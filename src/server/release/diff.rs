//! 发布差异计算逻辑。
//!
//! 负责按发布范围读取 Git diff，并把结果整理为前端可直接展示的结构。

use std::path::Path;

use wp_git::{GitClient, LocalRepository};

use crate::constants::release::GROUP_DRAFT;
use crate::db::{
    Release, ReleaseGroup, find_latest_successful_release_by_group,
    find_previous_successful_release_by_group, find_release_by_id, find_release_git_targets,
};
use crate::error::AppError;
use crate::server::{Setting, sync::build_git_client_for_version_area};
use crate::utils::{ProjectArea, SystemKind, layout_for_system};

use super::stage::parse_release_status;
use super::{
    DiffStats, ReleaseDiffFileInfo, ReleaseDiffGroupSummary, ReleaseDiffResponse, ReleaseStatus,
    all_release_groups, release_contains_group, release_system,
};

/// 单个发布分组的 diff 摘要与文件列表。
#[derive(Clone)]
struct ReleaseDiffGroupData {
    summary: ReleaseDiffGroupSummary,
    files: Vec<ReleaseDiffFileInfo>,
}

/// 获取版本差异，以成功发布记录作为基线，按文件分批返回。
pub async fn get_release_diff_logic(
    id: i32,
    offset: usize,
    limit: usize,
) -> Result<ReleaseDiffResponse, AppError> {
    let release = match find_release_by_id(id).await? {
        Some(rel) => rel,
        None => return Err(AppError::NotFound("发布记录不存在".to_string())),
    };

    let (offset, limit) = normalize_release_diff_window(offset, limit);
    let diff_groups = collect_release_diff_groups_for_release(&release).await?;
    let merged_files = diff_groups
        .iter()
        .flat_map(|group| group.files.iter().cloned())
        .collect::<Vec<_>>();
    let merged_stats = diff_groups.iter().fold(
        DiffStats {
            files_changed: 0,
            insertions: 0,
            deletions: 0,
        },
        |mut acc, item| {
            acc.files_changed += item.summary.stats.files_changed;
            acc.insertions += item.summary.stats.insertions;
            acc.deletions += item.summary.stats.deletions;
            acc
        },
    );
    let total_files = merged_files.len();
    let files = merged_files
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    let loaded_count = offset.saturating_add(files.len());
    let mut conflicts = Vec::new();
    if release.release_group == GROUP_DRAFT {
        let system = release_system(&release)?;
        let layout = layout_for_system(system);
        let paths = if system.is_wfusion() {
            vec![("models", layout.models_root)]
        } else {
            vec![("models", layout.models_root), ("infra", layout.infra_root)]
        };
        for (area, path) in paths {
            let project_area = if area == "infra" {
                ProjectArea::Infra
            } else {
                ProjectArea::Models
            };
            let client = build_git_client_for_version_area(
                &Setting::load(),
                system,
                project_area,
                &release.version,
            )?;
            let repo = open_release_repo(&client, &path)?;
            if crate::server::sync::draft_needs_resolution(
                &repo,
                &release.version,
                &client.branch(),
            )? {
                conflicts.push(area.to_string());
            }
        }
    }

    Ok(ReleaseDiffResponse {
        conflicts,
        groups: diff_groups.into_iter().map(|group| group.summary).collect(),
        files,
        stats: merged_stats,
        total_files,
        offset,
        limit,
        has_more: loaded_count < total_files,
    })
}

fn open_release_repo(client: &GitClient, path: &Path) -> Result<LocalRepository, AppError> {
    if !path.join(".git").exists() {
        let repo = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("unknown");
        tracing::warn!(
            "发布差异所需的本地 Git 仓库不存在: repo={}, path={}",
            repo,
            path.display()
        );
        return Err(AppError::conflict_with_code(
            "LOCAL_GIT_REPOSITORY_MISSING",
            format!(
                "本地 Git 仓库 {repo} 不存在，请检查 Station 的 git_repos 持久化目录，再点击同步远端"
            ),
        ));
    }
    client.open(path).map_err(AppError::git)
}

/// 归一化分页窗口，避免前端传入过大的 diff 明细范围。
fn normalize_release_diff_window(offset: usize, limit: usize) -> (usize, usize) {
    const DEFAULT_RELEASE_DIFF_LIMIT: usize = 10;
    const MAX_RELEASE_DIFF_LIMIT: usize = 50;

    let normalized_limit = if limit == 0 {
        DEFAULT_RELEASE_DIFF_LIMIT
    } else {
        limit.min(MAX_RELEASE_DIFF_LIMIT)
    };

    (offset, normalized_limit)
}

