//! 从 Doris `intel.stix_object` 读取 MITRE ATT&CK 分类字典，并原子切换 Redis Hash。

use std::collections::BTreeMap;
use std::env;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use redis::AsyncCommands;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::Row;
use sqlx::SqlitePool;
use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions};
use tracing::{info, warn};

use crate::RunHistory;

const PAGE_SIZE: i64 = 5000;
const META_KEY: &str = "attck:taxonomy:meta";
const TACTICS_KEY: &str = "attck:taxonomy:tactics";
const TECHNIQUES_KEY: &str = "attck:taxonomy:techniques";
const REVOKED_KEY: &str = "attck:taxonomy:revoked_by";
const OBJECT_SQL: &str = "SELECT \
    id, \
    type, \
    COALESCE(name, '') AS name, \
    COALESCE(DATE_FORMAT(modified, '%Y-%m-%d %H:%i:%s'), '') AS modified_at, \
    COALESCE(get_json_string(CAST(object_data AS STRING), '$.x_mitre_version'), '') AS x_mitre_version, \
    COALESCE(get_json_string(CAST(object_data AS STRING), '$.x_mitre_attack_spec_version'), '') AS x_mitre_attack_spec_version, \
    COALESCE(get_json_string(CAST(object_data AS STRING), '$.x_mitre_shortname'), '') AS x_mitre_shortname, \
    COALESCE(CAST(json_extract(CAST(object_data AS STRING), '$.revoked') AS STRING), '0') AS revoked, \
    COALESCE(CAST(json_extract(CAST(object_data AS STRING), '$.x_mitre_deprecated') AS STRING), '0') AS x_mitre_deprecated, \
    COALESCE(get_json_string(CAST(object_data AS STRING), '$.external_references'), '[]') AS external_references, \
    COALESCE(get_json_string(CAST(object_data AS STRING), '$.kill_chain_phases'), '[]') AS kill_chain_phases, \
    COALESCE(get_json_string(CAST(object_data AS STRING), '$.x_mitre_platforms'), '[]') AS x_mitre_platforms, \
    COALESCE(get_json_string(CAST(object_data AS STRING), '$.x_mitre_data_sources'), '[]') AS x_mitre_data_sources \
FROM intel.stix_object \
WHERE x_source = 'attack-stix' \
  AND type IN ('x-mitre-collection', 'x-mitre-tactic', 'attack-pattern', 'x-mitre-data-component') \
  AND id > ? \
ORDER BY id \
LIMIT 5000";
const RELATION_SQL: &str = "SELECT \
    id, \
    get_json_string(CAST(object_data AS STRING), '$.source_ref') AS source_ref, \
    get_json_string(CAST(object_data AS STRING), '$.target_ref') AS target_ref \
FROM intel.stix_object \
WHERE type = 'relationship' \
  AND x_source = 'attack-stix' \
  AND get_json_string(CAST(object_data AS STRING), '$.relationship_type') = 'revoked-by' \
  AND get_json_string(CAST(object_data AS STRING), '$.source_ref') LIKE 'attack-pattern--%' \
  AND get_json_string(CAST(object_data AS STRING), '$.target_ref') LIKE 'attack-pattern--%' \
  AND id > ? \
ORDER BY id \
LIMIT 5000";
const SWITCH_SCRIPT: &str = r#"
local keys = {KEYS[1], KEYS[2], KEYS[3], KEYS[4]}
local staging = {KEYS[5], KEYS[6], KEYS[7], KEYS[8]}
if redis.call('TYPE', staging[1]).ok ~= 'string' then
    return redis.error_reply('invalid meta staging type')
end
local meta_type = redis.call('TYPE', keys[1]).ok
if meta_type ~= 'none' and meta_type ~= 'string' then
    return redis.error_reply('invalid meta key type')
end
for i=2,4 do
    local expected = tonumber(ARGV[i - 1])
    local source_type = redis.call('TYPE', staging[i]).ok
    local target_type = redis.call('TYPE', keys[i]).ok
    if target_type ~= 'none' and target_type ~= 'hash' then
        return redis.error_reply('invalid target key type')
    end
    if expected == 0 then
        if source_type ~= 'none' and source_type ~= 'hash' then
            return redis.error_reply('invalid staging key type')
        end
        if source_type == 'hash' and redis.call('HLEN', staging[i]) ~= 0 then
            return redis.error_reply('staging key count changed')
        end
    else
        if source_type ~= 'hash' then
            return redis.error_reply('invalid staging key type')
        end
        if redis.call('HLEN', staging[i]) ~= expected then
            return redis.error_reply('staging key count changed')
        end
    end
