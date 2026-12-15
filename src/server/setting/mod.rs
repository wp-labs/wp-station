//! 应用配置与工作区路径模型。
//!
//! 负责加载 `config/config.toml`、提供默认值，
//! 并集中定义服务运行时使用的设置结构体。

mod defaults;

use config::{Config, File};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use strum::{AsRefStr, Display, EnumString};

use self::defaults::{
    default_connect_timeout, default_database_host, default_database_name,
    default_database_password, default_database_port, default_database_username,
    default_idle_timeout, default_max_connections, default_max_retries_admin_api,
    default_min_connections, default_poll_interval, default_poll_timeout, default_ssl_mode,
};
use crate::utils::{ProjectArea, SystemKind, layout_for_system};

pub(crate) use self::defaults::default_data_collect_url;

/// 日志输出配置。
#[derive(Debug, Deserialize, Clone)]
pub struct LogConf {
    pub level: String,
    pub output: String,
    pub output_path: String,
}

impl Default for LogConf {
    fn default() -> Self {
        LogConf {
            level: "debug".to_string(),
            output: "Console".to_string(),
            output_path: "./logs/".to_string(),
        }
    }
}

/// Web 服务监听配置。
#[derive(Debug, Deserialize, Clone)]
pub struct WebConf {
    pub host: String,
    pub port: u16,
}

impl Default for WebConf {
    fn default() -> Self {
        WebConf {
            host: "0.0.0.0".to_string(),
            port: 8081,
        }
    }
}

/// 数据库连接配置。
#[derive(Debug, Deserialize, Clone)]
pub struct DatabaseConf {
    #[serde(default)]
    pub url: String,
    #[serde(default = "default_database_host")]
    pub host: String,
    #[serde(default = "default_database_port")]
    pub port: u16,
    #[serde(default = "default_database_name")]
    pub name: String,
    #[serde(default = "default_database_username")]
    pub username: String,
    #[serde(default = "default_database_password")]
    pub password: String,
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
    #[serde(default = "default_min_connections")]
    pub min_connections: u32,
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout: u64,
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout: u64,
    #[serde(default = "default_ssl_mode")]
    pub ssl_mode: String,
}

/// 数据库类型枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, AsRefStr)]
#[strum(serialize_all = "snake_case")]
pub enum DatabaseKind {
    Postgres,
    Sqlite,
}

impl Default for DatabaseConf {
    fn default() -> Self {
        DatabaseConf {
            url: String::new(),
            host: default_database_host(),
            port: default_database_port(),
            name: default_database_name(),
            username: default_database_username(),
            password: default_database_password(),
            max_connections: default_max_connections(),
            min_connections: default_min_connections(),
            connect_timeout: default_connect_timeout(),
            idle_timeout: default_idle_timeout(),
            ssl_mode: default_ssl_mode(),
        }
    }
}

impl DatabaseConf {
    /// 返回数据库类型。
    pub fn database_kind(&self) -> DatabaseKind {
        let url = self.url.trim().to_ascii_lowercase();
        if url.starts_with("sqlite:") {
            DatabaseKind::Sqlite
        } else {
            DatabaseKind::Postgres
        }
    }

    /// 生成连接字符串
    pub fn connection_string(&self) -> String {
        if !self.url.trim().is_empty() {
            let url = self.url.trim();
            return if matches!(self.database_kind(), DatabaseKind::Sqlite) {
                self.resolve_sqlite_url(url)
            } else {
                url.to_string()
            };
        }
        format!(
            "postgresql://{}:{}@{}:{}/{}",
            self.username, self.password, self.host, self.port, self.name
        )
    }

    /// 生成连接字符串（带 SSL 模式）
    pub fn connection_string_with_options(&self) -> String {
        if !self.url.trim().is_empty() {
            return self.connection_string();
        }
        match self.database_kind() {
            DatabaseKind::Sqlite => self.connection_string(),
            DatabaseKind::Postgres => {
                format!("{}?sslmode={}", self.connection_string(), self.ssl_mode)
            }
        }
    }

    /// 将 SQLite 相对路径固定到应用工作区，避免连接池新建连接时随进程 cwd 变化。
    fn resolve_sqlite_url(&self, url: &str) -> String {
        let (base, suffix) = url
            .find(['?', '#'])
            .map(|index| (&url[..index], &url[index..]))
            .unwrap_or((url, ""));
        let (prefix, raw_path) = if let Some(path) = base.strip_prefix("sqlite://") {
            ("sqlite://", path)
        } else if let Some(path) = base.strip_prefix("sqlite:") {
            ("sqlite:", path)
        } else {
            return url.to_string();
        };

        if raw_path.is_empty() || raw_path == ":memory:" {
            return url.to_string();
        }

        let path = Path::new(raw_path);
        if path.is_absolute() {
            return url.to_string();
        }

        let absolute_path = Setting::workspace_root().join(path);
        format!("{}{}{}", prefix, absolute_path.display(), suffix)
    }

