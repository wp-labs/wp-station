//! 发布版本对应 Git 仓库的推进状态数据访问层。

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use wp_station_migrations::entity::release_git_target;

use crate::db::get_pool;
use crate::error::DbResult;
use crate::utils::SystemKind;

pub type ReleaseGitTarget = release_git_target::Model;

/// 保存草稿当前对应的远端 main 和本地候选分支提交。
pub async fn record_draft_git_source(
    release_id: i32,
    system: SystemKind,
    repo: &str,
    version: &str,
    remote_main_sha: &str,
    branch_sha: &str,
) -> DbResult<()> {
    let now = Utc::now();
    let existing = release_git_target::Entity::find()
        .filter(release_git_target::Column::ReleaseId.eq(release_id))
        .filter(release_git_target::Column::Repo.eq(repo))
        .one(get_pool().inner())
        .await?;
    if let Some(existing) = existing {
        let mut active: release_git_target::ActiveModel = existing.into();
        active.phase = Set("DRAFT".to_string());
        active.base_main_sha = Set(Some(remote_main_sha.to_string()));
        active.branch_sha = Set(Some(branch_sha.to_string()));
        active.updated_at = Set(now);
        active.update(get_pool().inner()).await?;
    } else {
        release_git_target::ActiveModel {
            release_id: Set(release_id),
            system: Set(system.as_ref().to_string()),
            repo: Set(repo.to_string()),
            version: Set(version.to_string()),
            phase: Set("DRAFT".to_string()),
            base_main_sha: Set(Some(remote_main_sha.to_string())),
            branch_sha: Set(Some(branch_sha.to_string())),
            attempt_no: Set(0),
            started_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(get_pool().inner())
        .await?;
    }
    Ok(())
}

/// 发布 Git 仓库状态的一次更新内容。
#[derive(Debug, Clone, Copy)]
pub struct ReleaseGitTargetUpdate<'a> {
    pub phase: &'a str,
    pub base_main_sha: Option<&'a str>,
    pub branch_sha: Option<&'a str>,
    pub final_main_sha: Option<&'a str>,
    pub tag_sha: Option<&'a str>,
    pub error_message: Option<&'a str>,
    pub completed: bool,
}

/// 开始或重试一个发布仓库的 main/tag 推进。
pub async fn begin_release_git_target(
    release_id: i32,
    system: SystemKind,
    repo: &str,
    version: &str,
    base_main_sha: Option<&str>,
    branch_sha: Option<&str>,
) -> DbResult<ReleaseGitTarget> {
    let now = Utc::now();
    let existing = release_git_target::Entity::find()
        .filter(release_git_target::Column::ReleaseId.eq(release_id))
        .filter(release_git_target::Column::Repo.eq(repo))
        .one(get_pool().inner())
        .await?;

    if let Some(existing) = existing {
        let next_attempt_no = existing.attempt_no + 1;
        let mut active: release_git_target::ActiveModel = existing.into();
        active.system = Set(system.as_ref().to_string());
        active.version = Set(version.to_string());
        active.phase = Set("PREPARING".to_string());
        active.base_main_sha = Set(base_main_sha.map(str::to_string));
        active.branch_sha = Set(branch_sha.map(str::to_string));
        active.final_main_sha = Set(None);
        active.tag_sha = Set(None);
        active.attempt_no = Set(next_attempt_no);
        active.error_message = Set(None);
        active.started_at = Set(now);
        active.updated_at = Set(now);
        active.completed_at = Set(None);
        return Ok(active.update(get_pool().inner()).await?);
    }

    Ok(release_git_target::ActiveModel {
        release_id: Set(release_id),
        system: Set(system.as_ref().to_string()),
        repo: Set(repo.to_string()),
        version: Set(version.to_string()),
        phase: Set("PREPARING".to_string()),
        base_main_sha: Set(base_main_sha.map(str::to_string)),
        branch_sha: Set(branch_sha.map(str::to_string)),
        final_main_sha: Set(None),
        tag_sha: Set(None),
        attempt_no: Set(1),
        error_message: Set(None),
        started_at: Set(now),
        updated_at: Set(now),
        completed_at: Set(None),
        ..Default::default()
    }
    .insert(get_pool().inner())
    .await?)
}

/// 推进仓库状态，并记录已知 main/tag SHA 或本阶段错误。
pub async fn update_release_git_target(
    release_id: i32,
    repo: &str,
    update: ReleaseGitTargetUpdate<'_>,
) -> DbResult<ReleaseGitTarget> {
    let target = release_git_target::Entity::find()
        .filter(release_git_target::Column::ReleaseId.eq(release_id))
        .filter(release_git_target::Column::Repo.eq(repo))
        .one(get_pool().inner())
        .await?
        .ok_or_else(|| sea_orm::DbErr::Custom("发布仓库状态记录不存在".to_string()))?;
    let now = Utc::now();
    let mut active: release_git_target::ActiveModel = target.into();
    active.phase = Set(update.phase.to_string());
    if let Some(sha) = update.base_main_sha {
        active.base_main_sha = Set(Some(sha.to_string()));
    }
    if let Some(sha) = update.branch_sha {
        active.branch_sha = Set(Some(sha.to_string()));
    }
    if let Some(sha) = update.final_main_sha {
        active.final_main_sha = Set(Some(sha.to_string()));
    }
    if let Some(sha) = update.tag_sha {
        active.tag_sha = Set(Some(sha.to_string()));
    }
    active.error_message = Set(update.error_message.map(str::to_string));
    active.updated_at = Set(now);
    if update.completed {
        active.completed_at = Set(Some(now));
    }
    Ok(active.update(get_pool().inner()).await?)
}

/// 查询某次发布涉及的 Git 仓库推进状态。
pub async fn find_release_git_targets(release_id: i32) -> DbResult<Vec<ReleaseGitTarget>> {
    Ok(release_git_target::Entity::find()
        .filter(release_git_target::Column::ReleaseId.eq(release_id))
        .order_by_asc(release_git_target::Column::Id)
        .all(get_pool().inner())
        .await?)
}
