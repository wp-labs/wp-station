#[allow(dead_code)]
mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use sea_orm::ConnectionTrait;
use tempfile::TempDir;
use wp_station::db::{
    NewRelease, ReleaseGitTargetUpdate, ReleaseGroup, ReleaseStatus, create_release,
    find_release_git_targets, find_release_targets_by_release, find_workspace_git_sync_states,
    record_draft_git_source, record_workspace_git_sync_failure, record_workspace_git_sync_success,
    release_workspace_git_lock, renew_workspace_git_lock, try_acquire_workspace_git_lock,
    update_release_git_target,
};
use wp_station::server::push_and_tag_release_groups;
use wp_station::utils::SystemKind;
use wp_station_migrations::{Migrator, MigratorTrait};

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git should be installed");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_remote(root: &Path, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let remote = root.join(format!("{name}.git"));
    let source = root.join(format!("{name}-source"));
    let output = Command::new("git")
        .args(["init", "--bare", "--initial-branch=main"])
        .arg(&remote)
        .output()
        .expect("git should be installed");
    assert!(output.status.success());
    fs::create_dir_all(&source).expect("source directory should be created");
    let output = Command::new("git")
        .args(["init", "--initial-branch=main"])
        .current_dir(&source)
        .output()
        .expect("git should be installed");
    assert!(output.status.success());
    git(&source, &["config", "user.name", "Station Recovery Test"]);
    git(
        &source,
        &["config", "user.email", "station-recovery@localhost"],
    );
    fs::write(source.join("rule.wfl"), "base\n").expect("base should be written");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-m", "baseline"]);
    git(&source, &["tag", "v1.0.0"]);
    git(&source, &["checkout", "-b", "v1.0.1"]);
    fs::write(source.join("rule.wfl"), "release\n").expect("release should be written");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-m", "release branch"]);
    git(
        &source,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&source, &["push", "origin", "main", "--tags"]);
    git(&source, &["push", "origin", "v1.0.1"]);
    (remote, source)
}