end
redis.call('RENAME', staging[1], keys[1])
redis.call('PERSIST', keys[1])
for i=2,4 do
    if redis.call('EXISTS', staging[i]) == 1 then
        redis.call('RENAME', staging[i], keys[i])
        redis.call('PERSIST', keys[i])
    else
        redis.call('DEL', keys[i])
    end
end
return 1
"#;

const TACTIC_ZH: &[(&str, &str)] = &[
    ("TA0043", "侦察"),
    ("TA0042", "资源开发"),
    ("TA0001", "初始访问"),
    ("TA0002", "执行"),
    ("TA0003", "持久化"),
    ("TA0004", "权限提升"),
    ("TA0005", "隐蔽"),
    ("TA0112", "防御削弱"),
    ("TA0006", "凭证访问"),
    ("TA0007", "发现"),
    ("TA0008", "横向移动"),
    ("TA0009", "收集"),
    ("TA0010", "数据渗出"),
    ("TA0011", "命令与控制"),
    ("TA0040", "影响"),
];

/// 部署环境注入的 ATT&CK 同步连接与周期。
#[derive(Clone)]
pub struct AttckSyncConfig {
    pub doris_host: String,
    pub doris_port: u16,
    pub doris_user: String,
    pub doris_password: String,
    pub doris_database: String,
    pub redis_url: String,
    pub interval: Duration,
}