/// 根据发布记录收集可对比的分组差异摘要。
async fn collect_release_diff_groups_for_release(
    release: &Release,
) -> Result<Vec<ReleaseDiffGroupData>, AppError> {
    let release_status = parse_release_status(release)?;
    let system = release_system(release)?;
    if release_status == ReleaseStatus::WAIT {
        return collect_draft_diff_groups(system, release).await;
    }

    let mut groups = Vec::new();
    for group in all_release_groups()
        .into_iter()
        .filter(|group| release_contains_group(&release.release_group, *group))
    {
        groups.push(
            collect_release_diff_for_group(
                system,
                group.as_ref(),
                Some(&release.version),
                Some(release),
            )
            .await?,
        );
    }
    Ok(groups)
}

/// 草稿发布场景下收集 models / infra 两个固定分组的差异。
async fn collect_draft_diff_groups(
    system: SystemKind,
    release: &Release,
) -> Result<Vec<ReleaseDiffGroupData>, AppError> {
    let models_diff =
        collect_release_diff_for_group(system, ReleaseGroup::Models.as_ref(), None, Some(release))
            .await?;
    let infra_diff =
        collect_release_diff_for_group(system, ReleaseGroup::Infra.as_ref(), None, Some(release))
            .await?;
    Ok(vec![models_diff, infra_diff])
}

/// 计算单个发布分组相对上一基线版本的差异明细。
async fn collect_release_diff_for_group(
    system: SystemKind,
    release_group: &str,
    target_version: Option<&str>,
    current_release: Option<&Release>,
) -> Result<ReleaseDiffGroupData, AppError> {
    let parsed_group = ReleaseGroup::parse(release_group)?;
    let setting = Setting::load();
    let layout = layout_for_system(system).as_repo_layout();
    let release_version = current_release
        .map(|release| release.version.as_str())
        .or(target_version)
        .unwrap_or("v1.0.0");
    let area = match parsed_group {
        ReleaseGroup::Models => ProjectArea::Models,
        ReleaseGroup::Infra => ProjectArea::Infra,
    };
    let git_client = build_git_client_for_version_area(&setting, system, area, release_version)?;
    let repo_targets = match parsed_group {
        ReleaseGroup::Models => vec![layout.models_root],
        ReleaseGroup::Infra => vec![layout.infra_root],
    };

    let previous_release = match current_release {
        Some(current) => {
            find_previous_successful_release_by_group(system, release_group, current).await?
        }
        None => find_latest_successful_release_by_group(system, release_group).await?,
    };
    let previous_version = previous_release
        .as_ref()
        .map(|rel| rel.version.clone())
        .unwrap_or_else(|| {
            if git_client.branch() == "main" {
                "v1.0.0".to_string()
            } else {
                format!("v1.0.0-{}", git_client.branch())
            }
        });
    let baseline_version = previous_version.as_str();
    let repo_alias = match (system, parsed_group) {
        (SystemKind::Wparse, ReleaseGroup::Models) => "wparse-models",
        (SystemKind::Wparse, ReleaseGroup::Infra) => "wparse-infra",
        (SystemKind::WfusionSec, _) => "wfusion-sec",
        (SystemKind::WfusionOps, _) => "wfusion-ops",
    };
    let previous_sha = if let Some(previous) = &previous_release {
        find_release_git_targets(previous.id)
            .await?
            .into_iter()
            .find(|target| target.repo == repo_alias)
            .and_then(|target| target.final_main_sha)
    } else {
        None
    };
    let current_sha = if let Some(current) = current_release {
        find_release_git_targets(current.id)
            .await?
            .into_iter()
            .find(|target| target.repo == repo_alias)
            .and_then(|target| {
                if target_version.is_some() {
                    target.final_main_sha
                } else {
                    target.branch_sha
                }
            })
    } else {
        None
    };

    let mut merged_files = Vec::new();
    let mut draft_comparison_label = None;
    let mut draft_target_label = None;
    for project_path in repo_targets {
        let repo = open_release_repo(&git_client, &project_path)?;
        let draft_conflict = target_version.is_none()
            && crate::server::sync::draft_needs_resolution(
                &repo,
                release_version,
                &git_client.branch(),
            )?;
        let last_published_ref = previous_sha.clone().or_else(|| {
            if previous_release.is_some() {
                Some(format!("refs/tags/{baseline_version}"))
            } else if repo
                .raw_repo()
                .raw_repo()
                .revparse_single(&format!(
                    "refs/station/branch-baselines/{}",
                    git_client.branch()
                ))
                .is_ok()
            {
                Some(format!(
                    "refs/station/branch-baselines/{}",
                    git_client.branch()
                ))
            } else if repo
                .raw_repo()
                .raw_repo()
                .revparse_single("refs/station/local-baseline")
                .is_ok()
            {
                Some("refs/station/local-baseline".to_string())
            } else {
                None
            }
        });
        // 新发布使用数据库记录的提交 SHA；旧发布没有 SHA 时才回退到 tag。
        let base_ref = if target_version.is_none() {
            if draft_conflict {
                draft_comparison_label = Some("本地草稿".to_string());
                draft_target_label = Some(format!("远端 {}", git_client.branch()));
                Some(format!("refs/heads/{release_version}"))
            } else {
                draft_comparison_label = Some(baseline_version.to_string());
                draft_target_label = Some("本地草稿".to_string());
                last_published_ref.clone()
            }
        } else {
            last_published_ref
        };
        let target_ref = if draft_conflict {
            Some(format!("refs/remotes/origin/{}", git_client.branch()))
        } else if target_version.is_some() {
            current_sha
                .clone()
                .or_else(|| target_version.map(|v| format!("refs/tags/{v}")))
        } else {
            Some(format!("refs/heads/{release_version}"))
        };
        let diff_result = repo
            .raw_repo()
            .diff_commit_trees(base_ref.as_deref(), target_ref.as_deref().unwrap_or("HEAD"));

        let diff_result = diff_result.map_err(|error| {
            AppError::git(format!(
                "计算发布差异失败: release_group={}, baseline={}, target={}, repo={}, error={}",
                release_group,
                baseline_version,
                target_version.unwrap_or("draft HEAD"),
                project_path.display(),
                error
            ))
        })?;
        merged_files.extend(filter_workspace_group_files(
            diff_result.files,
            system,
            parsed_group,
        ));
    }

    let files = filter_release_diff_files(merged_files)
        .into_iter()
        .map(|f| ReleaseDiffFileInfo {
            release_group: release_group.to_string(),
            file_path: f.file_path,
            old_path: f.old_path,
            change_type: f.change_type,
            diff_text: f.diff_text,
        })
        .collect::<Vec<_>>();
    let stats = diff_stats_from_files(&files);

    Ok(ReleaseDiffGroupData {
        summary: ReleaseDiffGroupSummary {
            release_group: release_group.to_string(),
            title: crate::constants::release::group_title(parsed_group.as_ref()).to_string(),
            current_version: target_version
                .map(str::to_string)
                .or(draft_target_label)
                .unwrap_or_else(|| GROUP_DRAFT.to_string()),
            previous_version: Some(if target_version.is_none() {
                draft_comparison_label.unwrap_or_else(|| format!("远端 {}", git_client.branch()))
            } else {
                previous_version
            }),
            stats,
            total_files: files.len(),
        },
        files,
    })
}

