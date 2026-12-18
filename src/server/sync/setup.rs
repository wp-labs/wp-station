//! 远端 Git 仓库准备与草稿对账。

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ConnectionTrait, DbBackend, EntityTrait, Set, TransactionTrait};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use wp_station_migrations::entity::{release, release_git_target};

use crate::db::{
    ReleaseGroup, find_all_releases, find_latest_draft_release,
    find_latest_successful_release_by_group, find_release_git_targets, get_pool,
    record_draft_git_source, record_workspace_git_sync_failure, record_workspace_git_sync_success,
};
use crate::error::AppError;
use crate::server::{Setting, refresh_draft_release_logic_locked};
use crate::utils::{ProjectArea, SystemKind, all_system_layouts, layout_for_system, repo_name};
use wp_git::GitClient;

const LOCAL_BASELINE_REF: &str = "refs/station/local-baseline";
const DEPLOYED_BRANCH: &str = "station-deployed";

#[derive(Clone)]
struct RepoSpec {
    system: SystemKind,
    area: ProjectArea,
    path: PathBuf,
    url: String,
}

/// 固定本地目录由 `repo_name` 决定，远端地址单独从 `[git]` 配置读取。
fn configured_repositories(setting: &Setting) -> Vec<RepoSpec> {
    let mut repos = Vec::new();
    for system in [
        SystemKind::Wparse,
        SystemKind::WfusionSec,
        SystemKind::WfusionOps,
    ] {
        let layout = layout_for_system(system).as_repo_layout();
        if system == SystemKind::Wparse {
            for area in [ProjectArea::Models, ProjectArea::Infra] {
                repos.push(RepoSpec {
                    system,
                    area,
                    path: match area {
                        ProjectArea::Models => layout.models_root.clone(),
                        ProjectArea::Infra => layout.infra_root.clone(),
                    },
                    url: setting.git_remote_url(system, area).trim().to_string(),
                });
            }
        } else {
            repos.push(RepoSpec {
                system,
                area: ProjectArea::Models,
                path: layout.models_root,
                url: setting
                    .git_remote_url(system, ProjectArea::Models)
                    .trim()
                    .to_string(),
            });
        }
    }
    repos
}

/// 初始化并同步全部四个远端仓库，不从 Station 默认配置补文件。
pub async fn init_git_repositories() -> Result<(), AppError> {
    ensure_project_repositories().await
}

/// 按配置的四个 Git URL 克隆或拉取仓库；以各工作区配置的目标分支为准。
pub async fn ensure_project_repositories() -> Result<(), AppError> {
    let setting = Setting::load();
    let specs = configured_repositories(&setting);
    let repo_root = specs[0]
        .path
        .parent()
        .ok_or_else(|| AppError::git("本地仓库目录无效"))?;
    // 崩溃或手动创建的空 git_repos 目录仍应执行首次初始化。
    let first_initialization =
        !repo_root.exists() || specs.iter().all(|spec| !has_git_metadata(&spec.path));
    // 先验证已有仓库的目标分支，避免 WParse 双仓库切换到新分支时只更新其中一个。
    for spec in &specs {
        if !has_git_metadata(&spec.path) {
            continue;
        }
        let client = super::build_git_client_for_area(&setting, spec.system, spec.area)?;
        let repo = client.open(&spec.path).map_err(AppError::git)?;
        if repo
            .raw_repo()
            .raw_repo()
            .config()
            .and_then(|config| config.get_string("station.targetBranch"))
            .unwrap_or_else(|_| "main".to_string())
            == client.branch()
        {
            continue;
        }
        if repo
            .raw_repo()
            .raw_repo()
            .find_remote("origin")
            .ok()
            .and_then(|remote| remote.url().ok().map(str::to_string))
            .as_deref()
            != Some(spec.url.as_str())
        {
            continue;
        }
        repo.raw_repo()
            .fetch_all()
            .map_err(|error| remote_repository_access_error(spec, "预检目标分支", error))?;
        if repo
            .raw_repo()
            .raw_repo()
            .find_reference(&format!("refs/remotes/origin/{}", client.branch()))
            .is_err()
        {
            return Err(AppError::validation(format!(
                "目标 Git 分支不存在: system={}, area={}, branch={}",
                spec.system.as_ref(),
                spec.area.as_ref(),
                client.branch()
            )));
        }
    }
    for spec in &specs {
        let _workspace_lock = super::lock_workspace_git(spec.system).await?;
        let client = super::build_git_client_for_area(&setting, spec.system, spec.area)?;
        if let Err(error) = ensure_single_repository(&client, spec).await {
            if first_initialization {
                let _ = std::fs::remove_dir_all(repo_root);
            }
            return Err(error);
        }
    }
    if first_initialization {
        if let Err(error) = reset_release_history_and_seed_baseline(&setting, &specs).await {
            let _ = std::fs::remove_dir_all(repo_root);
            return Err(error);
        }
        return Ok(());
    }

    // 启动恢复已有草稿的版本分支，让文件操作落在草稿分支上。
    for layout in all_system_layouts() {
        let _workspace_lock = super::lock_workspace_git(layout.system).await?;
        if let Some(draft) = find_latest_draft_release(layout.system).await? {
            let client = super::build_git_client(&setting, layout.system)?;
            activate_release_branch(&client, layout.system, &draft.version).await?;
        }
    }
    Ok(())
}

