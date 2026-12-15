use crate::types::{FileStatus, GitError};
use crate::types::{DEFAULT_BRANCH, DEFAULT_ORIGIN};
use crate::utils::{configure_ssh_callbacks_with_key, ensure_ssh_url};
use crate::{DiffResultWithFiles, DiffStats, FileDiffInfo};
use git2::{Commit, ObjectType, Oid, Repository, Signature, Sort, StatusOptions};
use std::path::{Path, PathBuf};
use std::{cell::RefCell, rc::Rc};

enum AuthConfig {
    UserPassword {
        username: String,
        password: String,
    },
    DeployKey {
        private_key: String,
        passphrase: Option<String>,
    },
}

#[cfg(test)]
mod merge_check_tests {
    use super::GitRepository;
    use std::path::Path;
    use std::process::Command;

    #[test]
    fn git_transports_support_private_remote_urls() {
        let version = git2::Version::get();
        assert!(version.https(), "libgit2 must support HTTPS remotes");
        assert!(version.ssh(), "libgit2 must support SSH remotes");
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn deleted_remote_tag_does_not_block_reuse_of_local_tag_name() {
        let dir = tempfile::tempdir().unwrap();
        let remote = dir.path().join("remote.git");
        let local = dir.path().join("local");
        std::fs::create_dir(&local).unwrap();
        git(dir.path(), &["init", "--bare", remote.to_str().unwrap()]);
        git(&local, &["init", "-b", "main"]);
        git(&local, &["config", "user.name", "Station Test"]);
        git(&local, &["config", "user.email", "station@test.local"]);
        std::fs::write(local.join("config.toml"), "value = 1\n").unwrap();
        git(&local, &["add", "."]);
        git(&local, &["commit", "-m", "base"]);
        git(
            &local,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&local, &["push", "origin", "main"]);
        git(&local, &["tag", "v1.0.1"]);
        git(&local, &["push", "origin", "v1.0.1"]);

        let repo = GitRepository::new_with_username_password(
            Some("main".to_string()),
            local.clone(),
            "test".to_string(),
            String::new(),
        )
        .unwrap();
        assert!(repo.sync_remote_tag("v1.0.1").unwrap());
        git(&local, &["push", "origin", ":refs/tags/v1.0.1"]);
        assert!(!repo.sync_remote_tag("v1.0.1").unwrap());
        assert!(repo.raw_repo().find_reference("refs/tags/v1.0.1").is_err());
    }

    #[test]
    fn pushed_refs_are_confirmed_on_remote() {
        let dir = tempfile::tempdir().unwrap();
        let remote = dir.path().join("remote.git");
        let local = dir.path().join("local");
        std::fs::create_dir(&local).unwrap();
        git(dir.path(), &["init", "--bare", remote.to_str().unwrap()]);
        git(&local, &["init", "-b", "main"]);
        git(&local, &["config", "user.name", "Station Test"]);
        git(&local, &["config", "user.email", "station@test.local"]);
        std::fs::write(local.join("config.toml"), "value = 1\n").unwrap();
        git(&local, &["add", "."]);
        git(&local, &["commit", "-m", "base"]);
        git(
            &local,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&local, &["tag", "v1.0.1"]);

        let repo = GitRepository::new_with_username_password(
            Some("main".to_string()),
            local,
            "test".to_string(),
            String::new(),
        )
        .unwrap();
        repo.push_main().unwrap();
        repo.push_tag("v1.0.1").unwrap();
        let remote_repo = git2::Repository::open_bare(remote).unwrap();
        assert!(remote_repo.find_reference("refs/heads/main").is_ok());
        assert!(remote_repo.find_reference("refs/tags/v1.0.1").is_ok());
    }

    #[test]
    fn diff_ignores_line_ending_changes() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        git(dir.path(), &["config", "user.name", "Station Test"]);
        git(dir.path(), &["config", "user.email", "station@test.local"]);
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "version = 1\n[models]\nwpl = \"old\"\noml = \"old\"\n[other]\nvalue = 1\n",
        )
        .unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "before"]);
        let before = git_output(dir.path(), &["rev-parse", "HEAD"]);
        std::fs::write(
            &path,
            "version = 1\r\n[models]\r\nwpl = \"new\"\r\noml = \"new\"\r\n[other]\r\nvalue = 1\r\n",
        )
        .unwrap();
        git(dir.path(), &["commit", "-am", "after"]);
        let after = git_output(dir.path(), &["rev-parse", "HEAD"]);

        let repo = GitRepository::new_with_username_password(
            Some("main".to_string()),
            dir.path().to_path_buf(),
            "test".to_string(),
            String::new(),
        )
        .unwrap();
        let diff = repo.diff_commit_trees(Some(&before), &after).unwrap();
        assert_eq!(diff.stats.insertions, 2);
        assert_eq!(diff.stats.deletions, 2);
        assert_eq!(diff.files.len(), 1);
        assert!(!diff.files[0].diff_text.contains("-version = 1"));
    }

    #[test]
    fn diff_omits_file_changed_only_by_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        git(dir.path(), &["config", "user.name", "Station Test"]);
        git(dir.path(), &["config", "user.email", "station@test.local"]);
        let path = dir.path().join("adm.oml");
        std::fs::write(&path, "name : sample\nrule : sample\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "before"]);
        let before = git_output(dir.path(), &["rev-parse", "HEAD"]);
        std::fs::write(&path, "name : sample\r\nrule : sample\r\n").unwrap();
        git(dir.path(), &["commit", "-am", "after"]);
        let after = git_output(dir.path(), &["rev-parse", "HEAD"]);
        let repo = GitRepository::new_with_username_password(
            Some("main".to_string()),
            dir.path().to_path_buf(),
            "test".to_string(),
            String::new(),
        )
        .unwrap();
        let diff = repo.diff_commit_trees(Some(&before), &after).unwrap();
        assert!(diff.files.is_empty());
        assert_eq!(diff.stats.files_changed, 0);
    }

    fn git_output(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    #[test]
    fn conflicting_draft_does_not_move_branch() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        git(dir.path(), &["config", "user.name", "Station Test"]);
        git(dir.path(), &["config", "user.email", "station@test.local"]);
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "value = 1\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "base"]);
        git(dir.path(), &["checkout", "-b", "v1.0.1"]);
        std::fs::write(&file, "value = 2\n").unwrap();
        git(dir.path(), &["commit", "-am", "draft"]);
        git(dir.path(), &["checkout", "main"]);
        std::fs::write(&file, "value = 3\n").unwrap();
        git(dir.path(), &["commit", "-am", "remote"]);

        let client = GitRepository::new_with_username_password(
            Some("main".to_string()),
            dir.path().to_path_buf(),
            "test".to_string(),
            String::new(),
        )
        .unwrap();
        let before = client
            .raw_repo()
            .revparse_single("refs/heads/v1.0.1")
            .unwrap()
            .id();
        assert!(client.check_version_branch_merge("v1.0.1").is_err());
        let after = client
            .raw_repo()
            .revparse_single("refs/heads/v1.0.1")
            .unwrap()
            .id();
        assert_eq!(before, after);
    }

    #[test]
    fn deployed_files_advance_only_when_promoted() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        git(dir.path(), &["config", "user.name", "Station Test"]);
        git(dir.path(), &["config", "user.email", "station@test.local"]);
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "value = 1\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "deployed"]);
        git(dir.path(), &["branch", "station-deployed"]);
        std::fs::write(&file, "value = 2\n").unwrap();
        git(dir.path(), &["commit", "-am", "remote candidate"]);
        let candidate = git2::Repository::open(dir.path())
            .unwrap()
            .head()
            .unwrap()
            .target()
            .unwrap()
            .to_string();
        git(dir.path(), &["checkout", "station-deployed"]);
        let client = GitRepository::new_with_username_password(
            Some("main".to_string()),
            dir.path().to_path_buf(),
            "test".to_string(),
            String::new(),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "value = 1\n");
        client.checkout_deployed_commit(&candidate).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "value = 2\n");
    }
}

