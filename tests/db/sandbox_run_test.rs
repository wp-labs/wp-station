use crate::common::setup_db;
use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use wp_station::db::{
    count_sandbox_runs_by_release, delete_sandbox_run_record, find_latest_sandbox_run,
    find_sandbox_run_by_task_id, insert_sandbox_run_record, list_sandbox_runs_by_release,
    update_sandbox_run_record,
};
use wp_station::server::sandbox::{Conclusion, SandboxRun, SandboxStage, StageStatus, TaskStatus};
use wp_station::utils::SystemKind;
use wp_station_migrations::entity::sandbox_run;

#[tokio::test]
async fn sandbox_run_records_round_trip_update_list_and_delete() {
    setup_db().await;
    let release_id = 7302;
    let mut older = SandboxRun::new(
        release_id,
        SystemKind::Wparse,
        Vec::new(),
        Default::default(),
    );
    older.task_id = "sandbox-db-older".to_string();
    older.created_at = Utc::now() - chrono::Duration::seconds(2);
    insert_sandbox_run_record(&older)
        .await
        .expect("insert older run");

    let mut run = SandboxRun::new(
        release_id,
        SystemKind::Wparse,
        Vec::new(),
        Default::default(),
    );
    run.task_id = "sandbox-db-current".to_string();
    run.workspace_path = Some("/isolated/workspace".to_string());
    insert_sandbox_run_record(&run)
        .await
        .expect("insert queued run");

    let stored = find_sandbox_run_by_task_id(&run.task_id)
        .await
        .expect("find run")
        .expect("run exists");
    assert_eq!(stored.status, TaskStatus::Queued);
    assert_eq!(
        stored.workspace_path.as_deref(),
        Some("/isolated/workspace")
    );
    assert!(stored.conclusion.is_none());
    assert_eq!(count_sandbox_runs_by_release(release_id).await.unwrap(), 2);
    assert!(
        find_sandbox_run_by_task_id("sandbox-db-missing")
            .await
            .unwrap()
            .is_none()
    );

    run.status = TaskStatus::Success;
    run.started_at = Some(Utc::now());
    run.ended_at = Some(Utc::now());
    run.conclusion = Some(Conclusion::passed());
    let stage = run
        .stage_mut(SandboxStage::PreflightCheck)
        .expect("preflight stage exists");
    stage.status = StageStatus::Success;
    stage.summary = Some("fixture checks passed".to_string());
    update_sandbox_run_record(&run)
        .await
        .expect("update run result");

    let updated = find_sandbox_run_by_task_id(&run.task_id)
        .await
        .expect("read updated run")
        .expect("updated run exists");
    assert_eq!(updated.status, TaskStatus::Success);
    assert!(updated.conclusion.unwrap().passed);
    assert_eq!(updated.overrides.len(), 0);
    assert_eq!(
        updated
            .stages
            .iter()
            .find(|stage| stage.stage == SandboxStage::PreflightCheck)
            .unwrap()
            .summary
            .as_deref(),
        Some("fixture checks passed")
    );

    let latest = find_latest_sandbox_run(release_id)
        .await
        .expect("query latest")
        .expect("latest run exists");
    assert_eq!(latest.task_id, run.task_id);
    let limited = list_sandbox_runs_by_release(release_id, Some(1))
        .await
        .expect("list one run");
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].task_id, run.task_id);
    let all = list_sandbox_runs_by_release(release_id, None)
        .await
        .expect("list using default limit");
    assert_eq!(all.len(), 2);

    delete_sandbox_run_record(&run.task_id)
        .await
        .expect("delete current run");
    assert!(
        find_sandbox_run_by_task_id(&run.task_id)
            .await
            .unwrap()
            .is_none()
    );
    delete_sandbox_run_record("sandbox-db-does-not-exist")
        .await
        .expect("delete absent run is harmless");
    assert_eq!(count_sandbox_runs_by_release(release_id).await.unwrap(), 1);
}

#[tokio::test]
async fn sandbox_run_reader_rejects_unknown_persisted_status() {
    setup_db().await;
    let mut run = SandboxRun::new(7303, SystemKind::Wparse, Vec::new(), Default::default());
    run.task_id = "sandbox-db-invalid-status".to_string();
    insert_sandbox_run_record(&run).await.expect("insert run");

    let pool = wp_station::db::get_pool();
    let stored = sandbox_run::Entity::find()
        .filter(sandbox_run::Column::TaskId.eq(run.task_id.clone()))
        .one(pool.inner())
        .await
        .expect("query entity")
        .expect("entity exists");
    let mut active: sandbox_run::ActiveModel = stored.into();
    active.status = Set("corrupt-status".to_string());
    active
        .update(pool.inner())
        .await
        .expect("corrupt fixture row");

    assert!(find_sandbox_run_by_task_id(&run.task_id).await.is_err());
    assert!(list_sandbox_runs_by_release(7303, None).await.is_err());
    assert!(find_latest_sandbox_run(7303).await.is_err());
}