impl AttckSyncConfig {
    /// 缺少 Doris 或 Redis 地址时不启用；周期默认 3600 秒。
    pub fn from_env() -> Result<Option<Self>> {
        let Ok(doris_host) = env::var("WP_KSYNC_DORIS_HOST") else {
            return Ok(None);
        };
        let Ok(redis_url) = env::var("WP_KSYNC_REDIS_URL") else {
            return Ok(None);
        };
        if doris_host.trim().is_empty() || redis_url.trim().is_empty() {
            bail!("ATT&CK 同步连接地址不能为空");
        }
        let doris_port = env::var("WP_KSYNC_DORIS_PORT")
            .unwrap_or_else(|_| "9030".into())
            .parse()
            .context("Doris 端口无效")?;
        let seconds: u64 = env::var("WP_KSYNC_ATTCK_INTERVAL")
            .unwrap_or_else(|_| "3600".into())
            .parse()
            .context("ATT&CK 同步周期无效")?;
        if seconds < 60 {
            bail!("ATT&CK 同步周期不能短于 60 秒");
        }
        Ok(Some(Self {
            doris_host,
            doris_port,
            doris_user: env::var("WP_KSYNC_DORIS_USER").unwrap_or_else(|_| "root".into()),
            doris_password: env::var("WP_KSYNC_DORIS_PASSWORD").unwrap_or_default(),
            doris_database: "intel".into(),
            redis_url,
            interval: Duration::from_secs(seconds),
        }))
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AttckRun {
    pub id: i64,
    pub status: String,
    pub stage: String,
    pub read_count: i64,
    pub invalid_count: i64,
    pub tactic_count: i64,
    pub technique_count: i64,
    pub revoked_count: i64,
    pub data_component_count: i64,
    pub version: Option<String>,
    pub error: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AttckSyncStatus {
    pub configured: bool,
    pub interval_seconds: Option<u64>,
    pub version: Option<String>,
    pub tactic_count: Option<i64>,
    pub technique_count: Option<i64>,
    pub data_component_count: Option<i64>,
    pub latest_run: Option<AttckRun>,
    pub latest_success_run: Option<AttckRun>,
    pub error: Option<String>,
}

impl AttckSyncStatus {
    pub fn unconfigured() -> Self {
        Self {
            configured: false,
            interval_seconds: None,
            version: None,
            tactic_count: None,
            technique_count: None,
            data_component_count: None,
            latest_run: None,
            latest_success_run: None,
            error: None,
        }
    }

    pub fn unavailable(error: impl Into<String>) -> Self {
        Self {
            configured: true,
            error: Some(error.into()),
            ..Self::unconfigured()
        }
    }
}

#[derive(Clone)]
pub struct AttckSyncService {
    doris: MySqlPool,
    target: SqlitePool,
    redis: redis::Client,
    interval: Duration,
}

impl AttckSyncService {
    pub async fn connect(config: AttckSyncConfig, target: SqlitePool) -> Result<Self> {
        let mut doris_options = MySqlConnectOptions::new()
            .host(&config.doris_host)
            .port(config.doris_port)
            .username(&config.doris_user)
            .database(&config.doris_database);
        if !config.doris_password.is_empty() {
            doris_options = doris_options.password(&config.doris_password);
        }
        let doris = MySqlPoolOptions::new()
            .max_connections(2)
            .connect_with(doris_options)
            .await
            .context("连接 Doris 失败")?;
        let redis = redis::Client::open(config.redis_url).context("解析 Redis 地址失败")?;
        let mut connection = redis
            .get_multiplexed_async_connection()
            .await
            .context("连接 Redis 失败")?;
        let _: String = redis::cmd("PING")
            .query_async(&mut connection)
            .await
            .context("检查 Redis 失败")?;
        Ok(Self {
            doris,
            target,
            redis,
            interval: config.interval,
        })
    }

    pub async fn initialize(&self) -> Result<AttckSyncStatus> {
        sqlx::query(
            "UPDATE attck_sync_runs SET status='interrupted', stage='interrupted', \
             error='Station 重启导致任务中断', finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE status='running'",
        )
        .execute(&self.target)
        .await
        .context("恢复中断的 ATT&CK 任务失败")?;
        self.status().await
    }

    pub async fn status(&self) -> Result<AttckSyncStatus> {
        let mut connection = self
            .redis
            .get_multiplexed_async_connection()
            .await
            .context("读取 Redis ATT&CK 状态失败")?;
        let meta: Option<String> = connection.get(META_KEY).await.unwrap_or(None);
        let parsed = meta
            .as_deref()
            .and_then(|value| serde_json::from_str::<Value>(value).ok());
        let tactic_count: i64 = connection.hlen(TACTICS_KEY).await.unwrap_or(0);
        let technique_count: i64 = connection.hlen(TECHNIQUES_KEY).await.unwrap_or(0);
        let latest = sqlx::query(&format!("{RUN_SELECT} ORDER BY id DESC LIMIT 1"))
            .fetch_optional(&self.target)
            .await
            .context("读取最近 ATT&CK 任务失败")?;
        let success = sqlx::query(&format!(
            "{RUN_SELECT} WHERE status='succeeded' ORDER BY id DESC LIMIT 1"
        ))
        .fetch_optional(&self.target)
        .await
        .context("读取最近成功 ATT&CK 任务失败")?;
        Ok(AttckSyncStatus {
            configured: true,
            interval_seconds: Some(self.interval.as_secs()),
            version: parsed
                .as_ref()
                .and_then(|value| value.get("version"))
                .and_then(Value::as_str)
                .map(str::to_string),
            tactic_count: Some(tactic_count),
            technique_count: Some(technique_count),
            data_component_count: parsed
                .as_ref()
                .and_then(|value| value.get("data_component_count"))
                .and_then(Value::as_i64),
            latest_run: latest.map(parse_run).transpose()?,
            latest_success_run: success.map(parse_run).transpose()?,
            error: None,
        })
    }

    pub async fn history(&self, limit: i64, offset: i64) -> Result<RunHistory<AttckRun>> {
        let total: i64 = sqlx::query_scalar("SELECT count(*) FROM attck_sync_runs")
            .fetch_one(&self.target)
            .await?;
        let rows = sqlx::query(&format!("{RUN_SELECT} ORDER BY id DESC LIMIT $1 OFFSET $2"))
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.target)
            .await?;
        Ok(RunHistory {
            items: rows
                .into_iter()
                .map(parse_run)
                .collect::<Result<Vec<_>>>()?,
            total,
        })
    }

    pub async fn clear_history(&self) -> Result<u64> {
        let mut transaction = self.target.begin().await?;
        let running: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM attck_sync_runs WHERE status='running')",
        )
        .fetch_one(&mut *transaction)
        .await?;
        if running {
            bail!("ATT&CK 同步正在执行，完成后才能清空历史");
        }
        let deleted = sqlx::query("DELETE FROM attck_sync_runs")
            .execute(&mut *transaction)
            .await?
            .rows_affected();
        transaction.commit().await?;
        Ok(deleted)
    }

