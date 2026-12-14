use sea_orm::Schema;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        if !manager.has_table("workspace_git_locks").await? {
            manager
                .create_table(
                    schema.create_table_from_entity(crate::entity::workspace_git_lock::Entity),
                )
                .await?;
        }
        if !manager.has_table("workspace_git_sync_states").await? {
            manager
                .create_table(
                    schema
                        .create_table_from_entity(crate::entity::workspace_git_sync_state::Entity),
                )
                .await?;
        }
        if !manager
            .has_index(
                "workspace_git_sync_states",
                "idx_workspace_git_sync_state_system_repo",
            )
            .await?
        {
            manager
                .create_index(
                    Index::create()
                        .name("idx_workspace_git_sync_state_system_repo")
                        .table(crate::entity::workspace_git_sync_state::Entity)
                        .col(crate::entity::workspace_git_sync_state::Column::System)
                        .col(crate::entity::workspace_git_sync_state::Column::Repo)
                        .unique()
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_table("workspace_git_sync_states").await? {
            manager
                .drop_table(
                    Table::drop()
                        .table(crate::entity::workspace_git_sync_state::Entity)
                        .to_owned(),
                )
                .await?;
        }
        if manager.has_table("workspace_git_locks").await? {
            manager
                .drop_table(
                    Table::drop()
                        .table(crate::entity::workspace_git_lock::Entity)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
