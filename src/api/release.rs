//! 发布管理 API。
//!
//! 负责发布列表、详情、创建、校验、发布、差异、重试和回滚入口。
//! 双系统改造后，发布相关接口全部围绕显式 `system` 或发布记录上的 `system` 工作。

use actix_web::{HttpResponse, get, post, web};

use crate::db::{ReleaseGroup, find_release_by_id};
use crate::error::AppError;
use crate::server::{
    CreateReleaseRequest, ReleaseActionRequest, ReleaseListQuery, ReleaseTargetActionRequest,
    Setting, create_release_logic, get_release_detail_logic, get_release_diff_logic,
    get_workspace_git_sync_status, list_releases_logic, publish_release_logic,
    reconcile_release_workspace, resolve_release_conflict, retry_release_logic,
    rollback_release_logic, validate_release_logic,
};
use crate::utils::SystemKind;

#[derive(serde::Deserialize)]
pub struct ReconcileReleaseRequest {
    pub system: SystemKind,
}

#[derive(serde::Deserialize)]
pub struct GitSyncStatusQuery {
    pub system: SystemKind,
}

#[get("/api/releases/git-sync")]
/// 查询工作区各远端仓库最近一次同步状态。
pub async fn get_git_sync_status(
    query: web::Query<GitSyncStatusQuery>,
) -> Result<HttpResponse, AppError> {
    let states = get_workspace_git_sync_status(query.system).await?;
    Ok(HttpResponse::Ok().json(states))
}

#[derive(serde::Serialize)]
pub struct ReconcileReleaseResponse {
    pub success: bool,
    pub system: String,
    pub draft_version: Option<String>,
}

#[post("/api/releases/reconcile")]
/// 用户手动同步该工作区远端变更并准备草稿。
pub async fn reconcile_release_workspace_api(
    req: web::Json<ReconcileReleaseRequest>,
) -> Result<HttpResponse, AppError> {
    let system = req.system;
    let draft_version = match reconcile_release_workspace(system).await {
        Ok(version) => version,
        Err(error) => {
            if matches!(error, AppError::Conflict { .. } | AppError::Validation(_)) {
                return Err(error);
            }
            let setting = Setting::load();
            let detail = [
                setting.git_remote_url(SystemKind::Wparse, crate::utils::ProjectArea::Infra),
                setting.git_remote_url(SystemKind::Wparse, crate::utils::ProjectArea::Models),
                setting.git_remote_url(SystemKind::WfusionSec, crate::utils::ProjectArea::Models),
                setting.git_remote_url(SystemKind::WfusionOps, crate::utils::ProjectArea::Models),
            ]
            .into_iter()
            .filter(|url| !url.is_empty())
            .fold(error.to_string(), |detail, url| {
                detail.replace(url, "<配置的远端仓库>")
            });
            error!(
                "发布页面 Git 仓库同步失败: system={}, error={}",
                system.as_ref(),
                detail
            );
            return Err(AppError::git(
                "项目 Git 仓库同步失败，请检查本地仓库目录、远端地址、凭据和网络；详细原因请查看 Station 服务端日志",
            ));
        }
    };
    Ok(HttpResponse::Ok().json(ReconcileReleaseResponse {
        success: true,
        system: system.as_ref().to_string(),
        draft_version,
    }))
}

#[derive(serde::Deserialize)]
pub struct ResolveConflictRequest {
    pub system: SystemKind,
    pub choice: String,
}

#[post("/api/releases/{id}/resolve-conflict")]
pub async fn resolve_release_conflict_api(
    path: web::Path<ReleaseDetailPath>,
    req: web::Json<ResolveConflictRequest>,
) -> Result<HttpResponse, AppError> {
    let use_remote = match req.choice.as_str() {
        "remote" => true,
        "local" => false,
        _ => return Err(AppError::validation("请选择远端或本地配置")),
    };
    resolve_release_conflict(req.system, path.id, use_remote).await?;
    Ok(HttpResponse::Ok().json(serde_json::json!({ "success": true })))
}

/// 发布详情路径参数。
#[derive(serde::Deserialize)]
pub struct ReleaseDetailPath {
    pub id: i32,
}

#[derive(serde::Deserialize)]
pub struct ReleaseSystemQuery {
    pub system: Option<SystemKind>,
}