    pub fn spawn_timer(&self) {
        let service = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(duration_until_next_tick(service.interval)).await;
                if let Err(error) = service.run_once().await {
                    warn!("ATT&CK 定时同步失败: error={:#}", error);
                }
            }
        });
    }

    pub async fn run_once(&self) -> Result<AttckRun> {
        let row = sqlx::query(
            "INSERT INTO attck_sync_runs(status,stage,started_at) VALUES ('running','reading',strftime('%Y-%m-%dT%H:%M:%fZ','now')) \
             RETURNING id",
        )
        .fetch_one(&self.target)
        .await
        .context("创建 ATT&CK 任务失败，可能已有任务正在执行")?;
        let id: i64 = row.try_get("id")?;
        info!("ATT&CK 同步开始: run_id={}", id);
        let result = self.execute(id).await;
        match result {
            Ok(snapshot) => {
                sqlx::query(
                    "UPDATE attck_sync_runs SET status='succeeded',stage='completed', \
                     read_count=$2,invalid_count=$3,tactic_count=$4,technique_count=$5, \
                     revoked_count=$6,data_component_count=$7,version=$8, \
                     finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=$1",
                )
                .bind(id)
                .bind(snapshot.read)
                .bind(snapshot.invalid)
                .bind(snapshot.tactic_count)
                .bind(snapshot.technique_count)
                .bind(snapshot.revoked_count)
                .bind(snapshot.data_component_count)
                .bind(&snapshot.version)
                .execute(&self.target)
                .await
                .context("记录 ATT&CK 同步成功失败")?;
                info!(
                    "ATT&CK 同步完成: run_id={}, version={}, tactics={}, techniques={}",
                    id, snapshot.version, snapshot.tactic_count, snapshot.technique_count
                );
            }
            Err(error) => {
                let message = format!("{error:#}");
                sqlx::query(
                    "UPDATE attck_sync_runs SET status='failed',stage='failed', \
                     error=$2,finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=$1",
                )
                .bind(id)
                .bind(message.chars().take(500).collect::<String>())
                .execute(&self.target)
                .await
                .context("记录 ATT&CK 同步失败原因失败")?;
                bail!("{message}");
            }
        }
        self.run(id).await?.context("ATT&CK 运行记录不存在")
    }

    async fn run(&self, id: i64) -> Result<Option<AttckRun>> {
        let row = sqlx::query(&format!("{RUN_SELECT} WHERE id=$1"))
            .bind(id)
            .fetch_optional(&self.target)
            .await?;
        row.map(parse_run).transpose()
    }

    async fn execute(&self, id: i64) -> Result<Snapshot> {
        let meta_stage = format!("{META_KEY}:staging:{id}");
        let tactics_stage = format!("{TACTICS_KEY}:staging:{id}");
        let techniques_stage = format!("{TECHNIQUES_KEY}:staging:{id}");
        let revoked_stage = format!("{REVOKED_KEY}:staging:{id}");
        let mut redis = self.redis.get_multiplexed_async_connection().await?;
        let result = self
            .build_snapshot(
                &mut redis,
                &meta_stage,
                &tactics_stage,
                &techniques_stage,
                &revoked_stage,
            )
            .await;
        if result.is_err() {
            let _: redis::RedisResult<()> = redis::cmd("DEL")
                .arg(&meta_stage)
                .arg(&tactics_stage)
                .arg(&techniques_stage)
                .arg(&revoked_stage)
                .query_async(&mut redis)
                .await;
        }
        result
    }

    async fn build_snapshot(
        &self,
        redis: &mut redis::aio::MultiplexedConnection,
        meta_stage: &str,
        tactics_stage: &str,
        techniques_stage: &str,
        revoked_stage: &str,
    ) -> Result<Snapshot> {
        let _: i64 = redis::cmd("DEL")
            .arg(meta_stage)
            .arg(tactics_stage)
            .arg(techniques_stage)
            .arg(revoked_stage)
            .query_async(redis)
            .await?;
        let taxonomy = self.load_taxonomy().await?;
        if taxonomy.tactics.is_empty() || taxonomy.techniques.is_empty() {
            bail!("有效 ATT&CK 战术或技术为空，保留上一版 Redis 缓存");
        }
        write_hash(redis, tactics_stage, &taxonomy.tactics).await?;
        write_hash(redis, techniques_stage, &taxonomy.techniques).await?;
        write_hash(redis, revoked_stage, &taxonomy.revoked_by).await?;
        let _: () = redis
            .set(meta_stage, taxonomy.meta.to_string())
            .await
            .context("写入 ATT&CK 元信息失败")?;
        let _: bool = redis::cmd("EXPIRE")
            .arg(meta_stage)
            .arg(7200)
            .query_async(redis)
            .await?;
        let _: i64 = redis::cmd("EVAL")
            .arg(SWITCH_SCRIPT)
            .arg(8)
            .arg(META_KEY)
            .arg(TACTICS_KEY)
            .arg(TECHNIQUES_KEY)
            .arg(REVOKED_KEY)
            .arg(meta_stage)
            .arg(tactics_stage)
            .arg(techniques_stage)
            .arg(revoked_stage)
            .arg(taxonomy.tactics.len() as i64)
            .arg(taxonomy.techniques.len() as i64)
            .arg(taxonomy.revoked_by.len() as i64)
            .query_async(redis)
            .await
            .context("切换 Redis ATT&CK 字典失败")?;
        Ok(taxonomy.snapshot)
    }

    async fn load_taxonomy(&self) -> Result<Taxonomy> {
        let mut after_id = String::new();
        let mut read = 0i64;
        let mut invalid = 0i64;
        let mut collection: Option<CollectionMeta> = None;
        let mut tactics = BTreeMap::new();
        let mut short_name_to_tactic = BTreeMap::new();
        let mut pending_techniques = Vec::new();
        let mut data_component_count = 0i64;
        loop {
            let rows = sqlx::query(OBJECT_SQL)
                .bind(&after_id)
                .fetch_all(&self.doris)
                .await
                .context("分页读取 ATT&CK 对象失败")?;
            if rows.is_empty() {
                break;
            }
            let page_len = rows.len();
            for row in rows {
                after_id = row.try_get("id")?;
                read += 1;
                let object_type: String = row.try_get("type")?;
                match object_type.as_str() {
                    "x-mitre-collection" => {
                        collection = Some(CollectionMeta {
                            version: row.try_get::<String, _>("x_mitre_version")?,
                            spec: row.try_get::<String, _>("x_mitre_attack_spec_version")?,
                            modified: row.try_get::<String, _>("modified_at")?,
                        });
                    }
                    "x-mitre-tactic" => {
                        let Some(id) =
                            mitre_external_id(&row.try_get::<String, _>("external_references")?)
                        else {
                            invalid += 1;
                            continue;
                        };
                        let short_name: String = row.try_get("x_mitre_shortname")?;
                        let name_en: String = row.try_get("name")?;
                        let name_zh = tactic_zh(&id).unwrap_or(&name_en).to_string();
                        short_name_to_tactic.insert(short_name.clone(), id.clone());
                        tactics.insert(
                            id.clone(),
                            json!({
                                "id": id,
                                "short_name": short_name,
                                "name_en": name_en,
                                "name_zh": name_zh,
                                "enterprise_observable": true,
                            })
                            .to_string(),
                        );
                    }
                    "attack-pattern" => {
                        let Some(external_id) =
                            mitre_external_id(&row.try_get::<String, _>("external_references")?)
                        else {
                            invalid += 1;
                            continue;
                        };
                        pending_techniques.push(PendingTechnique {
                            stix_id: row.try_get("id")?,
                            external_id,
                            name_en: row.try_get("name")?,
                            revoked: parse_flag(&row.try_get::<String, _>("revoked")?),
                            deprecated: parse_flag(
                                &row.try_get::<String, _>("x_mitre_deprecated")?,
                            ),
                            kill_chain_phases: row.try_get("kill_chain_phases")?,
                            platforms: row.try_get("x_mitre_platforms")?,
                            data_sources: row.try_get("x_mitre_data_sources")?,
                        });
                    }
                    "x-mitre-data-component" => {
                        data_component_count += 1;
                    }
                    _ => {}
                }
            }
            if page_len < PAGE_SIZE as usize {
                break;
            }
        }

        let mut stix_to_technique = BTreeMap::new();
        let mut techniques = BTreeMap::new();
        for item in pending_techniques {
            stix_to_technique.insert(item.stix_id, item.external_id.clone());
            let mut body = Map::new();
            body.insert("name_en".into(), Value::String(item.name_en.clone()));
            body.insert("name_zh".into(), Value::String(item.name_en));
            body.insert(
                "tactics".into(),
                Value::Array(
                    tactic_ids_from_phases(&item.kill_chain_phases, &short_name_to_tactic)
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ),
            );
            body.insert(
                "data_components".into(),
                Value::Array(
                    parse_string_array(&item.data_sources)
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ),
            );
            body.insert(
                "platforms".into(),
                Value::Array(
                    parse_string_array(&item.platforms)
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ),
            );
            body.insert("revoked".into(), Value::Bool(item.revoked));
            body.insert("deprecated".into(), Value::Bool(item.deprecated));
            if let Some(parent) = technique_parent(&item.external_id) {
                body.insert("parent".into(), Value::String(parent));
            }
            techniques.insert(item.external_id, Value::Object(body).to_string());
        }

        let mut after_rel = String::new();
        let mut revoked_stix = Vec::new();
        loop {
            let rows = sqlx::query(RELATION_SQL)
                .bind(&after_rel)
                .fetch_all(&self.doris)
                .await
                .context("分页读取 ATT&CK 废止关系失败")?;
            if rows.is_empty() {
                break;
            }
            let page_len = rows.len();
            for row in rows {
                after_rel = row.try_get("id")?;
                read += 1;
                let source: Option<String> = row.try_get("source_ref")?;
                let target: Option<String> = row.try_get("target_ref")?;
                match (source, target) {
                    (Some(source), Some(target)) => revoked_stix.push((source, target)),
                    _ => invalid += 1,
                }
            }
            if page_len < PAGE_SIZE as usize {
                break;
            }
        }

        let mut revoked_by = BTreeMap::new();
        for (source, target) in revoked_stix {
            match (
                stix_to_technique.get(&source),
                stix_to_technique.get(&target),
            ) {
                (Some(old_id), Some(new_id)) => {
                    revoked_by.insert(old_id.clone(), new_id.clone());
                    if let Some(payload) = techniques.get_mut(old_id)
                        && let Ok(mut value) = serde_json::from_str::<Value>(payload)
                    {
                        value.as_object_mut().map(|object| {
                            object.insert("revoked_by".into(), Value::String(new_id.clone()))
                        });
                        *payload = value.to_string();
                    }
                }
                _ => invalid += 1,
            }
        }

        let collection = collection.context("未找到 ATT&CK collection 版本信息")?;
        if tactics.is_empty() || techniques.is_empty() {
            bail!("Doris ATT&CK 结果为空，保留上一版 Redis 缓存");
        }
        let active = techniques
            .values()
            .filter(|payload| {
                serde_json::from_str::<Value>(payload)
                    .ok()
                    .and_then(|value| value.get("revoked").and_then(Value::as_bool))
                    != Some(true)
                    && serde_json::from_str::<Value>(payload)
                        .ok()
                        .and_then(|value| value.get("deprecated").and_then(Value::as_bool))
                        != Some(true)
            })
            .count() as i64;
        let revoked_technique_count = techniques
            .values()
            .filter(|payload| {
                serde_json::from_str::<Value>(payload)
                    .ok()
                    .and_then(|value| value.get("revoked").and_then(Value::as_bool))
                    == Some(true)
            })
            .count() as i64;
        let deprecated_technique_count = techniques
            .values()
            .filter(|payload| {
                serde_json::from_str::<Value>(payload)
                    .ok()
                    .and_then(|value| value.get("deprecated").and_then(Value::as_bool))
                    == Some(true)
            })
            .count() as i64;
        let meta = json!({
            "framework": "MITRE ATT&CK Enterprise",
            "version": collection.version,
            "attack_spec_version": collection.spec,
            "modified": collection.modified,
            "source": "intel.stix_object (attack-stix)",
            "tactic_count": tactics.len(),
            "active_technique_count": active,
            "revoked_technique_count": revoked_technique_count,
            "deprecated_technique_count": deprecated_technique_count,
            "returned_technique_count": techniques.len(),
            "data_component_count": data_component_count,
        });
        Ok(Taxonomy {
            snapshot: Snapshot {
                read,
                invalid,
                tactic_count: tactics.len() as i64,
                technique_count: techniques.len() as i64,
                revoked_count: revoked_by.len() as i64,
                data_component_count,
                version: collection.version,
            },
            meta,
            tactics,
            techniques,
            revoked_by,
        })
    }
}

