use crate::common::setup_db;
use wp_station::db::{
    ReleaseGitTargetUpdate, begin_release_git_target, find_release_git_targets,
    record_draft_git_source, update_release_git_target,
};
use wp_station::utils::SystemKind;

#[tokio::test]
async fn release_git_target_tracks_draft_retry_and_completion() {
    setup_db().await;
    let release_id = 7301;

    assert!(
        find_release_git_targets(release_id)
            .await
            .expect("empty release git targets")
            .is_empty()
    );

    record_draft_git_source(
        release_id,
        SystemKind::Wparse,
        "wparse-models",
        "v9.1.0",
        "main-1",
        "draft-1",
    )
    .await
    .expect("record initial draft source");
    let draft = find_release_git_targets(release_id)
        .await
        .expect("read draft source");
    assert_eq!(draft.len(), 1);
    assert_eq!(draft[0].phase, "DRAFT");
    assert_eq!(draft[0].attempt_no, 0);
    assert_eq!(draft[0].base_main_sha.as_deref(), Some("main-1"));
    assert_eq!(draft[0].branch_sha.as_deref(), Some("draft-1"));

    record_draft_git_source(
        release_id,
        SystemKind::Wparse,
        "wparse-models",
        "v9.1.0",
        "main-2",
        "draft-2",
    )
    .await
    .expect("refresh existing draft source");
    let refreshed = find_release_git_targets(release_id)
        .await
        .expect("read refreshed draft source");
    assert_eq!(refreshed.len(), 1);
    assert_eq!(refreshed[0].base_main_sha.as_deref(), Some("main-2"));
    assert_eq!(refreshed[0].branch_sha.as_deref(), Some("draft-2"));

    let first_attempt = begin_release_git_target(
        release_id,
        SystemKind::Wparse,
        "wparse-models",
        "v9.1.0",
        Some("main-2"),
        Some("candidate-1"),
    )
    .await
    .expect("begin first promotion attempt");
    assert_eq!(first_attempt.phase, "PREPARING");
    assert_eq!(first_attempt.attempt_no, 1);

    let completed = update_release_git_target(
        release_id,
        "wparse-models",
        ReleaseGitTargetUpdate {
            phase: "PUBLISHED",
            base_main_sha: None,
            branch_sha: None,
            final_main_sha: Some("main-final"),
            tag_sha: Some("tag-final"),
            error_message: None,
            completed: true,
        },
    )
    .await
    .expect("mark promotion completed");
    assert_eq!(completed.base_main_sha.as_deref(), Some("main-2"));
    assert_eq!(completed.branch_sha.as_deref(), Some("candidate-1"));
    assert_eq!(completed.final_main_sha.as_deref(), Some("main-final"));
    assert_eq!(completed.tag_sha.as_deref(), Some("tag-final"));
    assert!(completed.completed_at.is_some());

    let retry = begin_release_git_target(
        release_id,
        SystemKind::WfusionSec,
        "wparse-models",
        "v9.2.0",
        None,
        None,
    )
    .await
    .expect("begin retry");
    assert_eq!(retry.system, "wfusion-sec");
    assert_eq!(retry.version, "v9.2.0");
    assert_eq!(retry.attempt_no, 2);
    assert_eq!(retry.base_main_sha, None);
    assert_eq!(retry.branch_sha, None);
    assert_eq!(retry.final_main_sha, None);
    assert_eq!(retry.tag_sha, None);
    assert_eq!(retry.error_message, None);
    assert_eq!(retry.completed_at, None);

    let failed = update_release_git_target(
        release_id,
        "wparse-models",
        ReleaseGitTargetUpdate {
            phase: "FAILED",
            base_main_sha: Some("main-retry"),
            branch_sha: Some("candidate-retry"),
            final_main_sha: None,
            tag_sha: None,
            error_message: Some("push rejected"),
            completed: false,
        },
    )
    .await
    .expect("record retry failure");
    assert_eq!(failed.phase, "FAILED");
    assert_eq!(failed.error_message.as_deref(), Some("push rejected"));
    assert_eq!(failed.completed_at, None);

    begin_release_git_target(
        release_id,
        SystemKind::Wparse,
        "wparse-infra",
        "v9.2.0",
        Some("infra-main"),
        Some("infra-candidate"),
    )
    .await
    .expect("begin second repository");
    let targets = find_release_git_targets(release_id)
        .await
        .expect("list release repositories");
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].repo, "wparse-models");
    assert_eq!(targets[1].repo, "wparse-infra");

    assert!(
        update_release_git_target(
            release_id,
            "missing-repository",
            ReleaseGitTargetUpdate {
                phase: "FAILED",
                base_main_sha: None,
                branch_sha: None,
                final_main_sha: None,
                tag_sha: None,
                error_message: None,
                completed: false,
            },
        )
        .await
        .is_err()
    );
}
