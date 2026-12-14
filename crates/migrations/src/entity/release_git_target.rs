use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// 发布版本在各 Git 仓库中的推进状态。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "release_git_targets")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub release_id: i32,
    pub system: String,
    pub repo: String,
    pub version: String,
    pub phase: String,
    pub base_main_sha: Option<String>,
    pub branch_sha: Option<String>,
    pub final_main_sha: Option<String>,
    pub tag_sha: Option<String>,
    pub attempt_no: i32,
    pub error_message: Option<String>,
    pub started_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    pub completed_at: Option<DateTimeUtc>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