#[tokio::test]
async fn migration_lock_sync_state_and_two_repo_publish_retry() {
    let temp = TempDir::new().expect("temporary directory should be created");
    let (models_remote, _) = init_remote(temp.path(), "models");
    let (infra_remote, infra_source) = init_remote(temp.path(), "infra");
    // 预置一个与待发布 main 不同提交同名的 tag，模拟部分仓库已有冲突版本标签。
    git(&infra_source, &["tag", "v1.0.1", "main"]);
    git(&infra_source, &["push", "origin", "refs/tags/v1.0.1"]);
    unsafe {
        std::env::set_var(
            "WP_STATION__GIT__WPARSE_MODELS_URL",
            models_remote.to_str().unwrap(),
        );
        std::env::set_var(
            "WP_STATION__GIT__WPARSE_INFRA_URL",
            infra_remote.to_str().unwrap(),
        );
    }

    common::setup_db().await;

    // 模拟从“已启用三工作区、尚无 Git 状态表”的数据库升级。
    let pool = wp_station::db::get_pool();
    pool.inner()
        .execute_unprepared("DROP TABLE IF EXISTS workspace_git_sync_states")
        .await
        .expect("old schema should drop sync state table");
    pool.inner()
        .execute_unprepared("DROP TABLE IF EXISTS workspace_git_locks")
        .await
        .expect("old schema should drop lock table");
    pool.inner()
        .execute_unprepared("DROP TABLE IF EXISTS release_git_targets")
        .await
        .expect("old schema should drop release git table");
    pool.inner()
        .execute_unprepared(
            "DELETE FROM seaql_migrations WHERE version IN (\
             'm20261208_000002_create_release_git_targets', \
             'm20261208_000003_create_workspace_git_state')",
        )
        .await
        .expect("latest migration rows should be removed");
    Migrator::up(pool.inner(), None)
        .await
        .expect("upgrade from the previous schema should recreate new tables");

    let owner_a = "station-test-owner-a";
    let owner_b = "station-test-owner-b";
    assert!(
        try_acquire_workspace_git_lock(SystemKind::WfusionSec, owner_a, 30)
            .await
            .expect("first process should acquire workspace lease")
    );
    assert!(
        !try_acquire_workspace_git_lock(SystemKind::WfusionSec, owner_b, 30)
            .await
            .expect("second process should inspect workspace lease")
    );
    assert!(
        renew_workspace_git_lock(SystemKind::WfusionSec, owner_a, 30)
            .await
            .expect("lease should renew")
    );
    release_workspace_git_lock(SystemKind::WfusionSec, owner_a)
        .await
        .expect("lease should release");
    assert!(
        try_acquire_workspace_git_lock(SystemKind::WfusionSec, owner_b, 30)
            .await
            .expect("second process should acquire after release")
    );
    release_workspace_git_lock(SystemKind::WfusionSec, owner_b)
        .await
        .expect("second lease should release");
    let stale_owner = "station-test-stale-owner";
    assert!(
        try_acquire_workspace_git_lock(SystemKind::WfusionMetrics, stale_owner, 1)
            .await
            .expect("stale lease should acquire")
    );
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    assert!(
        try_acquire_workspace_git_lock(SystemKind::WfusionMetrics, owner_b, 30)
            .await
            .expect("another process should take over an expired lease")
    );
    assert!(
        !renew_workspace_git_lock(SystemKind::WfusionMetrics, stale_owner, 30)
            .await
            .expect("old owner should not renew a replaced lease")
    );
    release_workspace_git_lock(SystemKind::WfusionMetrics, owner_b)
        .await
        .expect("replacement lease should release");

    record_workspace_git_sync_success(
        SystemKind::WfusionMetrics,
        "wfusion-ops",
        "remote-main-sha",
        Some("v1.0.1"),
        Some("branch-sha"),
        Some("v1.0.0"),
    )
    .await
    .expect("sync snapshot should persist");
    record_workspace_git_sync_failure(
        SystemKind::WfusionMetrics,
        "wfusion-ops",
        "temporary fetch failure",
    )
    .await
    .expect("sync failure should persist");
    let sync_states = find_workspace_git_sync_states(SystemKind::WfusionMetrics)
        .await
        .expect("sync states should query");
    assert_eq!(sync_states[0].status, "FAILED");
    assert_eq!(
        sync_states[0].remote_main_sha.as_deref(),
        Some("remote-main-sha")
    );
    assert_eq!(
        sync_states[0].last_successful_tag.as_deref(),
        Some("v1.0.0")
    );

    let layout = wp_station::utils::layout_for_system(SystemKind::Wparse).as_repo_layout();
    for (checkout, remote) in [
        (&layout.models_root, &models_remote),
        (&layout.infra_root, &infra_remote),
    ] {
        let _ = fs::remove_dir_all(checkout);
        let output = Command::new("git")
            .args([
                "clone",
                remote.to_str().unwrap(),
                checkout.to_str().unwrap(),
            ])
            .output()
            .expect("git should be installed");
        assert!(output.status.success());
    }

    let release_id = create_release(NewRelease {
        system: SystemKind::Wparse,
        version: "v1.0.1".to_string(),
        release_group: "draft".to_string(),
        pipeline: None,
        created_by: None,
        stages: None,
        status: Some(ReleaseStatus::WAIT),
    })
    .await
    .expect("release should be created");
    for (alias, checkout) in [
        ("wparse-models", &layout.models_root),
        ("wparse-infra", &layout.infra_root),
    ] {
        git(checkout, &["fetch", "origin", "v1.0.1"]);
        git(checkout, &["branch", "v1.0.1", "FETCH_HEAD"]);
        let main_sha = git(checkout, &["rev-parse", "origin/main"]);
        let branch_sha = git(checkout, &["rev-parse", "v1.0.1"]);
        record_draft_git_source(
            release_id,
            SystemKind::Wparse,
            alias,
            "v1.0.1",
            &main_sha,
            &branch_sha,
        )
        .await
        .expect("draft source should persist");
    }
    let groups = [ReleaseGroup::Models, ReleaseGroup::Infra];
    assert!(
        push_and_tag_release_groups(release_id, "v1.0.1", SystemKind::Wparse, &groups)
            .await
            .is_err(),
        "infra tag conflict should stop the publish before either repository advances"
    );

    let first_attempt = find_release_git_targets(release_id)
        .await
        .expect("first attempt states should query");
    assert_eq!(first_attempt.len(), 2);
    assert!(first_attempt.iter().all(|target| target.phase == "DRAFT"));
    assert!(first_attempt.iter().all(|target| target.attempt_no == 0));
    assert_eq!(
        git(&models_remote, &["rev-parse", "refs/heads/main"]),
        first_attempt[0].base_main_sha.as_deref().unwrap()
    );
    assert_eq!(
        git(&infra_remote, &["rev-parse", "refs/heads/main"]),
        first_attempt[1].base_main_sha.as_deref().unwrap()
    );
    assert_eq!(
        find_release_targets_by_release(release_id)
            .await
            .expect("device targets should query")
            .len(),
        0,
        "devices must not be enqueued while one repository is not tagged"
    );

    git(&layout.infra_root, &["tag", "-d", "v1.0.1"]);
    let delete_tag = Command::new("git")
        .args([
            "--git-dir",
            infra_remote.to_str().unwrap(),
            "update-ref",
            "-d",
            "refs/tags/v1.0.1",
        ])
        .output()
        .expect("git should be installed");
    assert!(delete_tag.status.success());
    push_and_tag_release_groups(release_id, "v1.0.1", SystemKind::Wparse, &groups)
        .await
        .expect("retry should finish the previously failed repository");
    let retried = find_release_git_targets(release_id)
        .await
        .expect("retry states should query");
    assert_eq!(retried.len(), 2);
    assert!(retried.iter().all(|target| target.phase == "TAG_PUSHED"));
    assert!(retried.iter().all(|target| target.attempt_no == 1));
    assert!(retried.iter().all(|target| target.tag_sha.is_some()));
    for remote in [&models_remote, &infra_remote] {
        assert_eq!(
            git(remote, &["rev-parse", "refs/tags/v1.0.1^{}"]),
            git(remote, &["rev-parse", "refs/heads/main"]),
            "successful retry should leave each remote tag at main"
        );
    }

    // 已记录 TAG_PUSHED 的远端标签被运维删除后，重试必须以远端现状为准重新推送。
    git(&models_remote, &["update-ref", "-d", "refs/tags/v1.0.1"]);
    push_and_tag_release_groups(release_id, "v1.0.1", SystemKind::Wparse, &groups)
        .await
        .expect("retry should restore the missing models tag");
    assert_eq!(
        git(&models_remote, &["rev-parse", "refs/tags/v1.0.1^{}"]),
        git(&models_remote, &["rev-parse", "refs/heads/main"])
    );

    // main 已推送、tag 未推送的失败状态应保留快照并从 tag 阶段恢复。
    git(&infra_remote, &["update-ref", "-d", "refs/tags/v1.0.1"]);
    update_release_git_target(
        release_id,
        "wparse-infra",
        ReleaseGitTargetUpdate {
            phase: "FAILED",
            base_main_sha: None,
            branch_sha: None,
            final_main_sha: None,
            tag_sha: None,
            error_message: Some("tag push rejected"),
            completed: true,
        },
    )
    .await
    .expect("record failed tag push");
    push_and_tag_release_groups(release_id, "v1.0.1", SystemKind::Wparse, &groups)
        .await
        .expect("retry should recover the failed infra tag push");
    assert_eq!(
        git(&infra_remote, &["rev-parse", "refs/tags/v1.0.1^{}"]),
        git(&infra_remote, &["rev-parse", "refs/heads/main"])
    );
}
