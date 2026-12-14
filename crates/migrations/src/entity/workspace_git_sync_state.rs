use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// 每个工作区远端仓库最近一次同步状态。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "workspace_git_sync_states")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub system: String,
    pub repo: String,
    pub remote_main_sha: Option<String>,
    pub active_branch: Option<String>,
    pub active_branch_sha: Option<String>,
    pub last_successful_tag: Option<String>,
    pub status: String,
    pub error_message: Option<String>,
    pub last_synced_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
