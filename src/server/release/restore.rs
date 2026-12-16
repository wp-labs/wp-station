//! 历史成功版本还原任务创建与查询。

use crate::constants::release::{GROUP_ALL, GROUP_INFRA, GROUP_MODELS};
use crate::db::{
    Release, ReleaseGroup, ReleaseStatus, find_release_by_id, find_restore_jobs_by_source,
};
use crate::error::AppError;
use crate::utils::format_beijing_time;

use super::RestoreAttemptDto;

/// 返回可参与指定范围还原判定的成功版本，列表页和创建还原任务必须共用这套口径。
///
/// 只统计包含目标范围的成功记录；INIT、草稿和失败记录都不能让历史版本
/// 凭空获得“还原”按钮。发布时间相同时再用更新时间和 ID 保证最新版本
/// 判定稳定，避免列表刷新后按钮在两条记录之间跳动。
pub(super) fn successful_releases_for_group(
    releases: &[Release],
    group: ReleaseGroup,
) -> Vec<&Release> {
    let mut passed = releases
        .iter()
        .filter(|release| release.status == ReleaseStatus::PASS.as_ref())
        .filter(|release| super::release_contains_group(&release.release_group, group))
        .collect::<Vec<_>>();
    passed.sort_by(|left, right| {
        left.published_at
            .cmp(&right.published_at)
            .then_with(|| left.updated_at.cmp(&right.updated_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    passed
}

/// 返回来源版本当前允许选择的还原范围。
pub(super) fn available_restore_groups(source: &Release, releases: &[Release]) -> Vec<String> {
    let source_groups = match source.release_group.as_str() {
        GROUP_ALL => vec![ReleaseGroup::Models, ReleaseGroup::Infra],
        GROUP_MODELS => vec![ReleaseGroup::Models],
        GROUP_INFRA => vec![ReleaseGroup::Infra],
        _ => Vec::new(),
    };
    let mut groups = source_groups
        .iter()
        .filter(|group| {
            let passed = successful_releases_for_group(releases, **group);
            passed.len() >= 2 && passed.last().map(|release| release.id) != Some(source.id)
        })
        .map(|group| group.as_ref().to_string())
        .collect::<Vec<_>>();

    if source.release_group == GROUP_ALL
        && groups.iter().any(|group| group == GROUP_MODELS)
        && groups.iter().any(|group| group == GROUP_INFRA)
    {
        groups.push(GROUP_ALL.to_string());
    }
    groups
}

pub async fn restore_attempts_for_release(
    source_release_id: i32,
) -> Result<Vec<RestoreAttemptDto>, AppError> {
    let jobs = find_restore_jobs_by_source(source_release_id).await?;
    let mut attempts = Vec::with_capacity(jobs.len());
    for job in jobs {
        let release_group = find_release_by_id(job.target_release_id)
            .await?
            .map(|release| release.release_group)
            .unwrap_or_else(|| GROUP_ALL.to_string());
        attempts.push(RestoreAttemptDto {
            job_id: job.id,
            source_release_id: job.source_release_id,
            source_version: job.source_version.clone(),
            target_release_id: job.target_release_id,
            target_version: job.source_version,
            release_group,
            status: job.status,
            phase: job.phase,
            error_message: job.error_message,
            created_at: format_beijing_time(job.created_at),
            completed_at: job.completed_at.map(format_beijing_time),
        });
    }
    Ok(attempts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};

    fn release(id: i32, status: ReleaseStatus, group: &str, published_offset: i64) -> Release {
        let now = Utc::now();
        Release {
            id,
            system: "wparse".to_string(),
            version: format!("v1.0.{id}"),
            release_group: group.to_string(),
            status: status.as_ref().to_string(),
            pipeline: None,
            created_by: None,
            stages: None,
            error_message: None,
            created_at: now,
            updated_at: now + Duration::seconds(id as i64),
            published_at: Some(now + Duration::seconds(published_offset)),
        }
    }

    #[test]
    fn successful_release_selection_and_available_groups_follow_latest_passed_versions() {
        let releases = vec![
            release(1, ReleaseStatus::PASS, "models", 1),
            release(2, ReleaseStatus::PASS, "models", 2),
            release(3, ReleaseStatus::PASS, "infra", 1),
            release(4, ReleaseStatus::PASS, "infra", 2),
            release(5, ReleaseStatus::WAIT, "all", 3),
            release(6, ReleaseStatus::FAIL, "all", 4),
        ];

        let models = successful_releases_for_group(&releases, ReleaseGroup::Models);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, 1);
        assert_eq!(models[1].id, 2);
        let infra = successful_releases_for_group(&releases, ReleaseGroup::Infra);
        assert_eq!(infra.len(), 2);
        assert_eq!(infra[0].id, 3);
        assert_eq!(infra[1].id, 4);

        let source_all = release(99, ReleaseStatus::PASS, "all", 99);
        assert_eq!(
            available_restore_groups(&source_all, &releases),
            vec!["models".to_string(), "infra".to_string(), "all".to_string()]
        );
        let source_models = release(99, ReleaseStatus::PASS, "models", 99);
        assert_eq!(
            available_restore_groups(&source_models, &releases),
            vec!["models".to_string()]
        );
        let source_infra = release(99, ReleaseStatus::PASS, "infra", 99);
        assert_eq!(
            available_restore_groups(&source_infra, &releases),
            vec!["infra".to_string()]
        );
        let unsupported = release(99, ReleaseStatus::PASS, "draft", 99);
        assert!(available_restore_groups(&unsupported, &releases).is_empty());
    }

    #[test]
    fn latest_source_range_is_not_offered_as_a_restore_target() {
        let source_models = release(20, ReleaseStatus::PASS, "models", 20);
        let releases = vec![
            release(1, ReleaseStatus::PASS, "models", 1),
            source_models.clone(),
        ];
        assert!(available_restore_groups(&source_models, &releases).is_empty());

        let only_one_success = vec![release(1, ReleaseStatus::PASS, "models", 1)];
        assert!(
            available_restore_groups(
                &release(30, ReleaseStatus::PASS, "models", 30),
                &only_one_success
            )
            .is_empty()
        );
    }
}