/// Git仓库操作的主结构体，封装了git2库的核心功能
///
/// 此结构体仅作为内部实现细节使用，外部推荐通过 LocalRepository 进行操作。
#[doc(hidden)]
pub struct GitRepository {
    pub repo: Repository,
    pub branch: String,
    pub local_path: PathBuf,
    auth: AuthConfig,
    author_name: String,
    author_email: String,
}

impl GitRepository {
    fn should_ignore_repo_path(path: &Path) -> bool {
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.eq_ignore_ascii_case("README.md"))
            .unwrap_or(false)
        {
            return true;
        }

        path.components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .map(|name| name == ".run")
                .unwrap_or(false)
        })
    }

    /// 创建一个新的GitRepository实例，使用用户名密码认证
    ///
    /// # 参数
    /// * `branch` - 分支名
    /// * `local_path` - 本地仓库路径
    /// * `user_name` - 用户名
    /// * `password` - 密码
    ///
    /// # 返回值
    /// * `Ok(Self)` - 成功初始化仓库时返回GitRepository实例
    /// * `Err(GitError)` - 初始化失败时返回错误
    pub fn new_with_username_password(
        branch: Option<String>,
        local_path: PathBuf,
        user_name: String,
        password: String,
    ) -> Result<Self, GitError> {
        let repo = Repository::open(local_path.as_path())
            .map_err(|e| GitError::InvalidOperation(e.to_string()))?;
        let author_name = user_name.clone();
        let author_email = format!("{}@localhost", user_name);
        Ok(Self {
            repo,
            branch: branch.unwrap_or(DEFAULT_BRANCH.to_string()),
            local_path,
            auth: AuthConfig::UserPassword {
                username: user_name,
                password,
            },
            author_name,
            author_email,
        })
    }

    /// 创建一个新的GitRepository实例
    ///
    /// # 参数
    /// * `branch` - 分支名
    /// * `local_path` - 本地仓库路径
    /// * `user_name` - 用户名（可选，用于设置 Git 作者信息）
    /// * `deploy_key` - 部署密钥
    ///
    /// # 返回值
    /// * `Ok(Self)` - 成功初始化仓库时返回GitRepository实例
    /// * `Err(GitError)` - 初始化失败时返回错误
    pub fn new_with_deploykey(
        branch: Option<String>,
        local_path: PathBuf,
        user_name: Option<String>,
        deploy_key: String,
    ) -> Result<Self, GitError> {
        // 确认远程地址为 SSH 方案，否则 deploy key 无法认证。
        if deploy_key.is_empty() {
            return Err(GitError::Auth("部署密钥不能为空".to_string()));
        }

        let repo = Repository::open(local_path.as_path())
            .map_err(|e| GitError::InvalidOperation(e.to_string()))?;
        let (author_name, author_email) = match &user_name {
            Some(name) => (name.clone(), format!("{}@localhost", name)),
            None => ("git".to_string(), "git@localhost".to_string()),
        };
        Ok(Self {
            repo,
            branch: branch.unwrap_or(DEFAULT_BRANCH.to_string()),
            local_path,
            auth: AuthConfig::DeployKey {
                private_key: deploy_key,
                passphrase: None,
            },
            author_name,
            author_email,
        })
    }

    /// 获取底层git2仓库引用
    ///
    /// # 返回值
    /// 返回git2::Repository类型的不可变引用，用于高级操作
    pub fn raw_repo(&self) -> &Repository {
        &self.repo
    }
}

impl GitRepository {
    /// 添加远程仓库
    /// 目前只支持 SSH 地址
    /// # 参数
    /// * `remote_name` - 远程仓库名称（如 "origin"）
    /// * `url` - 远程仓库URL
    ///
    /// # 返回值
    /// * `Ok(())` - 成功添加远程仓库
    /// * `Err(GitError)` - 添加失败时返回错误
    pub fn add_remote(&self, remote_name: &str, url: &str) -> Result<(), GitError> {
        // 验证URL是否为SSH格式
        ensure_ssh_url(url)?;
        self.raw_repo().remote(remote_name, url)?;
        Ok(())
    }

    /// 添加文件到暂存区
    ///
    /// # 参数
    /// * `path` - 要添加到暂存区的文件路径
    ///
    /// # 返回值
    /// * `Ok(())` - 成功添加文件到暂存区
    /// * `Err(GitError)` - 添加失败时返回错误
    pub fn add(&self, path: &Path) -> Result<(), GitError> {
        // 获取索引并添加文件
        let mut index = self.raw_repo().index()?;

        index.add_path(path)?;

        index.write()?;
        Ok(())
    }

    /// 添加所有未跟踪和修改的文件到暂存区（相当于git add .）
    ///
    /// # 返回值
    /// * `Ok(())` - 成功添加所有文件到暂存区
    /// * `Err(GitError)` - 添加失败时返回错误
    pub fn add_all(&self) -> Result<(), GitError> {
        // 获取索引
        let mut index = self.raw_repo().index()?;
        let mut filter = |path: &Path, _matched: &[u8]| {
            if Self::should_ignore_repo_path(path) {
                1
            } else {
                0
            }
        };

        // 先添加新增/修改文件，再同步已跟踪文件的删除状态，效果等价于 `git add -A`。
        index.add_all(["*"], git2::IndexAddOption::DEFAULT, Some(&mut filter))?;
        index.update_all(["*"], Some(&mut filter))?;

        // 写入索引
        index.write()?;
        Ok(())
    }

    /// 提交更改
    ///
    /// # 参数
    /// * `message` - 提交信息
    ///
    /// # 返回值
    /// * `Ok(Oid)` - 成功提交时返回新提交的OID
    /// * `Err(GitError)` - 提交失败时返回错误
    pub fn commit(&self, message: &str) -> Result<Oid, GitError> {
        // 获取HEAD引用
        let head = self.raw_repo().head()?;
        // 获取当前分支的引用
        let tree_id = self.raw_repo().index()?.write_tree()?;
        let tree = self.raw_repo().find_tree(tree_id)?;

        // 确定parent commits
        let parents = if head.name().is_ok() {
            vec![head.peel_to_commit()?]
        } else {
            Vec::new()
        };

        let signature = self.signature()?;

        // 执行提交
        self.raw_repo().commit(
            Some("HEAD"),                        // 引用名称
            &signature,                          // 作者
            &signature,                          // 提交者
            message,                             // 提交信息
            &tree,                               // 树对象
            &parents.iter().collect::<Vec<_>>(), // 父提交
        )?;

        // 重新获取刚刚创建的提交 OID
        Ok(self.raw_repo().head()?.peel_to_commit()?.id())
    }

    /// 从远程仓库拉取更新
    /// 默认拉取 DEFAULT_BRANCH 分支
    ///
    /// # 返回值
    /// * `Ok(())` - 成功拉取
    /// * `Err(GitError)` - 拉取失败时返回错误
    pub fn pull(&self) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;

        // 配置认证回调
        let callbacks = self.configure_remote_callbacks()?;

        let mut fetch_options = git2::FetchOptions::new();
        fetch_options.remote_callbacks(callbacks);

        // 拉取远程分支
        remote.fetch(&[DEFAULT_BRANCH], Some(&mut fetch_options), None)?;

        // 获取 FETCH_HEAD
        let fetch_head = self.raw_repo().find_reference("FETCH_HEAD")?;
        let fetch_commit = self.raw_repo().reference_to_annotated_commit(&fetch_head)?;

        // 执行合并分析
        let (merge_analysis, _) = self.raw_repo().merge_analysis(&[&fetch_commit])?;

