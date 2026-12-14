//! 发布写操作逻辑。

use chrono::Utc;
use tempfile::tempdir;
use tracing::info;

use crate::constants::release::{GROUP_ALL, GROUP_INFRA, GROUP_MODELS};
use crate::db::{
    NewReleaseTarget, ReleaseGroup, ReleaseStatus, ReleaseTargetStatus, ReleaseTargetUpdate,
    create_release_targets, find_device_previous_success_version, find_devices_by_ids,
    find_release_by_id, find_release_git_targets, find_release_targets_by_release,
    update_release_group, update_release_pipeline, update_release_status, update_release_target,
};
use crate::error::AppError;
use crate::utils::project_check::{ProjectCheckTarget, validate_project_in_dir};
use crate::utils::{SystemKind, compose_repo_layout_into, layout_for_system};

use super::{
    ReleasePublishResponse, ReleaseTargetActionRequest, ReleaseValidateResponse,
    can_publish_release, default_target_stage_trace, latest_target_per_device_group,
    normalize_note, release_system, rollback_target_stage_trace, serialize_stage_summary,
    serialize_stage_trace, stage_summary_for_release, stage_summary_for_status,
    summarize_published_groups,
};

/// 校验发布版本。
///
/// 将双仓库合成后执行全部项目组件的完整性校验（WPL、OML、Engine、Sources、Sinks、Connectors）。
pub async fn validate_release_logic(id: i32) -> Result<ReleaseValidateResponse, AppError> {
    info!("发布版本校验请求: release_id={}", id);
    let filename = format!("版本 {}", id);

    async {
        let release = find_release_by_id(id)
            .await?
            .ok_or_else(|| AppError::NotFound("发布记录不存在".to_string()))?;
        let system = release_system(&release)?;
        let layout = layout_for_system(system).as_repo_layout();
        let validate_dir = tempdir().map_err(AppError::internal)?;
        compose_repo_layout_into(&layout, validate_dir.path())?;

        let check_result = validate_project_in_dir(
            system,
            validate_dir.path(),
            ProjectCheckTarget::WholeProject,
        );

        match check_result {
            Ok(_) => {
                info!("发布版本校验通过: release_id={}", id);
                Ok::<_, AppError>(ReleaseValidateResponse {
                    filename,
                    lines: 0,
                    warnings: 0,
                    r#type: "发布包".to_string(),
                    valid: true,
                    details: vec!["所有组件校验通过".to_string()],
                })
            }
            Err(err) => {
                warn!("发布版本校验失败: release_id={}, error={}", id, err);
                Ok::<_, AppError>(ReleaseValidateResponse {
                    filename,
                    lines: 0,
                    warnings: 1,
                    r#type: "发布包".to_string(),
                    valid: false,
                    details: vec![err.to_string()],
                })
            }
        }
    }
    .await
}