    /// 生成用于日志输出的脱敏数据库描述
    pub fn safe_summary(&self) -> String {
        match self.database_kind() {
            DatabaseKind::Sqlite => {
                let sqlite_url = self.connection_string();
                let path = sqlite_url
                    .trim_start_matches("sqlite://")
                    .trim_start_matches("sqlite:");
                format!("sqlite:{}", path)
            }
            DatabaseKind::Postgres => {
                if !self.url.trim().is_empty() {
                    "postgres:url(provided)".to_string()
                } else {
                    format!(
                        "{}@{}:{}/{}?sslmode={}",
                        self.username, self.host, self.port, self.name, self.ssl_mode
                    )
                }
            }
        }
    }
}

/// 四个工作区使用的 Git 远端地址与机器人认证信息。
///
/// WFusion 的每个配置仓库包含完整的项目目录树，因此两个 release group 共用一个 URL。
#[derive(Debug, Deserialize, Clone, Default)]
pub struct GitConf {
    #[serde(default)]
    pub wp_infra_url: String,
    #[serde(default)]
    pub wp_models_url: String,
    #[serde(default)]
    pub wf_sec_url: String,
    #[serde(default)]
    pub wf_ops_url: String,
    #[serde(default, rename = "wparse_infra_url")]
    pub legacy_wp_infra_url: String,
    #[serde(default, rename = "wparse_models_url")]
    pub legacy_wp_models_url: String,
    #[serde(default, rename = "wfusion_sec_url")]
    pub legacy_wf_sec_url: String,
    #[serde(default, rename = "wfusion_ops_url")]
    pub legacy_wf_ops_url: String,
    #[serde(default)]
    pub wp_models_branch: String,
    #[serde(default)]
    pub wp_infra_branch: String,
    #[serde(default)]
    pub wf_sec_branch: String,
    #[serde(default)]
    pub wf_ops_branch: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

/// Assist 外部服务配置。
#[derive(Debug, Deserialize, Clone, Default)]
pub struct AssistConf {
    pub base_url: String,
    #[serde(default)]
    pub callback_base_url: String,
}

/// 设备管理接口配置。
///
/// 当前由 `wparse` / `wfusion` 共用，用于：
/// - 访问协议（HTTP/HTTPS）
/// - TLS CA 证书
/// - 发布轮询节奏
#[derive(Debug, Deserialize, Clone)]
pub struct AdminApiConf {
    pub enabled: bool,
    #[serde(default)]
    pub ca_file: String,
    #[serde(default = "default_poll_interval")]
    pub poll_interval_seconds: u64,
    #[serde(default = "default_poll_timeout")]
    pub poll_timeout_seconds: u64,
    #[serde(default = "default_max_retries_admin_api")]
    pub max_retries: u32,
}

/// 前端特性开关相关配置。
#[derive(Debug, Deserialize, Clone)]
pub struct FeaturesConf {
    #[serde(default = "default_data_collect_url")]
    pub data_collect_url: String,
}

impl Default for FeaturesConf {
    fn default() -> Self {
        FeaturesConf {
            data_collect_url: default_data_collect_url(),
        }
    }
}

/// 应用顶层运行配置。
#[derive(Debug, Deserialize, Clone)]
pub struct Setting {
    pub log: LogConf,
    pub web: WebConf,
    pub database: DatabaseConf,
    #[serde(default)]
    pub git: GitConf,
    #[serde(default)]
    pub assist: AssistConf,
    pub admin_api: AdminApiConf,
    #[serde(default)]
    pub features: FeaturesConf,
}

/// 单个系统的 models/infra 仓库根目录。
///
/// `connectors_root` 保留为文件读写兼容字段，值与 `infra_root` 相同。
#[derive(Debug, Clone)]
pub struct RepoLayout {
    pub models_root: PathBuf,
    pub infra_root: PathBuf,
    pub connectors_root: PathBuf,
    /// WFusion 仓库包含 models、conf、connectors、topology 整棵项目树。
    pub single_repo: bool,
}

impl Default for Setting {
    fn default() -> Self {
        Setting {
            log: LogConf::default(),
            web: WebConf::default(),
            database: DatabaseConf::default(),
            git: GitConf::default(),
            assist: AssistConf::default(),
            admin_api: AdminApiConf {
                enabled: true,
                ca_file: String::new(),
                poll_interval_seconds: default_poll_interval(),
                poll_timeout_seconds: default_poll_timeout(),
                max_retries: default_max_retries_admin_api(),
            },
            features: FeaturesConf::default(),
        }
    }
}

impl Setting {
    /// 从配置文件和环境变量加载运行配置。
    pub fn load() -> Self {
        static SETTING: OnceLock<Setting> = OnceLock::new();

        SETTING
            .get_or_init(|| {
                let config_path = "config/config.toml";

                if !Path::new(&config_path).exists() {
                    panic!(
                        "配置文件 {} 不存在，请先创建配置文件再启动服务",
                        config_path
                    );
                }

                // 本地私密配置可覆盖基础配置；环境变量优先级最高。
                // config.local.toml 专门存放本机凭据，并由 .gitignore 排除。
                let local_config_path = "config/config.local.toml";
                let mut builder = Config::builder().add_source(File::with_name(config_path));
                if Path::new(local_config_path).exists() {
                    builder = builder.add_source(File::with_name(local_config_path));
                }

                // 环境变量可覆盖配置文件中的任意字段
                // 格式：WP_STATION__DATABASE__HOST、WP_STATION__DATABASE__NAME 等
                // 前缀与首层 key、各层 key 之间统一用双下划线 __ 分隔
                let builder = builder.add_source(
                    config::Environment::with_prefix("WP_STATION")
                        .separator("__")
                        .try_parsing(true),
                );

                let config = builder.build().unwrap_or_else(|err| {
                    panic!("读取配置文件 {} 失败: {}", config_path, err);
                });

                config.try_deserialize().unwrap_or_else(|err| {
                    panic!("解析配置文件 {} 失败: {}", config_path, err);
                })
            })
            .clone()
    }

