use rand::RngExt;
use sea_orm::ConnectionTrait;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use tokio::sync::OnceCell;
use wp_station::db::get_pool;
use wp_station::server::RepoLayout;
use wp_station::utils::{SystemKind, layout_for_system};
use wp_station::{Setting, init_pool};

static SETTINGS: OnceCell<Setting> = OnceCell::const_new();
static MIGRATIONS_DONE: OnceCell<()> = OnceCell::const_new();
static TEST_BASE_ROOT: OnceLock<PathBuf> = OnceLock::new();

fn init_test_environment() {
    TEST_BASE_ROOT.get_or_init(|| {
        let base = std::env::temp_dir().join(format!("wp-station-tests-{}", std::process::id()));
        let sqlite_db = base.join("station-test.db");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("failed to create test workspace root");
        std::fs::File::create(&sqlite_db).expect("failed to create test sqlite database file");
        let remotes = base.join("remotes");
        fs::create_dir_all(&remotes).expect("create test remote directory");
        for name in [
            "wparse-models",
            "wparse-infra",
            "wfusion-sec",
            "wfusion-ops",
        ] {
            let remote = remotes.join(format!("{name}.git"));
            let seed = base.join("seed").join(name);
            fs::create_dir_all(&seed).expect("create seed repository directory");
            run_git(&remotes, &["init", "--bare", remote.to_str().unwrap()]);
            run_git(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
            run_git(&seed, &["init", "-b", "main"]);
            run_git(&seed, &["config", "user.name", "Station Test"]);
            run_git(&seed, &["config", "user.email", "station@test.local"]);
            fs::write(seed.join("README.md"), "Test repository\n").expect("write seed file");
            run_git(&seed, &["add", "."]);
            run_git(&seed, &["commit", "-m", "test baseline"]);
            run_git(
                &seed,
                &["remote", "add", "origin", remote.to_str().unwrap()],
            );
            run_git(&seed, &["push", "origin", "main"]);
        }
        unsafe {
            std::env::set_var(
                "WP_STATION__DATABASE__URL",
                format!("sqlite://{}", sqlite_db.display()),
            );
            std::env::set_var("WP_STATION__DATABASE__MAX_CONNECTIONS", "1");
            std::env::set_var("WP_STATION__DATABASE__MIN_CONNECTIONS", "1");
            std::env::set_var("WARP_STATION_SKIP_GITEA", "1");
            std::env::set_var("WARP_STATION_SKIP_RULE_CHECK", "1");
            std::env::set_var("WARP_STATION_SKIP_SANDBOX", "1");
            std::env::set_var("WP_STATION_TEST_WORKSPACE_ROOT", &base);
            for (key, name) in [
                ("WP_STATION__GIT__WPARSE_MODELS_URL", "wparse-models"),
                ("WP_STATION__GIT__WPARSE_INFRA_URL", "wparse-infra"),
                ("WP_STATION__GIT__WFUSION_SEC_URL", "wfusion-sec"),
                ("WP_STATION__GIT__WFUSION_METRICS_URL", "wfusion-ops"),
            ] {
                std::env::set_var(key, remotes.join(format!("{name}.git")));
            }
            std::env::remove_var("WP_STATION_DEVICE_TOKEN_KEY");
        }
        assert_eq!(
            wp_station::utils::device_token::initialize_key()
                .expect("initialize test device token key"),
            wp_station::utils::device_token::KeySource::BuiltIn,
        );
        base
    });
}

fn run_git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

pub async fn setup_db() {
    init_test_environment();

    let setting = SETTINGS
        .get_or_init(|| async {
            init_test_environment();
            Setting::load()
        })
        .await
        .clone();

    // Always reinitialize the pool so each test owns a fresh Sqlx connection
    init_pool(&setting.database)
        .await
        .expect("failed to initialize database pool");

    MIGRATIONS_DONE
        .get_or_init(|| async {
            let pool = get_pool();
            use wp_station_migrations::{Migrator, MigratorTrait};
            Migrator::up(pool.inner(), None)
                .await
                .expect("failed to run migrations");
        })
        .await;

    get_pool()
        .inner()
        .execute_unprepared("DELETE FROM workspace_git_locks")
        .await
        .expect("clear test workspace locks");

    cleanup_test_artifacts().await;
}

pub fn test_base_root() -> PathBuf {
    init_test_environment();
    TEST_BASE_ROOT
        .get()
        .expect("test base root initialized")
        .clone()
}

pub fn test_models_root() -> PathBuf {
    init_test_environment();
    layout_for_system(SystemKind::Wparse).models_root
}

pub fn test_infra_root() -> PathBuf {
    init_test_environment();
    layout_for_system(SystemKind::Wparse).infra_root
}

pub fn test_connectors_root() -> PathBuf {
    test_infra_root()
}

pub fn test_project_layout() -> RepoLayout {
    RepoLayout {
        models_root: test_models_root(),
        infra_root: test_infra_root(),
        connectors_root: test_connectors_root(),
        single_repo: false,
    }
}

pub fn resolve_project_path(relative: impl AsRef<Path>) -> PathBuf {
    let relative = relative.as_ref();
    if relative.is_absolute() {
        return relative.to_path_buf();
    }

    let mut components = relative.components();
    let first = components
        .next()
        .and_then(|component| component.as_os_str().to_str())
        .unwrap_or_default();

    match first {
        "conf" | "topology" => test_infra_root().join(relative),
        "connectors" => test_connectors_root().join(relative),
        ".run" | "models" => test_models_root().join(relative),
        _ => test_models_root().join(relative),
    }
}

pub fn remove_project_path(relative: impl AsRef<std::path::Path>) {
    let path = resolve_project_path(relative);
    if path.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}

pub fn rand_suffix() -> String {
    rand::rng().random_range(10_000..99_999).to_string()
}

pub fn unique_name(prefix: &str) -> String {
    format!("{prefix}-{}", rand_suffix())
}

async fn cleanup_test_artifacts() {
    let wparse_layout = layout_for_system(SystemKind::Wparse);
    let wfusion_layout = layout_for_system(SystemKind::WfusionSec);
    let wfusion_ops_layout = layout_for_system(SystemKind::WfusionMetrics);
    for (path, remote_name) in [
        (&wparse_layout.models_root, "wparse-models"),
        (&wparse_layout.infra_root, "wparse-infra"),
        (&wfusion_layout.models_root, "wfusion-sec"),
        (&wfusion_ops_layout.models_root, "wfusion-ops"),
    ] {
        let _ = fs::remove_dir_all(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create test checkout directory");
        }
        let remote = test_base_root()
            .join("remotes")
            .join(format!("{remote_name}.git"));
        run_git(
            test_base_root().as_path(),
            &["clone", remote.to_str().unwrap(), path.to_str().unwrap()],
        );
    }
}
