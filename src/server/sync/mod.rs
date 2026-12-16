//! 远端 Git 同步与发布辅助模块。
//!
//! 统一处理四个配置远端的初始化、同步、删除同步和版本 tag 管理。
//! 仓库选择通过 `system + area/group` 解析，所有 Station 提交都进入版本分支。

mod publish;
mod setup;

use crate::db::{
    ReleaseGroup, RuleType, find_latest_draft_release, find_release_git_targets,
    find_workspace_git_sync_states, release_workspace_git_lock, renew_workspace_git_lock,
    try_acquire_workspace_git_lock,
};
use crate::error::AppError;
use crate::server::{RepoLayout, Setting};
use crate::utils::format_beijing_time;
use crate::utils::{ProjectArea, SystemKind, layout_for_system};
use std::path::PathBuf;
use tokio::sync::{Mutex, MutexGuard};
use tokio::task::JoinHandle;
use wp_git::{GitClient, GitConfig};

pub(crate) use self::publish::get_next_version_for_system_locked;
pub use self::publish::{
    get_next_version, get_next_version_for_system, push_and_tag_release,
    push_and_tag_release_groups,
};
pub(crate) use self::setup::activate_release_branch;
pub(crate) use self::setup::draft_needs_resolution;
pub use self::setup::{
    ensure_project_repositories, init_git_repositories, reconcile_release_workspace,
    resolve_release_conflict, spawn_git_remote_sync_task,
};

/// 发布记录页展示的单仓库远端对账快照。
#[derive(Debug, serde::Serialize)]
pub struct WorkspaceGitSyncStatus {
    pub repo: String,
    pub status: String,
    pub remote_main_sha: Option<String>,
    pub active_branch: Option<String>,
    pub active_branch_sha: Option<String>,
    pub last_successful_tag: Option<String>,
    pub error_message: Option<String>,
    pub last_synced_at: Option<String>,
    pub updated_at: String,
}

/// 查询某工作区最近一次远端对账结果。
pub async fn get_workspace_git_sync_status(
    system: SystemKind,
) -> Result<Vec<WorkspaceGitSyncStatus>, AppError> {
    find_workspace_git_sync_states(system)
        .await
        .map(|states| {
            states
                .into_iter()
                .map(|state| WorkspaceGitSyncStatus {
                    repo: state.repo,
                    status: state.status,
                    remote_main_sha: state.remote_main_sha,
                    active_branch: state.active_branch,
                    active_branch_sha: state.active_branch_sha,
                    last_successful_tag: state.last_successful_tag,
                    error_message: state.error_message,
                    last_synced_at: state.last_synced_at.map(format_beijing_time),
                    updated_at: format_beijing_time(state.updated_at),
                })
                .collect()
        })
        .map_err(AppError::from)
}

/// 全部设备成功后，才把本地已部署文件推进到这次发布的提交。
pub async fn promote_local_deployed_worktree(
    release_id: i32,
    system: SystemKind,
) -> Result<(), AppError> {
    let _workspace_lock = lock_workspace_git(system).await?;
    let setting = Setting::load();
    let layout = layout_for_system(system).as_repo_layout();
    for target in find_release_git_targets(release_id).await? {
        if target.phase != "TAG_PUSHED" {
            continue;
        }
        let Some(sha) = target.final_main_sha else {
            continue;
        };
        let path = match target.repo.as_str() {
            "wparse-models" | "wfusion-sec" | "wfusion-ops" => &layout.models_root,
            "wparse-infra" => &layout.infra_root,
            _ => continue,
        };
        let client = build_git_client_for_area(
            &setting,
            system,
            if target.repo == "wparse-infra" {
                ProjectArea::Infra
            } else {
                ProjectArea::Models
            },
        )?;
        let repo = client.open(path).map_err(AppError::git)?;
        let current_branch_sha = repo
            .raw_repo()
            .raw_repo()
            .find_reference(&format!("refs/heads/{}", client.branch()))
            .and_then(|reference| reference.peel_to_commit())
            .map_err(AppError::git)?
            .id()
            .to_string();
        if current_branch_sha != sha {
            continue;
        }
        if repo
            .status()
            .map_err(AppError::git)?
            .iter()
            .any(|entry| entry.status.bits() != 0)
        {
            return Err(AppError::git(format!(
                "本地已部署目录存在未提交改动，不能推进到版本 {}: repo={}",
                target.version, target.repo
            )));
        }
        repo.raw_repo()
            .checkout_deployed_commit(&sha)
            .map_err(AppError::git)?;
    }
    Ok(())
}

static WPARSE_GIT_LOCK: Mutex<()> = Mutex::const_new(());
static WFUSION_SEC_GIT_LOCK: Mutex<()> = Mutex::const_new(());
static WFUSION_OPS_GIT_LOCK: Mutex<()> = Mutex::const_new(());
static NEXT_GIT_LOCK_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
const GIT_LOCK_LEASE_SECONDS: i64 = 180;
const GIT_LOCK_RENEW_SECONDS: u64 = 45;

