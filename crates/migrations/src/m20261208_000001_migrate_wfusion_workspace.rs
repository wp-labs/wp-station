use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in ["devices", "releases", "release_restore_jobs"] {
            db.execute_unprepared(&format!(
                "UPDATE {table} SET system = 'wfusion-sec' WHERE system IN ('wfusion', 'wfusion_sec')"
            ))
            .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in ["devices", "releases", "release_restore_jobs"] {
            db.execute_unprepared(&format!(
                "UPDATE {table} SET system = 'wfusion' WHERE system = 'wfusion-sec'"
            ))
            .await?;
        }
        Ok(())
    }
}