const RUN_SELECT: &str = "SELECT id,status,stage,read_count,invalid_count,tactic_count,technique_count, \
     revoked_count,data_component_count,version,error,started_at,finished_at FROM attck_sync_runs";

struct PendingTechnique {
    stix_id: String,
    external_id: String,
    name_en: String,
    revoked: bool,
    deprecated: bool,
    kill_chain_phases: String,
    platforms: String,
    data_sources: String,
}

struct CollectionMeta {
    version: String,
    spec: String,
    modified: String,
}

struct Snapshot {
    read: i64,
    invalid: i64,
    tactic_count: i64,
    technique_count: i64,
    revoked_count: i64,
    data_component_count: i64,
    version: String,
}

struct Taxonomy {
    snapshot: Snapshot,
    meta: Value,
    tactics: BTreeMap<String, String>,
    techniques: BTreeMap<String, String>,
    revoked_by: BTreeMap<String, String>,
}

async fn write_hash(
    redis: &mut redis::aio::MultiplexedConnection,
    key: &str,
    values: &BTreeMap<String, String>,
) -> Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    let mut command = redis::cmd("HSET");
    command.arg(key);
    for (field, value) in values {
        command.arg(field).arg(value);
    }
    let _: i64 = command
        .query_async(redis)
        .await
        .with_context(|| format!("写入 Redis Hash {key} 失败"))?;
    let _: bool = redis::cmd("EXPIRE")
        .arg(key)
        .arg(7200)
        .query_async(redis)
        .await?;
    Ok(())
}

