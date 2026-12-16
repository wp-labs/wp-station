//! 版本分支提交、main 合并与发布 tag。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::constants::release::GROUP_DRAFT;
use crate::db::{
    ReleaseGitTargetUpdate, ReleaseGroup, begin_release_git_target, find_all_releases,
    find_release_git_targets, update_release_git_target,
};
use crate::error::AppError;
use crate::server::Setting;
use crate::utils::{ProjectArea, SystemKind, layout_for_system};
use wp_git::GitClient;

/// 版本序列仅由 Station 发布记录决定；远端已有同名 tag 时发布报错。
pub async fn get_next_version_for_system(system: SystemKind) -> Result<String, AppError> {
    let _workspace_lock = super::lock_workspace_git(system).await?;
    get_next_version_for_system_locked(system).await
}

/// 调用方已持有工作区锁时计算版本，避免嵌套获取互斥锁。
pub(crate) async fn get_next_version_for_system_locked(
    system: SystemKind,
) -> Result<String, AppError> {
    let setting = Setting::load();
    super::build_git_client(&setting, system)?;
    let branch = setting.git_target_branch(system);
    let suffix = if branch == "main" { None } else { Some(branch) };
    let mut page = 1;
    let mut latest = None;
    loop {
        let (releases, total) =
            find_all_releases(Some(system), page, 1000, None, None, None, None).await?;
        for release in &releases {
            if release.release_group != GROUP_DRAFT {
                latest = latest.max(parse_semver(&release.version, suffix));
            }
        }
        if releases.is_empty() || page * 1000 >= total {
            break;
        }
        page += 1;
    }

    let next = latest
        .map(|(major, minor, patch)| (major, minor, patch.saturating_add(1)))
        .unwrap_or((1, 0, 1));
    let version = format!("v{}.{}.{}", next.0, next.1, next.2);
    Ok(if let Some(suffix) = suffix {
        format!("{version}-{suffix}")
    } else {
        version
    })
}

/// 兼容旧调用：默认按 WParse 工作区计算版本号。
pub async fn get_next_version() -> Result<String, AppError> {
    get_next_version_for_system(SystemKind::Wparse).await
}

fn parse_semver(raw: &str, expected_suffix: Option<&str>) -> Option<(u32, u32, u32)> {
    let value = raw.strip_prefix('v').or_else(|| raw.strip_prefix('V'))?;
    let (number, suffix) = value
        .split_once('-')
        .map_or((value, None), |(number, suffix)| (number, Some(suffix)));
    if suffix != expected_suffix {
        return None;
    }
    let mut pieces = number.split('.');
    let major = pieces.next()?.parse().ok()?;
    let minor = pieces.next()?.parse().ok()?;
    let patch = pieces.next()?.parse().ok()?;
    pieces.next().is_none().then_some((major, minor, patch))
}

#[cfg(test)]
mod version_tests {
    use super::parse_semver;

    #[test]
    fn main_and_named_branch_versions_have_separate_sequences() {
        assert_eq!(parse_semver("v1.0.8", None), Some((1, 0, 8)));
        assert_eq!(parse_semver("v1.0.8-alpha", Some("alpha")), Some((1, 0, 8)));
        assert_eq!(parse_semver("v1.0.8-alpha", None), None);
        assert_eq!(parse_semver("v1.0.8", Some("alpha")), None);
        assert_eq!(parse_semver("v1.0.8-beta", Some("alpha")), None);
    }
}

/// 将一次配置/规则修改只提交到 Station 本地版本分支。
pub(super) fn sync_repository_to_branch(
    client: &GitClient,
    project_path: &Path,
    commit_message: &str,
    version: &str,
    system: SystemKind,
    area: ProjectArea,
) -> Result<(), AppError> {
    let repo = client.open(project_path).map_err(AppError::git)?;
    let branch = repo
        .raw_repo()
        .raw_repo()
        .head()
        .ok()
        .and_then(|head| head.shorthand().ok().map(str::to_string));
    if branch.as_deref() != Some(version) {
        return Err(AppError::git(format!(
            "当前 Git 分支与草稿版本不一致: system={}, area={}, expected={version}, actual={}",
            system.as_ref(),
            area.as_ref(),
            branch.as_deref().unwrap_or("detached")
        )));
    }

    let changed = repo
        .status()
        .map_err(AppError::git)?
        .iter()
        .any(|status| status.status.bits() != 0);
    if changed {
        repo.add_all().map_err(AppError::git)?;
        repo.commit(commit_message).map_err(AppError::git)?;
    }
    info!(
        "配置已提交到本地版本分支: system={}, area={}, version={}, changed={}",
        system.as_ref(),
        area.as_ref(),
        version,
        changed
    );
    Ok(())
}

