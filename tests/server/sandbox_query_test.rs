use crate::common::{rand_suffix, setup_db, test_base_root};
use chrono::{Duration, Utc};
use std::fs;
use std::sync::Arc;
use wp_station::db::{NewRelease, ReleaseStatus, create_release, insert_sandbox_run_record};
use wp_station::error::AppError;
use wp_station::server::sandbox::{Conclusion, SandboxTaskHandle};
use wp_station::server::{
    SandboxRun, SandboxStage, SandboxState, TaskStatus, get_latest_sandbox_run_logic,
    get_sandbox_run_logic, get_stage_logs_logic, list_sandbox_history_logic,
};
use wp_station::utils::SystemKind;

async fn create_release_for_query_test() -> i32 {
    create_release(NewRelease {
        system: SystemKind::Wparse,
        version: format!("sandbox-query-{}", rand_suffix()),
        release_group: "models".to_string(),
        pipeline: Some("test".to_string()),
        created_by: Some("test".to_string()),
        stages: None,
        status: Some(ReleaseStatus::WAIT),
    })
    .await
    .expect("create isolated release")
}

fn run(release_id: i32, task_id: &str, created_at: chrono::DateTime<Utc>) -> SandboxRun {
    let mut run = SandboxRun::new(
        release_id,
        SystemKind::Wparse,
        Vec::new(),
        Default::default(),
    );
    run.task_id = task_id.to_string();
    run.created_at = created_at;
    run
}