fn duration_until_next_tick(period: Duration) -> Duration {
    let period_nanos = period.as_nanos();
    if period_nanos == 0 {
        return Duration::ZERO;
    }
    let elapsed_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let remainder = elapsed_nanos % period_nanos;
    let wait_nanos = if remainder == 0 {
        period_nanos
    } else {
        period_nanos - remainder
    };
    Duration::new(
        (wait_nanos / 1_000_000_000) as u64,
        (wait_nanos % 1_000_000_000) as u32,
    )
}

fn parse_flag(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "t"
    )
}

fn parse_string_array(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<Value>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| match value {
            Value::String(text) => Some(text),
            other => other.as_str().map(str::to_string),
        })
        .filter(|text| !text.is_empty())
        .collect()
}

fn mitre_external_id(raw: &str) -> Option<String> {
    let items = serde_json::from_str::<Vec<Value>>(raw).ok()?;
    items.into_iter().find_map(|item| {
        let source = item.get("source_name")?.as_str()?;
        if source != "mitre-attack" {
            return None;
        }
        item.get("external_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|id| !id.is_empty())
    })
}

fn tactic_ids_from_phases(
    raw: &str,
    short_name_to_tactic: &BTreeMap<String, String>,
) -> Vec<String> {
    serde_json::from_str::<Vec<Value>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| {
            let phase = item.get("phase_name")?.as_str()?;
            short_name_to_tactic.get(phase).cloned()
        })
        .collect()
}

