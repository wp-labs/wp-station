use std::path::PathBuf;

use serde::Serialize;

use crate::repository::GitRepository;
use crate::types::{FileStatus, GitConfig, GitError};

/// 本地 Git 仓库操作对象
///
/// 内部复用现有的 GitRepository，实现 add_all/commit/push 等本地操作。
pub struct LocalRepository {
    repo: GitRepository,
    local_path: PathBuf,
}

impl LocalRepository {
    /// 内部使用的构造函数，根据配置和本地路径打开仓库
    pub(crate) fn new(config: GitConfig, local_path: PathBuf) -> Result<Self, GitError> {
        let repo = GitRepository::new_with_username_password(
            Some(config.default_branch()),
            local_path.clone(),
            config.username.clone(),
            config.password.clone(),
        )?;

        Ok(Self { repo, local_path })
    }

    pub fn add_all(&self) -> Result<(), GitError> {
        self.repo.add_all()
    }

    pub fn add(&self, path: &std::path::Path) -> Result<(), GitError> {
        self.repo.add(path)
    }

    /// 提交更改，返回提交 OID 字符串
    pub fn commit(&self, message: &str) -> Result<String, GitError> {
        let oid = self.repo.commit(message)?;
        Ok(oid.to_string())
    }

    pub fn push(&self) -> Result<(), GitError> {
        self.repo.push()
    }

    pub fn pull(&self) -> Result<(), GitError> {
        self.repo.pull()
    }

    /// 拉取远端标签，供按历史发布版本恢复工作区使用。
    pub fn fetch_tags(&self) -> Result<(), GitError> {
        self.repo.fetch_tags()
    }

    pub fn force_push(&self) -> Result<(), GitError> {
        self.repo.force_push()
    }

    /// 查看暂存区与 HEAD 的差异（已暂存的更改）
    pub fn diff_index_to_head(&self) -> Result<DiffResult, GitError> {
        let content = self.repo.diff_index_to_head()?;
        let (files_changed, insertions, deletions) = self.repo.diff_stats()?;
        Ok(DiffResult {
            content,
            stats: DiffStats {
                files_changed,
                insertions,
                deletions,
            },
        })
    }

    /// 查看两个提交之间的差异
    pub fn diff_commits(
        &self,
        old_commit_id: &str,
        new_commit_id: &str,
    ) -> Result<DiffResult, GitError> {
        let content = self.repo.diff_commits(old_commit_id, new_commit_id)?;
        let (files_changed, insertions, deletions) = self.repo.diff_stats()?;
        Ok(DiffResult {
            content,
            stats: DiffStats {
                files_changed,
                insertions,
                deletions,
            },
        })
    }

    /// 查看最新标签与 HEAD 的差异
    pub fn diff_latest_tag_to_head(&self) -> Result<DiffResultWithFiles, GitError> {
        let diff_result = self.repo.diff_tag_with_head_and_stats()?;
        Ok(diff_result)
    }

    /// 查看当前版本与前一个版本的差异
    ///
    /// # 参数
    /// * `curr_version` - 当前版本标签名称
    ///
    /// # 返回值
    /// * `Ok(DiffResultWithFiles)` - 返回差异结果
    /// * `Err(GitError)` - 获取差异失败时返回错误
    pub fn diff_with_previous_version(
        &self,
        curr_version: &str,
    ) -> Result<DiffResultWithFiles, GitError> {
        let diff_result = self.repo.diff_with_previous_version(curr_version)?;
        Ok(diff_result)
    }

    /// 比较两个明确指定的版本 tag。
    pub fn diff_between_tags(
        &self,
        base_version: &str,
        target_version: &str,
    ) -> Result<DiffResultWithFiles, GitError> {
        self.repo.diff_between_tags(base_version, target_version)
    }

    /// 比较指定基线 tag 与仓库当前已提交的 HEAD。
    pub fn diff_tag_to_head(&self, base_version: &str) -> Result<DiffResultWithFiles, GitError> {
        self.repo.diff_tag_to_head(base_version)
    }

