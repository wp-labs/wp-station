use crate::common::setup_db;
use chrono::{Duration, Utc};
use wp_station::db::{
    NewReleaseTarget, ReleaseTargetStatus, ReleaseTargetUpdate, create_release_targets,
    find_device_previous_success_version, find_due_release_targets,
    find_release_targets_by_release, update_release_target,
};

fn target(
    release_id: i32,
    device_id: i32,
    group: &str,
    operation: &str,
    status: ReleaseTargetStatus,
    version: &str,
    next_poll_at: Option<chrono::DateTime<Utc>>,
    attempt_no: i32,
) -> NewReleaseTarget {
    NewReleaseTarget {
        release_id,
        device_id,
        release_group: group.to_string(),
        status,
        stage_trace: None,
        remote_job_id: None,
        rollback_job_id: None,
        current_config_version: None,
        target_config_version: version.to_string(),
        client_version: None,
        error_message: None,
        next_poll_at,
        poll_attempts: 0,
        attempt_no,
        operation: operation.to_string(),
        previous_group_version: None,
        request_summary: None,
        response_status: None,
        response_summary: None,
    }
}

#[tokio::test]
async fn release_targets_assign_attempts_update_fields_and_find_previous_success() {
    setup_db().await;
    assert!(
        create_release_targets(Vec::new())
            .await
            .expect("empty insert is a no-op")
            .is_empty()
    );

    let release_id = 7401;
    let ids = create_release_targets(vec![
        target(
            release_id,
            31,
            "models",
            "publish",
            ReleaseTargetStatus::PENDING,
            "v2.0.0",
            None,
            0,
        ),
        target(
            release_id,
            31,
            "models",
            "publish",
            ReleaseTargetStatus::QUEUED,
            "v2.0.0",
            None,
            0,
        ),
        target(
            release_id,
            31,
            "models",
            "publish",
            ReleaseTargetStatus::RUNNING,
            "v2.0.0",
            None,
            10,
        ),
        target(
            release_id,
            31,
            "infra",
            "publish",
            ReleaseTargetStatus::PENDING,
            "v2.0.0",
            None,
            0,
        ),
        target(
            release_id,
            31,
            "models",
            "rollback",
            ReleaseTargetStatus::ROLLBACK_PENDING,
            "v1.0.0",
            None,
            0,
        ),
    ])
    .await
    .expect("insert targets");
    assert_eq!(ids.len(), 5);

    let rows = find_release_targets_by_release(release_id)
        .await
        .expect("list inserted targets");
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0].attempt_no, 1);
    assert_eq!(rows[1].attempt_no, 2);
    assert_eq!(rows[2].attempt_no, 10);
    assert_eq!(rows[3].attempt_no, 1);
    assert_eq!(rows[4].attempt_no, 1);

    let next_ids = create_release_targets(vec![target(
        release_id,
        31,
        "models",
        "publish",
        ReleaseTargetStatus::PENDING,
        "v2.1.0",
        None,
        1,
    )])
    .await
    .expect("insert subsequent attempt");
    let subsequent = find_release_targets_by_release(release_id)
        .await
        .expect("list subsequent attempt");
    assert_eq!(subsequent.last().unwrap().id, next_ids[0]);
    assert_eq!(subsequent.last().unwrap().attempt_no, 11);

    let updated = update_release_target(
        ids[0],
        ReleaseTargetUpdate {
            status: Some(ReleaseTargetStatus::RUNNING),
            stage_trace: Some(Some("[{\"label\":\"publish\"}]".to_string())),
            remote_job_id: Some(Some("remote-31".to_string())),
            rollback_job_id: Some(Some("rollback-31".to_string())),
            current_config_version: Some(Some("v1.9.0".to_string())),
            target_config_version: Some("v2.0.0".to_string()),
            client_version: Some(Some("2.4.1".to_string())),
            error_message: Some(Some("retry requested".to_string())),
            next_poll_at: Some(Some(Utc::now() + Duration::minutes(5))),
            poll_attempts: Some(3),
            completed_at: Some(Some(Utc::now())),
            request_summary: Some(Some("request body".to_string())),
            response_status: Some(Some("accepted".to_string())),
            response_summary: Some(Some("queued".to_string())),
        },
    )
    .await
    .expect("update target details");
    assert_eq!(updated.status, "RUNNING");
    assert_eq!(
        updated.stage_trace.as_deref(),
        Some("[{\"label\":\"publish\"}]")
    );
    assert_eq!(updated.remote_job_id.as_deref(), Some("remote-31"));
    assert_eq!(updated.rollback_job_id.as_deref(), Some("rollback-31"));
    assert_eq!(updated.current_config_version.as_deref(), Some("v1.9.0"));
    assert_eq!(updated.client_version.as_deref(), Some("2.4.1"));
    assert_eq!(updated.error_message.as_deref(), Some("retry requested"));
    assert_eq!(updated.poll_attempts, 3);
    assert!(updated.completed_at.is_some());
    assert_eq!(updated.request_summary.as_deref(), Some("request body"));
    assert_eq!(updated.response_status.as_deref(), Some("accepted"));
    assert_eq!(updated.response_summary.as_deref(), Some("queued"));

    let cleared = update_release_target(
        ids[0],
        ReleaseTargetUpdate {
            status: Some(ReleaseTargetStatus::PENDING),
            stage_trace: Some(None),
            remote_job_id: Some(None),
            rollback_job_id: Some(None),
            current_config_version: Some(None),
            client_version: Some(None),
            error_message: Some(None),
            next_poll_at: Some(None),
            completed_at: Some(None),
            request_summary: Some(None),
            response_status: Some(None),
            response_summary: Some(None),
            ..Default::default()
        },
    )
    .await
    .expect("clear optional target fields");
    assert_eq!(cleared.status, "PENDING");
    assert_eq!(cleared.stage_trace, None);
    assert_eq!(cleared.remote_job_id, None);
    assert_eq!(cleared.rollback_job_id, None);
    assert_eq!(cleared.current_config_version, None);
    assert_eq!(cleared.client_version, None);
    assert_eq!(cleared.error_message, None);
    assert_eq!(cleared.completed_at, None);
    assert_eq!(cleared.request_summary, None);
    assert_eq!(cleared.response_status, None);
    assert_eq!(cleared.response_summary, None);
    assert!(
        update_release_target(99_999, ReleaseTargetUpdate::default())
            .await
            .is_err()
    );

    let success_ids = create_release_targets(vec![
        target(
            release_id,
            88,
            "models",
            "publish",
            ReleaseTargetStatus::SUCCESS,
            "v3.0.0",
            None,
            1,
        ),
        target(
            release_id,
            88,
            "models",
            "publish",
            ReleaseTargetStatus::SUCCESS,
            "v4.0.0",
            None,
            2,
        ),
    ])
    .await
    .expect("insert successful versions");
    update_release_target(
        success_ids[0],
        ReleaseTargetUpdate {
            completed_at: Some(Some(Utc::now() - Duration::minutes(2))),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    update_release_target(
        success_ids[1],
        ReleaseTargetUpdate {
            completed_at: Some(Some(Utc::now())),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        find_device_previous_success_version(88, "models")
            .await
            .expect("find previous version")
            .as_deref(),
        Some("v4.0.0")
    );
    assert_eq!(
        find_device_previous_success_version(999, "models")
            .await
            .expect("no previous version")
            .as_deref(),
        None
    );
}

#[tokio::test]
async fn due_release_targets_filter_status_and_poll_time() {
    setup_db().await;
    let now = Utc::now();
    let due = Utc::now() - Duration::seconds(1);
    let future = Utc::now() + Duration::hours(1);
    let ids = create_release_targets(vec![
        target(
            7402,
            1,
            "models",
            "publish",
            ReleaseTargetStatus::PENDING,
            "v1",
            Some(due),
            1,
        ),
        target(
            7402,
            2,
            "models",
            "publish",
            ReleaseTargetStatus::QUEUED,
            "v1",
            None,
            1,
        ),
        target(
            7402,
            3,
            "models",
            "publish",
            ReleaseTargetStatus::RUNNING,
            "v1",
            Some(now),
            1,
        ),
        target(
            7402,
            4,
            "models",
            "rollback",
            ReleaseTargetStatus::ROLLBACK_PENDING,
            "v1",
            Some(due),
            1,
        ),
        target(
            7402,
            5,
            "models",
            "rollback",
            ReleaseTargetStatus::ROLLBACKING,
            "v1",
            Some(future),
            1,
        ),
        target(
            7402,
            6,
            "models",
            "publish",
            ReleaseTargetStatus::SUCCESS,
            "v1",
            None,
            1,
        ),
        target(
            7402,
            7,
            "models",
            "publish",
            ReleaseTargetStatus::FAIL,
            "v1",
            Some(due),
            1,
        ),
    ])
    .await
    .expect("insert poll candidates");

    let found = find_due_release_targets(now, 20)
        .await
        .expect("query due targets");
    let found_ids = found.iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(found_ids.len(), 4);
    for id in [&ids[0], &ids[1], &ids[2], &ids[3]] {
        assert!(found_ids.contains(id));
    }
    assert!(!found_ids.contains(&ids[4]));
    assert!(!found_ids.contains(&ids[5]));
    assert!(!found_ids.contains(&ids[6]));
    assert!(
        find_due_release_targets(now, 2)
            .await
            .expect("apply due limit")
            .len()
            <= 2
    );
}