        // 处理合并分析结果
        match merge_analysis {
            // 快进合并
            analysis if analysis.is_fast_forward() => {
                let refname = format!("refs/heads/{}", DEFAULT_BRANCH);
                let mut reference = self.raw_repo().find_reference(&refname)?;
                reference.set_target(fetch_commit.id(), "Fast-Forward")?;
                self.raw_repo().set_head(&refname)?;
                self.raw_repo()
                    .checkout_head(Some(git2::build::CheckoutBuilder::default().force()))?;
            }
            // 需要正常合并
            analysis if analysis.is_normal() => {
                return Err(GitError::InvalidOperation("需要手动合并".to_string()));
            }
            // 其他情况（如已经是最新的）无需特殊处理
            _ => {}
        }

        Ok(())
    }

    /// 拉取远端全部标签，不改变当前分支指向和工作区内容。
    pub fn fetch_tags(&self) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;
        let callbacks = self.configure_remote_callbacks()?;
        let mut fetch_options = git2::FetchOptions::new();
        fetch_options.remote_callbacks(callbacks);
        remote.fetch(&["refs/tags/*:refs/tags/*"], Some(&mut fetch_options), None)?;
        Ok(())
    }

    /// 推送到远程仓库
    ///
    /// # 参数
    /// * `remote_name` - 远程仓库名称（如 "origin"）
    /// * `branch` - 要推送的分支名称
    ///
    /// # 返回值
    /// * `Ok(())` - 成功推送
    /// * `Err(GitError)` - 推送失败时返回错误
    pub fn push(&self) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;

        let callbacks = self.configure_remote_callbacks()?;

        let mut push_options = git2::PushOptions::new();
        push_options.remote_callbacks(callbacks);

        // 推送到远程分支
        let refspec = format!(
            "refs/heads/{}:refs/heads/{}",
            DEFAULT_BRANCH, DEFAULT_BRANCH
        );
        remote.push(&[&refspec], Some(&mut push_options))?;

        Ok(())
    }

    /// 强制推送到远程仓库
    ///
    /// 警告：强制推送会覆盖远程分支的历史记录，可能导致团队协作问题。
    /// 请谨慎使用此方法，确保您知道自己在做什么。
    ///
    /// # 参数
    /// * 无参数，使用默认的远程仓库和分支
    ///
    /// # 返回值
    /// * `Ok(())` - 成功强制推送
    /// * `Err(GitError)` - 推送失败时返回错误
    pub fn force_push(&self) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;

        let callbacks = self.configure_remote_callbacks()?;

        let mut push_options = git2::PushOptions::new();
        push_options.remote_callbacks(callbacks);

        // 强制推送：在refspec前添加'+'符号
        let refspec = format!(
            "+refs/heads/{}:refs/heads/{}",
            DEFAULT_BRANCH, DEFAULT_BRANCH
        );
        remote.push(&[&refspec], Some(&mut push_options))?;

        Ok(())
    }

    /// 获取工作目录的状态
    ///
    /// # 返回值
    /// * `Ok(Vec<FileStatus>)` - 成功获取状态时返回文件状态列表
    /// * `Err(GitError)` - 获取状态失败时返回错误
    pub fn status(&self) -> Result<Vec<FileStatus>, GitError> {
        let mut opts = StatusOptions::new();
        opts.show(git2::StatusShow::IndexAndWorkdir)
            .include_untracked(true)
            .recurse_untracked_dirs(true);

        let statuses = self.raw_repo().statuses(Some(&mut opts))?;

        let mut result = Vec::new();
        for entry in statuses.iter() {
            if let Ok(path) = entry.path() {
                let path = Path::new(path);
                if Self::should_ignore_repo_path(path) {
                    continue;
                }
                result.push(FileStatus {
                    path: path.to_string_lossy().to_string(),
                    status: entry.status(),
                });
            }
        }

        Ok(result)
    }

    /// 配置远程操作的认证回调
    ///
    /// # 返回值
    /// * `Ok(RemoteCallbacks)` - 成功配置的认证回调
    /// * `Err(GitError)` - 配置失败时返回错误
    pub fn configure_remote_callbacks(&self) -> Result<git2::RemoteCallbacks<'_>, GitError> {
        let mut callbacks = git2::RemoteCallbacks::new();

        match &self.auth {
            AuthConfig::DeployKey {
                private_key,
                passphrase,
            } => {
                configure_ssh_callbacks_with_key(
                    &mut callbacks,
                    private_key.clone(),
                    passphrase.as_deref(),
                );
                Ok(callbacks)
            }
            AuthConfig::UserPassword { username, password } => {
                callbacks.credentials(move |_url, username_from_url, allowed| {
                    if allowed.contains(git2::CredentialType::USER_PASS_PLAINTEXT)
                        && !username.is_empty()
                        && !password.is_empty()
                    {
                        git2::Cred::userpass_plaintext(
                            username_from_url.unwrap_or(username),
                            password.as_str(),
                        )
                    } else if allowed.contains(git2::CredentialType::SSH_KEY) {
                        git2::Cred::ssh_key_from_agent(username_from_url.unwrap_or("git"))
                    } else {
                        git2::Cred::default()
                    }
                });
                Ok(callbacks)
            }
        }
    }

    /// 拉取远程 main、所有版本分支和 tags，但不自动改写本地工作区。
    pub fn fetch_all(&self) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;
        let callbacks = self.configure_remote_callbacks()?;
        let mut options = git2::FetchOptions::new();
        options.remote_callbacks(callbacks);
        remote.fetch(
            &[
                "+refs/heads/*:refs/remotes/origin/*",
                "+refs/tags/*:refs/tags/*",
            ],
            Some(&mut options),
            None,
        )?;
        Ok(())
    }

    /// 以远端引用为准检查发布标签，并清除远端已删除的本地缓存标签。
    pub fn sync_remote_tag(&self, name: &str) -> Result<bool, GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;
        let callbacks = self.configure_remote_callbacks()?;
        let connection = remote.connect_auth(git2::Direction::Fetch, Some(callbacks), None)?;
        let reference = format!("refs/tags/{name}");
        let exists = connection
            .list()?
            .iter()
            .any(|head| head.name() == reference);
        drop(connection);
        if !exists {
            if let Ok(mut local) = self.raw_repo().find_reference(&reference) {
                local.delete()?;
            }
        }
        Ok(exists)
    }

    /// 确保本地 main 只快进到远端 main；远端改写或本地分叉时停止并报告。
    pub fn fast_forward_main_from_origin(&self) -> Result<(), GitError> {
        let branch = &self.branch;
        let remote_ref = format!("refs/remotes/origin/{branch}");
        let local_ref_name = format!("refs/heads/{branch}");
        let remote_main = self
            .raw_repo()
            .find_reference(&remote_ref)?
            .peel_to_commit()?;
        let mut local_ref = match self.raw_repo().find_reference(&local_ref_name) {
            Ok(reference) => reference,
            Err(_) => self.raw_repo().reference(
                &local_ref_name,
                remote_main.id(),
                true,
                "Create main from origin/main",
            )?,
        };
        let local_main = local_ref.peel_to_commit()?;
        if local_main.id() == remote_main.id() {
            return Ok(());
        }
        if self
            .raw_repo()
            .graph_descendant_of(remote_main.id(), local_main.id())?
        {
            self.advance_branch(
                &mut local_ref,
                remote_main.id(),
                "Fast-forward main from origin",
            )?;
            return Ok(());
        }
        // 发布推进到远端失败后，本地 main 会领先 origin/main；保留这个提交以便重试，
        // 只有双方真正分叉时才中止，不能把可恢复的本地 ahead 状态误判为冲突。
        if self
            .raw_repo()
            .graph_descendant_of(local_main.id(), remote_main.id())?
        {
            return Ok(());
        }
        Err(GitError::InvalidOperation(format!(
            "本地目标分支 {branch} 与远端已分叉，自动同步已停止"
        )))
    }

    /// 第一次切换到独立远端仓库时，让其 main 成为本地 main 的新历史基点。
    pub fn reset_main_to_origin(&self) -> Result<(), GitError> {
        let branch = &self.branch;
        let remote_ref = format!("refs/remotes/origin/{branch}");
        let local_ref_name = format!("refs/heads/{branch}");
        let remote_main = self
            .raw_repo()
            .find_reference(&remote_ref)?
            .peel_to_commit()?;
        let mut local_main = match self.raw_repo().find_reference(&local_ref_name) {
            Ok(reference) => reference,
            Err(_) => self.raw_repo().reference(
                &local_ref_name,
                remote_main.id(),
                true,
                "Reset main to new origin",
            )?,
        };
        local_main.set_target(remote_main.id(), "Use newly configured origin/main")?;
        self.raw_repo().set_head(&local_ref_name)?;
        let mut checkout = git2::build::CheckoutBuilder::new();
        checkout.force();
        self.raw_repo()
            .checkout_tree(remote_main.as_object(), Some(&mut checkout))?;
        Ok(())
    }

    /// 首次切换远端时丢弃旧远端的跟踪引用、tags 和版本分支。
    ///
    /// Station 不继承旧 Gitea 的历史；清理这些本地引用可避免旧 tag 被误当成
    /// 当前远端的成功基线，也避免同名旧草稿分支污染新仓库。
    pub fn clear_history_for_remote_switch(&self) -> Result<(), GitError> {
        let repo = self.raw_repo();
        let local_ref_name = format!("refs/heads/{}", self.branch);
        if let Ok(main_ref) = repo.find_reference(&local_ref_name) {
            let main_commit = main_ref.peel_to_commit()?;
            repo.set_head(&local_ref_name)?;
            let mut checkout = git2::build::CheckoutBuilder::new();
            checkout.force();
            repo.checkout_tree(main_commit.as_object(), Some(&mut checkout))?;
        }

        let references = repo
            .references()?
            .filter_map(Result::ok)
            .filter_map(|reference| reference.name().ok().map(str::to_string))
            .filter(|name| {
                name.starts_with("refs/remotes/origin/")
                    || name.starts_with("refs/tags/")
                    || name.starts_with("refs/station/")
                    || (name.starts_with("refs/heads/") && name != &local_ref_name)
            })
            .collect::<Vec<_>>();
        for name in references {
            if let Ok(mut reference) = repo.find_reference(&name) {
                reference.delete()?;
            }
        }
        Ok(())
    }

    /// 基于本地 main 创建版本分支，或将 main 的新增提交合并进该分支。
    /// 远端同名分支属于远端仓库自己的引用，不参与 Station 版本分支。
    pub fn ensure_version_branch(&self, version: &str) -> Result<(), GitError> {
        let branch_ref_name = format!("refs/heads/{version}");
        if self.raw_repo().find_reference(&branch_ref_name).is_err() {
            let start = self
                .raw_repo()
                .find_reference(&format!("refs/heads/{}", self.branch))?
                .peel_to_commit()?;
            self.raw_repo().branch(version, &start, false)?;
        }
        self.merge_branch_into(version, &self.branch)
    }

    /// 只检查草稿分支合并 main 是否会冲突，不移动任何引用。
    pub fn check_version_branch_merge(&self, version: &str) -> Result<(), GitError> {
        let repo = self.raw_repo();
        let Ok(branch) = repo.find_reference(&format!("refs/heads/{version}")) else {
            return Ok(());
        };
        let draft = branch.peel_to_commit()?;
        let main = repo
            .find_reference(&format!("refs/remotes/origin/{}", self.branch))
            .or_else(|_| repo.find_reference(&format!("refs/heads/{}", self.branch)))?
            .peel_to_commit()?;
        if draft.id() == main.id()
            || repo.graph_descendant_of(draft.id(), main.id())?
            || repo.graph_descendant_of(main.id(), draft.id())?
        {
            return Ok(());
        }
        let base = repo
            .find_commit(repo.merge_base(draft.id(), main.id())?)?
            .tree()?;
        let merged = repo.merge_trees(&base, &draft.tree()?, &main.tree()?, None)?;
        if merged.has_conflicts() {
            return Err(GitError::InvalidOperation(format!(
                "草稿与远端目标分支 {} 存在文件冲突: version={version}",
                self.branch
            )));
        }
        Ok(())
    }

    /// 对整个草稿选择远端或本地文件树；本地选择保留远端提交为父提交。
    pub fn resolve_version_branch(&self, version: &str, use_remote: bool) -> Result<(), GitError> {
        let repo = self.raw_repo();
        let branch_name = format!("refs/heads/{version}");
        let local = repo.find_reference(&branch_name)?.peel_to_commit()?;
        let remote = repo
            .find_reference(&format!("refs/remotes/origin/{}", self.branch))?
            .peel_to_commit()?;
        let target = if use_remote || local.id() == remote.id() {
            remote.id()
        } else if repo.graph_descendant_of(local.id(), remote.id())? {
            local.id()
        } else {
            let signature = repo
                .signature()
                .or_else(|_| git2::Signature::now("Station", "station@local"))?;
            let tree = local.tree()?;
            repo.commit(
                None,
                &signature,
                &signature,
                "Resolve draft using local configuration",
                &tree,
                &[&local, &remote],
            )?
        };
        repo.reference(
            &branch_name,
            target,
            true,
            "Resolve complete draft difference",
        )?;
        self.checkout_branch(version)
    }

    /// 设备发布成功后，把已部署工作树切到本次发布提交。
    pub fn checkout_deployed_commit(&self, commit_sha: &str) -> Result<(), GitError> {
        let repo = self.raw_repo();
        let commit = repo.revparse_single(commit_sha)?.peel_to_commit()?;
        repo.reference(
            "refs/heads/station-deployed",
            commit.id(),
            true,
            "Promote successful Station release",
        )?;
        self.checkout_branch("station-deployed")
    }

    /// 首次克隆时以远端 main 的内容建立已部署工作树。
    pub fn initialize_deployed_from_main(&self) -> Result<(), GitError> {
        let repo = self.raw_repo();
        let commit_oid = repo
            .find_reference(&format!("refs/heads/{}", self.branch))?
            .peel_to_commit()?
            .id();
        repo.reference(
            "refs/station/local-baseline",
            commit_oid,
            true,
            "Initial remote main baseline",
        )?;
        repo.reference(
            &format!("refs/station/branch-baselines/{}", self.branch),
            commit_oid,
            true,
            "Initial target branch baseline",
        )?;
        self.checkout_deployed_commit(&commit_oid.to_string())
    }

    // 移动当前分支时同步索引和工作树，避免旧文件被 Git 识别为反向暂存的修改。
    fn advance_branch(
        &self,
        branch: &mut git2::Reference<'_>,
        oid: Oid,
        message: &str,
    ) -> Result<(), GitError> {
        let repo = self.raw_repo();
        if repo.head()?.name() == branch.name() {
            let commit = repo.find_commit(oid)?;
            repo.checkout_tree(
                commit.as_object(),
                Some(git2::build::CheckoutBuilder::new().safe()),
            )?;
        }
        branch.set_target(oid, message)?;
        Ok(())
    }

    /// 将 source 分支合并到 target 分支；快进或创建无冲突 merge commit，遇冲突不改写分支。
    pub fn merge_branch_into(&self, target: &str, source: &str) -> Result<(), GitError> {
        let target_ref_name = format!("refs/heads/{target}");
        let source_ref_name = if source.starts_with("refs/") {
            source.to_string()
        } else {
            format!("refs/heads/{source}")
        };
        let mut target_ref = self.raw_repo().find_reference(&target_ref_name)?;
        let target_commit = target_ref.peel_to_commit()?;
        let source_commit = self
            .raw_repo()
            .find_reference(&source_ref_name)?
            .peel_to_commit()?;

        if target_commit.id() == source_commit.id()
            || self
                .raw_repo()
                .graph_descendant_of(target_commit.id(), source_commit.id())?
        {
            return Ok(());
        }
        if self
            .raw_repo()
            .graph_descendant_of(source_commit.id(), target_commit.id())?
        {
            self.advance_branch(
                &mut target_ref,
                source_commit.id(),
                "Fast-forward version branch",
            )?;
            return Ok(());
        }

        let base_oid = self
            .raw_repo()
            .merge_base(target_commit.id(), source_commit.id())?;
        let base_tree = self.raw_repo().find_commit(base_oid)?.tree()?;
        let target_tree = target_commit.tree()?;
        let source_tree = source_commit.tree()?;
        let mut index =
            self.raw_repo()
                .merge_trees(&base_tree, &target_tree, &source_tree, None)?;
        if index.has_conflicts() {
            return Err(GitError::InvalidOperation(format!(
                "分支合并存在冲突: target={target}, source={source}"
            )));
        }
        let tree_oid = index.write_tree_to(self.raw_repo())?;
        let tree = self.raw_repo().find_tree(tree_oid)?;
        let signature = self.signature()?;
        let commit_oid = self.raw_repo().commit(
            None,
            &signature,
            &signature,
            &format!("Merge {source} into {target}"),
            &tree,
            &[&target_commit, &source_commit],
        )?;
        self.advance_branch(&mut target_ref, commit_oid, "Merge source branch")?;
        Ok(())
    }

    /// 将指定本地分支推送到同名远端分支。
    pub fn push_branch(&self, branch: &str) -> Result<(), GitError> {
        self.push_ref(&format!("refs/heads/{branch}"))
    }

    /// 推送 main；远端非快进时返回错误，不强制覆盖远端提交。
    pub fn push_main(&self) -> Result<(), GitError> {
        self.push_branch(&self.branch)
    }

    /// 在指定 commit 上创建或校验 tag。若同名 tag 已指向其他 commit，拒绝覆盖。
    pub fn ensure_tag_at(&self, name: &str, commit_id: Oid) -> Result<(), GitError> {
        let reference = format!("refs/tags/{name}");
        if let Ok(existing) = self.raw_repo().find_reference(&reference) {
            let existing_commit = existing.peel_to_commit()?;
            if existing_commit.id() == commit_id {
                return Ok(());
            }
            return Err(GitError::InvalidOperation(format!(
                "tag 已存在且指向不同提交: tag={name}"
            )));
        }
        let commit = self.raw_repo().find_commit(commit_id)?;
        let signature = self.signature()?;
        self.raw_repo().tag(
            name,
            commit.as_object(),
            &signature,
            &format!("Release {name}"),
            false,
        )?;
        Ok(())
    }

    /// 创建签名
    ///
    /// # 参数
    /// * `name` - 用户名
    /// * `email` - 邮箱地址
    ///
    /// # 返回值
    /// * `Ok(Signature)` - 成功创建签名时返回签名对象
    /// * `Err(GitError)` - 创建签名失败时返回错误
    pub fn signature(&self) -> Result<Signature<'_>, GitError> {
        // 从系统获取签名信息
        let default_name = "git"; // 默认用户名
        let default_email = "git@localhost"; // 默认邮箱

        let name = if self.author_name.is_empty() {
            default_name
        } else {
            self.author_name.as_str()
        };
        let email = if self.author_email.is_empty() {
            default_email
        } else {
            self.author_email.as_str()
        };

        Signature::now(name, email).map_err(|e| e.into())
    }
}