    /// 获取 diff 统计信息 (文件数, 插入行数, 删除行数)
    pub fn diff_stats(&self) -> Result<DiffStats, GitError> {
        let (files_changed, insertions, deletions) = self.repo.diff_stats()?;
        Ok(DiffStats {
            files_changed,
            insertions,
            deletions,
        })
    }

    pub fn status(&self) -> Result<Vec<FileStatus>, GitError> {
        self.repo.status()
    }

    pub fn create_tag(&self, name: &str) -> Result<(), GitError> {
        self.repo.create_tag(name)
    }

    pub fn get_latest_tag(&self) -> Result<String, GitError> {
        self.repo.get_latest_tag()
    }

    pub fn list_tags(&self) -> Result<Vec<String>, GitError> {
        self.repo.list_tags()
    }

    pub fn delete_tag(&self, tag_name: &str) -> Result<(), GitError> {
        self.repo.delete_tag(tag_name)
    }

    pub fn push_tag(&self, tag_name: &str) -> Result<(), GitError> {
        self.repo.push_tag(tag_name)
    }

    /// 推送所有标签到远程
    pub fn push_tags(&self) -> Result<(), GitError> {
        self.repo.push_all_tags()
    }

    pub fn delete_remote_tag(&self, tag_name: &str) -> Result<(), GitError> {
        self.repo.delete_remote_tag(tag_name)
    }

    /// 创建新分支（基于当前 HEAD 提交），不暴露 git2 底层类型
    pub fn create_branch(&self, branch_name: &str) -> Result<(), GitError> {
        let head = self.repo.raw_repo().head()?;
        let commit = head.peel_to_commit()?;
        self.repo.create_branch(branch_name, &commit)?;
        Ok(())
    }

    pub fn list_branches(&self) -> Result<Vec<String>, GitError> {
        self.repo.list_branches()
    }

