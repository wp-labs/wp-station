use wp_station::utils::SystemKind;
use wp_station::{DatabaseConf, DatabaseKind, Setting};

#[test]
fn git_config_uses_new_names_and_workspace_branches() {
    let git: wp_station::server::setting::GitConf = toml::from_str(
        r#"
wp_models_url = "https://example.test/wp-models"
wp_infra_url = "https://example.test/wp-infra"
wf_sec_url = "https://example.test/wf-sec"
wf_ops_url = "https://example.test/wf-ops"
wp_models_branch = "alpha"
wp_infra_branch = "beta"
wf_sec_branch = "beta"
"#,
    )
    .unwrap();
    let setting = Setting {
        git,
        ..Setting::default()
    };
    assert_eq!(setting.git_target_branch(SystemKind::Wparse), "alpha");
    assert_eq!(
        setting
            .git_target_branch_for_area(SystemKind::Wparse, wp_station::utils::ProjectArea::Infra),
        "beta"
    );
    assert_eq!(setting.git_target_branch(SystemKind::WfusionSec), "beta");
    assert_eq!(setting.git_target_branch(SystemKind::WfusionOps), "main");
    assert_eq!(
        setting.git_baseline_version(SystemKind::Wparse),
        "v1.0.0-alpha"
    );
}

#[test]
fn old_git_url_keys_remain_readable() {
    let git: wp_station::server::setting::GitConf = toml::from_str(
        "wparse_models_url = 'https://example.test/old'\nwfusion_ops_url = 'https://example.test/ops'",
    ).unwrap();
    let setting = Setting {
        git,
        ..Setting::default()
    };
    assert_eq!(
        setting.git_remote_url(SystemKind::Wparse, wp_station::utils::ProjectArea::Models),
        "https://example.test/old"
    );
    assert_eq!(
        setting.git_remote_url(
            SystemKind::WfusionOps,
            wp_station::utils::ProjectArea::Models
        ),
        "https://example.test/ops"
    );
}

#[test]
fn test_database_conf_connection_string_helpers() {
    let conf = DatabaseConf::default();
    let base = conf.connection_string();
    assert!(base.contains(&conf.name));

    let with_options = conf.connection_string_with_options();
    assert!(with_options.ends_with(&format!("?sslmode={}", conf.ssl_mode)));
}

#[test]
fn test_database_conf_prefers_sqlite_url_when_present() {
    let conf = DatabaseConf {
        url: "sqlite:///tmp/wp-station/station.db".to_string(),
        ..DatabaseConf::default()
    };

    assert_eq!(conf.database_kind(), DatabaseKind::Sqlite);
    assert_eq!(conf.connection_string(), conf.url);
    assert_eq!(conf.connection_string_with_options(), conf.url);
    assert!(conf.safe_summary().contains("/tmp/wp-station/station.db"));
}

#[test]
fn test_database_conf_resolves_relative_sqlite_url_to_workspace() {
    let conf = DatabaseConf {
        url: "sqlite://db/station.db".to_string(),
        ..DatabaseConf::default()
    };

    let expected = format!(
        "sqlite://{}/db/station.db",
        Setting::workspace_root().display()
    );
    assert_eq!(conf.connection_string(), expected);
    assert_eq!(conf.connection_string_with_options(), expected);
}

#[test]
fn test_database_conf_deserializes_with_sqlite_url_only() {
    let conf: DatabaseConf = toml::from_str(
        r#"
url = "sqlite:///tmp/wp-station/station.db"
"#,
    )
    .expect("sqlite-only database config should deserialize");

    assert_eq!(conf.database_kind(), DatabaseKind::Sqlite);
    assert_eq!(
        conf.connection_string(),
        "sqlite:///tmp/wp-station/station.db"
    );
    assert_eq!(conf.host, "localhost");
    assert_eq!(conf.port, 5432);
}

#[test]
fn test_database_conf_keeps_postgres_url_mode() {
    let conf = DatabaseConf {
        url: "postgresql://station:secret@db.example.com:5432/wp-station".to_string(),
        ..DatabaseConf::default()
    };

    assert_eq!(conf.database_kind(), DatabaseKind::Postgres);
    assert_eq!(conf.connection_string(), conf.url);
    assert_eq!(conf.connection_string_with_options(), conf.url);
    assert_eq!(conf.safe_summary(), "postgres:url(provided)");
}

#[test]
fn test_workspace_root_points_to_existing_dir() {
    let root = Setting::workspace_root();
    assert!(root.exists(), "workspace root should exist: {:?}", root);
}

#[test]
fn test_setting_default_values() {
    let setting = wp_station::server::setting::Setting::default();
    assert_eq!(setting.web.port, 8081);
    assert_eq!(setting.database.port, 5432);
    assert_eq!(setting.assist.base_url, String::new());
}
