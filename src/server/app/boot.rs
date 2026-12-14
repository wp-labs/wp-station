//! 应用启动阶段的初始化逻辑。
//!
//! 这一层只负责：
//! - 日志级别拼装
//! - 数据库和迁移初始化
//! - 外部依赖预热
//! - 项目 Git 仓库检查与后台同步
//! - 后台任务启动

use crate::db::device::migrate_plaintext_device_tokens;
use crate::db::{DeviceStatus, find_all_devices, get_pool, init_pool};
use crate::server::sync::{ensure_project_repositories, spawn_git_remote_sync_task};
use crate::server::{KnowledgeSyncState, Setting, spawn_release_task_runner};
use crate::utils::{WarpParseService, WfusionService, check_device_health};
use wp_station_migrations::MigratorTrait;

/// 为高噪音依赖追加模块级日志过滤，避免校验接口刷出大量中间过程日志。
pub(super) fn build_runtime_log_level(level: &str) -> String {
    let base_level = if level.trim().is_empty() {
        "debug"
    } else {
        level.trim()
    };

    let noisy_targets = ["orion_error", "wp_config", "wp_engine", "maxminddb"];

    let mut runtime_level = base_level.to_string();
    for target in noisy_targets {
        if !base_level.contains(&format!("{target}=")) {
            runtime_level.push(',');
            runtime_level.push_str(target);
            runtime_level.push_str("=warn");
        }
    }

    runtime_level
}

/// 完成应用启动前的所有初始化动作。
pub(super) async fn initialize_runtime(setting: &Setting) -> std::io::Result<KnowledgeSyncState> {
    info!("启动 WarpStation 服务器");
    info!("Web 地址: {}:{}", setting.web.host, setting.web.port);
    info!("数据库: {}", setting.database.safe_summary());

    init_pool(&setting.database).await.map_err(|e| {
        error!("数据库连接失败: {}", e);
        std::io::Error::other(format!("数据库连接失败: {}", e))
    })?;

    let pool = get_pool();
    wp_station_migrations::Migrator::up(pool.inner(), None)
        .await
        .map_err(|e| {
            error!("数据库迁移失败: {}", e);
            std::io::Error::other(format!("数据库迁移失败: {}", e))
        })?;
    info!("数据库迁移完成");

    let key_source = crate::utils::device_token::initialize_key().map_err(|error| {
        error!("设备 Token 加密密钥初始化失败: error={}", error);
        std::io::Error::other(error)
    })?;
    let migrated = migrate_plaintext_device_tokens().await.map_err(|error| {
        error!("设备 Token 加密迁移失败: error={}", error);
        std::io::Error::other(error)
    })?;
    info!(
        "设备 Token 加密检查完成: key_source={}, migrated={}",
        key_source.as_str(),
        migrated
    );

    preload_admin_api_tls(setting)?;

    match ensure_project_repositories().await {
        Ok(_) => {
            info!("项目 Git 仓库检查完成");
            spawn_release_task_runner(setting.admin_api.clone());
            spawn_git_remote_sync_task();
        }
        Err(e) => warn!("项目 Git 初始化停止，请在发布页面查看错误并手动重试: {}", e),
    }

    let sqlite_url = matches!(
        setting.database.database_kind(),
        crate::server::DatabaseKind::Sqlite
    )
    .then(|| setting.database.connection_string_with_options());
    let knowledge_sync_state = KnowledgeSyncState::initialize(sqlite_url.as_deref()).await;

    spawn_health_check_task();
    Ok(knowledge_sync_state)
}

/// 启动时预加载设备管理接口 TLS 证书，尽早暴露证书问题。
fn preload_admin_api_tls(setting: &Setting) -> std::io::Result<()> {
    if setting.admin_api.enabled {
        WarpParseService::preload_tls(&setting.admin_api).map_err(|e| {
            error!("WarpParse TLS 证书加载失败: {}", e);
            std::io::Error::other(format!("WarpParse TLS 证书加载失败: {}", e))
        })?;
        WfusionService::preload_tls(&setting.admin_api).map_err(|e| {
            error!("wfusion TLS 证书加载失败: {}", e);
            std::io::Error::other(format!("wfusion TLS 证书加载失败: {}", e))
        })?;
        info!("设备管理接口访问协议: https，TLS 证书加载完成");
    } else {
        info!("设备管理接口访问协议: http，已跳过 TLS 证书加载");
    }

    Ok(())
}

/// 后台健康检查定时任务：每 60 秒遍历所有非删除连接，调用 `/health` 更新状态。
///
/// 启动时立即执行一次，然后定时执行。
fn spawn_health_check_task() {
    tokio::spawn(async move {
        info!("启动时执行设备健康检查");
        match find_all_devices().await {
            Ok(devices) => {
                let count = devices.len();
                for device in devices {
                    if device.status != DeviceStatus::Deleted.as_ref() {
                        check_device_health(device.id).await;
                    }
                }
                info!("启动时设备健康检查完成，共检查 {} 台设备", count);
            }
            Err(e) => {
                warn!("启动时健康检查失败: {}", e);
            }
        }

        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(60)).await;

            match find_all_devices().await {
                Ok(devices) => {
                    let count = devices.len();
                    debug!("定时执行设备健康检查，共 {} 台设备", count);
                    for device in devices {
                        if device.status != DeviceStatus::Deleted.as_ref() {
                            check_device_health(device.id).await;
                        }
                    }
                }
                Err(e) => {
                    warn!("健康检查定时任务查询连接失败: {}", e);
                }
            }
        }
    });
}