async fn reset_release_history_and_seed_baseline(
    setting: &Setting,
    specs: &[RepoSpec],
) -> Result<(), AppError> {
    let now = Utc::now();
    let pool = get_pool();
    let transaction = pool.inner().begin().await.map_err(AppError::internal)?;
    for statement in [
        "UPDATE devices SET last_release_id = NULL",
        "DELETE FROM release_restore_jobs",
        "DELETE FROM release_git_targets",
        "DELETE FROM release_targets",
        "DELETE FROM sandbox_runs WHERE release_id IS NOT NULL",
        "DELETE FROM releases",
        "DELETE FROM workspace_git_sync_states",
    ] {
        transaction
            .execute_unprepared(statement)
            .await
            .map_err(AppError::internal)?;
    }
    // 基线仅用于内部比较，不占用用户可见发布记录的正数 ID。
    for (baseline_id, system) in [
        SystemKind::Wparse,
        SystemKind::WfusionSec,
        SystemKind::WfusionOps,
    ]
    .into_iter()
    .enumerate()
    {
        let baseline_id = -1 - baseline_id as i32;
        release::Entity::insert(release::ActiveModel {
            id: Set(baseline_id),
            system: Set(system.as_ref().to_string()),
            version: Set(setting.git_baseline_version(system)),
            release_group: Set("all".to_string()),
            status: Set("PASS".to_string()),
            pipeline: Set(Some("__station_baseline__".to_string())),
            created_at: Set(now),
            updated_at: Set(now),
            published_at: Set(Some(now)),
            ..Default::default()
        })
        .exec_without_returning(&transaction)
        .await
        .map_err(AppError::internal)?;
        for spec in specs.iter().filter(|spec| spec.system == system) {
            let client = super::build_git_client_for_area(setting, system, spec.area)?;
            let repo = client.open(&spec.path).map_err(AppError::git)?;
            let sha = repo
                .raw_repo()
                .raw_repo()
                .revparse_single(&format!("refs/heads/{}", client.branch()))
                .map_err(AppError::git)?
                .id()
                .to_string();
            release_git_target::ActiveModel {
                release_id: Set(baseline_id),
                system: Set(system.as_ref().to_string()),
                repo: Set(release_target_alias(system, spec.area).to_string()),
                version: Set(setting.git_baseline_version(system)),
                phase: Set("BASELINE".to_string()),
                base_main_sha: Set(Some(sha.clone())),
                branch_sha: Set(Some(sha.clone())),
                final_main_sha: Set(Some(sha)),
                tag_sha: Set(None),
                attempt_no: Set(0),
                error_message: Set(None),
                started_at: Set(now),
                updated_at: Set(now),
                completed_at: Set(Some(now)),
                ..Default::default()
            }
            .insert(&transaction)
            .await
            .map_err(AppError::internal)?;
        }
    }
    // SQLite 删除记录不会重置 AUTOINCREMENT。保留 1 作为起点，首条可见草稿从 2 开始。
    if transaction.get_database_backend() == DbBackend::Sqlite {
        transaction
            .execute_unprepared("DELETE FROM sqlite_sequence WHERE name = 'releases'")
            .await
            .map_err(AppError::internal)?;
        transaction
            .execute_unprepared("INSERT INTO sqlite_sequence (name, seq) VALUES ('releases', 1)")
            .await
            .map_err(AppError::internal)?;
    }
    transaction.commit().await.map_err(AppError::internal)?;
    info!("四个远端仓库初始化成功，已清空旧发布记录并按目标分支建立隐藏基线");
    Ok(())
}

/// 对指定工作区拉取远端，并按成功版本判断是否需要新草稿。
pub async fn reconcile_release_workspace(system: SystemKind) -> Result<Option<String>, AppError> {
    let repo_root = layout_for_system(SystemKind::Wparse)
        .models_root
        .parent()
        .ok_or_else(|| AppError::git("本地仓库目录无效"))?
        .to_path_buf();
    if !repo_root.exists() {
        ensure_project_repositories().await?;
        crate::server::spawn_release_task_runner(Setting::load().admin_api.clone());
        spawn_git_remote_sync_task();
        return Ok(None);
    }
    let _workspace_lock = super::lock_workspace_git(system).await?;
    let setting = Setting::load();
    let client = super::build_git_client(&setting, system)?;
    let specs = configured_repositories(&setting)
        .into_iter()
        .filter(|spec| spec.system == system)
        .collect::<Vec<_>>();
    for spec in &specs {
        let client = super::build_git_client_for_area(&setting, system, spec.area)?;
        ensure_single_repository(&client, spec).await?;
    }

    let draft = find_latest_draft_release(system).await?;
    if draft.is_none() && has_unreleased_changes(&client, system, &specs).await? {
        let created = refresh_draft_release_logic_locked(system, None).await?;
        activate_release_branch(&client, system, &created.version).await?;
        persist_draft_sources(&client, &specs, created.id, &created.version).await?;
        info!(
            "远端更新已生成草稿: system={}, version={}",
            system.as_ref(),
            created.version
        );
        return Ok(Some(created.version));
    }

    if let Some(draft) = draft {
        let mut remote_only = Vec::new();
        for spec in &specs {
            let client = super::build_git_client_for_area(&setting, system, spec.area)?;
            let needs_resolution = {
                let repo = client.open(&spec.path).map_err(AppError::git)?;
                draft_needs_resolution(&repo, &draft.version, &client.branch())?
            };
            if needs_resolution {
                if draft_matches_last_published_tree(spec, &draft.version).await? {
                    remote_only.push(spec);
                    continue;
                }
                return Err(AppError::conflict_with_code(
                    "RELEASE_DRAFT_CONFLICT",
                    format!(
                        "远端更新与本地草稿存在未处理的差异: system={}, area={}；请打开草稿详情选择远程或本地",
                        system.as_ref(),
                        spec.area.as_ref()
                    ),
                ));
            }
        }
        for spec in remote_only {
            let client = super::build_git_client_for_area(&setting, system, spec.area)?;
            let repo = client.open(&spec.path).map_err(AppError::git)?;
            repo.raw_repo()
                .resolve_version_branch(&draft.version, true)
                .map_err(AppError::git)?;
        }
        persist_draft_sources(&client, &specs, draft.id, &draft.version).await?;
        return Ok(Some(draft.version));
    }

    Ok(None)
}