impl GitRepository {
    /// 创建新分支
    ///
    /// # 参数
    /// * `branch_name` - 新分支名称
    /// * `commit` - 分支将基于的提交
    ///
    /// # 返回值
    /// * `Ok(Branch)` - 成功创建分支时返回分支对象
    /// * `Err(GitError)` - 创建分支失败时返回错误
    pub fn create_branch(
        &self,
        branch_name: &str,
        commit: &Commit,
    ) -> Result<git2::Branch<'_>, GitError> {
        self.raw_repo()
            .branch(branch_name, commit, false)
            .map_err(|e| e.into())
    }

    /// 切换到指定分支
    ///
    /// # 参数
    /// * `branch_name` - 要切换到的分支名称
    ///
    /// # 返回值
    /// * `Ok(())` - 成功切换分支
    /// * `Err(GitError)` - 切换分支失败时返回错误，包括分支不存在的情况
    pub fn checkout_branch(&self, branch_name: &str) -> Result<(), GitError> {
        let branch = match self
            .raw_repo()
            .find_branch(branch_name, git2::BranchType::Local)
        {
            Ok(branch) => branch,
            Err(_) => return Err(GitError::BranchNotFound(branch_name.to_string())),
        };

        let target = branch.get();
        let object = target.peel(ObjectType::Commit)?;

        // 检出分支
        let mut opts = git2::build::CheckoutBuilder::new();
        opts.force();
        self.raw_repo().checkout_tree(&object, Some(&mut opts))?;
        self.raw_repo()
            .set_head(&format!("refs/heads/{}", branch_name))?;

        Ok(())
    }

    /// 列出所有本地分支
    ///
    /// # 返回值
    /// * `Ok(Vec<String>)` - 成功获取分支列表时返回分支名称列表
    /// * `Err(GitError)` - 获取分支列表失败时返回错误
    pub fn list_branches(&self) -> Result<Vec<String>, GitError> {
        let mut branches = Vec::new();
        let branch_iter = self.raw_repo().branches(Some(git2::BranchType::Local))?;

        for branch_result in branch_iter {
            let (branch, _) = branch_result?;
            if let Some(name) = branch.name()? {
                branches.push(name.to_string());
            }
        }

        Ok(branches)
    }

    /// 获取提交历史
    ///
    /// # 参数
    /// * `limit` - 要获取的提交数量限制
    ///
    /// # 返回值
    /// * `Ok(Vec<Commit>)` - 成功获取提交历史时返回提交对象列表
    /// * `Err(GitError)` - 获取提交历史失败时返回错误
    pub fn get_history(&self, limit: usize) -> Result<Vec<Commit<'_>>, GitError> {
        // 处理HEAD未设置的情况
        let head_commit = match self.raw_repo().head() {
            Ok(head) => head.peel_to_commit()?,
            Err(_) => {
                return Err(GitError::InvalidOperation(
                    "HEAD引用未设置，无法获取历史".to_string(),
                ));
            }
        };

        let mut revwalk = self.raw_repo().revwalk()?;
        revwalk.push(head_commit.id())?;
        revwalk.set_sorting(Sort::TIME | Sort::REVERSE)?;

        let mut commits = Vec::new();
        for (i, oid_result) in revwalk.enumerate() {
            if i >= limit {
                break;
            }

            let oid = oid_result?;
            let commit = self.raw_repo().find_commit(oid)?;
            commits.push(commit);
        }

        Ok(commits)
    }

    /// 检出指定提交或文件
    ///
    /// # 参数
    /// * `treeish` - 可以是提交ID、分支名、标签名或路径
    ///
    /// # 返回值
    /// * `Ok(())` - 成功检出
    /// * `Err(GitError)` - 检出失败时返回错误
    pub fn checkout(&self, treeish: &str) -> Result<(), GitError> {
        let object = self.raw_repo().revparse_single(treeish)?;
        let mut opts = git2::build::CheckoutBuilder::new();
        opts.force();
        self.raw_repo().checkout_tree(&object, Some(&mut opts))?;

        Ok(())
    }
}

