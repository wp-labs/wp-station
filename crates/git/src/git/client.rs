use std::path::Path;

use crate::types::GitError;

use super::local_repo::LocalRepository;
pub use crate::types::GitConfig;

/// 通用 Git 客户端，只负责 clone/open 等 Git transport 操作，不访问托管平台 API。
#[derive(Clone)]
pub struct GitClient {
    config: GitConfig,
}

impl GitClient {
    pub fn new(config: GitConfig) -> Self {
        Self { config }
    }

    pub fn branch(&self) -> String {
        self.config.default_branch()
    }

    pub async fn clone_existing<P: AsRef<Path>>(
        &self,
        clone_url: &str,
        local_path: P,
    ) -> Result<LocalRepository, GitError> {
        // 凭证只交给 transport callback，不写进 origin URL。
        let mut callbacks = git2::RemoteCallbacks::new();
        let username = self.config.username.clone();
        let password = self.config.password.clone();
        callbacks.credentials(move |_url, username_from_url, allowed| {
            if allowed.contains(git2::CredentialType::USER_PASS_PLAINTEXT)
                && !username.is_empty()
                && !password.is_empty()
            {
                git2::Cred::userpass_plaintext(
                    username_from_url.unwrap_or(&username),
                    password.as_str(),
                )
            } else if allowed.contains(git2::CredentialType::SSH_KEY) {
                git2::Cred::ssh_key_from_agent(username_from_url.unwrap_or("git"))
            } else {
                git2::Cred::default()
            }
        });
        let mut fetch_options = git2::FetchOptions::new();
        fetch_options.remote_callbacks(callbacks);
        let mut builder = git2::build::RepoBuilder::new();
        builder.branch(&self.config.default_branch());
        builder.fetch_options(fetch_options);
        builder
            .clone(clone_url, local_path.as_ref())
            .map_err(|error| {
                let message = error.to_string();
                match (error.code(), error.class()) {
                    (git2::ErrorCode::Auth, _) => GitError::Auth(message),
                    (git2::ErrorCode::NotFound, _) => GitError::NotFound(message),
                    (_, git2::ErrorClass::Net | git2::ErrorClass::Http | git2::ErrorClass::Ssh) => {
                        GitError::Network(message)
                    }
                    _ => GitError::Git2(error),
                }
            })?;

        LocalRepository::new(self.config.clone(), local_path.as_ref().to_path_buf())
    }

    pub fn open<P: AsRef<Path>>(&self, local_path: P) -> Result<LocalRepository, GitError> {
        LocalRepository::new(self.config.clone(), local_path.as_ref().to_path_buf())
    }
}