    /// 获取工作空间根目录（配置文件所在目录的父目录）
    pub fn workspace_root() -> &'static std::path::PathBuf {
        static WORKSPACE_ROOT: OnceLock<std::path::PathBuf> = OnceLock::new();

        WORKSPACE_ROOT.get_or_init(|| {
            // 在服务启动时保存当前工作目录
            std::env::current_dir().unwrap_or_else(|err| panic!("无法获取当前工作目录: {}", err))
        })
    }

    /// 返回 `wparse` 的固定双仓库布局。
    pub fn wparse_layout(&self) -> RepoLayout {
        layout_for_system(SystemKind::Wparse).as_repo_layout()
    }

    /// 返回一个工作区/区域配置的远端地址。WFusion 的两个区域共用一个仓库。
    pub fn git_remote_url(&self, system: SystemKind, area: crate::utils::ProjectArea) -> &str {
        use crate::utils::ProjectArea;
        match (system, area) {
            (SystemKind::Wparse, ProjectArea::Infra)
                if !self.git.legacy_wp_infra_url.is_empty() =>
            {
                &self.git.legacy_wp_infra_url
            }
            (SystemKind::Wparse, ProjectArea::Models)
                if !self.git.legacy_wp_models_url.is_empty() =>
            {
                &self.git.legacy_wp_models_url
            }
            (SystemKind::WfusionSec, _) if !self.git.legacy_wf_sec_url.is_empty() => {
                &self.git.legacy_wf_sec_url
            }
            (SystemKind::WfusionOps, _) if !self.git.legacy_wf_ops_url.is_empty() => {
                &self.git.legacy_wf_ops_url
            }
            (SystemKind::Wparse, ProjectArea::Infra) => &self.git.wp_infra_url,
            (SystemKind::Wparse, ProjectArea::Models) => &self.git.wp_models_url,
            (SystemKind::WfusionSec, _) => &self.git.wf_sec_url,
            (SystemKind::WfusionOps, _) => &self.git.wf_ops_url,
        }
    }

    pub fn git_target_branch(&self, system: SystemKind) -> &str {
        self.git_target_branch_for_area(system, ProjectArea::Models)
    }

    pub fn git_target_branch_for_area(&self, system: SystemKind, area: ProjectArea) -> &str {
        let configured = match system {
            SystemKind::Wparse => match area {
                ProjectArea::Models => &self.git.wp_models_branch,
                ProjectArea::Infra => &self.git.wp_infra_branch,
            },
            SystemKind::WfusionSec => &self.git.wf_sec_branch,
            SystemKind::WfusionOps => &self.git.wf_ops_branch,
        };
        if configured.is_empty() {
            "main"
        } else {
            configured
        }
    }

    pub fn git_baseline_version(&self, system: SystemKind) -> String {
        let branch = self.git_target_branch(system);
        if branch == "main" {
            "v1.0.0".to_string()
        } else {
            format!("v1.0.0-{branch}")
        }
    }
}