/// 执行发布动作（多台设备）。
pub async fn publish_release_logic(
    id: i32,
    release_group: ReleaseGroup,
    device_ids: Vec<i32>,
    note: Option<String>,
    full_publish: bool,
) -> Result<ReleasePublishResponse, AppError> {
    if device_ids.is_empty() {
        return Err(AppError::Validation("请至少选择一台目标设备".to_string()));
    }

    let release = find_release_by_id(id)
        .await?
        .ok_or_else(|| AppError::NotFound("发布记录不存在".to_string()))?;
    let release_system = release_system(&release)?;

    let release_status = super::stage::parse_release_status(&release)?;
    if !can_publish_release(&release, &release_status) {
        return Err(AppError::Validation(format!(
            "当前状态({})不允许继续发布",
            release.status
        )));
    }

    let devices = find_devices_by_ids(&device_ids).await?;
    if devices.len() != device_ids.len() {
        return Err(AppError::Validation("部分设备不存在或已被删除".to_string()));
    }
    if devices
        .iter()
        .any(|device| device.system != release_system.as_ref())
    {
        return Err(AppError::Validation(
            "所选设备不属于当前发布工作区，不能跨工作区发布".to_string(),
        ));
    }

    let normalized_note = normalize_note(note);
    info!(
        "触发发布: release_id={}, release_group={}, version={}",
        id,
        release_group.as_ref(),
        release.version
    );

    // full publish 下两个区域必须在同一把工作区锁内合并和打 tag，避免保存/对账插入其间。
    let mut git_groups = if release_system.is_wfusion() {
        // WFusion 的 models/infra 文件都在同一仓库中，只需准备并推送一次标签。
        vec![ReleaseGroup::Models]
    } else if full_publish {
        vec![ReleaseGroup::Models, ReleaseGroup::Infra]
    } else {
        vec![release_group]
    };
    let existing_git_targets = find_release_git_targets(id).await?;
    git_groups.retain(|group| {
        let alias = match (release_system, group) {
            (SystemKind::Wparse, ReleaseGroup::Models) => "wparse-models",
            (SystemKind::Wparse, ReleaseGroup::Infra) => "wparse-infra",
            (SystemKind::WfusionSec, _) => "wfusion-sec",
            (SystemKind::WfusionMetrics, _) => "wfusion-ops",
        };
        !existing_git_targets
            .iter()
            .any(|target| target.repo == alias && target.phase == "TAG_PUSHED")
    });
    if !git_groups.is_empty() {
        crate::server::push_and_tag_release_groups(
            id,
            &release.version,
            release_system,
            &git_groups,
        )
        .await?;
    }

    let stage_trace_str = serialize_stage_trace(&default_target_stage_trace());
    // 两种系统都保留 models/infra 逻辑目标，供详情页展示完整范围；WFusion 的 infra
    // 目标由调度器在同一次单仓库更新成功后置为成功，不会单独调用运行时。
    let has_infra_target = full_publish;
    let target_release_group = if release_system.is_wfusion() {
        ReleaseGroup::Models
    } else {
        release_group
    };
    let mut new_targets = Vec::with_capacity(devices.len() * if has_infra_target { 2 } else { 1 });
    for device in &devices {
        new_targets.push(NewReleaseTarget {
            release_id: id,
            device_id: device.id,
            release_group: target_release_group.as_ref().to_string(),
            status: ReleaseTargetStatus::QUEUED,
            stage_trace: Some(stage_trace_str.clone()),
            remote_job_id: None,
            rollback_job_id: None,
            current_config_version: device.config_version.clone(),
            target_config_version: release.version.clone(),
            client_version: device.client_version.clone(),
            error_message: None,
            next_poll_at: Some(Utc::now()),
            poll_attempts: 0,
            attempt_no: 1,
            operation: "publish".to_string(),
            previous_group_version: None,
            request_summary: None,
            response_status: None,
            response_summary: None,
        });
        if has_infra_target {
            new_targets.push(NewReleaseTarget {
                release_id: id,
                device_id: device.id,
                release_group: ReleaseGroup::Infra.as_ref().to_string(),
                status: ReleaseTargetStatus::PENDING,
                stage_trace: Some(stage_trace_str.clone()),
                remote_job_id: None,
                rollback_job_id: None,
                current_config_version: device.config_version.clone(),
                target_config_version: release.version.clone(),
                client_version: device.client_version.clone(),
                error_message: None,
                next_poll_at: None,
                poll_attempts: 0,
                attempt_no: 1,
                operation: "publish".to_string(),
                previous_group_version: None,
                request_summary: None,
                response_status: None,
                response_summary: None,
            });
        } else if target_release_group != ReleaseGroup::Models {
            new_targets.last_mut().unwrap().release_group =
                target_release_group.as_ref().to_string();
        }
    }

    create_release_targets(new_targets).await?;

    let mut published_parts = Vec::new();
    if release.release_group == GROUP_MODELS || release.release_group == GROUP_ALL {
        published_parts.push(ReleaseGroup::Models);
    }
    if release.release_group == GROUP_INFRA || release.release_group == GROUP_ALL {
        published_parts.push(ReleaseGroup::Infra);
    }
    if !published_parts.contains(&release_group) {
        published_parts.push(release_group);
    }
    let effective_release_group = if release_system.is_wfusion() || full_publish {
        GROUP_ALL.to_string()
    } else {
        summarize_published_groups(&published_parts)
    };

    let stage_summary = serialize_stage_summary(&stage_summary_for_release(
        &ReleaseStatus::RUNNING,
        &effective_release_group,
    ));
    update_release_group(id, &effective_release_group).await?;
    update_release_pipeline(id, normalized_note.as_deref()).await?;
    update_release_status(id, ReleaseStatus::RUNNING, None, Some(&stage_summary)).await?;

    Ok(ReleasePublishResponse {
        success: true,
        message: format!("已触发发布，共 {} 台设备", device_ids.len()),
        release_status: ReleaseStatus::RUNNING.as_ref().to_string(),
        enqueued: device_ids.len(),
    })
}