    pub fn get_history(&self, limit: usize) -> Result<Vec<git2::Commit<'_>>, GitError> {
        self.repo.get_history(limit)
    }

    /// 获取最新一次提交的信息
    pub fn latest_commit(&self) -> Result<CommitInfo, GitError> {
        let head = self.repo.raw_repo().head()?;
        let commit = head.peel_to_commit()?;
        let author_sig = commit.author();
        let author = author_sig.name().unwrap_or("Unknown").to_string();
        let email = author_sig.email().unwrap_or("").to_string();
        let message = commit.message().unwrap_or("").to_string();
        let timestamp = commit.time().seconds();

        Ok(CommitInfo {
            oid: commit.id().to_string(),
            author,
            email,
            message,
            timestamp,
        })
    }

    /// 获取提交历史（返回简化的 CommitInfo 列表）
    pub fn history(&self, limit: usize) -> Result<Vec<CommitInfo>, GitError> {
        let commits = self.repo.get_history(limit)?;
        let mut result = Vec::with_capacity(commits.len());

        for commit in commits {
            result.push(CommitInfo {
                oid: commit.id().to_string(),
                author: commit.author().name().unwrap_or("Unknown").to_string(),
                email: commit.author().email().unwrap_or("").to_string(),
                message: commit.message().unwrap_or("").to_string(),
                timestamp: commit.time().seconds(),
            });
        }

        Ok(result)
    }

    pub fn checkout(&self, treeish: &str) -> Result<(), GitError> {
        self.repo.checkout(treeish)
    }

    /// 创建“内容等于历史标签、父提交为当前 main”的候选提交并推送新标签。
    ///
    /// 该操作不移动当前分支，适合先让设备按新版本拉取，全部成功后再提升 main。
    pub fn create_candidate_from_tag(
        &self,
        source_tag: &str,
        target_tag: &str,
        message: &str,
    ) -> Result<(String, String), GitError> {
        let repo = self.repo.raw_repo();
        let head = repo.find_reference("refs/heads/main")?.peel_to_commit()?;
        let previous_head = head.id().to_string();
        let source = repo
            .revparse_single(&format!("refs/tags/{source_tag}"))?
            .peel_to_commit()?;
        let tree = source.tree()?;
        let signature = head.author();
        let candidate_ref = format!("refs/station/restore-candidates/{target_tag}");
        let candidate = repo.commit(
            Some(&candidate_ref),
            &signature,
            &signature,
            message,
            &tree,
            &[&head],
        )?;
        let object = repo.find_object(candidate, None)?;
        repo.tag(
            target_tag,
            &object,
            &signature,
            &format!("Tag {target_tag}"),
            false,
        )?;
        self.push_tag(target_tag)?;
        Ok((previous_head, candidate.to_string()))
    }

    /// 在当前提交上仅替换指定顶层目录为历史标签中的内容，并创建候选提交。
    ///
    /// WFusion 的 models 与 infra 共处一个仓库；部分范围还原时必须保留另一范围
    /// 的当前内容，不能直接把整个仓库回退到来源标签。
    pub fn create_candidate_from_tag_paths(
        &self,
        source_tag: &str,
        target_tag: &str,
        message: &str,
        paths: &[&str],
    ) -> Result<(String, String), GitError> {
        let repo = self.repo.raw_repo();
        let head = repo.find_reference("refs/heads/main")?.peel_to_commit()?;
        let source = repo
            .revparse_single(&format!("refs/tags/{source_tag}"))?
            .peel_to_commit()?;
        let head_tree = head.tree()?;
        let source_tree = source.tree()?;
        let mut builder = repo.treebuilder(Some(&head_tree))?;

        for path in paths {
            match source_tree.get_name(path) {
                Some(entry) => {
                    builder.insert(path, entry.id(), entry.filemode())?;
                }
                None => {
                    if head_tree.get_name(path).is_some() {
                        builder.remove(path)?;
                    }
                }
            }
        }

        let tree_id = builder.write()?;
        let tree = repo.find_tree(tree_id)?;
        let signature = head.author();
        let candidate_ref = format!("refs/station/restore-candidates/{target_tag}");
        let candidate = repo.commit(
            Some(&candidate_ref),
            &signature,
            &signature,
            message,
            &tree,
            &[&head],
        )?;
        let object = repo.find_object(candidate, None)?;
        repo.tag(
            target_tag,
            &object,
            &signature,
            &format!("Tag {target_tag}"),
            false,
        )?;
        self.push_tag(target_tag)?;
        Ok((head.id().to_string(), candidate.to_string()))
    }

    /// 在 main 仍指向预期提交时，将其快进到候选提交并推送。
    pub fn promote_candidate(
        &self,
        expected_head: &str,
        candidate_commit: &str,
    ) -> Result<(), GitError> {
        let repo = self.repo.raw_repo();
        let mut head_ref = repo.find_reference("refs/heads/main")?;
        let actual_head = head_ref.peel_to_commit()?.id().to_string();
        if actual_head == candidate_commit {
            repo.set_head("refs/heads/main")?;
            let candidate = git2::Oid::from_str(candidate_commit)?;
            let object = repo.find_object(candidate, None)?;
            let mut checkout = git2::build::CheckoutBuilder::new();
            checkout.force();
            repo.checkout_tree(&object, Some(&mut checkout))?;
            self.repo.push_main()?;
            return Ok(());
        }
        if actual_head != expected_head {
            return Err(GitError::InvalidOperation(format!(
                "main 已变化，拒绝提升候选版本: expected={expected_head}, actual={actual_head}"
            )));
        }
        let candidate = git2::Oid::from_str(candidate_commit)?;
        head_ref.set_target(candidate, "promote restore candidate")?;
        let object = repo.find_object(candidate, None)?;
        let mut checkout = git2::build::CheckoutBuilder::new();
        checkout.force();
        repo.set_head("refs/heads/main")?;
        repo.checkout_tree(&object, Some(&mut checkout))?;
        self.repo.push_main()
    }

    pub fn raw_repo(&self) -> &GitRepository {
        &self.repo
    }

    pub fn local_path(&self) -> &PathBuf {
        &self.local_path
    }
}