/// WFusion 使用同一个 Git 仓库，但发布分组仍按逻辑目录独立展示 diff。
fn filter_workspace_group_files(
    files: Vec<wp_git::FileDiffInfo>,
    system: SystemKind,
    group: ReleaseGroup,
) -> Vec<wp_git::FileDiffInfo> {
    if !system.is_wfusion() {
        return files;
    }
    files
        .into_iter()
        .filter(|file| {
            let path = file.file_path.as_str();
            let in_group = match group {
                ReleaseGroup::Models => path.starts_with("models/"),
                ReleaseGroup::Infra => {
                    path.starts_with("conf/")
                        || path.starts_with("connectors/")
                        || path.starts_with("topology/")
                }
            };
            in_group
                || file
                    .old_path
                    .as_deref()
                    .is_some_and(|old_path| match group {
                        ReleaseGroup::Models => old_path.starts_with("models/"),
                        ReleaseGroup::Infra => {
                            old_path.starts_with("conf/")
                                || old_path.starts_with("connectors/")
                                || old_path.starts_with("topology/")
                        }
                    })
        })
        .collect()
}

/// 判断某个文件路径是否应从发布 diff 中过滤掉。
fn should_ignore_release_diff_path(path: &str) -> bool {
    let path = Path::new(path);
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.eq_ignore_ascii_case("README.md"))
        .unwrap_or(false)
    {
        return true;
    }

    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .map(|name| name == ".run")
            .unwrap_or(false)
    })
}