/// 根据设备 ID 或目标 ID 筛选本次重试/回滚要处理的发布目标。
fn select_targets<'a>(
    targets: &'a [crate::db::ReleaseTarget],
    req: &ReleaseTargetActionRequest,
) -> Vec<&'a crate::db::ReleaseTarget> {
    if req.device_ids.is_empty() {
        if req.target_ids.is_empty() {
            targets.iter().collect()
        } else {
            targets
                .iter()
                .filter(|t| req.target_ids.contains(&t.id))
                .collect()
        }
    } else {
        targets
            .iter()
            .filter(|t| req.device_ids.contains(&t.device_id))
            .collect()
    }
}

/// 重试失败的发布子任务。
pub async fn retry_release_logic(
    id: i32,
    req: ReleaseTargetActionRequest,
) -> Result<ReleasePublishResponse, AppError> {
    let release = find_release_by_id(id)
        .await?
        .ok_or_else(|| AppError::NotFound("发布记录不存在".to_string()))?;
    let system = release_system(&release)?;
    let targets = latest_target_per_device_group(find_release_targets_by_release(id).await?);
    let selected = select_targets(&targets, &req);
    let failed = selected
        .into_iter()
        .filter(|target| target.status == ReleaseTargetStatus::FAIL.as_ref())
        .collect::<Vec<_>>();

    if failed.is_empty() {
        return Err(AppError::Validation("未找到失败的设备任务".to_string()));
    }

    let mut affected = 0usize;
    let is_full_publish = release.release_group == GROUP_ALL;
    let selected_device_ids = failed
        .iter()
        .map(|target| target.device_id)
        .collect::<std::collections::BTreeSet<_>>();

    for device_id in selected_device_ids {
        let device_targets = targets
            .iter()
            .filter(|target| target.device_id == device_id)
            .collect::<Vec<_>>();
        let models = device_targets
            .iter()
            .find(|target| target.release_group == GROUP_MODELS);
        let infra = device_targets
            .iter()
            .find(|target| target.release_group == GROUP_INFRA);

        if is_full_publish && system.is_wfusion() {
            // 兼容旧的双 target 记录：WFusion models 请求已覆盖单仓库全部文件，
            // infra 目标只作为历史展示状态，等同一请求完成后不再重复调用运行时。
            if let Some(models) = models
                && models.status != ReleaseTargetStatus::SUCCESS.as_ref()
                && failed.iter().any(|target| target.id == models.id)
            {
                queue_failed_target(models.id).await?;
                affected += 1;
                if let Some(infra) = infra
                    && infra.status != ReleaseTargetStatus::SUCCESS.as_ref()
                {
                    park_infra_target(infra.id).await?;
                }
            } else if let Some(infra) = infra
                && infra.status == ReleaseTargetStatus::FAIL.as_ref()
            {
                // models 已成功时，单仓库更新已经覆盖 infra，无需重新部署。
                mark_single_repo_infra_success(infra.id).await?;
                affected += 1;
            }
            continue;
        }

        if is_full_publish && system == SystemKind::Wparse {
            if let Some(models) = models
                && models.status == ReleaseTargetStatus::FAIL.as_ref()
                && failed.iter().any(|target| target.id == models.id)
            {
                queue_failed_target(models.id).await?;
                affected += 1;
                if let Some(infra) = infra
                    && infra.status != ReleaseTargetStatus::SUCCESS.as_ref()
                {
                    park_infra_target(infra.id).await?;
                }
            } else if let Some(infra) = infra
                && infra.status == ReleaseTargetStatus::FAIL.as_ref()
                && failed.iter().any(|target| target.id == infra.id)
                && models
                    .is_some_and(|target| target.status == ReleaseTargetStatus::SUCCESS.as_ref())
            {
                // 全量发布继续遵循 models 完成后才启动 infra 的顺序。
                queue_failed_target(infra.id).await?;
                affected += 1;
            }
            continue;
        }

        for target in failed.iter().filter(|target| target.device_id == device_id) {
            queue_failed_target(target.id).await?;
            affected += 1;
        }
    }

    if affected == 0 {
        return Err(AppError::Validation(
            "没有可重试的失败发布阶段；请先完成前置阶段".to_string(),
        ));
    }

    let stage_summary = serialize_stage_summary(&stage_summary_for_status(&ReleaseStatus::RUNNING));
    update_release_status(id, ReleaseStatus::RUNNING, None, Some(&stage_summary)).await?;

    Ok(ReleasePublishResponse {
        success: true,
        message: format!("已处理 {} 个失败发布阶段", affected),
        release_status: ReleaseStatus::RUNNING.as_ref().to_string(),
        enqueued: affected,
    })
}

