//! 发布阶段与状态摘要工具。
//!
//! 负责发布详情、发布列表、发布目标轨迹的序列化与反序列化，
//! 以及根据发布状态生成前端展示所需的阶段快照。

use crate::constants::release::{group_title, publish_label};
use crate::db::{Release, ReleaseStatus, ReleaseTarget};
use crate::error::AppError;
use crate::utils::format_beijing_time;

use super::{ReleaseDeviceDetail, StageSnapshot};

/// 根据发布状态和发布范围构造列表页/详情页的阶段摘要。
pub fn stage_summary_for_release(
    release_status: &ReleaseStatus,
    release_group: &str,
) -> Vec<StageSnapshot> {
    let publish_status = match release_status {
        ReleaseStatus::PASS => "pass",
        ReleaseStatus::FAIL => "fail",
        ReleaseStatus::PARTIAL_FAIL => "fail",
        ReleaseStatus::RUNNING => "running",
        _ => "pending",
    };

    vec![
        StageSnapshot {
            label: "沙盒".to_string(),
            status: "pass".to_string(),
            detail: Some("最近一次沙盒验证已通过".to_string()),
        },
        StageSnapshot {
            label: publish_label(release_group).to_string(),
            status: publish_status.to_string(),
            detail: Some(group_title(release_group).to_string()),
        },
    ]
}

/// 序列化发布摘要阶段信息。
pub fn serialize_stage_summary(stages: &[StageSnapshot]) -> String {
    serde_json::to_string(stages).unwrap_or_else(|_| "[]".to_string())
}

/// 序列化发布目标的阶段轨迹。
pub fn serialize_stage_trace(stages: &[StageSnapshot]) -> String {
    serde_json::to_string(stages).unwrap_or_else(|_| "[]".to_string())
}

/// 解析发布目标的阶段轨迹；解析失败时回退到默认轨迹。
pub fn parse_stage_trace(raw: Option<&str>) -> Vec<StageSnapshot> {
    raw.and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(default_target_stage_trace)
}

/// 默认的发布目标阶段轨迹。
pub fn default_target_stage_trace() -> Vec<StageSnapshot> {
    vec![
        StageSnapshot {
            label: "准备".to_string(),
            status: "pass".to_string(),
            detail: None,
        },
        StageSnapshot {
            label: "调用客户端".to_string(),
            status: "pending".to_string(),
            detail: None,
        },
        StageSnapshot {
            label: "运行状态".to_string(),
            status: "pending".to_string(),
            detail: None,
        },
    ]
}

/// 回滚场景下的发布目标阶段轨迹。
pub fn rollback_target_stage_trace() -> Vec<StageSnapshot> {
    vec![
        StageSnapshot {
            label: "准备".to_string(),
            status: "pass".to_string(),
            detail: Some("开启回滚流程".to_string()),
        },
        StageSnapshot {
            label: "调用客户端".to_string(),
            status: "pending".to_string(),
            detail: Some("重新推送旧版本配置".to_string()),
        },
        StageSnapshot {
            label: "运行状态".to_string(),
            status: "pending".to_string(),
            detail: None,
        },
    ]
}

/// 根据发布状态生成最简阶段摘要。
pub fn stage_summary_for_status(status: &ReleaseStatus) -> Vec<StageSnapshot> {
    let summary_status = match status {
        ReleaseStatus::PASS => "pass",
        ReleaseStatus::FAIL => "fail",
        ReleaseStatus::PARTIAL_FAIL => "fail",
        ReleaseStatus::RUNNING => "running",
        _ => "pending",
    };
    vec![StageSnapshot {
        label: "发布".to_string(),
        status: summary_status.to_string(),
        detail: None,
    }]
}

