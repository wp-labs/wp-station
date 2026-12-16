use crate::common::{rand_suffix, setup_db};
use actix_web::{App, http::StatusCode, test};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use wp_station::db::{NewRelease, ReleaseStatus, create_release};
use wp_station::utils::SystemKind;
use wp_station_migrations::entity::release::{Column as ReleaseColumn, Entity as ReleaseEntity};

async fn cleanup_release(version: &str) {
    let pool = wp_station::db::get_pool();
    let _ = ReleaseEntity::delete_many()
        .filter(ReleaseColumn::Version.eq(version))
        .exec(pool.inner())
        .await;
}

#[actix_web::test]
async fn test_release_api_end_to_end_flow() {
    setup_db().await;
    let version = format!("v1.0.{}-alpha", rand_suffix());
    let release_id = create_release(NewRelease {
        system: SystemKind::Wparse,
        version: version.clone(),
        release_group: "draft".to_string(),
        pipeline: Some(format!("pipeline-{}", rand_suffix())),
        created_by: None,
        stages: None,
        status: Some(ReleaseStatus::WAIT),
    })
    .await
    .expect("seed release record");

    let app = test::init_service(
        App::new()
            .service(wp_station::api::list_releases)
            .service(wp_station::api::get_release_detail)
            .service(wp_station::api::validate_release),
    )
    .await;

    let detail_req = test::TestRequest::get()
        .uri(&format!("/api/releases/{release_id}"))
        .to_request();
    let detail_resp = test::call_service(&app, detail_req).await;
    assert_eq!(detail_resp.status(), StatusCode::OK);
    let detail_payload: serde_json::Value = test::read_body_json(detail_resp).await;
    assert_eq!(detail_payload["version"], version);

    let list_uri = format!(
        "/api/releases?system=wparse&page=1&page_size=5&version={}",
        version
    );
    let list_req = test::TestRequest::get().uri(&list_uri).to_request();
    let list_resp = test::call_service(&app, list_req).await;
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_body: serde_json::Value = test::read_body_json(list_resp).await;
    assert!(
        list_body["items"]
            .as_array()
            .unwrap_or(&Vec::new())
            .iter()
            .any(|item| item["id"].as_i64() == Some(release_id as i64))
    );

    let validate_req = test::TestRequest::post()
        .uri(&format!("/api/releases/{release_id}/validate"))
        .set_json(serde_json::json!({ "rule_type": null }))
        .to_request();
    let validate_resp = test::call_service(&app, validate_req).await;
    assert_eq!(validate_resp.status(), StatusCode::OK);
    cleanup_release(&version).await;
}

#[actix_web::test]
async fn test_release_detail_rejects_other_system() {
    setup_db().await;
    let version = format!("v1.0.{}-alpha", rand_suffix());
    let id = create_release(NewRelease {
        system: SystemKind::Wparse,
        version: version.clone(),
        release_group: "draft".to_string(),
        pipeline: Some(format!("pipeline-{}", rand_suffix())),
        created_by: None,
        stages: None,
        status: Some(ReleaseStatus::WAIT),
    })
    .await
    .expect("seed release record");
    let app = test::init_service(
        App::new()
            .service(wp_station::api::get_release_detail)
            .service(wp_station::api::get_release_diff),
    )
    .await;

    for suffix in ["", "/diff"] {
        let request = test::TestRequest::get()
            .uri(&format!(
                "/api/releases/{}{}?system=wfusion-ops",
                id, suffix
            ))
            .to_request();
        assert_eq!(
            test::call_service(&app, request).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    let detail = test::TestRequest::get()
        .uri(&format!("/api/releases/{id}?system=wparse"))
        .to_request();
    let detail_response = test::call_service(&app, detail).await;
    assert_eq!(detail_response.status(), StatusCode::OK);
    cleanup_release(&version).await;
}
