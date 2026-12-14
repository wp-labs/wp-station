//! 工作区 Git 分布式租约和远端同步快照数据访问层。

use chrono::{Duration, Utc};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder, Set,
};
use wp_station_migrations::entity::{workspace_git_lock, workspace_git_sync_state};

use crate::db::get_pool;
use crate::error::DbResult;
use crate::utils::SystemKind;

pub type WorkspaceGitSyncState = workspace_git_sync_state::Model;

/// 尝试原子获取工作区 Git 租约；其他进程持有有效租约时返回 `false`。
pub async fn try_acquire_workspace_git_lock(
    system: SystemKind,
    owner: &str,
    lease_seconds: i64,
) -> DbResult<bool> {
    let pool = get_pool();
    let db = pool.inner();
    let now = Utc::now();
    let lease_expires_at = now + Duration::seconds(lease_seconds.max(1));
    workspace_git_lock::Entity::insert(workspace_git_lock::ActiveModel {
        system: Set(system.as_ref().to_string()),
        owner: Set(None),
        lease_expires_at: Set(None),
        updated_at: Set(now),
    })
    .on_conflict(
        OnConflict::column(workspace_git_lock::Column::System)
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(db)
    .await?;

    let updated = workspace_git_lock::Entity::update_many()
        .filter(workspace_git_lock::Column::System.eq(system.as_ref()))
        .filter(
            Condition::any()
                .add(workspace_git_lock::Column::Owner.is_null())
                .add(workspace_git_lock::Column::LeaseExpiresAt.is_null())
                .add(workspace_git_lock::Column::LeaseExpiresAt.lte(now))
                .add(workspace_git_lock::Column::Owner.eq(owner)),
        )
        .col_expr(
            workspace_git_lock::Column::Owner,
            Expr::value(owner.to_string()),
        )
        .col_expr(
            workspace_git_lock::Column::LeaseExpiresAt,
            Expr::value(lease_expires_at),
        )
        .col_expr(workspace_git_lock::Column::UpdatedAt, Expr::value(now))
        .exec(db)
        .await?;
    Ok(updated.rows_affected == 1)
}

/// 延长当前租约；owner 不匹配时返回 `false`，表示租约已丢失。
pub async fn renew_workspace_git_lock(
    system: SystemKind,
    owner: &str,
    lease_seconds: i64,
) -> DbResult<bool> {
    let now = Utc::now();
    let updated = workspace_git_lock::Entity::update_many()
        .filter(workspace_git_lock::Column::System.eq(system.as_ref()))
        .filter(workspace_git_lock::Column::Owner.eq(owner))
        .col_expr(
            workspace_git_lock::Column::LeaseExpiresAt,
            Expr::value(now + Duration::seconds(lease_seconds.max(1))),
        )
        .col_expr(workspace_git_lock::Column::UpdatedAt, Expr::value(now))
        .exec(get_pool().inner())
        .await?;
    Ok(updated.rows_affected == 1)
}

/// 释放租约时按 owner 条件更新，避免旧进程清掉新进程的锁。
pub async fn release_workspace_git_lock(system: SystemKind, owner: &str) -> DbResult<()> {
    workspace_git_lock::Entity::update_many()
        .filter(workspace_git_lock::Column::System.eq(system.as_ref()))
        .filter(workspace_git_lock::Column::Owner.eq(owner))
        .col_expr(
            workspace_git_lock::Column::Owner,
            Expr::value(Option::<String>::None),
        )
        .col_expr(
            workspace_git_lock::Column::LeaseExpiresAt,
            Expr::value(Option::<chrono::DateTime<Utc>>::None),
        )
        .col_expr(
            workspace_git_lock::Column::UpdatedAt,
            Expr::value(Utc::now()),
        )
        .exec(get_pool().inner())
        .await?;
    Ok(())
}

/// 成功同步后写入远端 main、当前分支和成功版本快照。
pub async fn record_workspace_git_sync_success(
    system: SystemKind,
    repo: &str,
    remote_main_sha: &str,
    active_branch: Option<&str>,
    active_branch_sha: Option<&str>,
    last_successful_tag: Option<&str>,
) -> DbResult<WorkspaceGitSyncState> {
    let pool = get_pool();
    let db = pool.inner();
    let now = Utc::now();
    let existing = workspace_git_sync_state::Entity::find()
        .filter(workspace_git_sync_state::Column::System.eq(system.as_ref()))
        .filter(workspace_git_sync_state::Column::Repo.eq(repo))
        .one(db)
        .await?;

    if let Some(existing) = existing {
        let mut active: workspace_git_sync_state::ActiveModel = existing.into();
        active.remote_main_sha = Set(Some(remote_main_sha.to_string()));
        active.active_branch = Set(active_branch.map(str::to_string));
        active.active_branch_sha = Set(active_branch_sha.map(str::to_string));
        if let Some(tag) = last_successful_tag {
            active.last_successful_tag = Set(Some(tag.to_string()));
        }
        active.status = Set("SUCCESS".to_string());
        active.error_message = Set(None);
        active.last_synced_at = Set(Some(now));
        active.updated_at = Set(now);
        return Ok(active.update(db).await?);
    }

    Ok(workspace_git_sync_state::ActiveModel {
        system: Set(system.as_ref().to_string()),
        repo: Set(repo.to_string()),
        remote_main_sha: Set(Some(remote_main_sha.to_string())),
        active_branch: Set(active_branch.map(str::to_string)),
        active_branch_sha: Set(active_branch_sha.map(str::to_string)),
        last_successful_tag: Set(last_successful_tag.map(str::to_string)),
        status: Set("SUCCESS".to_string()),
        error_message: Set(None),
        last_synced_at: Set(Some(now)),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await?)
}

/// 同步失败时保留上次成功 SHA，只更新错误与状态。
pub async fn record_workspace_git_sync_failure(
    system: SystemKind,
    repo: &str,
    error: &str,
) -> DbResult<WorkspaceGitSyncState> {
    let pool = get_pool();
    let db = pool.inner();
    let now = Utc::now();
    let existing = workspace_git_sync_state::Entity::find()
        .filter(workspace_git_sync_state::Column::System.eq(system.as_ref()))
        .filter(workspace_git_sync_state::Column::Repo.eq(repo))
        .one(db)
        .await?;

    if let Some(existing) = existing {
        let mut active: workspace_git_sync_state::ActiveModel = existing.into();
        active.status = Set("FAILED".to_string());
        active.error_message = Set(Some(error.to_string()));
        active.updated_at = Set(now);
        return Ok(active.update(db).await?);
    }

    Ok(workspace_git_sync_state::ActiveModel {
        system: Set(system.as_ref().to_string()),
        repo: Set(repo.to_string()),
        remote_main_sha: Set(None),
        active_branch: Set(None),
        active_branch_sha: Set(None),
        last_successful_tag: Set(None),
        status: Set("FAILED".to_string()),
        error_message: Set(Some(error.to_string())),
        last_synced_at: Set(None),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await?)
}

/// 按工作区读取每个远端仓库最近一次对账结果。
pub async fn find_workspace_git_sync_states(
    system: SystemKind,
) -> DbResult<Vec<WorkspaceGitSyncState>> {
    Ok(workspace_git_sync_state::Entity::find()
        .filter(workspace_git_sync_state::Column::System.eq(system.as_ref()))
        .order_by_asc(workspace_git_sync_state::Column::Repo)
        .all(get_pool().inner())
        .await?)
}