/// 提交信息（简化返回，而不是 git2::Commit）
#[derive(Debug, Clone)]
pub struct CommitInfo {
    pub oid: String,
    pub author: String,
    pub email: String,
    pub message: String,
    pub timestamp: i64,
}

/// Diff 统计信息（封装已有的 (usize, usize, usize) 返回）
#[derive(Debug, Clone, Serialize)]
pub struct DiffStats {
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
}

/// Diff 结果（包含原始 diff 文本和统计信息）
#[derive(Debug, Clone, Serialize)]
pub struct DiffResult {
    pub content: String,
    pub stats: DiffStats,
}

impl DiffResult {
    /// 以字符串形式获取原始 diff 内容
    pub fn as_str(&self) -> &str {
        &self.content
    }
}

/// Diff 结果（包含文件列表和统计信息）- 用于结构化差异数据
#[derive(Debug, Clone, Serialize)]
pub struct DiffResultWithFiles {
    pub files: Vec<FileDiffInfo>,
    pub stats: DiffStats,
}

/// 单个文件的差异信息（用于序列化）
#[derive(Debug, Clone, Serialize)]
pub struct FileDiffInfo {
    pub file_path: String,
    pub old_path: Option<String>,
    pub change_type: String,
    pub diff_text: String,
}

#[cfg(test)]
mod tests {
    use super::LocalRepository;
    use crate::types::GitConfig;
    use git2::{Repository, RepositoryInitOptions, Signature, Time};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct LocalRepoFixture(PathBuf);

    impl Drop for LocalRepoFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fixture() -> (LocalRepoFixture, LocalRepository, String) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "wp-git-local-repo-test-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("create temporary git directory");

        let initial_commit = {
            let mut options = RepositoryInitOptions::new();
            options.initial_head("main");
            let repo = Repository::init_opts(&path, &options).expect("initialize local repository");
            fs::write(path.join("config.yml"), "before: true\n").expect("write baseline file");
            let mut index = repo.index().expect("open git index");
            index
                .add_path(std::path::Path::new("config.yml"))
                .expect("stage baseline file");
            index.write().expect("write git index");
            let tree_id = index.write_tree().expect("write initial tree");
            let tree = repo.find_tree(tree_id).expect("find initial tree");
            let signature = Signature::new("Fixture", "fixture@example.test", &Time::new(1_000, 0))
                .expect("create initial signature");
            let commit_id = repo
                .commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
                .expect("create initial commit");
            repo.tag_lightweight("v1.0.0", &repo.find_object(commit_id, None).unwrap(), false)
                .expect("create baseline tag");
            commit_id.to_string()
        };