/// 发布前把 Station 版本分支合并进 main，再创建并推送指向 main 的同版本 tag。
pub async fn push_and_tag_release(
    version: &str,
    system: SystemKind,
    group: ReleaseGroup,
) -> Result<(), AppError> {
    push_and_tag_release_internal(None, version, system, &[group]).await
}

/// 在一次工作区锁内完成发布涉及的全部仓库合并和打标。
pub async fn push_and_tag_release_groups(
    release_id: i32,
    version: &str,
    system: SystemKind,
    groups: &[ReleaseGroup],
) -> Result<(), AppError> {
    push_and_tag_release_internal(Some(release_id), version, system, groups).await
}

async fn push_and_tag_release_internal(
    release_id: Option<i32>,
    version: &str,
    system: SystemKind,
    groups: &[ReleaseGroup],
) -> Result<(), AppError> {
    let _workspace_lock = super::lock_workspace_git(system).await?;
    let setting = Setting::load();
    let layout = layout_for_system(system).as_repo_layout();
    let mut seen_paths = BTreeSet::new();
    let mut repositories = Vec::new();
    for group in groups {
        for (path, label) in repo_paths(&layout, system, *group) {
            if seen_paths.insert(path.clone()) {
                let alias = repo_alias(system, *group);
                repositories.push((path, label, alias));
            }
        }
    }

    if let Some(release_id) = release_id {
        let sources = find_release_git_targets(release_id).await?;
        let mut pending = Vec::new();
        for (path, label, alias) in repositories {
            let client = release_repo_client(&setting, system, version, alias)?;
            let source = sources
                .iter()
                .find(|source| source.repo == alias)
                .ok_or_else(|| AppError::validation("草稿缺少远端提交快照，请先同步远端"))?;
            if source.phase == "TAG_PUSHED" {
                let repo = client.open(&path).map_err(AppError::git)?;
                if !repo
                    .raw_repo()
                    .sync_remote_tag(version)
                    .map_err(AppError::git)?
                {
                    return Err(AppError::validation(format!(
                        "仓库 {alias} 的历史版本 tag {version} 已从远端删除，无法直接重新部署"
                    )));
                }
                let tag_commit = repo
                    .raw_repo()
                    .raw_repo()
                    .revparse_single(&format!("refs/tags/{version}^{{commit}}"))
                    .map_err(AppError::git)?
                    .id()
                    .to_string();
                if source.tag_sha.as_deref() != Some(tag_commit.as_str())
                    || source.final_main_sha.as_deref() != Some(tag_commit.as_str())
                {
                    return Err(AppError::validation(format!(
                        "仓库 {alias} 的远端 tag {version} 与发布记录中的提交不一致"
                    )));
                }
                continue;
            }
            pending.push((path, label, alias));
        }
        repositories = pending;
        if repositories.is_empty() {
            return Ok(());
        }
        let mut expected_mains = BTreeMap::new();
        for (path, _, alias) in &repositories {
            let client = release_repo_client(&setting, system, version, alias)?;
            let source = sources
                .iter()
                .find(|source| {
                    source.repo == *alias
                        && matches!(source.phase.as_str(), "DRAFT" | "FAILED" | "TAG_PUSHED")
                })
                .ok_or_else(|| AppError::validation("草稿缺少远端提交快照，请先同步远端"))?;
            let expected_branch = source
                .branch_sha
                .as_deref()
                .ok_or_else(|| AppError::validation("草稿缺少候选提交，请先同步远端"))?;
            let repo = client.open(path).map_err(AppError::git)?;
            repo.raw_repo().fetch_all().map_err(AppError::git)?;
            if super::setup::draft_needs_resolution(&repo, version, &client.branch())? {
                return Err(AppError::conflict_with_code(
                    "RELEASE_DRAFT_CONFLICT",
                    format!(
                        "仓库 {alias} 的本地草稿尚未处理远端更新，请在草稿详情选择远程或本地后再发布"
                    ),
                ));
            }
            if repo
                .raw_repo()
                .sync_remote_tag(version)
                .map_err(AppError::git)?
            {
                return Err(AppError::validation(format!(
                    "仓库 {alias} 已存在同名 tag {version}，请由运维维护远端标签"
                )));
            }
            let raw = repo.raw_repo().raw_repo();
            let actual_main = raw
                .revparse_single(&format!("refs/remotes/origin/{}", client.branch()))
                .map_err(AppError::git)?
                .id()
                .to_string();
            let actual_branch = raw
                .revparse_single(&format!("refs/heads/{version}"))
                .map_err(AppError::git)?
                .id()
                .to_string();
            let expected_main = if source.phase != "DRAFT" {
                [
                    source.final_main_sha.as_deref(),
                    source.base_main_sha.as_deref(),
                ]
                .into_iter()
                .flatten()
                .find(|sha| *sha == actual_main)
            } else {
                source.base_main_sha.as_deref()
            }
            .ok_or_else(|| {
                AppError::validation(format!(
                    "仓库 {alias} 的远端 {} 已变化，请先同步远端并重新查看 diff",
                    client.branch()
                ))
            })?;
            if actual_main != expected_main || actual_branch != expected_branch {
                return Err(AppError::validation(format!(
                    "仓库 {alias} 的远端或草稿内容已变化，请先同步远端并重新查看 diff"
                )));
            }
            expected_mains.insert(*alias, expected_main.to_string());
        }
        for (_, _, alias) in &repositories {
            let source = sources.iter().find(|source| source.repo == *alias).unwrap();
            begin_release_git_target(
                release_id,
                system,
                alias,
                version,
                expected_mains.get(alias).map(String::as_str),
                source.branch_sha.as_deref(),
            )
            .await
            .map_err(AppError::from)?;
        }
    }

    if let Err(error) = super::setup::prepare_release_branch(system, version, groups).await {
        for (_, _, alias) in &repositories {
            record_git_target_failure(release_id, alias, &error, None, None).await;
        }
        return Err(error);
    }

    for (path, label, alias) in repositories {
        let client = release_repo_client(&setting, system, version, alias)?;
        merge_version_and_tag(release_id, alias, &client, &path, version, &label).await?;
    }
    Ok(())
}

