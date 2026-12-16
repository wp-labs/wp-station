use crate::common::setup_db;
use wp_station::db::{
    find_workspace_git_sync_states, record_workspace_git_sync_failure,
    record_workspace_git_sync_success, release_workspace_git_lock, renew_workspace_git_lock,
    try_acquire_workspace_git_lock,
};
use wp_station::utils::SystemKind;

#[tokio::test]
async fn workspace_lock_and_sync_state_are_persisted_independently_of_git_transport() {
    setup_db().await;

    let system = SystemKind::WfusionOps;
    let first_owner = "test-owner-first";
    let second_owner = "test-owner-second";

    assert!(
        try_acquire_workspace_git_lock(system, first_owner, 30)
            .await
            .expect("first owner acquires lease")
    );
    assert!(
        !try_acquire_workspace_git_lock(system, second_owner, 30)
            .await
            .expect("second owner observes held lease")
    );
    assert!(
        renew_workspace_git_lock(system, first_owner, 30)
            .await
            .expect("lease renews for its owner")
    );
    assert!(
        !renew_workspace_git_lock(system, second_owner, 30)
            .await
            .expect("another owner cannot renew the lease")
    );

    release_workspace_git_lock(system, first_owner)
        .await
        .expect("first lease releases");
    assert!(
        try_acquire_workspace_git_lock(system, second_owner, 30)
            .await
            .expect("second owner acquires released lease")
    );
    release_workspace_git_lock(system, second_owner)
        .await
        .expect("second lease releases");

    record_workspace_git_sync_success(
        system,
        "wfusion-ops",
        "main-sha-1",
        Some("alpha"),
        Some("branch-sha-1"),
        Some("v1.0.0"),
    )
    .await
    .expect("successful sync snapshot is saved");
    record_workspace_git_sync_failure(system, "wfusion-ops", "mock transport unavailable")
        .await
        .expect("failed sync status is saved");

    let states = find_workspace_git_sync_states(system)
        .await
        .expect("sync snapshots are listed");
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].status, "FAILED");
    assert_eq!(states[0].remote_main_sha.as_deref(), Some("main-sha-1"));
    assert_eq!(states[0].active_branch.as_deref(), Some("alpha"));
    assert_eq!(states[0].active_branch_sha.as_deref(), Some("branch-sha-1"));
    assert_eq!(states[0].last_successful_tag.as_deref(), Some("v1.0.0"));
    assert_eq!(
        states[0].error_message.as_deref(),
        Some("mock transport unavailable")
    );
}