impl GitRepository {
    /// 基于当前 HEAD 创建标签
    ///
    /// # 参数
    /// * `name` - 标签名称
    ///
    /// # 返回值
    /// * `Ok(())` - 成功创建标签
    /// * `Err(GitError)` - 创建标签失败时返回错误
    pub fn create_tag(&self, name: &str) -> Result<(), GitError> {
        // 获取当前分支的最新提交
        let head_commit = match self.raw_repo().head() {
            Ok(head) => head.peel_to_commit()?,
            Err(_) => {
                return Err(GitError::InvalidOperation(
                    "HEAD引用未设置，无法创建标签".to_string(),
                ));
            }
        };

        // 使用获取到的提交创建带注解的标签，并在 refs/tags/<name> 下创建引用
        // 注意：必须使用 Repository::tag，而不是仅创建注解对象，否则不会生成可见的标签引用。
        let sig = head_commit.author();
        let msg = format!("Tag {}", name);
        let obj = head_commit.as_object();
        self.raw_repo().tag(name, obj, &sig, &msg, false)?;
        Ok(())
    }

    /// 获取最新标签
    ///
    /// # 返回值
    /// * `Ok(String)` - 成功获取最新标签时返回标签名称
    /// * `Err(GitError)` - 获取最新标签失败时返回错误
    pub fn get_latest_tag(&self) -> Result<String, GitError> {
        // 获取所有标签名
        let tag_names = self.raw_repo().tag_names(None)?;
        let repo = self.raw_repo();

        // 如果没有标签，返回错误
        if tag_names.is_empty() {
            return Err(GitError::InvalidOperation("没有找到任何标签".to_string()));
        }

        // 收集所有标签及其时间，使用 Vec 避免多次查询
        let mut tags_with_time: Vec<(String, i64)> = Vec::with_capacity(tag_names.len());

        for tag_name in tag_names.iter().filter_map(Result::ok).flatten() {
            // 使用 revparse_single 一次性获取标签引用
            if let Ok(tag_ref) = repo.revparse_single(&format!("refs/tags/{}", tag_name)) {
                if let Ok(commit) = tag_ref.peel_to_commit() {
                    tags_with_time.push((tag_name.to_string(), commit.time().seconds()));
                }
            }
        }

        // 如果没有有效的标签，返回错误
        if tags_with_time.is_empty() {
            return Err(GitError::InvalidOperation("没有找到有效的标签".to_string()));
        }

        // 使用 max_by_key 找到时间最大的标签（性能更好）
        tags_with_time
            .into_iter()
            .max_by_key(|(_, time)| *time)
            .map(|(name, _)| name)
            .ok_or_else(|| GitError::InvalidOperation("无法确定最新标签".to_string()))
    }

