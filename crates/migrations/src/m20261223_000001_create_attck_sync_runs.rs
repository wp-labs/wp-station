use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TABLE IF NOT EXISTS attck_sync_runs (\
                 id INTEGER PRIMARY KEY AUTOINCREMENT,\
                 status TEXT NOT NULL,\
                 stage TEXT NOT NULL,\
                 read_count INTEGER NOT NULL DEFAULT 0,\
                 invalid_count INTEGER NOT NULL DEFAULT 0,\
                 tactic_count INTEGER NOT NULL DEFAULT 0,\
                 technique_count INTEGER NOT NULL DEFAULT 0,\
                 revoked_count INTEGER NOT NULL DEFAULT 0,\
                 data_component_count INTEGER NOT NULL DEFAULT 0,\
                 version TEXT,\
                 error TEXT,\
                 started_at TEXT NOT NULL,\
                 finished_at TEXT)",
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_attck_sync_one_running \
                 ON attck_sync_runs(status) WHERE status='running'",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS attck_sync_runs")
            .await?;
        Ok(())
    }
}
