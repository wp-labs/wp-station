use actix_web::{App, http::StatusCode, test};

#[actix_web::test]
async fn test_project_archive_api_exports_and_validates_upload_metadata() {
    crate::common::setup_db().await;
    let app = test::init_service(
        App::new()
            .service(wp_station::api::export_project_archive)
            .service(wp_station::api::import_project_archive),
    )
    .await;

    let export = test::TestRequest::get()
        .uri("/api/project/export/archive?system=wparse")
        .to_request();
    let response = test::call_service(&app, export).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/gzip")
    );
    let archive = test::read_body(response).await;
    assert_eq!(&archive[..2], &[0x1f, 0x8b]);

    let missing_system = test::TestRequest::get()
        .uri("/api/project/export/archive")
        .to_request();
    assert_eq!(
        test::call_service(&app, missing_system).await.status(),
        StatusCode::BAD_REQUEST
    );

    let missing_name = test::TestRequest::post()
        .uri("/api/project/import/archive?system=wparse")
        .set_payload("ignored because the name is missing")
        .to_request();
    assert_eq!(
        test::call_service(&app, missing_name).await.status(),
        StatusCode::BAD_REQUEST
    );

    let unsupported_archive_name = test::TestRequest::post()
        .uri("/api/project/import/archive?system=wparse")
        .insert_header(("x-file-name", "sample%20project.txt"))
        .set_payload("not a gzip archive")
        .to_request();
    assert_eq!(
        test::call_service(&app, unsupported_archive_name)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}