    /// 获取指定版本之前的最新标签
    ///
    /// # 参数
    /// * `curr_version` - 当前版本标签名称
    ///
    /// # 返回值
    /// * `Ok(String)` - 成功获取前一个标签时返回标签名称
    /// * `Err(GitError)` - 获取前一个标签失败时返回错误
    pub fn get_previous_tag(&self, curr_version: &str) -> Result<String, GitError> {
        let tag_names = self.raw_repo().tag_names(None)?;
        let repo = self.raw_repo();

        if tag_names.is_empty() {
            return Err(GitError::InvalidOperation("没有找到任何标签".to_string()));
        }

        // 首先获取当前版本的时间
        let curr_tag_ref = repo
            .revparse_single(&format!("refs/tags/{}", curr_version))
            .map_err(|_| GitError::InvalidOperation(format!("找不到标签: {}", curr_version)))?;
        let curr_commit = curr_tag_ref.peel_to_commit()?;
        let curr_time = curr_commit.time().seconds();
        let mut previous_time = 0i64;
        let mut previous_tag = "";

        for tag_name in tag_names.iter().filter_map(Result::ok).flatten() {
            if tag_name == curr_version {
                continue;
            }
            if let Ok(tag_ref) = repo.revparse_single(&format!("refs/tags/{}", tag_name)) {
                if let Ok(commit) = tag_ref.peel_to_commit() {
                    let tag_time = commit.time().seconds();
                    // 记录在当前版本之前的最新标签
                    if tag_time <= curr_time && tag_time >= previous_time {
                        previous_tag = tag_name;
                        previous_time = tag_time;
                    }
                }
            }
        }

        // 如果没有更早的标签，返回错误
        if previous_tag.is_empty() {
            return Err(GitError::InvalidOperation(format!(
                "没有找到早于 {} 的标签",
                curr_version
            )));
        }

        Ok(previous_tag.to_string())
    }

    /// 列出所有标签
    ///
    /// # 返回值
    /// * `Ok(Vec<String>)` - 成功获取标签列表时返回标签名称列表
    /// * `Err(GitError)` - 获取标签列表失败时返回错误
    pub fn list_tags(&self) -> Result<Vec<String>, GitError> {
        let tag_names = self.raw_repo().tag_names(None)?;
        let mut tags = Vec::new();

        for name in tag_names.iter().filter_map(Result::ok).flatten() {
            tags.push(name.to_string());
        }

        Ok(tags)
    }

    /// 删除本地标签
    ///
    /// # 参数
    /// * `tag_name` - 要删除的标签名称
    ///
    /// # 返回值
    /// * `Ok(())` - 成功删除标签
    /// * `Err(GitError)` - 删除失败时返回错误
    pub fn delete_tag(&self, tag_name: &str) -> Result<(), GitError> {
        self.raw_repo().tag_delete(tag_name)?;
        let candidate_ref = format!("refs/station/restore-candidates/{tag_name}");
        if let Ok(mut reference) = self.raw_repo().find_reference(&candidate_ref) {
            reference.delete()?;
        }
        Ok(())
    }

    /// 推送标签到远程仓库,更新仓库中的标签引用
    ///
    /// # 参数
    /// * `remote_name` - 远程仓库名称（如 "origin"）
    /// * `tag_name` - 要推送的标签名称
    /// * `username` - 用户名（可选）
    /// * `password` - 密码（可选）
    ///
    /// # 返回值
    /// * `Ok(())` - 成功推送标签
    /// * `Err(GitError)` - 推送失败时返回错误
    pub fn push_tag(&self, tag_name: &str) -> Result<(), GitError> {
        self.push_ref(&format!("refs/tags/{tag_name}"))
    }

    /// 推送一个引用并核实远端确实保存了它。
    /// libgit2 的 push 返回 Ok 时，远端仍可能在单个引用的状态中报告拒绝。
    fn push_ref(&self, reference: &str) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;
        let mut callbacks = self.configure_remote_callbacks()?;
        let rejected = Rc::new(RefCell::new(None::<String>));
        let rejected_for_callback = Rc::clone(&rejected);
        let expected_reference = reference.to_string();
        callbacks.push_update_reference(move |name, status| {
            if name == expected_reference {
                if let Some(message) = status {
                    *rejected_for_callback.borrow_mut() = Some(message.to_string());
                }
            }
            Ok(())
        });
        let mut push_options = git2::PushOptions::new();
        push_options.remote_callbacks(callbacks);
        let refspec = format!("{reference}:{reference}");
        remote.push(&[&refspec], Some(&mut push_options))?;
        if let Some(message) = rejected.borrow().as_deref() {
            return Err(GitError::InvalidOperation(format!(
                "远端拒绝推送 {reference}: {message}"
            )));
        }