fn release_repo_client(
    setting: &Setting,
    system: SystemKind,
    version: &str,
    alias: &str,
) -> Result<GitClient, AppError> {
    let area = if alias == "wparse-infra" {
        ProjectArea::Infra
    } else {
        ProjectArea::Models
    };
    super::build_git_client_for_version_area(setting, system, area, version)
}

fn repo_alias(system: SystemKind, group: ReleaseGroup) -> &'static str {
    match (system, group) {
        (SystemKind::Wparse, ReleaseGroup::Models) => "wparse-models",
        (SystemKind::Wparse, ReleaseGroup::Infra) => "wparse-infra",
        (SystemKind::WfusionSec, _) => "wfusion-sec",
        (SystemKind::WfusionOps, _) => "wfusion-ops",
    }
}

fn repo_paths(
    layout: &crate::server::RepoLayout,
    system: SystemKind,
    group: ReleaseGroup,
) -> Vec<(PathBuf, String)> {
    let (path, area) = match group {
        ReleaseGroup::Models => (layout.models_root.clone(), "models"),
        ReleaseGroup::Infra => (layout.infra_root.clone(), "infra"),
    };
    vec![(path, format!("system={}, area={area}", system.as_ref()))]
}

async fn merge_version_and_tag(
    release_id: Option<i32>,
    repo_alias: &str,
    client: &GitClient,
    path: &Path,
    version: &str,
    label: &str,
) -> Result<(), AppError> {
    let expected_source = if let Some(release_id) = release_id {
        find_release_git_targets(release_id)
            .await?
            .into_iter()
            .find(|target| target.repo == repo_alias)
            .map(|target| (target.base_main_sha, target.branch_sha))
    } else {
        None
    };
    let repo = match client.open(path) {
        Ok(repo) => repo,
        Err(error) => {
            let app_error = AppError::git(error);
            record_git_target_failure(release_id, repo_alias, &app_error, None, None).await;
            return Err(app_error);
        }
    };
    let mut main_sha: Option<String> = None;
    let mut tag_sha: Option<String> = None;
    let result = async {
        repo.raw_repo().fetch_all().map_err(|error| {
            AppError::git(format!("发布前拉取远端失败: repo={label}, error={error}"))
        })?;
        if repo
            .raw_repo()
            .sync_remote_tag(version)
            .map_err(AppError::git)?
        {
            return Err(AppError::validation(format!(
                "仓库 {repo_alias} 已存在同名 tag {version}，发布已停止，请由运维维护远端标签"
            )));
        }
        if let Some((Some(expected_main), Some(_expected_branch))) = &expected_source {
            let raw = repo.raw_repo().raw_repo();
            let remote_main = raw
                .revparse_single(&format!("refs/remotes/origin/{}", client.branch()))
                .map_err(AppError::git)?
                .id()
                .to_string();
            if &remote_main != expected_main {
                return Err(AppError::validation(format!(
                    "仓库 {repo_alias} 的待发布提交已变化，请同步远端并重新查看 diff"
                )));
            }
        }
        repo.raw_repo()
            .fast_forward_main_from_origin()
            .map_err(|error| {
                AppError::git(format!("发布前同步 main 失败: repo={label}, error={error}"))
            })?;
        let raw = repo.raw_repo().raw_repo();
        let remote = raw
            .find_reference(&format!("refs/remotes/origin/{}", client.branch()))
            .and_then(|reference| reference.peel_to_commit())
            .map_err(AppError::git)?;
        let candidate = raw
            .find_reference(&format!("refs/heads/{version}"))
            .and_then(|reference| reference.peel_to_commit())
            .map_err(AppError::git)?;
        let contains_remote = candidate.id() == remote.id()
            || raw
                .graph_descendant_of(candidate.id(), remote.id())
                .map_err(AppError::git)?;
        if !contains_remote {
            return Err(AppError::validation(format!(
                "仓库 {repo_alias} 的草稿尚未处理远端最新提交，请先查看 diff 并选择远程或本地"
            )));
        }

        let raw = repo.raw_repo().raw_repo();
        let base_main_sha = raw
            .find_reference(&format!("refs/heads/{}", client.branch()))
            .map_err(AppError::git)?
            .target()
            .ok_or_else(|| AppError::git(format!("目标分支 {} 缺少目标提交", client.branch())))?
            .to_string();
        let branch_sha = raw
            .find_reference(&format!("refs/heads/{version}"))
            .map_err(AppError::git)?
            .target()
            .ok_or_else(|| AppError::git(format!("版本分支缺少目标提交: version={version}")))?
            .to_string();
        if let Some((_, Some(expected_branch))) = &expected_source
            && &branch_sha != expected_branch
        {
            return Err(AppError::validation(format!(
                "仓库 {repo_alias} 的草稿提交已变化，请重新查看 diff 后发布"
            )));
        }
        if let Some(release_id) = release_id {
            update_release_git_target(
                release_id,
                repo_alias,
                ReleaseGitTargetUpdate {
                    phase: "PREPARED",
                    base_main_sha: Some(&base_main_sha),
                    branch_sha: Some(&branch_sha),
                    final_main_sha: None,
                    tag_sha: None,
                    error_message: None,
                    completed: false,
                },
            )
            .await
            .map_err(AppError::from)?;
        }

        repo.raw_repo()
            .merge_branch_into(&client.branch(), version)
            .map_err(|error| {
                AppError::git(format!(
                    "合并版本分支到 {} 失败: repo={label}, error={error}",
                    client.branch()
                ))
            })?;
        let main_commit = raw
            .find_reference(&format!("refs/heads/{}", client.branch()))
            .and_then(|reference| reference.peel_to_commit())
            .map_err(AppError::git)?;
        let main_commit_sha = main_commit.id().to_string();
        main_sha = Some(main_commit_sha.clone());

        if let Some(release_id) = release_id {
            update_release_git_target(
                release_id,
                repo_alias,
                ReleaseGitTargetUpdate {
                    phase: "MAIN_PUSHING",
                    base_main_sha: None,
                    branch_sha: None,
                    final_main_sha: Some(&main_commit_sha),
                    tag_sha: None,
                    error_message: None,
                    completed: false,
                },
            )
            .await
            .map_err(AppError::from)?;
        }
        repo.raw_repo().push_main().map_err(|error| {
            AppError::git(format!(
                "推送目标分支 {} 失败: repo={label}, error={error}",
                client.branch()
            ))
        })?;
        if let Some(release_id) = release_id {
            update_release_git_target(
                release_id,
                repo_alias,
                ReleaseGitTargetUpdate {
                    phase: "MAIN_PUSHED",
                    base_main_sha: None,
                    branch_sha: None,
                    final_main_sha: Some(&main_commit_sha),
                    tag_sha: None,
                    error_message: None,
                    completed: false,
                },
            )
            .await
            .map_err(AppError::from)?;
        }
        repo.raw_repo()
            .ensure_tag_at(version, main_commit.id())
            .map_err(|error| {
                AppError::git(format!("创建发布 tag 失败: repo={label}, error={error}"))
            })?;
        tag_sha = Some(main_commit_sha.clone());
        if let Some(release_id) = release_id {
            update_release_git_target(
                release_id,
                repo_alias,
                ReleaseGitTargetUpdate {
                    phase: "TAG_PUSHING",
                    base_main_sha: None,
                    branch_sha: None,
                    final_main_sha: Some(&main_commit_sha),
                    tag_sha: Some(&main_commit_sha),
                    error_message: None,
                    completed: false,
                },
            )
            .await
            .map_err(AppError::from)?;
        }
        if let Err(error) = repo.push_tag(version) {
            if let Ok(mut tag) = raw.find_reference(&format!("refs/tags/{version}")) {
                let _ = tag.delete();
            }
            return Err(AppError::git(format!(
                "推送发布 tag 失败: repo={label}, error={error}"
            )));
        }
        if let Some(release_id) = release_id {
            update_release_git_target(
                release_id,
                repo_alias,
                ReleaseGitTargetUpdate {
                    phase: "TAG_PUSHED",
                    base_main_sha: None,
                    branch_sha: None,
                    final_main_sha: Some(&main_commit_sha),
                    tag_sha: Some(&main_commit_sha),
                    error_message: None,
                    completed: true,
                },
            )
            .await
            .map_err(AppError::from)?;
        }
        info!(
            "发布版本已合并到目标分支 {} 并打 tag: repo={label}, version={version}",
            client.branch()
        );
        Ok::<(), AppError>(())
    }
    .await;

    if let (Some(release_id), Err(error)) = (release_id, &result) {
        record_git_target_failure(
            Some(release_id),
            repo_alias,
            error,
            main_sha.as_deref(),
            tag_sha.as_deref(),
        )
        .await;
    }
    result
}

async fn record_git_target_failure(
    release_id: Option<i32>,
    repo_alias: &str,
    error: &AppError,
    main_sha: Option<&str>,
    tag_sha: Option<&str>,
) {
    let Some(release_id) = release_id else {
        return;
    };
    if let Err(record_error) = update_release_git_target(
        release_id,
        repo_alias,
        ReleaseGitTargetUpdate {
            phase: "FAILED",
            base_main_sha: None,
            branch_sha: None,
            final_main_sha: main_sha,
            tag_sha,
            error_message: Some(&error.to_string()),
            completed: true,
        },
    )
    .await
    {
        warn!(
            "记录发布 Git 失败阶段失败: release_id={}, repo={}, error={}",
            release_id, repo_alias, record_error
        );
    }
}
