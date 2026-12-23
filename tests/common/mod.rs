use rand::RngExt;
use std::cell::RefCell;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use tempfile::TempDir;
use wp_station::db::get_pool;
use wp_station::init_pool;
use wp_station::server::{DatabaseConf, RepoLayout};
use wp_station::utils::{SystemKind, layout_for_system};

static TEST_CONTEXT_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static TEST_CONTEXT: RefCell<Option<TestContext>> = const { RefCell::new(None) };
}

struct TestContext {
    test_name: String,
    initial_working_directory: PathBuf,
    root: TempDir,
    previous_environment: Vec<(String, Option<OsString>)>,
    database_initialized: bool,
    _lock: MutexGuard<'static, ()>,
}

impl TestContext {
    fn new(test_name: String) -> Self {
        // Keep the process-global DB pool and environment overrides scoped to one test thread.
        let lock = TEST_CONTEXT_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let initial_working_directory =
            env::current_dir().expect("read test process working directory");
        let root = tempfile::tempdir().expect("create isolated test workspace");
        let assist_url = mock_assist_service_url();
        let mut previous_environment = Vec::new();

        set_test_environment(
            &mut previous_environment,
            "WP_STATION_TEST_WORKSPACE_ROOT",
            Some(root.path().as_os_str()),
        );
        set_test_environment(
            &mut previous_environment,
            "WP_STATION__DATABASE__URL",
            Some(OsString::from("sqlite://:memory:").as_os_str()),
        );
        set_test_environment(
            &mut previous_environment,
            "WP_STATION__DATABASE__MAX_CONNECTIONS",
            Some(OsString::from("1").as_os_str()),
        );
        set_test_environment(
            &mut previous_environment,
            "WP_STATION__DATABASE__MIN_CONNECTIONS",
            Some(OsString::from("1").as_os_str()),
        );
        set_test_environment(
            &mut previous_environment,
            "WP_STATION__ASSIST__BASE_URL",
            Some(OsString::from(assist_url).as_os_str()),
        );
        for key in [
            "WP_STATION_SKIP_GIT_SYNC",
            "WARP_STATION_SKIP_GITEA",
            "WARP_STATION_SKIP_RULE_CHECK",
            "WARP_STATION_SKIP_SANDBOX",
        ] {
            set_test_environment(
                &mut previous_environment,
                key,
                Some(OsString::from("1").as_os_str()),
            );
        }
        for key in [
            "WP_KSYNC_TARGET_URL",
            "WP_KSYNC_ASSET_TARGET_URL",
            "WP_KSYNC_ASSET_SOURCE_HOST",
            "WP_KSYNC_ASSET_SOURCE_PORT",
            "WP_KSYNC_ASSET_SOURCE_DATABASE",
            "WP_KSYNC_ASSET_SOURCE_USERNAME",
            "WP_KSYNC_ASSET_SOURCE_PASSWORD",
            "WP_KSYNC_ASSET_CRON",
            "WP_KSYNC_ASSET_CRON_HOST",
            "WP_KSYNC_ASSET_READER_ROLE",
            "WP_KSYNC_GEO_TARGET_URL",
            "WP_KSYNC_GEO_MAX_ROWS",
            "WP_KSYNC_MMDB_DIR",
            "WP_KSYNC_MMDB_WORK_DIR",
            "WP_KSYNC_INTEL_TARGET_URL",
            "WP_KSYNC_DORIS_HOST",
            "WP_KSYNC_DORIS_PORT",
            "WP_KSYNC_DORIS_USER",
            "WP_KSYNC_DORIS_PASSWORD",
            "WP_KSYNC_INTEL_INTERVAL",
            "WP_KSYNC_ATTCK_INTERVAL",
            "WP_KSYNC_REDIS_URL",
            "WP_KSYNC_AGENT_PROMETHEUS_URL",
            "WP_KSYNC_AGENT_INTERVAL",
        ] {
            set_test_environment(&mut previous_environment, key, None);
        }

        seed_workspace_fixtures(root.path());
        let mock_tool_dir = root.path().join("mock-bin");
        fs::create_dir_all(&mock_tool_dir).expect("create mock tool directory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let wfadm = mock_tool_dir.join("wfadm");
            fs::write(&wfadm, "#!/bin/sh\nexit 0\n").expect("write mock wfadm");
            let mut permissions = fs::metadata(&wfadm)
                .expect("read mock wfadm permissions")
                .permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&wfadm, permissions).expect("make mock wfadm executable");
        }
        #[cfg(windows)]
        fs::write(
            mock_tool_dir.join("wfadm.bat"),
            "@echo off\r\nexit /b 0\r\n",
        )
        .expect("write mock wfadm");

        let mut search_path = vec![mock_tool_dir];
        search_path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        let search_path = env::join_paths(search_path).expect("build test PATH");
        set_test_environment(
            &mut previous_environment,
            "PATH",
            Some(search_path.as_os_str()),
        );

        set_test_environment(
            &mut previous_environment,
            "WP_STATION_DEVICE_TOKEN_KEY",
            None,
        );

        Self {
            test_name,
            initial_working_directory,
            root,
            previous_environment,
            database_initialized: false,
            _lock: lock,
        }
    }
}

