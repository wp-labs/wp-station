//! 发布状态汇总与阶段轨迹辅助。

use super::*;
use crate::server::release::latest_target_per_device_group;

impl ReleaseTaskRunner {
    pub(super) async fn refresh_release_status(&self, release_id: i32) -> Result<()> {
        // 还原发布由独立状态机按 models → infra → promote 编排，不能在 models
        // 单阶段成功后由普通聚合器提前把 INIT 目标版本标记为 PASS。
        if find_restore_job_by_target_release(release_id)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let release = match find_release_by_id(release_id).await? {
            Some(release) => release,
            None => return Ok(()),
        };
        let targets =
            latest_target_per_device_group(find_release_targets_by_release(release_id).await?);
        if targets.is_empty() {
            return Ok(());
        }

        let mut success = 0;
        let mut fail = 0;
        let mut running = 0;
        let mut fail_messages = Vec::new();

        for target in &targets {
            let status = match target.status.parse::<ReleaseTargetStatus>() {
                Ok(s) => s,
                Err(_) => continue,
            };
            match status {
                ReleaseTargetStatus::SUCCESS | ReleaseTargetStatus::ROLLED_BACK => success += 1,
                ReleaseTargetStatus::FAIL => {
                    fail += 1;
                    let msg = target.error_message.as_deref().unwrap_or("未知错误");
                    fail_messages.push(format!("设备{}: {}", target.device_id, msg));
                }
                ReleaseTargetStatus::PENDING
                | ReleaseTargetStatus::QUEUED
                | ReleaseTargetStatus::RUNNING
                | ReleaseTargetStatus::ROLLBACK_PENDING
                | ReleaseTargetStatus::ROLLBACKING => running += 1,
            }
        }

        let new_status = if running > 0 {
            if fail > 0 {
                ReleaseStatus::PARTIAL_FAIL
            } else {
                ReleaseStatus::RUNNING
            }
        } else if fail == 0 {
            ReleaseStatus::PASS
        } else if success == 0 {
            ReleaseStatus::FAIL
        } else {
            ReleaseStatus::PARTIAL_FAIL
        };

        let is_wfusion = release
            .system
            .parse::<crate::utils::SystemKind>()
            .is_ok_and(crate::utils::SystemKind::is_wfusion);
        let aggregated_group = if is_wfusion {
            // 一个 WFusion 仓库包含全量配置，不能因 target 内部使用 models 键而降级成部分发布。
            GROUP_ALL.to_string()
        } else {
            match (
                targets
                    .iter()
                    .any(|target| target.release_group == GROUP_MODELS),
                targets
                    .iter()
                    .any(|target| target.release_group == GROUP_INFRA),
            ) {
                (true, true) => GROUP_ALL.to_string(),
                (true, false) => GROUP_MODELS.to_string(),
                (false, true) => GROUP_INFRA.to_string(),
                (false, false) => release.release_group.clone(),
            }
        };

        let summary =
            serialize_stage_summary(&stage_summary_for_release(&new_status, &aggregated_group));
        let error_text = if fail_messages.is_empty() {
            None
        } else {
            Some(fail_messages.join("; "))
        };

        // 没有聚合结果变化时不重复写库和打印 INFO，避免后台调度器在等待设备
        // 返回期间持续刷屏；真正的状态、分组或错误变化仍会正常记录。
        if release.status == new_status.as_ref()
            && release.release_group == aggregated_group
            && release.error_message == error_text
            && release.stages == Some(summary.clone())
        {
            return Ok(());
        }

        info!(
            "刷新发布单状态: release_id={}, previous_status={}, new_status={}, aggregated_group={}, success={}, fail={}, running={}",
            release_id,
            release.status,
            new_status.as_ref(),
            aggregated_group,
            success,
            fail,
            running
        );

        if new_status == ReleaseStatus::PASS {
            let system = release.system.parse::<crate::utils::SystemKind>()?;
            if let Err(error) =
                crate::server::sync::promote_local_deployed_worktree(release_id, system).await
            {
                warn!("设备发布已成功，本地工作区未更新: release_id={release_id}, error={error}");
            }
        }

        update_release_group(release_id, &aggregated_group).await?;
        update_release_status(
            release_id,
            new_status,
            error_text.as_deref(),
            Some(&summary),
        )
        .await?;
        Ok(())
    }
}

pub(super) struct StageUpdate<'a> {
    label: &'a str,
    status: &'a str,
    detail: Option<String>,
}

impl<'a> StageUpdate<'a> {
    pub(super) fn new(label: &'a str, status: &'a str, detail: Option<String>) -> Self {
        StageUpdate {
            label,
            status,
            detail,
        }
    }
}

pub(super) fn apply_stage_updates(raw: Option<&str>, updates: Vec<StageUpdate<'_>>) -> String {
    let mut stages = parse_stage_trace(raw);
    for update in updates {
        if let Some(stage) = stages.iter_mut().find(|s| s.label == update.label) {
            stage.status = update.status.to_string();
            stage.detail = update.detail.clone();
        }
    }
    serialize_stage_trace(&stages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_updates_apply_to_matching_stage_and_keep_other_stages() {
        let raw = r#"[
            {"label":"准备","status":"running","detail":null},
            {"label":"调用客户端","status":"pending","detail":null}
        ]"#;

        let updated = apply_stage_updates(
            Some(raw),
            vec![StageUpdate::new(
                "调用客户端",
                "fail",
                Some("客户端拒绝请求".to_string()),
            )],
        );
        let stages: Vec<crate::server::release::StageSnapshot> =
            serde_json::from_str(&updated).unwrap();

        assert_eq!(stages[0].status, "running");
        assert_eq!(stages[1].status, "fail");
        assert_eq!(stages[1].detail.as_deref(), Some("客户端拒绝请求"));
    }

    #[test]
    fn stage_updates_fall_back_to_default_trace_and_ignore_unknown_labels() {
        let updated = apply_stage_updates(
            Some("not-json"),
            vec![StageUpdate::new("missing", "fail", None)],
        );
        let stages: Vec<crate::server::release::StageSnapshot> =
            serde_json::from_str(&updated).unwrap();

        assert_eq!(stages.len(), 3);
        assert_eq!(stages[0].label, "准备");
        assert_eq!(stages[0].status, "pass");
        assert_eq!(stages[1].status, "pending");
    }
}
