use wp_station::db::RuleType;
use wp_station::utils::SystemKind;
use wp_station::utils::project_check::{ProjectCheckTarget, validate_project_in_dir};

#[test]
fn oml_validation_loads_project_with_git_placeholders() {
    let project = tempfile::tempdir().expect("temporary project");
    std::fs::create_dir_all(project.path().join("conf")).unwrap();
    std::fs::write(
        project.path().join("conf/wparse.toml"),
        r#"version = "1.0"
robust = "normal"
[models]
wpl = "./models/wpl"
oml = "./models/oml"
[topology]
sources = "./topology/sources"
sinks = "./topology/sinks"
[project_remote]
enabled = true
username = "${SEC_WP_GIT_USER}"
password = "${SEC_WP_GIT_TOKEN}"
[project_remote.models]
repo = "https://example.invalid/models"
init_version = "1.0.0"
"#,
    )
    .unwrap();

    let result = validate_project_in_dir(
        SystemKind::Wparse,
        project.path(),
        ProjectCheckTarget::RuleType(RuleType::Oml),
    );
    if let Err(error) = result {
        assert!(
            !error.to_string().contains("load engine config failed"),
            "project configuration did not load: {error}"
        );
    }
}
