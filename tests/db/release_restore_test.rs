use crate::common::{rand_suffix, setup_db};
use chrono::{Duration, Utc};
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use wp_station::db::{
    NewRelease, NewRestoreJob, ReleaseStatus, RestoreJobCreateOutcome, RestoreJobStatus,
    RestoreJobUpdate, RestorePhase, claim_restore_job, create_release, create_restore_job,
    find_active_restore_job, find_release_by_id, find_restore_job_by_id,
    find_restore_job_by_target_release, find_restore_jobs_by_source, find_runnable_restore_jobs,
    release_restore_job_lock, update_restore_job,
};
use wp_station::utils::SystemKind;
use wp_station_migrations::entity::release_restore_job;

async fn create_source_release(system: SystemKind) -> i32 {
    create_release(NewRelease {
        system,
        version: format!("restore-source-{}", rand_suffix()),
        release_group: "models".to_string(),
        pipeline: Some("test".to_string()),
        created_by: Some("tester".to_string()),
        stages: None,
        status: Some(ReleaseStatus::PASS),
    })
    .await
    .expect("create source release")
}

fn new_restore_job(system: SystemKind, source_release_id: i32, suffix: &str) -> NewRestoreJob {
    let source_version = format!("restore-source-{suffix}");
    NewRestoreJob {
        system,
        source_release_id,
        source_version: source_version.clone(),
        release_version: source_version,
        target_version: format!("restore-internal-{suffix}"),
        release_group: "models".to_string(),
        selected_device_ids: vec![17, 23],
        note: Some("restore test".to_string()),
        created_by: Some("tester".to_string()),
    }
}