async fn draft_matches_last_published_tree(
    spec: &RepoSpec,
    version: &str,
) -> Result<bool, AppError> {
    let previous = find_latest_successful_release_by_group(spec.system, spec.area.as_ref()).await?;
    let previous_sha = if let Some(previous) = previous {
        find_release_git_targets(previous.id)
            .await?
            .into_iter()
            .find(|target| target.repo == release_target_alias(spec.system, spec.area))
            .and_then(|target| target.final_main_sha)
    } else {
        None
    };
    let setting = Setting::load();
    let client = super::build_git_client_for_area(&setting, spec.system, spec.area)?;
    let repo = client.open(&spec.path).map_err(AppError::git)?;
    if repo
        .status()
        .map_err(AppError::git)?
        .iter()
        .any(|entry| entry.status.bits() != 0)
    {
        return Ok(false);
    }
    let raw = repo.raw_repo().raw_repo();
    let baseline = previous_sha
        .and_then(|sha| raw.revparse_single(&sha).ok())
        .or_else(|| raw.revparse_single(LOCAL_BASELINE_REF).ok());
    let Some(baseline) = baseline else {
        return Ok(false);
    };
    let baseline_tree = baseline.peel_to_tree().map_err(AppError::git)?;
    let candidate_tree = raw
        .find_reference(&format!("refs/heads/{version}"))
        .and_then(|reference| reference.peel_to_tree())
        .map_err(AppError::git)?;
    Ok(baseline_tree.id() == candidate_tree.id())
}

pub(crate) fn draft_needs_resolution(
    repo: &wp_git::LocalRepository,
    version: &str,
    target_branch: &str,
) -> Result<bool, AppError> {
    let raw = repo.raw_repo().raw_repo();
    let local = raw
        .find_reference(&format!("refs/heads/{version}"))
        .and_then(|reference| reference.peel_to_commit())
        .map_err(AppError::git)?;
    let remote = raw
        .find_reference(&format!("refs/remotes/origin/{target_branch}"))
        .and_then(|reference| reference.peel_to_commit())
        .map_err(AppError::git)?;
    Ok(local.id() != remote.id()
        && !raw
            .graph_descendant_of(local.id(), remote.id())
            .map_err(AppError::git)?)
}

pub async fn resolve_release_conflict(
    system: SystemKind,
    release_id: i32,
    use_remote: bool,
) -> Result<(), AppError> {
    let _workspace_lock = super::lock_workspace_git(system).await?;
    let draft = find_latest_draft_release(system)
        .await?
        .filter(|draft| draft.id == release_id)
        .ok_or_else(|| AppError::validation("只能处理当前草稿的远端差异"))?;
    let setting = Setting::load();
    let client = super::build_git_client(&setting, system)?;
    let specs = configured_repositories(&setting)
        .into_iter()
        .filter(|spec| spec.system == system)
        .collect::<Vec<_>>();
    for spec in &specs {
        let client = super::build_git_client_for_area(&setting, system, spec.area)?;
        let repo = client.open(&spec.path).map_err(AppError::git)?;
        if repo
            .status()
            .map_err(AppError::git)?
            .iter()
            .any(|entry| entry.status.bits() != 0)
        {
            return Err(AppError::validation(
                "本地存在未提交配置，请先保存再选择整个差异",
            ));
        }
        repo.raw_repo().fetch_all().map_err(AppError::git)?;
        repo.raw_repo()
            .fast_forward_main_from_origin()
            .map_err(AppError::git)?;
    }
    for spec in &specs {
        let client = super::build_git_client_for_area(&setting, system, spec.area)?;
        let repo = client.open(&spec.path).map_err(AppError::git)?;
        repo.raw_repo()
            .resolve_version_branch(&draft.version, use_remote)
            .map_err(AppError::git)?;
    }
    persist_draft_sources(&client, &specs, draft.id, &draft.version).await
}