/// 构造发布列表和详情页使用的概要阶段信息。
pub(super) fn build_release_summary_stages(
    sandbox_ready: bool,
    release_status: &ReleaseStatus,
    release_group: &str,
) -> Vec<StageSnapshot> {
    let sandbox_stage = StageSnapshot {
        label: "沙盒".to_string(),
        status: if sandbox_ready { "pass" } else { "pending" }.to_string(),
        detail: None,
    };

    let publish_status = match release_status {
        ReleaseStatus::PASS => "pass",
        ReleaseStatus::FAIL | ReleaseStatus::PARTIAL_FAIL => "fail",
        ReleaseStatus::RUNNING => "running",
        ReleaseStatus::WAIT if sandbox_ready => "running",
        _ => "pending",
    };

    vec![
        sandbox_stage,
        StageSnapshot {
            label: publish_label(release_group).to_string(),
            status: publish_status.to_string(),
            detail: None,
        },
    ]
}

/// 构造还原发布专用阶段，避免把还原过程误显示成普通发布流程。
pub(super) fn build_restore_summary_stages(
    status: &str,
    phase: &str,
    release_group: &str,
    targets: &[ReleaseDeviceDetail],
) -> Vec<StageSnapshot> {
    let status = status.to_ascii_uppercase();
    let phase = phase.to_ascii_uppercase();
    let failed = matches!(status.as_str(), "FAIL" | "PARTIAL_FAIL" | "ROLLBACK_FAILED");
    let passed = status == "PASS";

    let history_status = match phase.as_str() {
        "QUEUED" => "pending",
        "PREPARING" => "running",
        "PREPARE_FAILED" => "fail",
        _ => "pass",
    };
    let git_status = match phase.as_str() {
        "QUEUED" => "pending",
        "PREPARING" => "running",
        "PREPARE_FAILED" => "fail",
        "PROMOTING" | "PROMOTE_PENDING" => "running",
        _ => "pass",
    };

    let mut stages = vec![
        StageSnapshot {
            label: "拉取历史副本".to_string(),
            status: history_status.to_string(),
            detail: None,
        },
        StageSnapshot {
            label: "发布还原 Git".to_string(),
            status: git_status.to_string(),
            detail: None,
        },
    ];

    for (group, label) in [
        ("models", "发布还原规则配置"),
        ("infra", "发布还原设施配置"),
    ] {
        if release_group != "all" && release_group != group {
            continue;
        }
        let group_targets = targets
            .iter()
            .filter(|target| target.release_group == group)
            .collect::<Vec<_>>();
        let group_status = if group_targets
            .iter()
            .any(|target| target.operation == "compensate" || target.status == "FAIL")
        {
            "fail"
        } else if !group_targets.is_empty()
            && group_targets
                .iter()
                .all(|target| matches!(target.status.as_str(), "SUCCESS" | "ROLLED_BACK"))
        {
            if failed
                && group_targets
                    .iter()
                    .any(|target| target.operation == "compensate")
            {
                "fail"
            } else {
                "pass"
            }
        } else if passed {
            "pass"
        } else {
            match (group, phase.as_str()) {
                ("models", "MODELS_RUNNING") | ("infra", "INFRA_RUNNING") => "running",
                ("models", "MODELS_SUCCESS")
                | ("models", "INFRA_RUNNING")
                | ("models", "INFRA_SUCCESS")
                | ("models", "PROMOTING")
                | ("models", "PROMOTE_PENDING")
                | ("infra", "INFRA_SUCCESS")
                | ("infra", "PROMOTING")
                | ("infra", "PROMOTE_PENDING") => "pass",
                (_, "PREPARE_FAILED") | (_, "COMPLETED") if failed => "fail",
                _ => "pending",
            }
        };
        stages.push(StageSnapshot {
            label: label.to_string(),
            status: group_status.to_string(),
            detail: None,
        });
    }

    stages
}

/// 从数据库中的字符串状态解析为发布状态枚举。
pub(super) fn parse_release_status(release: &Release) -> Result<ReleaseStatus, AppError> {
    release
        .status
        .parse::<ReleaseStatus>()
        .map_err(|_| AppError::Validation("无效的发布状态".to_string()))
}

