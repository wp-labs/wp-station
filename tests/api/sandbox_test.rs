use crate::common::{rand_suffix, setup_db};
use actix_web::{App, http::StatusCode, test, web};
use chrono::{Duration, Utc};
use wp_station::db::{NewRelease, ReleaseStatus, create_release};
use wp_station::server::sandbox::SandboxTaskHandle;
use wp_station::server::{SandboxRun, SandboxState};
use wp_station::utils::SystemKind;

#[actix_web::test]
async fn sandbox_routes_cover_create_query_history_logs_and_stop() {
    setup_db().await;
    let release_id = create_release(NewRelease {
        system: SystemKind::Wparse,
        version: format!("sandbox-api-{}", rand_suffix()),
        release_group: "models".to_string(),
        pipeline: Some("test".to_string()),
        created_by: Some("test".to_string()),
        stages: None,
        status: Some(ReleaseStatus::WAIT),
    })
    .await
    .expect("create release fixture");

    let state = SandboxState::new();
    let mut current = SandboxRun::new(
        release_id,
        SystemKind::Wparse,
        Vec::new(),
        Default::default(),
    );
    current.task_id = "sandbox-api-current".to_string();
    current.created_at = Utc::now() - Duration::seconds(2);
    state
        .enqueue_task(std::sync::Arc::new(SandboxTaskHandle::new(
            current,
            SystemKind::Wparse,
        )))
        .await
        .expect("seed current task without starting runner");

    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(state))
            .service(wp_station::api::create_sandbox_run)
            .service(wp_station::api::get_sandbox_run)
            .service(wp_station::api::stop_sandbox_run)
            .service(wp_station::api::get_sandbox_stage_logs)
            .service(wp_station::api::get_latest_sandbox_run)
            .service(wp_station::api::list_sandbox_history),
    )
    .await;

    let create = test::TestRequest::post()
        .uri("/api/sandbox/runs")
        .set_json(serde_json::json!({ "release_id": release_id }))
        .to_request();
    let create_response = test::call_service(&app, create).await;
    assert_eq!(create_response.status(), StatusCode::ACCEPTED);
    let created: serde_json::Value = test::read_body_json(create_response).await;
    let task_id = created["task_id"].as_str().expect("created task id");
    assert_eq!(created["queue_position"], 1);

    let get = test::TestRequest::get()
        .uri(&format!("/api/sandbox/runs/{task_id}"))
        .to_request();
    let get_response = test::call_service(&app, get).await;
    assert_eq!(get_response.status(), StatusCode::OK);
    let detail: serde_json::Value = test::read_body_json(get_response).await;
    assert_eq!(detail["task_id"], task_id);

    let logs = test::TestRequest::get()
        .uri(&format!(
            "/api/sandbox/runs/{task_id}/logs/prepare_workspace"
        ))
        .to_request();
    let logs_response = test::call_service(&app, logs).await;
    assert_eq!(logs_response.status(), StatusCode::OK);
    let logs_body: serde_json::Value = test::read_body_json(logs_response).await;
    assert_eq!(logs_body["content"], "");

    let invalid_logs = test::TestRequest::get()
        .uri(&format!("/api/sandbox/runs/{task_id}/logs/not-a-stage"))
        .to_request();
    assert_eq!(
        test::call_service(&app, invalid_logs).await.status(),
        StatusCode::BAD_REQUEST
    );

    let latest = test::TestRequest::get()
        .uri(&format!("/api/releases/{release_id}/sandbox/latest"))
        .to_request();
    let latest_response = test::call_service(&app, latest).await;
    assert_eq!(latest_response.status(), StatusCode::OK);
    let latest_body: serde_json::Value = test::read_body_json(latest_response).await;
    assert_eq!(latest_body["task_id"], task_id);

    for suffix in ["", "?limit=0"] {
        let history = test::TestRequest::get()
            .uri(&format!("/api/releases/{release_id}/sandbox/runs{suffix}"))
            .to_request();
        let history_response = test::call_service(&app, history).await;
        assert_eq!(history_response.status(), StatusCode::OK);
        let history_body: serde_json::Value = test::read_body_json(history_response).await;
        assert!(history_body["items"].as_array().unwrap().len() >= 1);
    }

    let stop = test::TestRequest::post()
        .uri(&format!("/api/sandbox/runs/{task_id}/stop"))
        .to_request();
    let stop_response = test::call_service(&app, stop).await;
    assert_eq!(stop_response.status(), StatusCode::OK);
    let stopped: serde_json::Value = test::read_body_json(stop_response).await;
    assert_eq!(stopped["status"], "stopped");

    let stop_again = test::TestRequest::post()
        .uri(&format!("/api/sandbox/runs/{task_id}/stop"))
        .to_request();
    assert_eq!(
        test::call_service(&app, stop_again).await.status(),
        StatusCode::CONFLICT
    );

    let missing = test::TestRequest::get()
        .uri("/api/sandbox/runs/missing-task")
        .to_request();
    assert_eq!(
        test::call_service(&app, missing).await.status(),
        StatusCode::NOT_FOUND
    );
}
