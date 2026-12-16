use crate::common::{rand_suffix, setup_db};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use wp_station::db::{
    DeviceStatus, NewDevice, NewRelease, ReleaseGroup, ReleaseStatus, create_device, create_release,
};
use wp_station::server::release::{
    ReleaseListQuery, get_release_detail_logic, list_releases_logic, publish_release_logic,
    validate_release_logic,
};
use wp_station::utils::SystemKind;
use wp_station::utils::pagination::PageQuery;
use wp_station_migrations::entity::release::{Column as ReleaseColumn, Entity as ReleaseEntity};

async fn cleanup_release(version: &str) {
    let pool = wp_station::db::get_pool();
    let _ = ReleaseEntity::delete_many()
        .filter(ReleaseColumn::Version.eq(version))
        .exec(pool.inner())
        .await;
}

#[tokio::test]
async fn test_release_logic_flow() {
    setup_db().await;
    let requested_pipeline = format!("pipeline-{}", rand_suffix());
    let version = format!("v1.0.{}-alpha", rand_suffix());

    let release_id = create_release(NewRelease {
        system: SystemKind::Wparse,
        version: version.clone(),
        release_group: "draft".to_string(),
        pipeline: Some(requested_pipeline),
        created_by: None,
        stages: None,
        status: Some(ReleaseStatus::WAIT),
    })
    .await
    .expect("seed release record");

    let detail = get_release_detail_logic(release_id)
        .await
        .expect("detail logic");
    assert_eq!(detail.version, version);

    let list_resp = list_releases_logic(ReleaseListQuery {
        system: SystemKind::Wparse,
        note: None,
        pipeline: None,
        version: Some(version.clone()),
        owner: None,
        created_by: None,
        status: Some("WAIT".to_string()),
        page: PageQuery {
            page: Some(1),
            page_size: Some(10),
        },
    })
    .await
    .expect("list releases logic");
    assert!(list_resp.items.iter().any(|r| r.id == release_id));

    let validate_resp = validate_release_logic(release_id)
        .await
        .expect("validate release logic");
    assert!(
        validate_resp.valid,
        "validation failed: {:?}",
        validate_resp.details
    );

    cleanup_release(&version).await;
}

async fn create_publish_test_release(system: SystemKind, status: ReleaseStatus) -> i32 {
    create_release(NewRelease {
        system,
        version: format!("publish-{}", rand_suffix()),
        release_group: "models".to_string(),
        pipeline: None,
        created_by: None,
        stages: None,
        status: Some(status),
    })
    .await
    .expect("create release for publish validation")
}

#[tokio::test]
async fn test_publish_rejects_an_empty_device_list_before_git_operations() {
    setup_db().await;
    let error = publish_release_logic(i32::MAX, ReleaseGroup::Models, Vec::new(), None, false)
        .await
        .err()
        .expect("empty target list should be rejected");

    assert!(error.to_string().contains("请至少选择一台目标设备"));
}

#[tokio::test]
async fn test_publish_rejects_releases_that_are_not_waiting() {
    setup_db().await;
    let release_id = create_publish_test_release(SystemKind::Wparse, ReleaseStatus::INIT).await;

    let error = publish_release_logic(release_id, ReleaseGroup::Models, vec![1], None, false)
        .await
        .err()
        .expect("INIT release should not be publishable");

    assert!(error.to_string().contains("不允许继续发布"));
}

#[tokio::test]
async fn test_publish_rejects_missing_target_devices_before_git_operations() {
    setup_db().await;
    let release_id = create_publish_test_release(SystemKind::Wparse, ReleaseStatus::WAIT).await;

    let error = publish_release_logic(
        release_id,
        ReleaseGroup::Models,
        vec![i32::MAX],
        None,
        false,
    )
    .await
    .err()
    .expect("missing target device should be rejected");

    assert!(error.to_string().contains("部分设备不存在或已被删除"));
}

#[tokio::test]
async fn test_publish_rejects_devices_from_another_system_before_git_operations() {
    setup_db().await;
    let release_id = create_publish_test_release(SystemKind::Wparse, ReleaseStatus::WAIT).await;
    let device_id = create_device(NewDevice {
        system: SystemKind::WfusionSec,
        name: Some(format!("publish-target-{}", rand_suffix())),
        ip: "127.0.0.1".to_string(),
        port: 22001,
        remark: None,
        token: "fixture-token".to_string(),
        status: Some(DeviceStatus::Inactive),
    })
    .await
    .expect("create target device");

    let error = publish_release_logic(
        release_id,
        ReleaseGroup::Models,
        vec![device_id],
        None,
        false,
    )
    .await
    .err()
    .expect("cross-system target should be rejected");

    assert!(error.to_string().contains("不能跨工作区"));
}