#[tokio::test]
async fn restore_job_lifecycle_persists_lease_phase_error_and_completion() {
    setup_db().await;
    let source_id = create_source_release(SystemKind::Wparse).await;
    let created = create_restore_job(new_restore_job(SystemKind::Wparse, source_id, "lifecycle"))
        .await
        .expect("create restore job");
    let job = match created {
        RestoreJobCreateOutcome::Created(job) => job,
        RestoreJobCreateOutcome::Existing(_) => panic!("first job should be created"),
    };
    assert_eq!(job.status, "QUEUED");
    assert_eq!(job.phase, "QUEUED");
    assert_eq!(job.source_release_id, source_id);
    assert_eq!(job.selected_device_ids, "[17,23]");
    assert!(!job.models_promoted);
    assert!(!job.infra_promoted);

    let target_release = find_release_by_id(job.target_release_id)
        .await
        .expect("read created target release")
        .expect("target release exists");
    assert_eq!(target_release.status, "INIT");
    assert_eq!(target_release.version, job.source_version);
    assert_eq!(target_release.release_group, "models");

    assert_eq!(
        find_restore_job_by_id(job.id).await.unwrap().unwrap().id,
        job.id
    );
    assert_eq!(
        find_restore_job_by_target_release(job.target_release_id)
            .await
            .unwrap()
            .unwrap()
            .id,
        job.id
    );
    assert!(find_restore_job_by_id(99_999).await.unwrap().is_none());
    assert!(
        find_restore_job_by_target_release(99_999)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        find_active_restore_job(SystemKind::Wparse)
            .await
            .unwrap()
            .unwrap()
            .id,
        job.id
    );
    assert!(
        find_runnable_restore_jobs()
            .await
            .unwrap()
            .iter()
            .any(|item| item.id == job.id)
    );
    assert_eq!(
        find_restore_jobs_by_source(source_id).await.unwrap().len(),
        1
    );

    assert!(
        claim_restore_job(job.id, "owner-a", 1)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        claim_restore_job(job.id, "owner-b", 60)
            .await
            .unwrap()
            .is_none()
    );
    release_restore_job_lock(job.id, "wrong-owner")
        .await
        .expect("ignore release by a different owner");
    let still_owned = find_restore_job_by_id(job.id).await.unwrap().unwrap();
    assert_eq!(still_owned.lock_owner.as_deref(), Some("owner-a"));

    let started = update_restore_job(
        job.id,
        RestoreJobUpdate {
            status: Some(RestoreJobStatus::Running),
            phase: Some(RestorePhase::Preparing),
            models_previous_head: Some("models-base"),
            infra_previous_head: Some("infra-base"),
            models_candidate_commit: Some("models-candidate"),
            infra_candidate_commit: Some("infra-candidate"),
            models_promoted: Some(true),
            infra_promoted: Some(false),
            error_code: Some(Some("PREPARE_WARNING")),
            error_message: Some(Some("retry is possible")),
            mark_started: true,
            mark_completed: false,
        },
    )
    .await
    .expect("update running restore job");
    assert_eq!(started.status, "RUNNING");
    assert_eq!(started.phase, "PREPARING");
    assert_eq!(started.models_previous_head.as_deref(), Some("models-base"));
    assert_eq!(started.infra_previous_head.as_deref(), Some("infra-base"));
    assert_eq!(
        started.models_candidate_commit.as_deref(),
        Some("models-candidate")
    );
    assert_eq!(
        started.infra_candidate_commit.as_deref(),
        Some("infra-candidate")
    );
    assert!(started.models_promoted);
    assert!(!started.infra_promoted);
    assert_eq!(started.error_code.as_deref(), Some("PREPARE_WARNING"));
    assert_eq!(started.error_message.as_deref(), Some("retry is possible"));
    assert!(started.started_at.is_some());

    let pool = wp_station::db::get_pool();
    let model = release_restore_job::Entity::find_by_id(job.id)
        .one(pool.inner())
        .await
        .unwrap()
        .unwrap();
    let mut active: release_restore_job::ActiveModel = model.into();
    active.lock_expires_at = Set(Some(Utc::now() - Duration::seconds(1)));
    active.update(pool.inner()).await.unwrap();
    let reclaimed = claim_restore_job(job.id, "owner-b", 30)
        .await
        .unwrap()
        .expect("expired lease can be reclaimed");
    assert_eq!(reclaimed.lock_owner.as_deref(), Some("owner-b"));
    release_restore_job_lock(job.id, "owner-a")
        .await
        .expect("old owner cannot clear new lease");
    assert_eq!(
        find_restore_job_by_id(job.id)
            .await
            .unwrap()
            .unwrap()
            .lock_owner
            .as_deref(),
        Some("owner-b")
    );
    release_restore_job_lock(job.id, "owner-b")
        .await
        .expect("release current lease");
    assert!(
        claim_restore_job(job.id, "owner-c", 30)
            .await
            .unwrap()
            .is_some()
    );

    let completed = update_restore_job(
        job.id,
        RestoreJobUpdate {
            status: Some(RestoreJobStatus::Pass),
            phase: Some(RestorePhase::Completed),
            models_promoted: Some(true),
            infra_promoted: Some(true),
            error_code: Some(None),
            error_message: Some(None),
            mark_completed: true,
            ..Default::default()
        },
    )
    .await
    .expect("complete restore job");
    assert_eq!(completed.status, "PASS");
    assert_eq!(completed.phase, "COMPLETED");
    assert!(completed.models_promoted);
    assert!(completed.infra_promoted);
    assert_eq!(completed.error_code, None);
    assert_eq!(completed.error_message, None);
    assert!(completed.completed_at.is_some());
    assert!(
        find_active_restore_job(SystemKind::Wparse)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !find_runnable_restore_jobs()
            .await
            .unwrap()
            .iter()
            .any(|item| item.id == job.id)
    );
    assert!(
        claim_restore_job(job.id, "owner-d", 10)
            .await
            .unwrap()
            .is_none()
    );
    release_restore_job_lock(99_999, "no-owner")
        .await
        .expect("release missing lock is harmless");
    assert!(
        update_restore_job(99_999, RestoreJobUpdate::default())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn restore_job_creation_is_system_scoped_and_idempotent_while_active() {
    setup_db().await;
    let source_id = create_source_release(SystemKind::WfusionSec).await;
    assert!(
        create_restore_job(new_restore_job(
            SystemKind::WfusionOps,
            source_id,
            "without-anchor",
        ))
        .await
        .is_err()
    );

    let first = create_restore_job(new_restore_job(
        SystemKind::WfusionSec,
        source_id,
        "sec-active",
    ))
    .await
    .expect("create security restore job");
    let first = match first {
        RestoreJobCreateOutcome::Created(job) => job,
        RestoreJobCreateOutcome::Existing(_) => panic!("first security job should be created"),
    };
    let duplicate = create_restore_job(new_restore_job(
        SystemKind::WfusionSec,
        source_id,
        "sec-duplicate",
    ))
    .await
    .expect("active restore request is idempotent");
    match duplicate {
        RestoreJobCreateOutcome::Existing(job) => assert_eq!(job.id, first.id),
        RestoreJobCreateOutcome::Created(_) => panic!("duplicate active job should be reused"),
    }

    let wparse_source_id = create_source_release(SystemKind::Wparse).await;
    let other_system = create_restore_job(new_restore_job(
        SystemKind::Wparse,
        wparse_source_id,
        "wparse-active",
    ))
    .await
    .expect("create independent system restore job");
    let other_system = match other_system {
        RestoreJobCreateOutcome::Created(job) => job,
        RestoreJobCreateOutcome::Existing(_) => panic!("WParse job should be separate"),
    };
    assert_eq!(
        find_active_restore_job(SystemKind::WfusionSec)
            .await
            .unwrap()
            .unwrap()
            .id,
        first.id
    );
    assert_eq!(
        find_active_restore_job(SystemKind::Wparse)
            .await
            .unwrap()
            .unwrap()
            .id,
        other_system.id
    );

    update_restore_job(
        first.id,
        RestoreJobUpdate {
            status: Some(RestoreJobStatus::Fail),
            phase: Some(RestorePhase::PrepareFailed),
            ..Default::default()
        },
    )
    .await
    .expect("close first restore job");
    let retry = create_restore_job(new_restore_job(
        SystemKind::WfusionSec,
        source_id,
        "sec-retry",
    ))
    .await
    .expect("new job allowed after the active one finishes");
    assert!(matches!(retry, RestoreJobCreateOutcome::Created(_)));
    assert_eq!(
        find_restore_jobs_by_source(source_id)
            .await
            .expect("list attempts by source")
            .len(),
        2
    );
}