/// 发布动作路径参数。
#[derive(serde::Deserialize)]
pub struct ReleaseActionPath {
    pub id: i32,
}

/// 发布差异查询参数。
#[derive(serde::Deserialize)]
pub struct ReleaseDiffQuery {
    pub system: Option<SystemKind>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: usize,
}

#[get("/api/releases")]
/// 发布管理：获取发布版本列表。
pub async fn list_releases(query: web::Query<ReleaseListQuery>) -> Result<HttpResponse, AppError> {
    let resp = list_releases_logic(query.into_inner()).await?;

    Ok(HttpResponse::Ok().json(resp))
}

#[get("/api/releases/{id}")]
/// 发布管理：获取发布版本详情。
pub async fn get_release_detail(
    path: web::Path<ReleaseDetailPath>,
    query: web::Query<ReleaseSystemQuery>,
) -> Result<HttpResponse, AppError> {
    ensure_release_system(path.id, query.system).await?;
    let resp = get_release_detail_logic(path.id).await?;

    Ok(HttpResponse::Ok().json(resp))
}

#[post("/api/releases")]
/// 发布管理：创建发布版本。
pub async fn create_release(
    req: web::Json<CreateReleaseRequest>,
) -> Result<HttpResponse, AppError> {
    // 新建发布时必须显式绑定 system，避免再依赖默认 wparse。
    let resp = create_release_logic(req.system, req.pipeline.clone(), req.note.clone()).await?;

    Ok(HttpResponse::Ok().json(resp))
}

#[post("/api/releases/{id}/validate")]
/// 发布管理：校验发布版本。
pub async fn validate_release(
    path: web::Path<ReleaseActionPath>,
    _req: web::Json<ReleaseActionRequest>,
) -> Result<HttpResponse, AppError> {
    let resp = validate_release_logic(path.id).await?;

    Ok(HttpResponse::Ok().json(resp))
}

#[post("/api/releases/{id}/publish")]
/// 发布管理：执行发布。
pub async fn publish_release(
    path: web::Path<ReleaseActionPath>,
    req: web::Json<ReleaseActionRequest>,
) -> Result<HttpResponse, AppError> {
    let full_publish = req.full_publish.unwrap_or(false);
    let release_group = req.release_group.unwrap_or(ReleaseGroup::Models);
    let device_ids = req.device_ids.clone().unwrap_or_default();
    let note = req.note.clone();

    // 具体发布分发由 server 层根据发布记录中的 system 决定。
    let resp =
        publish_release_logic(path.id, release_group, device_ids, note, full_publish).await?;

    Ok(HttpResponse::Ok().json(resp))
}

#[get("/api/releases/{id}/diff")]
/// 发布管理：获取版本差异。
pub async fn get_release_diff(
    path: web::Path<ReleaseDetailPath>,
    query: web::Query<ReleaseDiffQuery>,
) -> Result<HttpResponse, AppError> {
    let query = query.into_inner();
    ensure_release_system(path.id, query.system).await?;
    let resp = get_release_diff_logic(path.id, query.offset, query.limit).await?;

    Ok(HttpResponse::Ok().json(resp))
}

async fn ensure_release_system(id: i32, requested: Option<SystemKind>) -> Result<(), AppError> {
    let Some(requested) = requested else {
        return Ok(());
    };
    let release = find_release_by_id(id)
        .await?
        .ok_or_else(|| AppError::NotFound("发布记录不存在".to_string()))?;
    if release.system != requested.as_ref() {
        return Err(AppError::NotFound("当前工作区没有这条发布记录".to_string()));
    }
    Ok(())
}

#[post("/api/releases/{id}/retry")]
/// 发布管理：重试失败设备。
pub async fn retry_release(
    path: web::Path<ReleaseActionPath>,
    req: web::Json<ReleaseTargetActionRequest>,
) -> Result<HttpResponse, AppError> {
    let resp = retry_release_logic(path.id, req.into_inner()).await?;

    Ok(HttpResponse::Ok().json(resp))
}

#[post("/api/releases/{id}/rollback")]
/// 发布管理：回滚到上一版本。
pub async fn rollback_release(
    path: web::Path<ReleaseActionPath>,
    req: web::Json<ReleaseTargetActionRequest>,
) -> Result<HttpResponse, AppError> {
    let resp = rollback_release_logic(path.id, req.into_inner()).await?;

    Ok(HttpResponse::Ok().json(resp))
}