async fn persist_draft_sources(
    _client: &GitClient,
    specs: &[RepoSpec],
    release_id: i32,
    version: &str,
) -> Result<(), AppError> {
    let existing_targets = find_release_git_targets(release_id).await?;
    for spec in specs {
        let setting = Setting::load();
        let client = super::build_git_client_for_area(&setting, spec.system, spec.area)?;
        let alias = release_target_alias(spec.system, spec.area);
        if let Some(completed) = existing_targets
            .iter()
            .find(|target| target.repo == alias && target.phase == "TAG_PUSHED")
        {
            let repo = client.open(&spec.path).map_err(AppError::git)?;
            if repo
                .raw_repo()
                .sync_remote_tag(version)
                .map_err(AppError::git)?
            {
                let tag_commit = repo
                    .raw_repo()
                    .raw_repo()
                    .revparse_single(&format!("refs/tags/{version}^{{commit}}"))
                    .map_err(AppError::git)?
                    .id()
                    .to_string();
                if completed.tag_sha.as_deref() == Some(tag_commit.as_str()) {
                    continue;
                }
            }
        }
        let (remote_main_sha, branch_sha) = {
            let repo = client.open(&spec.path).map_err(AppError::git)?;
            let raw = repo.raw_repo().raw_repo();
            let remote_main_sha = raw
                .revparse_single(&format!("refs/remotes/origin/{}", client.branch()))
                .map_err(AppError::git)?
                .id()
                .to_string();
            let branch_sha = raw
                .revparse_single(&format!("refs/heads/{version}"))
                .map_err(AppError::git)?
                .id()
                .to_string();
            (remote_main_sha, branch_sha)
        };
        record_draft_git_source(
            release_id,
            spec.system,
            alias,
            version,
            &remote_main_sha,
            &branch_sha,
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn persist_current_draft_sources(
    system: SystemKind,
    release_id: i32,
    version: &str,
) -> Result<(), AppError> {
    let setting = Setting::load();
    let client = super::build_git_client(&setting, system)?;
    let specs = configured_repositories(&setting)
        .into_iter()
        .filter(|spec| spec.system == system)
        .collect::<Vec<_>>();
    persist_draft_sources(&client, &specs, release_id, version).await
}

fn release_target_alias(system: SystemKind, area: ProjectArea) -> &'static str {
    if system == SystemKind::WfusionOps {
        "wfusion-ops"
    } else {
        repo_name(system, area)
    }
}

/// 每五分钟对远端 main 做一次对账，远端有新提交时创建或更新工作区草稿。
pub fn spawn_git_remote_sync_task() {
    tokio::spawn(async {
        const SYNC_INTERVAL: Duration = Duration::from_secs(300);
        info!(
            "定时 Git 对账任务已启动: interval_secs={}",
            SYNC_INTERVAL.as_secs()
        );
        let mut interval = tokio::time::interval(SYNC_INTERVAL);
        interval.tick().await;
        loop {
            let started = std::time::Instant::now();
            let mut succeeded = 0;
            let mut failed = 0;
            for system in [
                SystemKind::Wparse,
                SystemKind::WfusionSec,
                SystemKind::WfusionOps,
            ] {
                match reconcile_release_workspace(system).await {
                    Ok(draft) => {
                        succeeded += 1;
                        debug!(
                            "定时 Git 对账完成: system={}, draft={}",
                            system.as_ref(),
                            draft.as_deref().unwrap_or("none")
                        );
                    }
                    Err(error) => {
                        failed += 1;
                        warn!(
                            "定时 Git 对账失败: system={}, error={}",
                            system.as_ref(),
                            error
                        );
                    }
                }
            }
            info!(
                "定时 Git 对账完成: succeeded={}, failed={}, elapsed_ms={}",
                succeeded,
                failed,
                started.elapsed().as_millis()
            );
            interval.tick().await;
        }
    });
}

/// 只为本次发布涉及的仓库准备版本分支，避免改写其他分组的草稿快照。
pub(super) async fn prepare_release_branch(
    system: SystemKind,
    version: &str,
    groups: &[ReleaseGroup],
) -> Result<(), AppError> {
    let setting = Setting::load();
    for spec in configured_repositories(&setting)
        .into_iter()
        .filter(|spec| {
            if spec.system != system {
                return false;
            }
            system.is_wfusion()
                || groups.iter().any(|group| {
                    matches!(
                        (group, spec.area),
                        (ReleaseGroup::Models, ProjectArea::Models)
                            | (ReleaseGroup::Infra, ProjectArea::Infra)
                    )
                })
        })
    {
        let client =
            super::build_git_client_for_version_area(&setting, system, spec.area, version)?;
        let repo = client.open(&spec.path).map_err(AppError::git)?;
        let is_dirty = repo
            .status()
            .map_err(AppError::git)?
            .iter()
            .any(|status| status.status.bits() != 0);
        if is_dirty {
            preserve_dirty_worktree_on_release_branch(&repo, version)?;
            continue;
        }
        repo.raw_repo()
            .fetch_all()
            .and_then(|_| repo.raw_repo().fast_forward_main_from_origin())
            .map_err(|error| {
                AppError::git(format!(
                    "准备版本分支失败: system={}, version={}, error={error}",
                    system.as_ref(),
                    version
                ))
            })?;
        // 发布前只准备候选引用；实际文件由设备成功后的晋级流程更新。
    }
    Ok(())
}

fn preserve_dirty_worktree_on_release_branch(
    repo: &wp_git::LocalRepository,
    version: &str,
) -> Result<(), AppError> {
    let raw = repo.raw_repo().raw_repo();
    let head_name = raw
        .head()
        .ok()
        .and_then(|head| head.shorthand().ok().map(str::to_string));
    if head_name.as_deref() == Some(version) {
        return Ok(());
    }
    let is_previous_version_branch = head_name
        .as_deref()
        .and_then(|name| name.strip_prefix('v'))
        .is_some_and(|name| {
            let numeric = name.split_once('-').map_or(name, |(numeric, _)| numeric);
            let parts = numeric.split('.').collect::<Vec<_>>();
            parts.len() == 3
                && parts
                    .iter()
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        });
    if !matches!(head_name.as_deref(), Some(DEPLOYED_BRANCH))
        && head_name.as_deref() != Some(repo.raw_repo().branch.as_str())
        && !is_previous_version_branch
    {
        return Err(AppError::conflict_with_code(
            "LOCAL_GIT_WORKTREE_CONFLICT",
            format!("本地仓库当前分支不能安全切换到草稿 {version}，请检查本地未提交文件"),
        ));
    }

    let source_ref = raw
        .find_reference(&format!(
            "refs/heads/{}",
            head_name
                .as_deref()
                .unwrap_or(repo.raw_repo().branch.as_str())
        ))
        .map_err(AppError::git)?;
    let source_oid = source_ref
        .target()
        .ok_or_else(|| AppError::git("当前分支缺少目标提交"))?;
    match raw.find_reference(&format!("refs/heads/{version}")) {
        Ok(branch) if branch.target() == Some(source_oid) => {}
        Ok(_) => {
            return Err(AppError::conflict_with_code(
                "LOCAL_GIT_WORKTREE_CONFLICT",
                format!("草稿分支 {version} 与当前分支提交不同，无法带着未提交文件切换"),
            ));
        }
        Err(_) => {
            let source = raw.find_commit(source_oid).map_err(AppError::git)?;
            raw.branch(version, &source, false).map_err(AppError::git)?;
        }
    }
    raw.set_head(&format!("refs/heads/{version}"))
        .map_err(AppError::git)?;
    Ok(())
}

async fn ensure_single_repository(client: &GitClient, spec: &RepoSpec) -> Result<(), AppError> {
    let result = ensure_single_repository_inner(client, spec).await;
    match result {
        Ok(()) => {
            let state = repository_sync_snapshot(client, spec).await?;
            record_workspace_git_sync_success(
                spec.system,
                repo_name(spec.system, spec.area),
                &state.0,
                state.1.as_deref(),
                state.2.as_deref(),
                state.3.as_deref(),
            )
            .await
            .map_err(AppError::from)?;
            Ok(())
        }
        Err(error) => {
            let detail = redact_remote_url(&error.to_string(), &spec.url);
            error!(
                "项目 Git 仓库同步失败: system={}, area={}, local_repo={}, error={}",
                spec.system.as_ref(),
                spec.area.as_ref(),
                repo_name(spec.system, spec.area),
                detail
            );
            let public_error = safe_workspace_sync_error(&error);
            if let Err(record_error) = record_workspace_git_sync_failure(
                spec.system,
                repo_name(spec.system, spec.area),
                &public_error.to_string(),
            )
            .await
            {
                warn!(
                    "记录 Git 对账失败状态失败: system={}, repo={}, error={}",
                    spec.system.as_ref(),
                    repo_name(spec.system, spec.area),
                    record_error
                );
            }
            Err(public_error)
        }
    }
}

fn safe_workspace_sync_error(error: &AppError) -> AppError {
    match error {
        AppError::Validation(message) => AppError::validation(message.clone()),
        AppError::Git(message)
            if message.starts_with("无法连接远端 Git 仓库")
                || message.starts_with("无法访问远端 Git 仓库") =>
        {
            AppError::git(message.clone())
        }
        _ => AppError::git("Git 仓库同步失败，详细原因请查看 Station 服务端日志"),
    }
}

fn redact_remote_url(message: &str, remote_url: &str) -> String {
    if remote_url.is_empty() {
        message.to_string()
    } else {
        message.replace(remote_url, "<配置的远端仓库>")
    }
}

/// 使用固定的本地目录名保存克隆结果；远端仓库名仅来自 `[git]` 配置。
async fn clone_repository_into_fixed_path(
    client: &GitClient,
    spec: &RepoSpec,
) -> Result<(), AppError> {
    let staging_path = unique_sibling_path(&spec.path, "clone");
    match client.clone_existing(&spec.url, &staging_path).await {
        Ok(repository) => drop(repository),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging_path);
            if error.to_string().contains("refs/remotes/origin/") {
                return Err(AppError::validation(format!(
                    "目标 Git 分支不存在: system={}, area={}, branch={}",
                    spec.system.as_ref(),
                    spec.area.as_ref(),
                    client.branch()
                )));
            }
            return Err(remote_repository_access_error(spec, "克隆", error));
        }
    }

    if spec.path.is_dir()
        && let Err(error) = preserve_local_baseline(client, spec, &staging_path)
    {
        let _ = std::fs::remove_dir_all(&staging_path);
        return Err(error);
    }
    if !spec.path.is_dir() {
        let repo = client.open(&staging_path).map_err(AppError::git)?;
        if let Err(error) = repo.raw_repo().initialize_deployed_from_main() {
            let _ = std::fs::remove_dir_all(&staging_path);
            return Err(AppError::git(error));
        }
    }

    client
        .open(&staging_path)
        .map_err(AppError::git)?
        .raw_repo()
        .raw_repo()
        .config()
        .and_then(|mut config| config.set_str("station.targetBranch", &client.branch()))
        .map_err(AppError::git)?;

    let backup_path = if spec.path.exists() {
        let backup_path = unique_sibling_path(&spec.path, "replace");
        if let Err(error) = std::fs::rename(&spec.path, &backup_path) {
            let _ = std::fs::remove_dir_all(&staging_path);
            return Err(AppError::git(format!(
                "本地 Git 目录无法备份: local_repo={}, error={error}",
                repo_name(spec.system, spec.area)
            )));
        }
        Some(backup_path)
    } else {
        None
    };

    if let Err(error) = std::fs::rename(&staging_path, &spec.path) {
        let restore_error = backup_path
            .as_ref()
            .and_then(|backup| std::fs::rename(backup, &spec.path).err());
        let _ = std::fs::remove_dir_all(&staging_path);
        if let Some(restore_error) = restore_error {
            error!(
                "恢复本地 Git 目录失败: local_repo={}, error={}",
                repo_name(spec.system, spec.area),
                restore_error
            );
        }
        return Err(AppError::git(format!(
            "克隆结果无法写入固定本地目录: local_repo={}, error={error}",
            repo_name(spec.system, spec.area)
        )));
    }

    if let Some(backup_path) = backup_path
        && let Err(error) = std::fs::remove_dir_all(&backup_path)
    {
        warn!(
            "克隆已完成，但临时替换目录清理失败: path={}, error={error}",
            backup_path.display()
        );
    }

    Ok(())
}

