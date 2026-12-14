//! Station 使用的 Git transport 与本地仓库操作。
#[path = "git/client.rs"]
pub mod client;
#[path = "git/local_repo.rs"]
pub mod local_repo;
#[path = "git/repository.rs"]
mod repository;
#[path = "git/types.rs"]
pub mod types;
#[path = "git/util.rs"]
mod utils;

// 重新导出核心类型（仅新接口）
pub use client::GitClient;
pub use local_repo::{
    CommitInfo, DiffResult, DiffResultWithFiles, DiffStats, FileDiffInfo, LocalRepository,
};
pub use types::{FileStatus, GitConfig, GitError};