/// 过滤不需要展示给前端的 diff 文件项。
fn filter_release_diff_files(files: Vec<wp_git::FileDiffInfo>) -> Vec<wp_git::FileDiffInfo> {
    files
        .into_iter()
        .filter(|file| {
            !should_ignore_release_diff_path(&file.file_path)
                && file
                    .old_path
                    .as_deref()
                    .map(|path| !should_ignore_release_diff_path(path))
                    .unwrap_or(true)
        })
        .collect()
}

/// 从文件差异列表中汇总文件数、增删行统计。
fn diff_stats_from_files(files: &[ReleaseDiffFileInfo]) -> DiffStats {
    let mut stats = DiffStats {
        files_changed: files.len(),
        insertions: 0,
        deletions: 0,
    };

    for file in files {
        for line in file.diff_text.lines() {
            if line.starts_with("+++") || line.starts_with("---") {
                continue;
            }
            if line.starts_with('+') {
                stats.insertions += 1;
            } else if line.starts_with('-') {
                stats.deletions += 1;
            }
        }
    }

    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_file(path: &str, old_path: Option<&str>) -> wp_git::FileDiffInfo {
        wp_git::FileDiffInfo {
            file_path: path.to_string(),
            old_path: old_path.map(str::to_string),
            change_type: "modify".to_string(),
            diff_text: String::new(),
        }
    }

    fn release_file(path: &str, old_path: Option<&str>, diff: &str) -> ReleaseDiffFileInfo {
        ReleaseDiffFileInfo {
            release_group: "models".to_string(),
            file_path: path.to_string(),
            old_path: old_path.map(str::to_string),
            change_type: "modify".to_string(),
            diff_text: diff.to_string(),
        }
    }

    #[test]
    fn normalizes_release_diff_page_size() {
        assert_eq!(normalize_release_diff_window(7, 0), (7, 10));
        assert_eq!(normalize_release_diff_window(2, 12), (2, 12));
        assert_eq!(normalize_release_diff_window(0, 500), (0, 50));
    }

    #[test]
    fn filters_wfusion_files_by_current_and_previous_path() {
        let files = vec![
            git_file("models/rules/a.yml", None),
            git_file("topology/sinks/a.yml", None),
            git_file("models/rules/new.yml", Some("topology/sinks/old.yml")),
            git_file("docs/readme.md", None),
        ];

        let models = filter_workspace_group_files(
            files.clone(),
            SystemKind::WfusionSec,
            ReleaseGroup::Models,
        );
        assert_eq!(models.len(), 2);
        assert!(
            models
                .iter()
                .any(|file| file.file_path == "models/rules/a.yml")
        );
        assert!(
            models
                .iter()
                .any(|file| file.old_path.as_deref() == Some("topology/sinks/old.yml"))
        );

        let infra = filter_workspace_group_files(
            files.clone(),
            SystemKind::WfusionSec,
            ReleaseGroup::Infra,
        );
        assert_eq!(infra.len(), 2);
        assert!(
            infra
                .iter()
                .any(|file| file.file_path == "topology/sinks/a.yml")
        );

        let wparse =
            filter_workspace_group_files(files.clone(), SystemKind::Wparse, ReleaseGroup::Models);
        assert_eq!(wparse.len(), files.len());
    }

    #[test]
    fn removes_readmes_and_runtime_files_from_release_diff() {
        assert!(should_ignore_release_diff_path("README.md"));
        assert!(should_ignore_release_diff_path("models/readme.MD"));
        assert!(should_ignore_release_diff_path("models/.run/output.json"));
        assert!(!should_ignore_release_diff_path("models/rules/a.yml"));

        let filtered = filter_release_diff_files(vec![
            git_file("models/rules/keep.yml", None),
            git_file("README.md", None),
            git_file("models/rules/new.yml", Some(".run/old.yml")),
            git_file("models/.run/out.json", Some("models/rules/old.yml")),
        ]);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].file_path, "models/rules/keep.yml");
    }

    #[test]
    fn counts_changed_files_and_added_or_removed_diff_lines() {
        let files = vec![
            release_file(
                "models/rules/a.yml",
                None,
                "--- before\n+++ after\n-old\n+new\n context\n+another\n",
            ),
            release_file("models/rules/b.yml", None, "-gone\n+added\n"),
        ];
        let stats = diff_stats_from_files(&files);
        assert_eq!(stats.files_changed, 2);
        assert_eq!(stats.insertions, 3);
        assert_eq!(stats.deletions, 2);
    }
}