/// 持有期间通过数据库租约阻止其他 Station 进程修改相同工作区。
pub(crate) struct WorkspaceGitLockGuard {
    _local_guard: MutexGuard<'static, ()>,
    system: SystemKind,
    owner: String,
    renewal_task: JoinHandle<()>,
}

impl Drop for WorkspaceGitLockGuard {
    fn drop(&mut self) {
        self.renewal_task.abort();
        let system = self.system;
        let owner = self.owner.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = release_workspace_git_lock(system, &owner).await {
                    warn!(
                        "释放工作区 Git 租约失败: system={}, error={}",
                        system.as_ref(),
                        error
                    );
                }
            });
        }
    }
}

/// 同一工作区共享 Git 工作树和版本引用，所有会改写它们的流程必须串行执行。
pub(crate) async fn lock_workspace_git(
    system: SystemKind,
) -> Result<WorkspaceGitLockGuard, AppError> {
    let local_guard = match system {
        SystemKind::Wparse => WPARSE_GIT_LOCK.lock().await,
        SystemKind::WfusionSec => WFUSION_SEC_GIT_LOCK.lock().await,
        SystemKind::WfusionOps => WFUSION_OPS_GIT_LOCK.lock().await,
    };
    let now_nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_GIT_LOCK_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let owner = format!("station-{}-{now_nanos}-{sequence}", std::process::id());
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match try_acquire_workspace_git_lock(system, &owner, GIT_LOCK_LEASE_SECONDS).await? {
            true => break,
            false if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            false => {
                return Err(AppError::git(format!(
                    "等待工作区 Git 租约超时: system={}",
                    system.as_ref()
                )));
            }
        }
    }

    let renewal_owner = owner.clone();
    let renewal_task = tokio::spawn(async move {
        let mut interval =
            tokio::time::interval(std::time::Duration::from_secs(GIT_LOCK_RENEW_SECONDS));
        interval.tick().await;
        loop {
            interval.tick().await;
            match renew_workspace_git_lock(system, &renewal_owner, GIT_LOCK_LEASE_SECONDS).await {
                Ok(true) => {}
                Ok(false) => {
                    error!(
                        "工作区 Git 租约已被其他进程取代: system={}",
                        system.as_ref()
                    );
                    break;
                }
                Err(error) => {
                    error!(
                        "续期工作区 Git 租约失败: system={}, error={}",
                        system.as_ref(),
                        error
                    );
                }
            }
        }
    });

    Ok(WorkspaceGitLockGuard {
        _local_guard: local_guard,
        system,
        owner,
        renewal_task,
    })
}

/// 构造通用 Git 客户端；凭据只参与 Git transport，不调用托管平台 API。
pub(crate) fn build_git_client(
    setting: &Setting,
    system: SystemKind,
) -> Result<GitClient, AppError> {
    build_git_client_for_area(setting, system, ProjectArea::Models)
}

pub(crate) fn build_git_client_for_area(
    setting: &Setting,
    system: SystemKind,
    area: ProjectArea,
) -> Result<GitClient, AppError> {
    let configured = match system {
        SystemKind::Wparse => match area {
            ProjectArea::Models => &setting.git.wp_models_branch,
            ProjectArea::Infra => &setting.git.wp_infra_branch,
        },
        SystemKind::WfusionSec => &setting.git.wf_sec_branch,
        SystemKind::WfusionOps => &setting.git.wf_ops_branch,
    };
    if !configured.is_empty()
        && (configured == "main"
            || !configured.starts_with(|c: char| c.is_ascii_alphabetic())
            || !configured
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        return Err(AppError::validation(format!(
            "Git 目标分支配置无效: system={}；请使用字母开头且仅包含字母、数字、短横线的名称，main 请留空",
            system.as_ref()
        )));
    }
    let git_config = GitConfig::new(setting.git.username.clone(), setting.git.password.clone())
        .with_branch(setting.git_target_branch_for_area(system, area).to_string());

    Ok(GitClient::new(git_config))
}

pub(crate) fn build_git_client_for_version(
    setting: &Setting,
    system: SystemKind,
    version: &str,
) -> Result<GitClient, AppError> {
    let mut client = build_git_client(setting, system)?;
    let branch = version
        .strip_prefix('v')
        .unwrap_or(version)
        .split_once('-')
        .map_or("main", |(_, branch)| branch);
    if branch != client.branch() {
        client = GitClient::new(
            GitConfig::new(setting.git.username.clone(), setting.git.password.clone())
                .with_branch(branch.to_string()),
        );
    }
    Ok(client)
}