/// 首次接入时把部署目录做成仅本地的 Git 提交，供草稿比较；不推送该提交。
fn preserve_local_baseline(
    client: &GitClient,
    spec: &RepoSpec,
    cloned_path: &Path,
) -> Result<(), AppError> {
    let repo = client.open(cloned_path).map_err(AppError::git)?;
    let names: &[&str] = match (spec.system, spec.area) {
        (SystemKind::Wparse, ProjectArea::Models) => &["models"],
        (SystemKind::Wparse, ProjectArea::Infra) => &["conf", "connectors", "topology"],
        _ => &["conf", "connectors", "models", "topology"],
    };
    for name in names {
        let destination = cloned_path.join(name);
        if destination.exists() {
            std::fs::remove_dir_all(&destination).map_err(AppError::internal)?;
        }
        let source = spec.path.join(name);
        if source.is_dir() {
            copy_snapshot_tree(&source, &destination)?;
        }
    }
    repo.add_all().map_err(AppError::git)?;
    let sha = repo
        .commit("Station local deployed baseline")
        .map_err(AppError::git)?;
    let raw = repo.raw_repo().raw_repo();
    let oid = raw.revparse_single("HEAD").map_err(AppError::git)?.id();
    raw.reference(
        LOCAL_BASELINE_REF,
        oid,
        true,
        "Preserve local deployed baseline",
    )
    .map_err(AppError::git)?;
    raw.reference(
        &format!("refs/station/branch-baselines/{}", client.branch()),
        oid,
        true,
        "Preserve target branch baseline",
    )
    .map_err(AppError::git)?;
    let origin_main = raw
        .revparse_single(&format!("refs/remotes/origin/{}", client.branch()))
        .map_err(AppError::git)?
        .id();
    raw.reference(
        &format!("refs/heads/{DEPLOYED_BRANCH}"),
        oid,
        true,
        "Keep deployed configuration checked out",
    )
    .map_err(AppError::git)?;
    raw.set_head(&format!("refs/heads/{DEPLOYED_BRANCH}"))
        .map_err(AppError::git)?;
    raw.reference(
        &format!("refs/heads/{}", client.branch()),
        origin_main,
        true,
        "Track remote branch",
    )
    .map_err(AppError::git)?;
    info!(
        "已保存本地配置基线: system={}, area={}, commit={}",
        spec.system.as_ref(),
        spec.area.as_ref(),
        sha
    );
    Ok(())
}