        let expected_oid = self
            .raw_repo()
            .find_reference(reference)?
            .target()
            .ok_or_else(|| GitError::InvalidOperation(format!("本地引用缺少目标: {reference}")))?;
        let callbacks = self.configure_remote_callbacks()?;
        let connection = remote.connect_auth(git2::Direction::Fetch, Some(callbacks), None)?;
        let remote_oid = connection
            .list()?
            .iter()
            .find(|head| head.name() == reference)
            .map(|head| head.oid());
        if remote_oid != Some(expected_oid) {
            return Err(GitError::InvalidOperation(format!(
                "推送后远端引用未更新: {reference}, expected={expected_oid}, actual={remote_oid:?}"
            )));
        }
        Ok(())
    }

    /// 推送所有标签到远程仓库,更新仓库中的标签引用
    ///
    ///
    /// # 返回值
    /// * `Ok(())` - 成功推送所有标签
    /// * `Err(GitError)` - 推送失败时返回错误
    pub fn push_all_tags(&self) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;

        // 设置认证回调
        let callbacks = self.configure_remote_callbacks()?;

        let mut push_options = git2::PushOptions::new();
        push_options.remote_callbacks(callbacks);

        // 推送所有标签
        remote.push(&["refs/tags/*:refs/tags/*"], Some(&mut push_options))?;

        Ok(())
    }

    /// 删除远程标签
    ///
    /// # 参数
    /// * `tag_name` - 要删除的标签名称
    ///
    /// # 返回值
    /// * `Ok(())` - 成功删除远程标签
    /// * `Err(GitError)` - 删除失败时返回错误
    pub fn delete_remote_tag(&self, tag_name: &str) -> Result<(), GitError> {
        let mut remote = self.raw_repo().find_remote(DEFAULT_ORIGIN)?;

        // 设置认证回调
        let callbacks = self.configure_remote_callbacks()?;

        let mut push_options = git2::PushOptions::new();
        push_options.remote_callbacks(callbacks);

        // 删除远程标签（通过推送空引用）
        let refspec = format!(":refs/tags/{}", tag_name);
        remote.push(&[&refspec], Some(&mut push_options))?;

        Ok(())
    }
}

impl GitRepository {
    /// 查看暂存区与 HEAD 的差异（已暂存的更改）
    ///
    /// # 返回值
    /// * `Ok(String)` - 成功获取差异时返回 diff 字符串
    /// * `Err(GitError)` - 获取差异失败时返回错误
    pub fn diff_index_to_head(&self) -> Result<String, GitError> {
        let head = self.repo.head()?;
        let head_tree = head.peel_to_tree()?;

        let mut diff_opts = git2::DiffOptions::new();
        let diff = self
            .repo
            .diff_tree_to_index(Some(&head_tree), None, Some(&mut diff_opts))?;

        let mut diff_text = String::new();
        diff.print(git2::DiffFormat::Patch, |_delta, _hunk, line| {
            let origin = line.origin();
            let content = std::str::from_utf8(line.content()).unwrap_or("");

            match origin {
                '+' | '-' | ' ' => {
                    diff_text.push(origin);
                    diff_text.push_str(content);
                }
                _ => {
                    diff_text.push_str(content);
                }
            }
            true
        })?;

        Ok(diff_text)
    }

    /// 查看两个提交之间的差异
    ///
    /// # 参数
    /// * `old_commit_id` - 旧提交的 ID（字符串）
    /// * `new_commit_id` - 新提交的 ID（字符串）
    ///
    /// # 返回值
    /// * `Ok(String)` - 成功获取差异时返回 diff 字符串
    /// * `Err(GitError)` - 获取差异失败时返回错误
    pub fn diff_commits(
        &self,
        old_commit_id: &str,
        new_commit_id: &str,
    ) -> Result<String, GitError> {
        let old_oid = git2::Oid::from_str(old_commit_id)?;
        let new_oid = git2::Oid::from_str(new_commit_id)?;

        let old_commit = self.repo.find_commit(old_oid)?;
        let new_commit = self.repo.find_commit(new_oid)?;

        let old_tree = old_commit.tree()?;
        let new_tree = new_commit.tree()?;

        let mut diff_opts = git2::DiffOptions::new();
        let diff =
            self.repo
                .diff_tree_to_tree(Some(&old_tree), Some(&new_tree), Some(&mut diff_opts))?;

        let mut diff_text = String::new();
        diff.print(git2::DiffFormat::Patch, |_delta, _hunk, line| {
            let origin = line.origin();
            let content = std::str::from_utf8(line.content()).unwrap_or("");

            match origin {
                '+' | '-' | ' ' => {
                    diff_text.push(origin);
                    diff_text.push_str(content);
                }
                _ => {
                    diff_text.push_str(content);
                }
            }
            true
        })?;

        Ok(diff_text)
    }

    /// 查看最新标签与当前工作区（含 index）之间的差异，返回结构化的差异数据
    ///
    /// # 返回值
    /// * `Ok(DiffResult)` - 返回结构化的差异数据，包含每个文件的差异信息
    /// * `Err(GitError)` - 获取差异失败时返回错误
    pub fn diff_tag_with_head_and_stats(&self) -> Result<DiffResultWithFiles, GitError> {
        // 获取最新标签名
        let latest_tag = GitRepository::get_latest_tag(self)?;

        // 解析标签引用，获取标签指向的提交
        let tag_ref = self
            .repo
            .revparse_single(&format!("refs/tags/{}", latest_tag))?;
        let tag_commit = tag_ref.peel_to_commit()?;
        let tag_tree = tag_commit.tree()?;

        // 对比最新标签与当前工作区（同时纳入 index），用于草稿页展示“当前工作区 vs 上一个已发布版本”。
        let mut diff_opts = git2::DiffOptions::new();
        diff_opts
            .include_untracked(true)
            .recurse_untracked_dirs(true);
        let diff = self
            .repo
            .diff_tree_to_workdir_with_index(Some(&tag_tree), Some(&mut diff_opts))?;

        // 获取统计信息
        let stats = diff.stats()?;
        let files_changed = stats.files_changed();
        let insertions = stats.insertions();
        let deletions = stats.deletions();

        // 收集每个文件的差异信息
        let mut file_diffs = Vec::new();

        diff.foreach(
            &mut |delta, _progress| {
                let old_file = delta.old_file();
                let new_file = delta.new_file();

                // 确定文件路径
                let file_path = new_file
                    .path()
                    .or_else(|| old_file.path())
                    .and_then(|p| p.to_str())
                    .unwrap_or("unknown")
                    .to_string();

                let old_path = if delta.status() == git2::Delta::Renamed {
                    old_file
                        .path()
                        .and_then(|p| p.to_str())
                        .map(|s| s.to_string())
                } else {
                    None
                };

                // 确定变更类型
                let change_type = match delta.status() {
                    git2::Delta::Added => "add",
                    git2::Delta::Deleted => "delete",
                    git2::Delta::Modified => "modify",
                    git2::Delta::Renamed => "rename",
                    _ => "modify",
                }
                .to_string();

                file_diffs.push(FileDiffInfo {
                    file_path,
                    old_path,
                    change_type,
                    diff_text: String::new(), // 将在下一步填充
                });

                true
            },
            None,
            None,
            None,
        )?;

        // 为每个文件生成统一差异格式文本
        let mut file_index = 0;
        diff.print(git2::DiffFormat::Patch, |delta, _hunk, line| {
            // 检测文件头（diff --git）来切换到下一个文件
            let origin = line.origin();
            let content = std::str::from_utf8(line.content()).unwrap_or("");

            // 如果是文件头，移动到下一个文件
            if origin == 'F' || (origin == ' ' && content.starts_with("diff --git")) {
                // 查找对应的文件
                let new_file_path = delta
                    .new_file()
                    .path()
                    .or_else(|| delta.old_file().path())
                    .and_then(|p| p.to_str())
                    .unwrap_or("unknown");

                if let Some(pos) = file_diffs.iter().position(|f| f.file_path == new_file_path) {
                    file_index = pos;
                }
            }

            // 添加内容到当前文件的 diff_text
            if file_index < file_diffs.len() {
                match origin {
                    '+' | '-' | ' ' => {
                        file_diffs[file_index].diff_text.push(origin);
                        file_diffs[file_index].diff_text.push_str(content);
                    }
                    _ => {
                        file_diffs[file_index].diff_text.push_str(content);
                    }
                }
            }

            true
        })?;

        Ok(DiffResultWithFiles {
            files: file_diffs,
            stats: DiffStats {
                files_changed,
                insertions,
                deletions,
            },
        })
    }

