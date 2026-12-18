//! 发布任务调度器。
//!
//! 周期轮询 `release_targets`，并通过系统对应的设备服务
//! 驱动设备端发布、轮询结果和聚合状态刷新。

mod status;
mod target;

use crate::constants::release::{
    FIRST_POLL_DELAY_SECONDS, GROUP_ALL, GROUP_INFRA, GROUP_MODELS, LOOP_IDLE_SECONDS,
    MAX_BATCH_SIZE, STAGE_CALL_CLIENT, STAGE_RUNTIME,
};
use crate::db::{
    Device, ReleaseStatus, ReleaseTarget, ReleaseTargetStatus, ReleaseTargetUpdate,
    find_devices_by_ids, find_due_release_targets, find_release_by_id,
    find_release_targets_by_release, find_restore_job_by_target_release, find_running_release_ids,
    update_device_runtime_state, update_release_group, update_release_status,
    update_release_target,
};
use crate::server::release::{
    is_wfusion_full_publish_companion, parse_stage_trace, serialize_stage_summary,
    serialize_stage_trace, stage_summary_for_release, target_request_group,
};
use crate::server::setting::AdminApiConf;
use crate::utils::{WarpParseService, WfusionService};
use anyhow::Result;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use std::collections::{HashMap, HashSet};

/// 启动发布任务后台轮询协程。
pub fn spawn_release_task_runner(conf: AdminApiConf) {
    tokio::spawn(async move { ReleaseTaskRunner::new(conf).run().await });
}

struct ReleaseTaskRunner {
    poll_interval: ChronoDuration,
    poll_timeout: ChronoDuration,
    max_retries: i32,
    service: WarpParseService,
    wfusion_service: WfusionService,
}

impl ReleaseTaskRunner {
    fn new(conf: AdminApiConf) -> Self {
        let poll_interval = ChronoDuration::seconds(conf.poll_interval_seconds.max(1) as i64);
        let poll_timeout = ChronoDuration::seconds(conf.poll_timeout_seconds.max(1) as i64);
        let max_retries = conf.max_retries.max(1) as i32;
        let service = WarpParseService::default();
        let wfusion_service = WfusionService::default();

        ReleaseTaskRunner {
            poll_interval,
            poll_timeout,
            max_retries,
            service,
            wfusion_service,
        }
    }

    async fn run(self) {
        let idle = tokio::time::Duration::from_secs(LOOP_IDLE_SECONDS);
        loop {
            let had_work = match self.tick().await {
                Ok(has_work) => has_work,
                Err(err) => {
                    warn!("发布任务调度器执行失败: error={}", err);
                    false
                }
            };

            if !had_work {
                tokio::time::sleep(idle).await;
            }
        }
    }

    async fn tick(&self) -> Result<bool> {
        let now = Utc::now();
        let targets = find_due_release_targets(now, MAX_BATCH_SIZE).await?;
        // 全量发布的 infra 目标会以 PENDING 且 next_poll_at=NULL 等待 models
        // 完成，不能把它当成每轮都需要处理的到期任务，否则会形成忙循环。
        let had_actionable_targets = targets
            .iter()
            .any(|target| target.status != ReleaseTargetStatus::PENDING.as_ref());
        let mut touched_releases = HashSet::new();
        if !targets.is_empty() {
            let device_ids: Vec<i32> = targets.iter().map(|t| t.device_id).collect();
            let devices = find_devices_by_ids(&device_ids).await?;
            let device_map: HashMap<i32, Device> = devices.into_iter().map(|d| (d.id, d)).collect();

            for target in targets {
                let device = device_map.get(&target.device_id);
                match self.process_target(&target, device).await {
                    Ok(need_refresh) => {
                        if need_refresh {
                            touched_releases.insert(target.release_id);
                        }
                    }
                    Err(err) => {
                        warn!(
                            "处理发布子任务失败: target_id={}, release_id={}, error={}",
                            target.id, target.release_id, err
                        );
                    }
                }
            }
        }

        // 即使当前没有到期目标，也要检查运行中的全量发布，避免服务重启后
        // models 已完成但 infra 仍停留在 PENDING 时无人推进。
        touched_releases.extend(find_running_release_ids().await?);

        for release_id in touched_releases {
            if let Err(err) = self.advance_full_publish(release_id).await {
                warn!(
                    "推进全量发布下一分组失败: release_id={}, error={}",
                    release_id, err
                );
            }
            if let Err(err) = self.refresh_release_status(release_id).await {
                warn!(
                    "刷新发布单状态失败: release_id={}, error={}",
                    release_id, err
                );
            }
        }

        Ok(had_actionable_targets)
    }