async fn queue_failed_target(target_id: i32) -> Result<(), AppError> {
    update_release_target(
        target_id,
        ReleaseTargetUpdate {
            status: Some(ReleaseTargetStatus::QUEUED),
            stage_trace: Some(Some(serialize_stage_trace(&default_target_stage_trace()))),
            remote_job_id: Some(None),
            rollback_job_id: Some(None),
            error_message: Some(None),
            response_status: Some(None),
            response_summary: Some(None),
            next_poll_at: Some(Some(Utc::now())),
            poll_attempts: Some(0),
            completed_at: Some(None),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

async fn park_infra_target(target_id: i32) -> Result<(), AppError> {
    update_release_target(
        target_id,
        ReleaseTargetUpdate {
            status: Some(ReleaseTargetStatus::PENDING),
            stage_trace: Some(Some(serialize_stage_trace(&default_target_stage_trace()))),
            remote_job_id: Some(None),
            rollback_job_id: Some(None),
            error_message: Some(None),
            response_status: Some(None),
            response_summary: Some(None),
            next_poll_at: Some(None),
            poll_attempts: Some(0),
            completed_at: Some(None),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

async fn mark_single_repo_infra_success(target_id: i32) -> Result<(), AppError> {
    let mut stages = default_target_stage_trace();
    if let Some(runtime) = stages.iter_mut().find(|stage| stage.label == "运行状态") {
        runtime.status = "pass".to_string();
        runtime.detail = Some("WFusion 单仓库已随 models 阶段完成更新".to_string());
    }
    update_release_target(
        target_id,
        ReleaseTargetUpdate {
            status: Some(ReleaseTargetStatus::SUCCESS),
            stage_trace: Some(Some(serialize_stage_trace(&stages))),
            error_message: Some(None),
            response_status: Some(Some("SINGLE_REPO_APPLIED".to_string())),
            response_summary: Some(Some(
                "WFusion 单仓库已由同一 models 请求完整更新".to_string(),
            )),
            next_poll_at: Some(None),
            completed_at: Some(Some(Utc::now())),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

/// 回滚指定设备到上一个成功版本（如果没有则回滚到 `v1.0.0`）。
pub async fn rollback_release_logic(
    id: i32,
    req: ReleaseTargetActionRequest,
) -> Result<ReleasePublishResponse, AppError> {
    let targets = latest_target_per_device_group(find_release_targets_by_release(id).await?);
    let selected = select_targets(&targets, &req);

    if selected.is_empty() {
        return Err(AppError::Validation("未找到可回滚的设备".to_string()));
    }

    let mut affected = 0usize;
    for target in selected {
        let rollback_version =
            find_device_previous_success_version(target.device_id, &target.release_group)
                .await?
                .unwrap_or_else(|| "v1.0.0".to_string());

        info!(
            "设备回滚: device_id={}, 当前版本={}, 目标版本={}",
            target.device_id, target.target_config_version, rollback_version
        );

        let update = ReleaseTargetUpdate {
            status: Some(ReleaseTargetStatus::ROLLBACK_PENDING),
            stage_trace: Some(Some(serialize_stage_trace(&rollback_target_stage_trace()))),
            remote_job_id: Some(None),
            rollback_job_id: Some(None),
            target_config_version: Some(rollback_version),
            error_message: Some(None),
            next_poll_at: Some(Some(Utc::now())),
            poll_attempts: Some(0),
            completed_at: Some(None),
            ..Default::default()
        };
        update_release_target(target.id, update).await?;
        affected += 1;
    }

    let stage_summary = serialize_stage_summary(&stage_summary_for_status(&ReleaseStatus::RUNNING));
    update_release_status(id, ReleaseStatus::RUNNING, None, Some(&stage_summary)).await?;

    Ok(ReleasePublishResponse {
        success: true,
        message: format!("已触发 {} 台设备回滚到上一个成功版本", affected),
        release_status: ReleaseStatus::RUNNING.as_ref().to_string(),
        enqueued: affected,
    })
}
