use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// 跨 Station 进程的工作区 Git 操作租约。
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "workspace_git_locks")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub system: String,
    pub owner: Option<String>,
    pub lease_expires_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