fn copy_snapshot_tree(source: &Path, destination: &Path) -> Result<(), AppError> {
    std::fs::create_dir_all(destination).map_err(AppError::internal)?;
    for entry in std::fs::read_dir(source).map_err(AppError::internal)? {
        let entry = entry.map_err(AppError::internal)?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let source_path = entry.path();
        let target_path = destination.join(name);
        if source_path.is_dir() {
            copy_snapshot_tree(&source_path, &target_path)?;
        } else if source_path.is_file() {
            std::fs::copy(&source_path, &target_path).map_err(AppError::internal)?;
        }
    }
    Ok(())
}

fn unique_sibling_path(target: &Path, purpose: &str) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("repository");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    parent.join(format!(
        ".{name}.{purpose}-{}-{timestamp}",
        std::process::id()
    ))
}

fn has_git_metadata(path: &Path) -> bool {
    let git_dir = path.join(".git");
    git_dir.is_dir() || git_dir.is_file()
}

fn remote_repository_access_error(
    spec: &RepoSpec,
    operation: &str,
    error: impl std::fmt::Display,
) -> AppError {
    let detail = redact_remote_url(&error.to_string(), &spec.url);
    error!(
        "远端 Git 仓库访问失败: system={}, area={}, local_repo={}, operation={}, error={}",
        spec.system.as_ref(),
        spec.area.as_ref(),
        repo_name(spec.system, spec.area),
        operation,
        detail
    );
    AppError::git(format!(
        "无法连接远端 Git 仓库，请检查仓库地址、用户名/密钥和网络配置: system={}, area={}",
        spec.system.as_ref(),
        spec.area.as_ref()
    ))
}

async fn repository_sync_snapshot(
    client: &GitClient,
    spec: &RepoSpec,
) -> Result<(String, Option<String>, Option<String>, Option<String>), AppError> {
    let (remote_main_sha, active_branch, active_branch_sha) = {
        let repo = client.open(&spec.path).map_err(AppError::git)?;
        let raw = repo.raw_repo().raw_repo();
        let remote_main_sha = raw
            .find_reference(&format!("refs/remotes/origin/{}", client.branch()))
            .map_err(AppError::git)?
            .target()
            .ok_or_else(|| AppError::git(format!("远端 {} 缺少目标提交", client.branch())))?
            .to_string();
        let head = raw.head().map_err(AppError::git)?;
        (
            remote_main_sha,
            head.shorthand().ok().map(str::to_string),
            head.target().map(|oid| oid.to_string()),
        )
    };
    let last_successful_tag = if spec.system.is_wfusion() {
        let models =
            find_latest_successful_release_by_group(spec.system, ReleaseGroup::Models.as_ref())
                .await?;
        let infra =
            find_latest_successful_release_by_group(spec.system, ReleaseGroup::Infra.as_ref())
                .await?;
        match (models, infra) {
            (Some(models), Some(infra)) if infra.published_at > models.published_at => {
                Some(infra.version)
            }
            (Some(models), _) => Some(models.version),
            (None, Some(infra)) => Some(infra.version),
            (None, None) => None,
        }
    } else {
        find_latest_successful_release_by_group(spec.system, spec.area.as_ref())
            .await?
            .map(|release| release.version)
    };
    Ok((
        remote_main_sha,
        active_branch,
        active_branch_sha,
        last_successful_tag,
    ))
}

