use actix_web::{App, http::StatusCode, test, web};
use wp_station::server::KnowledgeSyncState;

#[actix_web::test]
async fn test_knowledge_sync_api_handles_unconfigured_services_without_connections() {
    crate::common::setup_db().await;
    let state = KnowledgeSyncState::initialize(None).await;
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(state))
            .service(wp_station::api::get_knowledge_sync_status)
            .service(wp_station::api::list_asset_runs)
            .service(wp_station::api::list_geo_runs)
            .service(wp_station::api::list_intel_runs)
            .service(wp_station::api::list_attck_runs)
            .service(wp_station::api::list_agent_runs)
            .service(wp_station::api::clear_sync_runs)
            .service(wp_station::api::list_mmdb_files)
            .service(wp_station::api::start_geo_import)
            .service(wp_station::api::get_geo_import_run),
    )
    .await;

    let status = test::TestRequest::get()
        .uri("/api/knowledge-sync/status")
        .to_request();
    let response = test::call_service(&app, status).await;
    assert_eq!(response.status(), StatusCode::OK);
    let status: serde_json::Value = test::read_body_json(response).await;
    for service in ["asset", "geo", "intel", "attck", "agent"] {
        assert_eq!(status[service]["configured"], false);
    }

    let files = test::TestRequest::get()
        .uri("/api/knowledge-sync/mmdb-files")
        .to_request();
    let response = test::call_service(&app, files).await;
    assert_eq!(response.status(), StatusCode::OK);
    let files: serde_json::Value = test::read_body_json(response).await;
    assert_eq!(files, serde_json::json!([]));

    for uri in [
        "/api/knowledge-sync/asset-runs?limit=0",
        "/api/knowledge-sync/geo-runs?offset=-1",
        "/api/knowledge-sync/asset-runs?limit=1",
        "/api/knowledge-sync/geo-runs?limit=1",
        "/api/knowledge-sync/intel-runs?limit=1",
        "/api/knowledge-sync/attck-runs?limit=1",
        "/api/knowledge-sync/agent-runs?limit=1",
    ] {
        let request = test::TestRequest::get().uri(uri).to_request();
        assert_eq!(
            test::call_service(&app, request).await.status(),
            StatusCode::BAD_REQUEST,
            "unexpected status for {uri}"
        );
    }

    for kind in ["invalid", "asset"] {
        let request = test::TestRequest::delete()
            .uri(&format!("/api/knowledge-sync/runs/{kind}/history"))
            .to_request();
        assert_eq!(
            test::call_service(&app, request).await.status(),
            StatusCode::BAD_REQUEST
        );
    }

    let import = test::TestRequest::post()
        .uri("/api/knowledge-sync/geo-imports")
        .set_json(serde_json::json!({ "file_name": "fixture.mmdb" }))
        .to_request();
    assert_eq!(
        test::call_service(&app, import).await.status(),
        StatusCode::BAD_REQUEST
    );

    let run = test::TestRequest::get()
        .uri("/api/knowledge-sync/runs/1")
        .to_request();
    assert_eq!(
        test::call_service(&app, run).await.status(),
        StatusCode::BAD_REQUEST
    );
}
