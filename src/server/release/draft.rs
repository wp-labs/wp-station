//! 发布草稿与版本号逻辑。

use crate::constants::release::GROUP_DRAFT;
use crate::db::{
    NewRelease, Release, ReleaseStatus, archive_extra_draft_releases,
    create_release as db_create_release, find_latest_draft_release, find_release_by_id,
    touch_release_as_draft,
};
use crate::error::AppError;
use crate::utils::SystemKind;

use super::{CreateReleaseResponse, serialize_stage_summary, stage_summary_for_status};

/// 返回草稿发布使用的固定分组值。
fn draft_release_group() -> String {
    GROUP_DRAFT.to_string()
}

/// 推导新草稿默认使用的版本号。
async fn next_draft_release_version(system: SystemKind) -> Result<String, AppError> {
    crate::server::get_next_version_for_system_locked(system).await
}

/// 确保每个系统始终只有一条可复用的草稿发布记录。
async fn ensure_single_draft_release(system: SystemKind) -> Result<Release, AppError> {
    let stages = serialize_stage_summary(&stage_summary_for_status(&ReleaseStatus::WAIT));
    let draft = if let Some(existing) = find_latest_draft_release(system).await? {
        let refreshed = touch_release_as_draft(
            existing.id,
            &existing.version,
            &draft_release_group(),
            Some(&stages),
        )
        .await?;
        find_release_by_id(refreshed.id)
            .await?
            .ok_or_else(|| AppError::NotFound("草稿发布记录不存在".to_string()))?
    } else {
        let version = next_draft_release_version(system).await?;
        let new_rel = NewRelease {
            system,
            version,
            release_group: draft_release_group(),
            pipeline: None,
            created_by: None,
            stages: Some(stages.clone()),
            status: Some(ReleaseStatus::WAIT),
        };
        let draft_id = db_create_release(new_rel).await?;
        find_release_by_id(draft_id)
            .await?
            .ok_or_else(|| AppError::NotFound("草稿发布记录不存在".to_string()))?
    };

    archive_extra_draft_releases(system, draft.id).await?;

    Ok(draft)
}

/// 在保存配置后刷新唯一草稿记录。
pub async fn refresh_draft_release_logic(
    system: SystemKind,
    _note: Option<&str>,
) -> Result<Release, AppError> {
    let _workspace_lock = crate::server::sync::lock_workspace_git(system).await?;
    ensure_single_draft_release(system).await
}

/// 调用方已经持有工作区 Git 锁时使用，避免对账/保存流程重复加锁。
pub(crate) async fn refresh_draft_release_logic_locked(
    system: SystemKind,
    _note: Option<&str>,
) -> Result<Release, AppError> {
    ensure_single_draft_release(system).await
}

/// 创建或刷新唯一草稿发布记录。
pub async fn create_release_logic(
    system: SystemKind,
    _pipeline: Option<String>,
    _note: Option<String>,
) -> Result<CreateReleaseResponse, AppError> {
    let _workspace_lock = crate::server::sync::lock_workspace_git(system).await?;
    async {
        let release = ensure_single_draft_release(system).await?;
        let setting = crate::server::Setting::load();
        let git_client = crate::server::sync::build_git_client(&setting, system)?;
        crate::server::sync::activate_release_branch(&git_client, system, &release.version).await?;
        Ok::<_, AppError>(CreateReleaseResponse {
            id: release.id,
            success: true,
        })
    }
    .await
}