async fn ensure_single_repository_inner(
    client: &GitClient,
    spec: &RepoSpec,
) -> Result<(), AppError> {
    if spec.url.is_empty() {
        return Err(AppError::validation(format!(
            "未配置 Git 远端地址: system={}, area={}",
            spec.system.as_ref(),
            spec.area.as_ref()
        )));
    }
    if let Some(parent) = spec.path.parent() {
        std::fs::create_dir_all(parent).map_err(AppError::internal)?;
    }

    if !has_git_metadata(&spec.path) {
        clone_repository_into_fixed_path(client, spec).await?;
        info!(
            "已克隆项目仓库: system={}, area={}, local_repo={}",
            spec.system.as_ref(),
            spec.area.as_ref(),
            repo_name(spec.system, spec.area)
        );
        return Ok(());
    }

    let published_sha = if let Some(release) =
        find_latest_successful_release_by_group(spec.system, spec.area.as_ref()).await?
    {
        find_release_git_targets(release.id)
            .await?
            .into_iter()
            .find(|target| target.repo == release_target_alias(spec.system, spec.area))
            .and_then(|target| target.final_main_sha)
    } else {
        None
    };

    let repo = client.open(&spec.path).map_err(AppError::git)?;
    let raw = repo.raw_repo().raw_repo();
    let old_url = raw
        .find_remote("origin")
        .ok()
        .and_then(|remote| remote.url().ok().map(str::to_string));
    let switched_remote = old_url.as_deref() != Some(spec.url.as_str());
    let previous_branch = raw
        .config()
        .and_then(|config| config.get_string("station.targetBranch"))
        .unwrap_or_else(|_| "main".to_string());
    let switched_branch = previous_branch != client.branch();
    let dirty = !repo
        .status()
        .map_err(AppError::git)?
        .iter()
        .all(|status| status.status.bits() == 0);
    if (switched_remote || switched_branch) && dirty {
        return Err(AppError::git(format!(
            "切换 Git 远端或目标分支前本地仓库必须干净: system={}, area={}",
            spec.system.as_ref(),
            spec.area.as_ref()
        )));
    }

    if switched_remote {
        repo.raw_repo()
            .clear_history_for_remote_switch()
            .map_err(|error| {
                AppError::git(format!(
                    "清理旧远端 Git 历史引用失败: system={}, area={}, error={error}",
                    spec.system.as_ref(),
                    spec.area.as_ref()
                ))
            })?;
    }

    match raw.find_remote("origin") {
        Ok(_) => raw
            .remote_set_url("origin", &spec.url)
            .map_err(AppError::git)?,
        Err(_) => {
            raw.remote("origin", &spec.url).map_err(AppError::git)?;
        }
    }
    repo.raw_repo()
        .fetch_all()
        .map_err(|error| remote_repository_access_error(spec, "拉取", error))?;
    if raw
        .find_reference(&format!("refs/remotes/origin/{}", client.branch()))
        .is_err()
    {
        return Err(AppError::validation(format!(
            "目标 Git 分支不存在: system={}, area={}, branch={}",
            spec.system.as_ref(),
            spec.area.as_ref(),
            client.branch()
        )));
    }

    if switched_remote {
        repo.raw_repo().reset_main_to_origin().map_err(|error| {
            AppError::git(format!(
                "首次切换远端并检出目标分支 {} 失败: system={}, area={}, error={error}",
                client.branch(),
                spec.system.as_ref(),
                spec.area.as_ref()
            ))
        })?;
        info!(
            "项目仓库已切换到新远端目标分支 {}: system={}, area={}",
            client.branch(),
            spec.system.as_ref(),
            spec.area.as_ref()
        );
    } else {
        repo.raw_repo()
            .fast_forward_main_from_origin()
            .map_err(|error| {
                AppError::git(format!(
                    "同步远端目标分支 {} 失败: system={}, area={}, error={error}",
                    client.branch(),
                    spec.system.as_ref(),
                    spec.area.as_ref()
                ))
            })?;
    }
    if switched_branch && !switched_remote {
        let target = raw
            .find_reference(&format!("refs/heads/{}", client.branch()))
            .and_then(|reference| reference.peel_to_commit())
            .map_err(AppError::git)?;
        let oid = target.id();
        raw.reference(
            LOCAL_BASELINE_REF,
            oid,
            true,
            "Switch Station target branch",
        )
        .map_err(AppError::git)?;
        raw.reference(
            &format!("refs/station/branch-baselines/{}", client.branch()),
            oid,
            true,
            "Preserve switched branch baseline",
        )
        .map_err(AppError::git)?;
        repo.raw_repo()
            .checkout_deployed_commit(&oid.to_string())
            .map_err(AppError::git)?;
    }
    raw.config()
        .and_then(|mut config| config.set_str("station.targetBranch", &client.branch()))
        .map_err(AppError::git)?;
    // 修复旧逻辑首次克隆时建立的空工作树；只处理带有该专用提交信息的基线。
    if let (Ok(baseline), Ok(deployed)) = (
        raw.revparse_single(LOCAL_BASELINE_REF)
            .and_then(|item| item.peel_to_commit()),
        raw.find_reference(&format!("refs/heads/{DEPLOYED_BRANCH}"))
            .and_then(|item| item.peel_to_commit()),
    ) && baseline.id() == deployed.id()
        && baseline.message().ok() == Some("Station empty deployed baseline")
    {
        repo.raw_repo()
            .initialize_deployed_from_main()
            .map_err(AppError::git)?;
    }
    if raw
        .find_reference(&format!("refs/heads/{DEPLOYED_BRANCH}"))
        .is_err()
    {
        let restore_sha = published_sha.or_else(|| {
            raw.revparse_single(LOCAL_BASELINE_REF)
                .ok()
                .map(|object| object.id().to_string())
        });
        if let Some(sha) = restore_sha {
            if repo
                .status()
                .map_err(AppError::git)?
                .iter()
                .any(|entry| entry.status.bits() != 0)
            {
                return Err(AppError::git(
                    "本地工作区存在未提交改动，无法迁移到已部署分支",
                ));
            }
            repo.raw_repo()
                .checkout_deployed_commit(&sha)
                .map_err(AppError::git)?;
        }
    }
    Ok(())
}

pub(crate) async fn activate_release_branch(
    client: &GitClient,
    system: SystemKind,
    version: &str,
) -> Result<(), AppError> {
    let specs = configured_repositories(&Setting::load())
        .into_iter()
        .filter(|spec| spec.system == system)
        .collect::<Vec<_>>();
    let saved_candidates = latest_saved_candidate_shas(system, &specs).await?;
    activate_release_branch_from_candidates(client, system, version, &saved_candidates)
}

/// 创建新草稿时优先延续最近发布记录中保存的候选提交。
fn activate_release_branch_from_candidates(
    _client: &GitClient,
    system: SystemKind,
    version: &str,
    saved_candidates: &HashMap<String, String>,
) -> Result<(), AppError> {
    let setting = Setting::load();
    let specs = configured_repositories(&setting)
        .into_iter()
        .filter(|spec| spec.system == system)
        .collect::<Vec<_>>();
    for spec in specs {
        let client = super::build_git_client_for_area(&setting, system, spec.area)?;
        let repo = client.open(&spec.path).map_err(AppError::git)?;
        let is_dirty = repo
            .status()
            .map_err(AppError::git)?
            .iter()
            .any(|status| status.status.bits() != 0);
        if is_dirty {
            preserve_dirty_worktree_on_release_branch(&repo, version)?;
            continue;
        }
        let raw = repo.raw_repo().raw_repo();
        if raw
            .find_reference(&format!("refs/heads/{version}"))
            .is_err()
        {
            let saved_candidate = saved_candidates
                .get(release_target_alias(spec.system, spec.area))
                .and_then(|sha| raw.revparse_single(sha).ok())
                .and_then(|object| object.peel_to_commit().ok());
            let remote = raw
                .find_reference(&format!("refs/remotes/origin/{}", client.branch()))
                .and_then(|reference| reference.peel_to_commit())
                .map_err(AppError::git)?;
            let branch_base = match saved_candidate {
                Some(candidate)
                    if candidate.id() != remote.id()
                        && !raw
                            .graph_descendant_of(remote.id(), candidate.id())
                            .map_err(AppError::git)? =>
                {
                    candidate
                }
                _ => remote,
            };
            raw.branch(version, &branch_base, false)
                .map_err(AppError::git)?;
        }
        repo.raw_repo()
            .checkout_branch(version)
            .map_err(AppError::git)?;
    }
    Ok(())
}

