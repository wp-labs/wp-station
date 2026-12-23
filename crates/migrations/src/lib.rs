// WarpStation 数据库迁移和实体定义

pub use sea_orm_migration::prelude::*;

pub mod entity;
mod m20250101_000001_create_tables;
mod m20260917_000002_create_release_restore_jobs;
mod m20260920_000001_add_active_restore_system_index;
mod m20261014_000001_create_knowledge_sync_runs;
mod m20261116_000001_create_agent_sync_runs;
mod m20261208_000001_migrate_wfusion_workspace;
mod m20261208_000002_create_release_git_targets;
mod m20261208_000003_create_workspace_git_state;
mod m20261211_000001_remove_user_management;
mod m20261223_000001_create_attck_sync_runs;

pub use entity::*;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20250101_000001_create_tables::Migration),
            Box::new(m20260917_000002_create_release_restore_jobs::Migration),
            Box::new(m20260920_000001_add_active_restore_system_index::Migration),
            Box::new(m20261014_000001_create_knowledge_sync_runs::Migration),
            Box::new(m20261116_000001_create_agent_sync_runs::Migration),
            Box::new(m20261208_000001_migrate_wfusion_workspace::Migration),
            Box::new(m20261208_000002_create_release_git_targets::Migration),
            Box::new(m20261208_000003_create_workspace_git_state::Migration),
            Box::new(m20261211_000001_remove_user_management::Migration),
            Box::new(m20261223_000001_create_attck_sync_runs::Migration),
        ]
    }
}
