use sea_orm::Schema;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        if !manager.has_table("release_git_targets").await? {
            manager
                .create_table(
                    schema.create_table_from_entity(crate::entity::release_git_target::Entity),
                )
                .await?;
        }
        if !manager
            .has_index(
                "release_git_targets",
                "idx_release_git_targets_release_repo",
            )
            .await?
        {
            manager
                .create_index(
                    Index::create()
                        .name("idx_release_git_targets_release_repo")
                        .table(crate::entity::release_git_target::Entity)
                        .col(crate::entity::release_git_target::Column::ReleaseId)
                        .col(crate::entity::release_git_target::Column::Repo)
                        .unique()
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_table("release_git_targets").await? {
            manager
                .drop_table(
                    Table::drop()
                        .table(crate::entity::release_git_target::Entity)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