pub(crate) fn build_git_client_for_version_area(
    setting: &Setting,
    system: SystemKind,
    area: ProjectArea,
    version: &str,
) -> Result<GitClient, AppError> {
    if system == SystemKind::Wparse && area == ProjectArea::Infra {
        build_git_client_for_area(setting, system, area)
    } else {
        build_git_client_for_version(setting, system, version)
    }
}

#[cfg(test)]
mod branch_tests {
    use super::*;

    #[test]
    fn version_suffix_selects_models_branch_while_infra_keeps_its_own_branch() {
        let mut setting = Setting::default();
        setting.git.wp_models_branch = "alpha".to_string();
        setting.git.wf_sec_branch = "alpha".to_string();

        let wp_models = build_git_client_for_version_area(
            &setting,
            SystemKind::Wparse,
            ProjectArea::Models,
            "v1.0.1-alpha",
        )
        .unwrap();
        let wp_infra = build_git_client_for_version_area(
            &setting,
            SystemKind::Wparse,
            ProjectArea::Infra,
            "v1.0.1-alpha",
        )
        .unwrap();
        assert_eq!(wp_models.branch(), "alpha");
        assert_eq!(wp_infra.branch(), "main");

        let historical_main = build_git_client_for_version_area(
            &setting,
            SystemKind::Wparse,
            ProjectArea::Models,
            "v1.0.1",
        )
        .unwrap();
        assert_eq!(historical_main.branch(), "main");

        let wf_sec = build_git_client_for_version_area(
            &setting,
            SystemKind::WfusionSec,
            ProjectArea::Models,
            "v1.0.1-alpha",
        )
        .unwrap();
        let wf_ops = build_git_client_for_version_area(
            &setting,
            SystemKind::WfusionOps,
            ProjectArea::Models,
            "v1.0.1",
        )
        .unwrap();
        assert_eq!(wf_sec.branch(), "alpha");
        assert_eq!(wf_ops.branch(), "main");
    }
}

/// 根据发布分组返回对应的本地仓库目录。
fn repo_path_for_group(layout: &RepoLayout, group: ReleaseGroup) -> PathBuf {
    match group {
        ReleaseGroup::Models => layout.models_root.clone(),
        ReleaseGroup::Infra => layout.infra_root.clone(),
    }
}

/// 将发布分组映射为固定仓库区域。
fn area_from_group(group: ReleaseGroup) -> ProjectArea {
    match group {
        ReleaseGroup::Models => ProjectArea::Models,
        ReleaseGroup::Infra => ProjectArea::Infra,
    }
}

/// 是否通过环境变量跳过 Git 同步。
fn should_skip_git_sync() -> bool {
    std::env::var("WP_STATION_SKIP_GIT_SYNC")
        .or_else(|_| std::env::var("WARP_STATION_SKIP_GITEA"))
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// 将指定分组的配置提交到当前本地草稿版本分支。
pub async fn sync_to_git(
    commit_message: &str,
    system: SystemKind,
    group: ReleaseGroup,
) -> Result<(), AppError> {
    if should_skip_git_sync() {
        info!(
            "跳过 Git 同步: group={}, reason=WP_STATION_SKIP_GIT_SYNC",
            group.as_ref()
        );
        return Ok(());
    }

    let _workspace_lock = lock_workspace_git(system).await?;

    let setting = Setting::load();
    let layout = layout_for_system(system).as_repo_layout();
    let git_client = build_git_client_for_area(&setting, system, area_from_group(group))?;
    let project_path = repo_path_for_group(&layout, group);
    let draft = match find_latest_draft_release(system).await? {
        Some(draft) => draft,
        None => crate::server::refresh_draft_release_logic_locked(system, None).await?,
    };
    setup::activate_release_branch(&git_client, system, &draft.version).await?;
    publish::sync_repository_to_branch(
        &git_client,
        &project_path,
        commit_message,
        &draft.version,
        system,
        area_from_group(group),
    )?;
    setup::persist_current_draft_sources(system, draft.id, &draft.version).await
}

/// 同步系统下所有逻辑分组到版本分支。
pub async fn sync_to_git_all(commit_message: &str, system: SystemKind) -> Result<(), AppError> {
    sync_to_git(commit_message, system, ReleaseGroup::Models).await?;
    sync_to_git(commit_message, system, ReleaseGroup::Infra).await?;
    Ok(())
}

/// 同步规则文件删除到版本分支。
pub async fn sync_delete_to_git(
    system: SystemKind,
    rule_type: RuleType,
    file_name: &str,
) -> Result<(), AppError> {
    let commit_message = format!("删除 {} 文件: {}", rule_type.as_ref(), file_name);
    sync_to_git(
        &commit_message,
        system,
        ReleaseGroup::from_rule_type(rule_type),
    )
    .await?;
    Ok(())
}