    /// 全量发布固定按 models → infra 执行，只有 models 的所有设备成功后才放行 infra。
    async fn advance_full_publish(&self, release_id: i32) -> Result<()> {
        if find_restore_job_by_target_release(release_id)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let Some(release) = find_release_by_id(release_id).await? else {
            return Ok(());
        };
        if release
            .system
            .parse::<crate::utils::SystemKind>()?
            .is_wfusion()
        {
            let targets = find_release_targets_by_release(release_id).await?;
            let latest = crate::server::release::latest_target_per_device_group(targets);
            for model in latest.iter().filter(|target| {
                target.operation == "publish"
                    && target.release_group == GROUP_MODELS
                    && target.status == ReleaseTargetStatus::SUCCESS.as_ref()
                    && (target_request_group(target).as_deref() == Some(GROUP_ALL)
                        || (target_request_group(target).is_none()
                            && release.release_group == GROUP_ALL))
            }) {
                if let Some(infra) = latest.iter().find(|target| {
                    target.operation == "publish"
                        && target.device_id == model.device_id
                        && target.release_group == GROUP_INFRA
                        && target.status != ReleaseTargetStatus::SUCCESS.as_ref()
                        && (is_wfusion_full_publish_companion(target)
                            || (target.status == ReleaseTargetStatus::PENDING.as_ref()
                                && target_request_group(target).is_none()
                                && release.release_group == GROUP_ALL))
                }) {
                    let mut stages = crate::server::release::default_target_stage_trace();
                    if let Some(runtime) = stages.iter_mut().find(|stage| stage.label == "运行状态")
                    {
                        runtime.status = "pass".to_string();
                        runtime.detail = Some("WFusion 单仓库已随 models 阶段完成更新".to_string());
                    }
                    update_release_target(
                        infra.id,
                        ReleaseTargetUpdate {
                            status: Some(ReleaseTargetStatus::SUCCESS),
                            stage_trace: Some(Some(crate::server::release::serialize_stage_trace(
                                &stages,
                            ))),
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
                }
            }
            return Ok(());
        }
        let targets = crate::server::release::latest_target_per_device_group(
            find_release_targets_by_release(release_id).await?,
        );
        let publish_targets = targets
            .iter()
            .filter(|target| target.operation == "publish")
            .collect::<Vec<_>>();
        let models = publish_targets
            .iter()
            .filter(|target| target.release_group == GROUP_MODELS)
            .collect::<Vec<_>>();
        let pending_infra = publish_targets
            .iter()
            .filter(|target| {
                target.release_group == GROUP_INFRA
                    && target.status == ReleaseTargetStatus::PENDING.as_ref()
            })
            .collect::<Vec<_>>();
        if models.is_empty() || pending_infra.is_empty() {
            return Ok(());
        }

        for target in pending_infra {
            let Some(model) = models
                .iter()
                .find(|model| model.device_id == target.device_id)
            else {
                continue;
            };
            if model.status == ReleaseTargetStatus::FAIL.as_ref() {
                update_release_target(
                    target.id,
                    ReleaseTargetUpdate {
                        status: Some(ReleaseTargetStatus::FAIL),
                        error_message: Some(Some("models 阶段失败，infra 未执行".to_string())),
                        response_status: Some(Some("SKIPPED".to_string())),
                        response_summary: Some(Some("前置分组未发布成功".to_string())),
                        completed_at: Some(Some(Utc::now())),
                        next_poll_at: Some(None),
                        ..Default::default()
                    },
                )
                .await?;
            } else if model.status == ReleaseTargetStatus::SUCCESS.as_ref() {
                update_release_target(
                    target.id,
                    ReleaseTargetUpdate {
                        status: Some(ReleaseTargetStatus::QUEUED),
                        next_poll_at: Some(Some(Utc::now())),
                        ..Default::default()
                    },
                )
                .await?;
                info!(
                    "全量发布进入 infra 阶段: release_id={}, device_id={}",
                    release_id, target.device_id
                );
            }
        }
        Ok(())
    }

    async fn process_target(
        &self,
        target: &ReleaseTarget,
        device: Option<&Device>,
    ) -> Result<bool> {
        let status = match target.status.parse::<ReleaseTargetStatus>() {
            Ok(s) => s,
            Err(_) => {
                warn!(
                    "未知发布子任务状态: target_id={}, status={}",
                    target.id, target.status
                );
                return Ok(false);
            }
        };

        match status {
            // PENDING 由全量发布编排器根据 models 阶段推进，不在设备轮询循环中处理。
            ReleaseTargetStatus::PENDING => Ok(false),
            ReleaseTargetStatus::QUEUED => self.handle_deploy(target, device, false).await,
            ReleaseTargetStatus::ROLLBACK_PENDING => self.handle_deploy(target, device, true).await,
            ReleaseTargetStatus::RUNNING => self.poll_target(target, device, false).await,
            ReleaseTargetStatus::ROLLBACKING => self.poll_target(target, device, true).await,
            _ => Ok(false),
        }
    }
}