fn seed_workspace_fixtures(root: &Path) {
    let fixture_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for repo in [
        "wparse-models",
        "wparse-infra",
        "wfusion-sec",
        "wfusion-ops",
    ] {
        let fixture_repo = if repo == "wfusion-ops" {
            "wfusion-sec"
        } else {
            repo
        };
        let source = fixture_root.join(fixture_repo);
        let destination = root.join("git_repos").join(repo);
        copy_fixture_tree(&source, &destination);
    }

    for directory in [
        "git_repos/wparse-models/models/wpl",
        "git_repos/wparse-models/models/oml",
        "git_repos/wparse-models/models/knowledge",
        "git_repos/wparse-infra/topology/sinks/business.d",
        "git_repos/wparse-infra/topology/sinks/infra.d",
        "git_repos/wparse-infra/connectors/source.d",
        "git_repos/wparse-infra/connectors/sink.d",
        "git_repos/wfusion-sec/models/rules",
        "git_repos/wfusion-sec/models/schemas",
        "git_repos/wfusion-sec/models/scenarios",
        "git_repos/wfusion-sec/topology/sinks/business.d",
        "git_repos/wfusion-sec/topology/sinks/infra.d",
        "git_repos/wfusion-ops/models/rules",
        "git_repos/wfusion-ops/models/schemas",
        "git_repos/wfusion-ops/models/scenarios",
        "git_repos/wfusion-ops/topology/sinks/business.d",
        "git_repos/wfusion-ops/topology/sinks/infra.d",
    ] {
        fs::create_dir_all(root.join(directory))
            .expect("create isolated project fixture directory");
    }
}

fn copy_fixture_tree(source: &Path, destination: &Path) {
    if !source.exists() {
        return;
    }
    fs::create_dir_all(destination).expect("create fixture destination");
    for entry in fs::read_dir(source).expect("read fixture directory") {
        let entry = entry.expect("read fixture entry");
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        if source_path.is_dir() {
            copy_fixture_tree(&source_path, &destination_path);
        } else {
            fs::copy(source_path, destination_path).expect("copy fixture file");
        }
    }
}

impl Drop for TestContext {
    fn drop(&mut self) {
        let _ = env::set_current_dir(&self.initial_working_directory);
        for (key, value) in self.previous_environment.drain(..).rev() {
            unsafe {
                if let Some(value) = value {
                    env::set_var(key, value);
                } else {
                    env::remove_var(key);
                }
            }
        }
    }
}

fn set_test_environment(
    previous: &mut Vec<(String, Option<OsString>)>,
    key: &str,
    value: Option<&std::ffi::OsStr>,
) {
    previous.push((key.to_string(), env::var_os(key)));
    unsafe {
        if let Some(value) = value {
            env::set_var(key, value);
        } else {
            env::remove_var(key);
        }
    }
}

fn test_root() -> PathBuf {
    // libtest names each test thread after the test case. Keep this fallback
    // stable for helper calls made outside a named test thread.
    let test_name = std::thread::current()
        .name()
        .unwrap_or("unnamed-integration-test")
        .to_string();
    let replace_context = TEST_CONTEXT.with(|context| {
        context
            .borrow()
            .as_ref()
            .is_none_or(|context| context.test_name != test_name)
    });

    if replace_context {
        let previous = TEST_CONTEXT.with(|context| context.borrow_mut().take());
        // Restore the previous test's environment and release its serialization
        // lock before constructing the next context.
        drop(previous);
        let next = TestContext::new(test_name);
        TEST_CONTEXT.with(|context| *context.borrow_mut() = Some(next));
    }

    TEST_CONTEXT.with(|context| {
        let context = context.borrow();
        context
            .as_ref()
            .expect("test context initialized")
            .root
            .path()
            .to_path_buf()
    })
}

pub async fn setup_db() {
    let root = test_root();
    let needs_database = TEST_CONTEXT.with(|context| {
        !context
            .borrow()
            .as_ref()
            .expect("test context initialized")
            .database_initialized
    });
    if !needs_database {
        return;
    }

    let database_path = root.join("database").join("station-test.db");
    let config = DatabaseConf {
        url: format!("sqlite://{}", database_path.display()),
        max_connections: 1,
        min_connections: 1,
        ..DatabaseConf::default()
    };
    init_pool(&config)
        .await
        .expect("initialize isolated SQLite database");

    wp_station::utils::device_token::initialize_key().expect("initialize device token key");

    use wp_station_migrations::{Migrator, MigratorTrait};
    let pool = get_pool();
    Migrator::up(pool.inner(), None)
        .await
        .expect("migrate isolated SQLite database");

    TEST_CONTEXT.with(|context| {
        context
            .borrow_mut()
            .as_mut()
            .expect("test context initialized")
            .database_initialized = true;
    });
}

fn mock_assist_service_url() -> String {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock assist service");
        let address = listener.local_addr().expect("mock assist address");
        std::thread::Builder::new()
            .name("mock-assist-service".to_string())
            .spawn(move || {
                for incoming in listener.incoming() {
                    let Ok(mut stream) = incoming else { continue };
                    let mut request = [0_u8; 8192];
                    let _ = stream.read(&mut request);
                    let body = r#"{"status":"pending","data":{"status":"pending"}}"#;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
            })
            .expect("start mock assist service");
        format!("http://{address}")
    })
    .clone()
}

pub fn test_base_root() -> PathBuf {
    test_root()
}

pub fn test_models_root() -> PathBuf {
    test_root();
    layout_for_system(SystemKind::Wparse).models_root
}

pub fn test_infra_root() -> PathBuf {
    test_root();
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
        _ => test_models_root().join(relative),
    }
}

pub fn remove_project_path(relative: impl AsRef<Path>) {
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