fn technique_parent(external_id: &str) -> Option<String> {
    let (parent, rest) = external_id.split_once('.')?;
    if parent.is_empty() || rest.is_empty() {
        None
    } else {
        Some(parent.to_string())
    }
}

fn tactic_zh(id: &str) -> Option<&'static str> {
    TACTIC_ZH
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, name)| *name)
}

fn parse_run(row: sqlx::sqlite::SqliteRow) -> Result<AttckRun> {
    Ok(AttckRun {
        id: row.try_get("id")?,
        status: row.try_get("status")?,
        stage: row.try_get("stage")?,
        read_count: row.try_get("read_count")?,
        invalid_count: row.try_get("invalid_count")?,
        tactic_count: row.try_get("tactic_count")?,
        technique_count: row.try_get("technique_count")?,
        revoked_count: row.try_get("revoked_count")?,
        data_component_count: row.try_get("data_component_count")?,
        version: row.try_get("version")?,
        error: row.try_get("error")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use redis::AsyncCommands;

    #[test]
    fn parse_doris_boolean_flags() {
        assert!(parse_flag("1"));
        assert!(parse_flag("TRUE"));
        assert!(!parse_flag("0"));
        assert!(!parse_flag("false"));
    }

    #[test]
    fn extract_mitre_external_id_and_parent() {
        let refs = r#"[{"source_name":"mitre-attack","external_id":"T1562.003"}]"#;
        assert_eq!(mitre_external_id(refs).as_deref(), Some("T1562.003"));
        assert_eq!(technique_parent("T1562.003").as_deref(), Some("T1562"));
        assert_eq!(technique_parent("T1562"), None);
    }

    #[test]
    fn map_kill_chain_phase_to_tactic_id() {
        let mut map = BTreeMap::new();
        map.insert("stealth".into(), "TA0005".into());
        let phases = r#"[{"kill_chain_name":"mitre-attack","phase_name":"stealth"}]"#;
        assert_eq!(tactic_ids_from_phases(phases, &map), vec!["TA0005"]);
    }

    #[tokio::test]
    #[ignore = "needs WP_KSYNC_DORIS_* and WP_KSYNC_REDIS_URL"]
    async fn sync_taxonomy_from_doris_to_local_redis() {
        let config = AttckSyncConfig::from_env()
            .expect("config")
            .expect("ATT&CK sync env is not set");
        let db_path = std::env::temp_dir().join(format!("attck-sync-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db_path);
        let url = format!("sqlite://{}?mode=rwc", db_path.display());
        let pool = sqlx::SqlitePool::connect(&url).await.expect("sqlite");
        sqlx::query(
            "CREATE TABLE attck_sync_runs (\
             id INTEGER PRIMARY KEY AUTOINCREMENT, status TEXT NOT NULL, stage TEXT NOT NULL, \
             read_count INTEGER NOT NULL DEFAULT 0, invalid_count INTEGER NOT NULL DEFAULT 0, \
             tactic_count INTEGER NOT NULL DEFAULT 0, technique_count INTEGER NOT NULL DEFAULT 0, \
             revoked_count INTEGER NOT NULL DEFAULT 0, data_component_count INTEGER NOT NULL DEFAULT 0, \
             version TEXT, error TEXT, started_at TEXT NOT NULL, finished_at TEXT)",
        )
        .execute(&pool)
        .await
        .expect("create table");
        sqlx::query(
            "CREATE UNIQUE INDEX idx_attck_sync_one_running ON attck_sync_runs(status) WHERE status='running'",
        )
        .execute(&pool)
        .await
        .expect("create index");
        let service = AttckSyncService::connect(config, pool)
            .await
            .expect("connect");
        let run = service.run_once().await.expect("sync");
        assert_eq!(run.status, "succeeded");
        assert_eq!(run.tactic_count, 15);
        assert_eq!(run.technique_count, 867);
        assert_eq!(run.revoked_count, 149);
        assert_eq!(run.version.as_deref(), Some("19.2"));
        let redis_url = std::env::var("WP_KSYNC_REDIS_URL").expect("redis url");
        let client = redis::Client::open(redis_url).expect("redis client");
        let mut redis = client
            .get_multiplexed_async_connection()
            .await
            .expect("redis");
        let tactic: String = redis.hget(TACTICS_KEY, "TA0001").await.expect("TA0001");
        assert!(tactic.contains("Initial Access"));
        let revoked: String = redis.hget(REVOKED_KEY, "T1562").await.expect("T1562");
        assert_eq!(revoked, "T1685");
        let technique: String = redis
            .hget(TECHNIQUES_KEY, "T1562")
            .await
            .expect("technique");
        assert!(technique.contains("\"revoked\":true"));
        assert!(technique.contains("T1685"));
        let _ = std::fs::remove_file(&db_path);
    }
}