        let local_repo = LocalRepository::new(
            GitConfig::new("fixture".to_string(), "unused-secret".to_string())
                .with_branch("main".to_string()),
            path.clone(),
        )
        .expect("open local repository wrapper");
        (LocalRepoFixture(path), local_repo, initial_commit)
    }

    #[test]
    fn conflicting_draft_choices_keep_the_selected_file_tree() {
        let (_fixture, repo, baseline_sha) = fixture();
        let raw = repo.raw_repo().raw_repo();
        let baseline = raw
            .find_commit(raw.revparse_single(&baseline_sha).unwrap().id())
            .unwrap();
        let signature = Signature::now("Fixture", "fixture@example.test").unwrap();
        let commit_with_content = |content: &str, message: &str| {
            let blob = raw.blob(content.as_bytes()).unwrap();
            let mut builder = raw.treebuilder(Some(&baseline.tree().unwrap())).unwrap();
            builder.insert("config.yml", blob, 0o100644).unwrap();
            let tree = raw.find_tree(builder.write().unwrap()).unwrap();
            raw.commit(None, &signature, &signature, message, &tree, &[&baseline])
                .unwrap()
        };
        let local = commit_with_content("value: local\n", "local draft");
        let remote = commit_with_content("value: remote\n", "remote update");
        raw.reference("refs/heads/v1.0.1", local, true, "draft")
            .unwrap();
        raw.reference("refs/remotes/origin/main", remote, true, "remote")
            .unwrap();
        assert!(repo
            .raw_repo()
            .check_version_branch_merge("v1.0.1")
            .is_err());

        let conflict_diff = repo
            .raw_repo()
            .diff_commit_trees(Some(&local.to_string()), &remote.to_string())
            .unwrap();
        assert!(conflict_diff.files[0].diff_text.contains("-value: local"));
        assert!(conflict_diff.files[0].diff_text.contains("+value: remote"));
        let local_draft_diff = repo
            .raw_repo()
            .diff_commit_trees(Some(&baseline_sha), &local.to_string())
            .unwrap();
        assert!(local_draft_diff.files[0]
            .diff_text
            .contains("+value: local"));

        repo.raw_repo()
            .resolve_version_branch("v1.0.1", true)
            .unwrap();
        assert_eq!(
            raw.find_reference("refs/heads/v1.0.1").unwrap().target(),
            Some(remote)
        );
        assert_eq!(
            fs::read_to_string(repo.local_path().join("config.yml")).unwrap(),
            "value: remote\n"
        );
        let selected_diff = repo
            .raw_repo()
            .diff_commit_trees(Some(&baseline_sha), &remote.to_string())
            .unwrap();
        assert_eq!(selected_diff.stats.files_changed, 1);
        assert!(selected_diff.files[0].diff_text.contains("+value: remote"));

        raw.reference("refs/heads/v1.0.1", local, true, "reset draft")
            .unwrap();
        repo.raw_repo().checkout_branch("v1.0.1").unwrap();
        repo.raw_repo()
            .resolve_version_branch("v1.0.1", false)
            .unwrap();
        let chosen_local = raw
            .find_reference("refs/heads/v1.0.1")
            .unwrap()
            .peel_to_commit()
            .unwrap();
        assert!(raw.graph_descendant_of(chosen_local.id(), remote).unwrap());
        assert_eq!(
            fs::read_to_string(repo.local_path().join("config.yml")).unwrap(),
            "value: local\n"
        );
        raw.reference("refs/heads/main", remote, true, "sync remote")
            .unwrap();
        repo.raw_repo().merge_branch_into("main", "v1.0.1").unwrap();
        assert_eq!(
            raw.find_reference("refs/heads/main").unwrap().target(),
            Some(chosen_local.id())
        );
        raw.tag_lightweight("v1.0.1", chosen_local.as_object(), false)
            .unwrap();
        let published_diff = repo
            .raw_repo()
            .diff_commit_trees(Some(&baseline_sha), "refs/tags/v1.0.1")
            .unwrap();
        assert_eq!(
            published_diff.files[0].diff_text,
            local_draft_diff.files[0].diff_text
        );
        assert!(repo.raw_repo().ensure_tag_at("v1.0.1", remote).is_err());
        repo.raw_repo()
            .ensure_tag_at("v1.0.1-alpha", remote)
            .unwrap();
        assert_eq!(
            raw.revparse_single("refs/tags/v1.0.1^{commit}")
                .unwrap()
                .id(),
            chosen_local.id()
        );
        assert_eq!(
            raw.revparse_single("refs/tags/v1.0.1-alpha^{commit}")
                .unwrap()
                .id(),
            remote
        );
    }

    #[test]
    fn local_repository_covers_file_commit_tag_history_and_checkout_operations() {
        let (_fixture, repo, initial_commit) = fixture();
        assert!(repo.status().expect("clean status").is_empty());

        fs::write(repo.local_path().join("config.yml"), "after: true\n")
            .expect("modify tracked file");
        fs::write(repo.local_path().join("new.yml"), "new: true\n").expect("write new file");
        fs::write(
            repo.local_path().join("README.md"),
            "ignored documentation\n",
        )
        .expect("write ignored readme");
        fs::create_dir_all(repo.local_path().join(".run"))
            .expect("create ignored runtime directory");
        fs::write(repo.local_path().join(".run/output.json"), "{}")
            .expect("write ignored runtime file");

        let working_status = repo.status().expect("read working tree status");
        assert!(working_status
            .iter()
            .any(|status| status.path == "config.yml"));
        assert!(working_status.iter().any(|status| status.path == "new.yml"));
        assert!(working_status
            .iter()
            .all(|status| status.path != "README.md"));
        assert!(working_status
            .iter()
            .all(|status| !status.path.starts_with(".run/")));

        repo.add_all().expect("stage allowed files");
        let staged_diff = repo.diff_index_to_head().expect("diff index against HEAD");
        assert_eq!(staged_diff.stats.files_changed, 2);
        assert!(staged_diff.content.contains("before: true"));
        assert!(staged_diff.content.contains("after: true"));

        let second_commit = repo.commit("change configuration").expect("commit changes");
        assert_ne!(second_commit, initial_commit);
        let latest = repo.latest_commit().expect("read latest commit");
        assert_eq!(latest.oid, second_commit);
        assert_eq!(latest.message, "change configuration");
        assert_eq!(latest.author, "fixture");
        assert_eq!(latest.email, "fixture@localhost");
        assert_eq!(repo.history(10).expect("read simplified history").len(), 2);
        assert_eq!(repo.get_history(10).expect("read git history").len(), 2);

        repo.create_tag("v1.1.0").expect("create release tag");
        assert_eq!(repo.get_latest_tag().expect("find latest tag"), "v1.1.0");
        assert!(repo
            .list_tags()
            .expect("list tags")
            .contains(&"v1.0.0".to_string()));

        let by_tag = repo
            .diff_between_tags("v1.0.0", "v1.1.0")
            .expect("compare release tags");
        assert_eq!(by_tag.stats.files_changed, 2);
        assert_eq!(by_tag.files.len(), 2);
        let by_previous = repo
            .diff_with_previous_version("v1.1.0")
            .expect("compare against previous release");
        assert_eq!(by_previous.stats.files_changed, 2);
        let to_head = repo
            .diff_tag_to_head("v1.0.0")
            .expect("compare tag against HEAD");
        assert_eq!(to_head.stats.files_changed, 2);
        fs::remove_file(repo.local_path().join("README.md")).expect("remove ignored readme");
        fs::remove_dir_all(repo.local_path().join(".run")).expect("remove ignored runtime files");
        assert_eq!(
            repo.diff_latest_tag_to_head()
                .expect("compare latest tag against HEAD")
                .stats
                .files_changed,
            0
        );
        let commit_diff = repo
            .diff_commits(&initial_commit, &second_commit)
            .expect("compare commit ids");
        assert!(commit_diff.content.contains("after: true"));
        assert!(commit_diff.content.contains("new: true"));

        repo.create_branch("feature").expect("create local branch");
        assert!(repo
            .list_branches()
            .expect("list local branches")
            .contains(&"feature".to_string()));
        repo.raw_repo()
            .checkout_branch("feature")
            .expect("checkout feature branch");
        fs::write(repo.local_path().join("feature.yml"), "feature: true\n")
            .expect("write feature file");
        repo.add_all().expect("stage feature file");
        repo.commit("feature change").expect("commit feature file");
        repo.checkout("main").expect("checkout main branch");
        assert!(!repo.local_path().join("feature.yml").exists());

        repo.delete_tag("v1.1.0").expect("delete local tag");
        assert!(!repo
            .list_tags()
            .expect("list remaining tags")
            .contains(&"v1.1.0".to_string()));
    }
}