#[tokio::test]
async fn sandbox_query_reads_persisted_runs_and_reports_missing_items() {
    setup_db().await;
    let release_id = create_release_for_query_test().await;
    let created_at = Utc::now();
    let stored = run(release_id, "sandbox-query-stored", created_at);
    insert_sandbox_run_record(&stored)
        .await
        .expect("persist sandbox run");

    let found = get_sandbox_run_logic(SandboxState::new(), &stored.task_id)
        .await
        .expect("read stored sandbox run");
    assert_eq!(found.task_id, stored.task_id);
    assert!(matches!(
        get_sandbox_run_logic(SandboxState::new(), "sandbox-query-absent").await,
        Err(AppError::NotFound(_))
    ));

    let mut latest = run(
        release_id,
        "sandbox-query-latest",
        created_at + Duration::seconds(1),
    );
    latest.status = TaskStatus::Success;
    latest.ended_at = Some(created_at + Duration::seconds(4));
    latest.conclusion = Some(Conclusion::passed());
    insert_sandbox_run_record(&latest)
        .await
        .expect("persist latest run");

    let response = get_latest_sandbox_run_logic(SandboxState::new(), release_id)
        .await
        .expect("get latest persisted run");
    assert_eq!(response.task_id, latest.task_id);
    assert_eq!(response.status, TaskStatus::Success);
    assert!(response.passed);
    assert_eq!(response.ended_at, latest.ended_at);

    assert!(matches!(
        get_latest_sandbox_run_logic(SandboxState::new(), release_id + 10_000).await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn sandbox_history_merges_active_and_persisted_runs_without_duplicates() {
    setup_db().await;
    let release_id = create_release_for_query_test().await;
    let base_time = Utc::now();
    let current = run(release_id, "sandbox-query-current", base_time);
    let old = run(
        release_id,
        "sandbox-query-old",
        base_time - Duration::minutes(1),
    );
    insert_sandbox_run_record(&current)
        .await
        .expect("persist current run for overlap");
    insert_sandbox_run_record(&old)
        .await
        .expect("persist old run");

    let mut queued = run(
        release_id,
        "sandbox-query-queued",
        base_time + Duration::seconds(1),
    );
    queued.options.sample_count = 7;
    queued.status = TaskStatus::Queued;
    queued.started_at = Some(base_time);
    queued.ended_at = Some(base_time + Duration::seconds(3));
    queued.conclusion = Some(Conclusion {
        failed_stage: Some(SandboxStage::PreflightCheck),
        ..Default::default()
    });

    let state = SandboxState::new();
    state
        .enqueue_task(Arc::new(SandboxTaskHandle::new(
            current.clone(),
            SystemKind::Wparse,
        )))
        .await
        .expect("set active task");
    state
        .enqueue_task(Arc::new(SandboxTaskHandle::new(
            queued.clone(),
            SystemKind::Wparse,
        )))
        .await
        .expect("set queued task");

    let history = list_sandbox_history_logic(state.clone(), release_id, 10)
        .await
        .expect("list history");
    assert_eq!(history.total, 3);
    assert_eq!(history.items.len(), 3);
    assert_eq!(history.items[0].task_id, current.task_id);
    assert_eq!(history.items[1].task_id, queued.task_id);
    assert_eq!(history.items[1].sample_count, 7);
    assert_eq!(history.items[1].duration_ms, Some(3_000));
    assert_eq!(
        history.items[1].failed_stage,
        Some(SandboxStage::PreflightCheck)
    );
    assert!(history.items.iter().any(|item| item.task_id == old.task_id));

    let active_only = list_sandbox_history_logic(state.clone(), release_id, 1)
        .await
        .expect("truncate active history to requested limit");
    assert_eq!(active_only.total, 1);
    assert_eq!(active_only.items.len(), 1);

    assert!(matches!(
        list_sandbox_history_logic(SandboxState::new(), release_id + 10_000, 5).await,
        Err(AppError::NotFound(_))
    ));

    let latest = get_latest_sandbox_run_logic(state, release_id)
        .await
        .expect("get latest active task");
    assert_eq!(latest.task_id, queued.task_id);
    assert!(!latest.passed);
    assert_eq!(latest.failed_stage, Some(SandboxStage::PreflightCheck));
}

#[tokio::test]
async fn sandbox_stage_logs_resolve_paths_and_handle_empty_missing_and_long_logs() {
    setup_db().await;
    let release_id = create_release_for_query_test().await;
    let log_root = test_base_root().join("sandbox-query-logs");
    fs::create_dir_all(&log_root).expect("create isolated log directory");
    fs::write(log_root.join("absolute.log"), "first line\nsecond line\n")
        .expect("write absolute log");
    fs::write(log_root.join("blank.log"), "  \n\t\n").expect("write blank log");
    let long_log = (1..=600)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(log_root.join("long.log"), long_log).expect("write long log");

    let mut stored = run(release_id, "sandbox-query-logs", Utc::now());
    stored
        .stage_mut(SandboxStage::PrepareWorkspace)
        .unwrap()
        .log_path = Some(log_root.join("absolute.log").to_string_lossy().to_string());
    stored
        .stage_mut(SandboxStage::StartDaemon)
        .unwrap()
        .log_path = Some(String::new());
    stored.stage_mut(SandboxStage::RunWpgen).unwrap().log_path =
        Some(log_root.join("absent.log").to_string_lossy().to_string());
    stored
        .stage_mut(SandboxStage::AnalyseRuntimeOutput)
        .unwrap()
        .log_path = Some(log_root.join("long.log").to_string_lossy().to_string());
    insert_sandbox_run_record(&stored)
        .await
        .expect("persist run with stage logs");

    let absolute = get_stage_logs_logic(
        SandboxState::new(),
        &stored.task_id,
        SandboxStage::PrepareWorkspace,
    )
    .await
    .expect("read absolute log");
    assert_eq!(absolute.content, "first line\nsecond line\n");
    assert!(absolute.log_path.is_some());

    let empty_path = get_stage_logs_logic(
        SandboxState::new(),
        &stored.task_id,
        SandboxStage::StartDaemon,
    )
    .await
    .expect("handle empty path");
    assert_eq!(empty_path.content, "日志文件路径为空");

    let missing =
        get_stage_logs_logic(SandboxState::new(), &stored.task_id, SandboxStage::RunWpgen)
            .await
            .expect("handle absent log file");
    assert_eq!(
        missing.content,
        "日志文件不存在，可能沙盒目录已清理或尚未生成。"
    );

    let long = get_stage_logs_logic(
        SandboxState::new(),
        &stored.task_id,
        SandboxStage::AnalyseRuntimeOutput,
    )
    .await
    .expect("truncate long log");
    assert!(long.content.contains("line 101"));
    assert!(
        long.content
            .ends_with("line 600\n...（日志超出 500 行，已截断，仅展示最新内容）")
    );

    let mut blank = run(release_id, "sandbox-query-blank", Utc::now());
    blank
        .stage_mut(SandboxStage::PrepareWorkspace)
        .unwrap()
        .log_path = Some(log_root.join("blank.log").to_string_lossy().to_string());
    insert_sandbox_run_record(&blank)
        .await
        .expect("persist blank log fixture");
    let blank_response = get_stage_logs_logic(
        SandboxState::new(),
        &blank.task_id,
        SandboxStage::PrepareWorkspace,
    )
    .await
    .expect("handle blank log");
    assert_eq!(blank_response.content, "日志为空（命令未产生任何输出）");

    let mut no_stage = run(release_id, "sandbox-query-no-stage", Utc::now());
    no_stage.stages.clear();
    insert_sandbox_run_record(&no_stage)
        .await
        .expect("persist run without stage info");
    assert!(matches!(
        get_stage_logs_logic(
            SandboxState::new(),
            &no_stage.task_id,
            SandboxStage::PrepareWorkspace
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        get_stage_logs_logic(
            SandboxState::new(),
            "sandbox-query-absent",
            SandboxStage::PrepareWorkspace
        )
        .await,
        Err(AppError::NotFound(_))
    ));
}