/// 按仓库查找最近一条已保存的候选 SHA，保留失败发布中的本地配置。
async fn latest_saved_candidate_shas(
    system: SystemKind,
    specs: &[RepoSpec],
) -> Result<HashMap<String, String>, AppError> {
    let (releases, _) = find_all_releases(Some(system), 1, 1000, None, None, None, None).await?;
    let mut candidates = HashMap::new();
    for release in releases {
        let targets = find_release_git_targets(release.id).await?;
        for spec in specs {
            let alias = release_target_alias(system, spec.area);
            if candidates.contains_key(alias) {
                continue;
            }
            if let Some(candidate) = targets
                .iter()
                .find(|target| {
                    target.repo == alias
                        && target.phase != "BASELINE"
                        && target.version == release.version
                })
                .and_then(|target| target.branch_sha.clone())
            {
                candidates.insert(alias.to_string(), candidate);
            }
        }
        if candidates.len() == specs.len() {
            break;
        }
    }
    Ok(candidates)
}

async fn has_unreleased_changes(
    _client: &GitClient,
    system: SystemKind,
    specs: &[RepoSpec],
) -> Result<bool, AppError> {
    let (releases, _) = find_all_releases(Some(system), 1, 1000, None, None, None, None).await?;
    for group in [ReleaseGroup::Models, ReleaseGroup::Infra] {
        // WFusion 的 models/infra 共用一个仓库；按两组检查会把已记录的失败发布
        // 在另一组再次误判为远端新改动。
        if system.is_wfusion() && group == ReleaseGroup::Infra {
            continue;
        }
        let latest = find_latest_successful_release_by_group(system, group.as_ref()).await?;
        let area = match group {
            ReleaseGroup::Models => ProjectArea::Models,
            ReleaseGroup::Infra => ProjectArea::Infra,
        };
        let Some(spec) = specs.iter().find(|spec| {
            spec.area == area || (system.is_wfusion() && spec.area == ProjectArea::Models)
        }) else {
            continue;
        };
        let alias = release_target_alias(system, area);
        let setting = Setting::load();
        let client = super::build_git_client_for_area(&setting, system, spec.area)?;
        let published_sha = if let Some(latest) = &latest {
            find_release_git_targets(latest.id)
                .await?
                .into_iter()
                .find(|target| target.repo == alias)
                .and_then(|target| target.final_main_sha)
        } else {
            None
        };
        let main_sha = {
            let repo = client.open(&spec.path).map_err(AppError::git)?;
            repo.raw_repo()
                .raw_repo()
                .find_reference(&format!("refs/heads/{}", client.branch()))
                .and_then(|reference| reference.peel_to_commit())
                .map_err(AppError::git)?
                .id()
                .to_string()
        };
        // 只使用 Station 记录的提交；远端人工 tag 不参与草稿判定。
        let mut recorded_shas = Vec::new();
        for release in releases.iter().filter(|release| {
            release.release_group != crate::constants::release::GROUP_DRAFT
                && (system.is_wfusion()
                    || release.release_group == group.as_ref()
                    || release.release_group == crate::constants::release::GROUP_ALL)
        }) {
            if let Some(target) = find_release_git_targets(release.id)
                .await?
                .into_iter()
                .find(|target| target.repo == alias)
            {
                recorded_shas.extend(target.final_main_sha);
                recorded_shas.extend(target.branch_sha);
            }
        }
        let repo = client.open(&spec.path).map_err(AppError::git)?;
        let raw = repo.raw_repo().raw_repo();
        let main_tree = raw
            .revparse_single(&main_sha)
            .and_then(|object| object.peel_to_tree())
            .map_err(AppError::git)?;
        if recorded_shas.iter().any(|sha| {
            sha == &main_sha
                || raw
                    .revparse_single(sha)
                    .and_then(|object| object.peel_to_tree())
                    .is_ok_and(|tree| tree.id() == main_tree.id())
        }) {
            continue;
        }
        let baseline_sha = published_sha.or_else(|| {
            raw.revparse_single(LOCAL_BASELINE_REF)
                .ok()
                .map(|object| object.id().to_string())
        });
        let diff = repo
            .raw_repo()
            .diff_commit_trees(baseline_sha.as_deref(), &main_sha)
            .map_err(AppError::git)?;
        if diff.stats.files_changed > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod dirty_branch_tests {
    use std::fs;
    use std::process::Command;

    use tempfile::TempDir;
    use wp_git::{GitClient, GitConfig};

    use super::preserve_dirty_worktree_on_release_branch;

    fn git(path: &std::path::Path, args: &[&str]) {
        let result = Command::new("git")
            .args(args)
            .current_dir(path)
            .output()
            .expect("git command");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[test]
    fn carries_saved_file_from_previous_version_when_commits_match() {
        let temp = TempDir::new().expect("temporary Git repository");
        git(temp.path(), &["init", "-b", "main"]);
        git(temp.path(), &["config", "user.name", "Station Test"]);
        git(temp.path(), &["config", "user.email", "station@localhost"]);
        fs::write(temp.path().join("rule.oml"), "original\n").expect("initial file");
        git(temp.path(), &["add", "."]);
        git(temp.path(), &["commit", "-m", "initial"]);
        git(temp.path(), &["branch", "v1.0.2"]);
        git(temp.path(), &["branch", "v1.0.3"]);
        git(temp.path(), &["checkout", "v1.0.2"]);
        fs::write(temp.path().join("rule.oml"), "saved change\n").expect("saved file");

        let client = GitClient::new(GitConfig::new(String::new(), String::new()));
        let repo = client.open(temp.path()).expect("open local repository");
        preserve_dirty_worktree_on_release_branch(&repo, "v1.0.3")
            .expect("switch to next draft without discarding saved file");

        assert_eq!(
            repo.raw_repo()
                .raw_repo()
                .head()
                .expect("HEAD")
                .shorthand()
                .expect("branch"),
            "v1.0.3"
        );
        assert_eq!(
            fs::read_to_string(temp.path().join("rule.oml")).expect("saved file"),
            "saved change\n"
        );
    }
}
