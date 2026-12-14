//! 数据访问层总入口。
//!
//! 统一声明各表访问模块，并 re-export 常用实体与 CRUD 函数。

pub mod assist_task;
pub mod device;
pub mod pool;
pub mod release;
pub mod release_git_target;
pub mod release_restore;
pub mod rule_type;
pub mod sandbox;
pub mod workspace_git;

// 导出类型定义
pub use assist_task::{
    AssistTargetRule, AssistTask, AssistTaskStatus, AssistTaskType, NewAssistTask,
};
pub use device::{Device, DeviceStatus, NewDevice, UpdateDevice};
pub use release::{
    NewRelease, NewReleaseTarget, Release, ReleaseGroup, ReleaseStatus, ReleaseTarget,
    ReleaseTargetStatus, ReleaseTargetUpdate, create_release_targets,
    find_device_previous_success_version, find_due_release_targets,
    find_release_targets_by_release, find_running_release_ids, update_release_target,
};
pub use release_git_target::{
    ReleaseGitTarget, ReleaseGitTargetUpdate, begin_release_git_target, find_release_git_targets,
    record_draft_git_source, update_release_git_target,
};
pub use release_restore::{
    NewRestoreJob, ReleaseRestoreJob, RestoreJobCreateOutcome, RestoreJobStatus, RestoreJobUpdate,
    RestorePhase, claim_restore_job, create_restore_job, find_active_restore_job,
    find_restore_job_by_id, find_restore_job_by_target_release, find_restore_jobs_by_source,
    find_runnable_restore_jobs, release_restore_job_lock, update_restore_job,
};
pub use rule_type::RuleType;
pub use sandbox::{
    count_sandbox_runs_by_release, delete_sandbox_run_record, find_latest_sandbox_run,
    find_sandbox_run_by_task_id, insert_sandbox_run_record, list_sandbox_runs_by_release,
    update_sandbox_run_record,
};
pub use workspace_git::{
    WorkspaceGitSyncState, find_workspace_git_sync_states, record_workspace_git_sync_failure,
    record_workspace_git_sync_success, release_workspace_git_lock, renew_workspace_git_lock,
    try_acquire_workspace_git_lock,
};

// 导出 device 函数
pub use device::{
    create_device, delete_device, find_all_devices, find_device_by_id, find_devices_by_ids,
    find_devices_by_system, find_devices_page, update_device, update_device_health_error,
    update_device_runtime_state, update_device_status,
};

// 导出 release 函数
pub use release::{
    archive_extra_draft_releases, create_release, find_all_releases, find_latest_draft_release,
    find_latest_passed_release, find_latest_successful_release_by_group,
    find_previous_successful_release_by_group, find_release_by_id, find_releases_by_system,
    touch_release_as_draft, update_release_group, update_release_pipeline, update_release_status,
};

// 导出 assist_task 函数
pub use assist_task::{
    create_assist_task, find_active_assist_task_by_type, find_assist_task_by_id, list_assist_tasks,
    update_assist_task_reply, update_assist_task_status,
};

// 导出连接池管理函数
pub use pool::{DbPool, get_pool, init_pool, is_pool_initialized, try_get_pool};

// 重新导出 sql_query 和 sql_knowdb_list 从 util::knowledge
pub use crate::utils::{sql_knowdb_list, sql_query};