/// 组装单台设备的发布详情。
pub(super) fn build_device_detail(
    target: &ReleaseTarget,
    device: Option<&crate::db::Device>,
) -> Result<ReleaseDeviceDetail, AppError> {
    let (ip, port, name, client_version, _config_version, last_seen_at) =
        if let Some(device) = device {
            (
                device.ip.clone(),
                device.port,
                device.name.clone(),
                device.client_version.clone(),
                device.config_version.clone(),
                device.last_seen_at.map(format_beijing_time),
            )
        } else {
            (
                "-".to_string(),
                0,
                None,
                None,
                None,
                Some(format_beijing_time(target.updated_at)),
            )
        };

    Ok(ReleaseDeviceDetail {
        id: target.id,
        device_id: target.device_id,
        release_group: target.release_group.clone(),
        device_name: name,
        ip,
        port,
        status: target.status.clone(),
        operation: target.operation.clone(),
        attempt_no: target.attempt_no,
        created_at: format_beijing_time(target.created_at),
        client_version,
        config_version: target.current_config_version.clone(),
        target_config_version: target.target_config_version.clone(),
        stage_trace: parse_stage_trace(target.stage_trace.as_deref()),
        error_message: target.error_message.clone(),
        request_summary: target.request_summary.clone(),
        response_status: target.response_status.clone(),
        response_summary: target.response_summary.clone(),
        last_seen_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};

    fn release(id: i32, status: &str, group: &str) -> Release {
        let now = Utc::now();
        Release {
            id,
            system: "wparse".to_string(),
            version: format!("v1.0.{id}"),
            release_group: group.to_string(),
            status: status.to_string(),
            pipeline: None,
            created_by: None,
            stages: None,
            error_message: None,
            created_at: now,
            updated_at: now,
            published_at: None,
        }
    }

    fn target(group: &str, status: &str, operation: &str) -> ReleaseTarget {
        let now = Utc::now();
        ReleaseTarget {
            id: 1,
            release_id: 1,
            device_id: 7,
            release_group: group.to_string(),
            status: status.to_string(),
            stage_trace: None,
            remote_job_id: None,
            rollback_job_id: None,
            current_config_version: Some("v1.0.0".to_string()),
            target_config_version: "v1.1.0".to_string(),
            client_version: Some("2.0.0".to_string()),
            error_message: None,
            next_poll_at: None,
            poll_attempts: 0,
            attempt_no: 1,
            operation: operation.to_string(),
            previous_group_version: None,
            request_summary: None,
            response_status: None,
            response_summary: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }

    fn detail(group: &str, status: &str, operation: &str) -> ReleaseDeviceDetail {
        build_device_detail(&target(group, status, operation), None).expect("build target detail")
    }

    fn stage_status<'a>(stages: &'a [StageSnapshot], label: &str) -> &'a str {
        stages
            .iter()
            .find(|stage| stage.label == label)
            .expect("stage exists")
            .status
            .as_str()
    }

    #[test]
    fn stage_summary_and_trace_helpers_cover_status_fallbacks() {
        for (status, expected) in [
            (ReleaseStatus::PASS, "pass"),
            (ReleaseStatus::FAIL, "fail"),
            (ReleaseStatus::PARTIAL_FAIL, "fail"),
            (ReleaseStatus::RUNNING, "running"),
            (ReleaseStatus::WAIT, "pending"),
            (ReleaseStatus::INIT, "pending"),
        ] {
            let summary = stage_summary_for_release(&status, "models");
            assert_eq!(summary.len(), 2);
            assert_eq!(summary[0].status, "pass");
            assert_eq!(summary[0].detail.as_deref(), Some("最近一次沙盒验证已通过"));
            assert_eq!(summary[1].status, expected);
            assert_eq!(stage_summary_for_status(&status)[0].status, expected);
        }

        assert_eq!(
            stage_summary_for_release(&ReleaseStatus::PASS, "infra")[1].label,
            publish_label("infra")
        );
        let default = default_target_stage_trace();
        assert_eq!(default.len(), 3);
        assert_eq!(default[0].status, "pass");
        assert_eq!(default[1].status, "pending");
        let rollback = rollback_target_stage_trace();
        assert_eq!(rollback[0].detail.as_deref(), Some("开启回滚流程"));
        assert_eq!(rollback[1].detail.as_deref(), Some("重新推送旧版本配置"));

        let serialized = serialize_stage_summary(&default);
        let trace = serialize_stage_trace(&default);
        assert_eq!(serialized, trace);
        assert_eq!(parse_stage_trace(Some(&trace)).len(), 3);
        assert_eq!(parse_stage_trace(None).len(), 3);
        assert_eq!(parse_stage_trace(Some("not-json")).len(), 3);
        assert!(parse_stage_trace(Some("[]")).is_empty());

        for (ready, status, expected_sandbox, expected_publish) in [
            (false, ReleaseStatus::PASS, "pending", "pass"),
            (true, ReleaseStatus::FAIL, "pass", "fail"),
            (true, ReleaseStatus::PARTIAL_FAIL, "pass", "fail"),
            (false, ReleaseStatus::RUNNING, "pending", "running"),
            (true, ReleaseStatus::WAIT, "pass", "running"),
            (false, ReleaseStatus::WAIT, "pending", "pending"),
            (false, ReleaseStatus::INIT, "pending", "pending"),
        ] {
            let stages = build_release_summary_stages(ready, &status, "models");
            assert_eq!(stage_status(&stages, "沙盒"), expected_sandbox);
            assert_eq!(
                stage_status(&stages, publish_label("models")),
                expected_publish
            );
        }

        assert!(matches!(
            parse_release_status(&release(1, "PASS", "models")),
            Ok(ReleaseStatus::PASS)
        ));
        assert!(matches!(
            parse_release_status(&release(1, "BROKEN", "models")),
            Err(AppError::Validation(_))
        ));
    }

    #[test]
    fn restore_summary_handles_phases_group_scopes_and_target_outcomes() {
        let empty = Vec::new();
        let queued = build_restore_summary_stages("queued", "queued", "all", &empty);
        assert_eq!(queued.len(), 4);
        assert_eq!(stage_status(&queued, "拉取历史副本"), "pending");
        assert_eq!(stage_status(&queued, "发布还原 Git"), "pending");
        assert_eq!(stage_status(&queued, "发布还原规则配置"), "pending");

        let preparing = build_restore_summary_stages("running", "preparing", "all", &empty);
        assert_eq!(stage_status(&preparing, "拉取历史副本"), "running");
        assert_eq!(stage_status(&preparing, "发布还原 Git"), "running");

        let prepare_failed = build_restore_summary_stages("fail", "prepare_failed", "all", &empty);
        assert_eq!(stage_status(&prepare_failed, "拉取历史副本"), "fail");
        assert_eq!(stage_status(&prepare_failed, "发布还原 Git"), "fail");
        assert_eq!(stage_status(&prepare_failed, "发布还原设施配置"), "fail");

        let models_running =
            build_restore_summary_stages("running", "models_running", "models", &empty);
        assert_eq!(models_running.len(), 3);
        assert_eq!(stage_status(&models_running, "发布还原规则配置"), "running");
        let infra_running =
            build_restore_summary_stages("running", "infra_running", "infra", &empty);
        assert_eq!(infra_running.len(), 3);
        assert_eq!(stage_status(&infra_running, "发布还原设施配置"), "running");
        let infra_after_models =
            build_restore_summary_stages("running", "infra_running", "all", &empty);
        assert_eq!(
            stage_status(&infra_after_models, "发布还原规则配置"),
            "pass"
        );
        assert_eq!(
            stage_status(&infra_after_models, "发布还原设施配置"),
            "running"
        );

        let passed = build_restore_summary_stages("pass", "completed", "all", &empty);
        assert_eq!(stage_status(&passed, "发布还原规则配置"), "pass");
        assert_eq!(stage_status(&passed, "发布还原设施配置"), "pass");
        let failed = build_restore_summary_stages("rollback_failed", "completed", "all", &empty);
        assert_eq!(stage_status(&failed, "发布还原规则配置"), "fail");
        assert_eq!(stage_status(&failed, "发布还原设施配置"), "fail");

        let targets = vec![
            detail("models", "SUCCESS", "publish"),
            detail("models", "ROLLED_BACK", "rollback"),
            detail("infra", "QUEUED", "publish"),
        ];
        let partially_done =
            build_restore_summary_stages("running", "infra_running", "all", &targets);
        assert_eq!(stage_status(&partially_done, "发布还原规则配置"), "pass");
        assert_eq!(stage_status(&partially_done, "发布还原设施配置"), "running");

        let failed_target = detail("models", "FAIL", "publish");
        let target_failed =
            build_restore_summary_stages("running", "models_running", "models", &[failed_target]);
        assert_eq!(stage_status(&target_failed, "发布还原规则配置"), "fail");
        let compensation = build_restore_summary_stages(
            "pass",
            "completed",
            "models",
            &[detail("models", "SUCCESS", "compensate")],
        );
        assert_eq!(stage_status(&compensation, "发布还原规则配置"), "fail");

        let all_success = build_restore_summary_stages(
            "fail",
            "completed",
            "all",
            &[
                detail("models", "SUCCESS", "publish"),
                detail("infra", "ROLLED_BACK", "rollback"),
            ],
        );
        assert_eq!(stage_status(&all_success, "发布还原规则配置"), "pass");
        assert_eq!(stage_status(&all_success, "发布还原设施配置"), "pass");
        let promoting = build_restore_summary_stages("running", "promote_pending", "all", &empty);
        assert_eq!(stage_status(&promoting, "发布还原 Git"), "running");
        assert_eq!(stage_status(&promoting, "发布还原规则配置"), "pass");
    }

    #[test]
    fn device_detail_uses_device_data_or_safe_fallbacks() {
        let mut target = target("models", "SUCCESS", "publish");
        target.stage_trace = Some("invalid".to_string());
        target.updated_at = Utc::now();
        let device = crate::db::Device {
            id: target.device_id,
            system: "wparse".to_string(),
            name: Some("edge-1".to_string()),
            ip: "192.0.2.5".to_string(),
            port: 19090,
            remark: None,
            status: "active".to_string(),
            token: "encrypted".to_string(),
            client_version: Some("2.5.0".to_string()),
            config_version: Some("v1.0.0".to_string()),
            health_error: None,
            last_release_id: None,
            last_seen_at: Some(Utc::now() - Duration::seconds(1)),
            created_at: Utc::now() - Duration::days(1),
            updated_at: Utc::now(),
        };

        let with_device = build_device_detail(&target, Some(&device)).expect("build device detail");
        assert_eq!(with_device.device_name.as_deref(), Some("edge-1"));
        assert_eq!(with_device.ip, "192.0.2.5");
        assert_eq!(with_device.port, 19090);
        assert_eq!(with_device.client_version.as_deref(), Some("2.5.0"));
        assert_eq!(with_device.config_version.as_deref(), Some("v1.0.0"));
        assert!(with_device.last_seen_at.is_some());
        assert_eq!(with_device.stage_trace.len(), 3);

        let without_device = build_device_detail(&target, None).expect("build fallback detail");
        assert_eq!(without_device.device_name, None);
        assert_eq!(without_device.ip, "-");
        assert_eq!(without_device.port, 0);
        assert_eq!(without_device.client_version, None);
        assert_eq!(without_device.config_version.as_deref(), Some("v1.0.0"));
        assert!(without_device.last_seen_at.is_some());
    }
}