    /// 查看当前版本与之前的版本的差异，返回结构化的差异数据
    ///
    /// # 参数
    /// * `curr_version` - 当前版本标签名称
    ///
    /// # 返回值
    /// * `Ok(DiffResultWithFiles)` - 返回结构化的差异数据，包含每个文件的差异信息
    /// * `Err(GitError)` - 获取差异失败时返回错误
    pub fn diff_with_previous_version(
        &self,
        curr_version: &str,
    ) -> Result<DiffResultWithFiles, GitError> {
        // 获取前一个版本的标签名
        let previous_tag = self.get_previous_tag(curr_version)?;
        self.diff_between_tags(&previous_tag, curr_version)
    }

    /// 比较两个明确指定的版本 tag，避免调用方依赖 Git 提交时间猜测基线。
    pub fn diff_between_tags(
        &self,
        base_version: &str,
        target_version: &str,
    ) -> Result<DiffResultWithFiles, GitError> {
        // 新接入的远端仓库可能没有历史基线 tag；此时按空树展示首个版本的完整内容。
        let base_tree = self.tag_tree(base_version).or_else(|_| self.empty_tree())?;
        let target_tree = self.tag_tree(target_version)?;
        self.diff_trees(&base_tree, &target_tree)
    }

    /// 比较指定基线 tag 与当前检出的提交，草稿分支只展示已经提交的仓库内容。
    pub fn diff_tag_to_head(&self, base_version: &str) -> Result<DiffResultWithFiles, GitError> {
        let base_tree = self.tag_tree(base_version).or_else(|_| self.empty_tree())?;
        let head_tree = self.repo.head()?.peel_to_tree()?;
        self.diff_trees(&base_tree, &head_tree)
    }

    /// 比较 Station 记录的发布提交与指定提交；首次发布以空树为基线。
    pub fn diff_commit_trees(
        &self,
        base_commit: Option<&str>,
        target_commit: &str,
    ) -> Result<DiffResultWithFiles, GitError> {
        let base_tree = match base_commit {
            Some(commit) => self
                .repo
                .revparse_single(commit)?
                .peel_to_commit()?
                .tree()?,
            None => self.empty_tree()?,
        };
        let target_tree = self
            .repo
            .revparse_single(target_commit)?
            .peel_to_commit()?
            .tree()?;
        self.diff_trees(&base_tree, &target_tree)
    }

    fn empty_tree(&self) -> Result<git2::Tree<'_>, GitError> {
        let builder = self.repo.treebuilder(None)?;
        let oid = builder.write()?;
        Ok(self.repo.find_tree(oid)?)
    }

    fn tag_tree(&self, version: &str) -> Result<git2::Tree<'_>, GitError> {
        let tag_ref = self
            .repo
            .revparse_single(&format!("refs/tags/{version}"))
            .map_err(|_| GitError::InvalidOperation(format!("找不到标签: {version}")))?;
        Ok(tag_ref.peel_to_commit()?.tree()?)
    }

    fn diff_trees(
        &self,
        old_tree: &git2::Tree<'_>,
        new_tree: &git2::Tree<'_>,
    ) -> Result<DiffResultWithFiles, GitError> {
        let mut diff_opts = git2::DiffOptions::new();
        // 编辑器可能把 LF 改为 CRLF；行尾差异不应把整份配置显示为重写。
        diff_opts.ignore_whitespace_eol(true).context_lines(2);
        let diff =
            self.repo
                .diff_tree_to_tree(Some(old_tree), Some(new_tree), Some(&mut diff_opts))?;

        // 获取统计信息
        let stats = diff.stats()?;
        let insertions = stats.insertions();
        let deletions = stats.deletions();

        // 收集每个文件的差异信息
        let mut file_diffs = Vec::new();

        diff.foreach(
            &mut |delta, _progress| {
                let old_file = delta.old_file();
                let new_file = delta.new_file();

                // 确定文件路径
                let file_path = new_file
                    .path()
                    .or_else(|| old_file.path())
                    .and_then(|p| p.to_str())
                    .unwrap_or("unknown")
                    .to_string();

                let old_path = if delta.status() == git2::Delta::Renamed {
                    old_file
                        .path()
                        .and_then(|p| p.to_str())
                        .map(|s| s.to_string())
                } else {
                    None
                };

                // 确定变更类型
                let change_type = match delta.status() {
                    git2::Delta::Added => "add",
                    git2::Delta::Deleted => "delete",
                    git2::Delta::Modified => "modify",
                    git2::Delta::Renamed => "rename",
                    _ => "modify",
                }
                .to_string();

                file_diffs.push(FileDiffInfo {
                    file_path,
                    old_path,
                    change_type,
                    diff_text: String::new(), // 将在下一步填充
                });

                true
            },
            None,
            None,
            None,
        )?;

        // 为每个文件生成统一差异格式文本
        let mut file_index = 0;
        diff.print(git2::DiffFormat::Patch, |delta, _hunk, line| {
            // 检测文件头（diff --git）来切换到下一个文件
            let origin = line.origin();
            let content = std::str::from_utf8(line.content()).unwrap_or("");

            // 如果是文件头，移动到下一个文件
            if origin == 'F' || (origin == ' ' && content.starts_with("diff --git")) {
                // 查找对应的文件
                let new_file_path = delta
                    .new_file()
                    .path()
                    .or_else(|| delta.old_file().path())
                    .and_then(|p| p.to_str())
                    .unwrap_or("unknown");

                if let Some(pos) = file_diffs.iter().position(|f| f.file_path == new_file_path) {
                    file_index = pos;
                }
            }

            // 添加内容到当前文件的 diff_text
            if file_index < file_diffs.len() {
                match origin {
                    '+' | '-' | ' ' => {
                        file_diffs[file_index].diff_text.push(origin);
                        file_diffs[file_index].diff_text.push_str(content);
                    }
                    _ => {
                        file_diffs[file_index].diff_text.push_str(content);
                    }
                }
            }

            true
        })?;

        // The diff may report a delta but no patch hunk when only LF/CRLF
        // changed. Omit that file so the viewer receives only valid patches.
        file_diffs.retain(|file| {
            file.change_type != "modify"
                || file.diff_text.lines().any(|line| line.starts_with("@@"))
                || file.diff_text.contains("Binary files")
        });
        let files_changed = file_diffs.len();

        Ok(DiffResultWithFiles {
            files: file_diffs,
            stats: DiffStats {
                files_changed,
                insertions,
                deletions,
            },
        })
    }

    /// 获取 diff 统计信息
    ///
    /// # 返回值
    /// * `Ok((usize, usize, usize))` - 返回 (文件数, 插入行数, 删除行数)
    /// * `Err(GitError)` - 获取统计失败时返回错误
    pub fn diff_stats(&self) -> Result<(usize, usize, usize), GitError> {
        let head = self.repo.head()?;
        let head_tree = head.peel_to_tree()?;

        let mut diff_opts = git2::DiffOptions::new();
        let diff = self
            .repo
            .diff_tree_to_workdir_with_index(Some(&head_tree), Some(&mut diff_opts))?;

        let stats = diff.stats()?;
        Ok((stats.files_changed(), stats.insertions(), stats.deletions()))
    }
}
