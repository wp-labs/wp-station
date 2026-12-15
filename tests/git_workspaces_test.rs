use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;
use wp_git::{GitClient, GitConfig};
use wp_station::utils::SystemKind;

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git should be installed");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[tokio::test]
async fn configured_alpha_branch_is_cloned_and_pushed_without_changing_main() {
    let temp = TempDir::new().unwrap();
    let origin = temp.path().join("origin.git");
    let source = temp.path().join("source");
    let checkout = temp.path().join("checkout");
    let infra_checkout = temp.path().join("infra-checkout");
    fs::create_dir_all(&source).unwrap();
    git(
        temp.path(),
        &[
            "init",
            "--bare",
            "--initial-branch=main",
            origin.to_str().unwrap(),
        ],
    );
    git(&source, &["init", "--initial-branch=main"]);
    git(&source, &["config", "user.name", "Station Test"]);
    git(&source, &["config", "user.email", "station@test.local"]);
    fs::write(source.join("rule.txt"), "main\n").unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-m", "main"]);
    git(
        &source,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&source, &["push", "origin", "main"]);
    let main_sha = git(&source, &["rev-parse", "main"]);
    git(&source, &["checkout", "-b", "alpha"]);
    fs::write(source.join("rule.txt"), "alpha\n").unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-m", "alpha"]);
    git(&source, &["push", "origin", "alpha"]);

    let infra_client = GitClient::new(GitConfig::new(String::new(), String::new()));
    infra_client
        .clone_existing(origin.to_str().unwrap(), &infra_checkout)
        .await
        .unwrap();
    assert_eq!(git(&infra_checkout, &["branch", "--show-current"]), "main");
    assert_eq!(
        fs::read_to_string(infra_checkout.join("rule.txt")).unwrap(),
        "main\n"
    );

    let client =
        GitClient::new(GitConfig::new(String::new(), String::new()).with_branch("alpha".into()));
    let repo = client
        .clone_existing(origin.to_str().unwrap(), &checkout)
        .await
        .unwrap();
    assert_eq!(git(&checkout, &["branch", "--show-current"]), "alpha");
    repo.raw_repo().initialize_deployed_from_main().unwrap();
    assert_eq!(
        git(
            &checkout,
            &["rev-parse", "refs/station/branch-baselines/alpha"]
        ),
        git(&checkout, &["rev-parse", "refs/heads/alpha"])
    );
    assert_eq!(
        fs::read_to_string(checkout.join("rule.txt")).unwrap(),
        "alpha\n"
    );
    repo.raw_repo()
        .ensure_version_branch("v1.0.1-alpha")
        .unwrap();
    repo.raw_repo().checkout_branch("v1.0.1-alpha").unwrap();
    fs::write(checkout.join("rule.txt"), "station-alpha\n").unwrap();
    repo.add_all().unwrap();
    repo.commit("candidate").unwrap();
    repo.raw_repo()
        .merge_branch_into("alpha", "v1.0.1-alpha")
        .unwrap();
    repo.raw_repo().push_main().unwrap();
    let alpha_commit = repo
        .raw_repo()
        .raw_repo()
        .find_reference("refs/heads/alpha")
        .unwrap()
        .peel_to_commit()
        .unwrap();
    repo.raw_repo()
        .ensure_tag_at("v1.0.1-alpha", alpha_commit.id())
        .unwrap();
    repo.raw_repo().push_tag("v1.0.1-alpha").unwrap();
    assert_eq!(
        git(&origin, &["show", "refs/heads/alpha:rule.txt"]),
        "station-alpha"
    );
    assert_eq!(git(&origin, &["rev-parse", "refs/heads/main"]), main_sha);
    assert_eq!(
        git(&origin, &["rev-parse", "refs/tags/v1.0.1-alpha^{}"]),
        git(&origin, &["rev-parse", "refs/heads/alpha"])
    );
}

#[tokio::test]
async fn wfusion_partial_restore_keeps_other_workspace_files_and_does_not_move_main_early() {
    let temp = TempDir::new().expect("temporary directory should be created");
    let origin = temp.path().join("origin.git");
    let source = temp.path().join("source");
    let checkout = temp.path().join("checkout");
    fs::create_dir_all(&source).expect("source directory should be created");

    Command::new("git")
        .args(["init", "--bare", "--initial-branch=main"])
        .arg(&origin)
        .status()
        .expect("bare repository should be initialized");
    Command::new("git")
        .args(["init", "--initial-branch=main"])
        .current_dir(&source)
        .status()
        .expect("source repository should be initialized");
    git(&source, &["config", "user.name", "Station Test"]);
    git(&source, &["config", "user.email", "station-test@localhost"]);

    fs::create_dir_all(source.join("models")).expect("models directory should be created");
    fs::create_dir_all(source.join("conf")).expect("conf directory should be created");
    fs::write(source.join("models/rule.wfl"), "baseline rule\n")
        .expect("baseline rule should be written");
    fs::write(source.join("conf/wfusion.toml"), "baseline config\n")
        .expect("baseline config should be written");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-m", "baseline"]);
    git(&source, &["tag", "v1.0.0"]);

    fs::write(source.join("models/rule.wfl"), "new rule\n").expect("rule should be updated");
    fs::write(source.join("conf/wfusion.toml"), "new config\n").expect("config should be updated");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-m", "main updates"]);
    git(
        &source,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&source, &["push", "-u", "origin", "main", "--tags"]);

    let client = GitClient::new(GitConfig::new(String::new(), String::new()));
    let repo = client
        .clone_existing(origin.to_str().unwrap(), &checkout)
        .await
        .expect("local repository should clone");
    let main_before = git(&checkout, &["rev-parse", "refs/heads/main"]);
    let (previous_head, candidate) = repo
        .create_candidate_from_tag_paths(
            "v1.0.0",
            "restore-test",
            "restore models only",
            &["models"],
        )
        .expect("models-only restore candidate should be created");

    assert_eq!(previous_head, main_before);
    assert_eq!(
        git(&checkout, &["rev-parse", "refs/heads/main"]),
        main_before
    );
    assert_eq!(
        git(
            &checkout,
            &["show", &format!("{candidate}:models/rule.wfl")]
        ),
        "baseline rule"
    );
    assert_eq!(
        git(
            &checkout,
            &["show", &format!("{candidate}:conf/wfusion.toml")]
        ),
        "new config"
    );

    repo.promote_candidate(&previous_head, &candidate)
        .expect("candidate should promote after validation");
    assert_eq!(git(&checkout, &["rev-parse", "refs/heads/main"]), candidate);
    assert_eq!(
        git(&origin, &["show", "refs/heads/main:models/rule.wfl"]),
        "baseline rule"
    );
    assert_eq!(
        git(&origin, &["show", "refs/heads/main:conf/wfusion.toml"]),
        "new config"
    );
}

#[tokio::test]
async fn switching_remote_discards_old_tags_and_version_branches() {
    let temp = TempDir::new().expect("temporary directory should be created");
    let old_origin = temp.path().join("old.git");
    let new_origin = temp.path().join("new.git");
    let old_source = temp.path().join("old-source");
    let new_source = temp.path().join("new-source");
    let checkout = temp.path().join("checkout");
    fs::create_dir_all(&old_source).expect("old source should be created");
    fs::create_dir_all(&new_source).expect("new source should be created");

    for origin in [&old_origin, &new_origin] {
        let output = Command::new("git")
            .args(["init", "--bare", "--initial-branch=main"])
            .arg(origin)
            .output()
            .expect("git should be installed");
        assert!(output.status.success());
    }

    for (source, origin, filename, contents) in [
        (&old_source, &old_origin, "old.txt", "old remote"),
        (&new_source, &new_origin, "new.txt", "new remote"),
    ] {
        let output = Command::new("git")
            .args(["init", "--initial-branch=main"])
            .current_dir(source)
            .output()
            .expect("git should be installed");
        assert!(output.status.success());
        git(source, &["config", "user.name", "Station Test"]);
        git(source, &["config", "user.email", "station-test@localhost"]);
        fs::write(source.join(filename), contents).expect("fixture should be written");
        git(source, &["add", "."]);
        git(source, &["commit", "-m", "initial"]);
        if filename == "old.txt" {
            git(source, &["tag", "v9.9.9"]);
        }
        git(
            source,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git(source, &["push", "-u", "origin", "main", "--tags"]);
    }

    let client = GitClient::new(GitConfig::new(String::new(), String::new()));
    let repo = client
        .clone_existing(old_origin.to_str().unwrap(), &checkout)
        .await
        .expect("old remote should clone");
    repo.raw_repo()
        .ensure_version_branch("v9.9.9")
        .expect("old release branch should exist for fixture");
    repo.raw_repo()
        .raw_repo()
        .remote_set_url("origin", new_origin.to_str().unwrap())
        .expect("origin should point to the new remote");

    repo.raw_repo()
        .clear_history_for_remote_switch()
        .expect("old tracking refs should be cleared");
    repo.raw_repo()
        .fetch_all()
        .expect("new remote should fetch");
    repo.raw_repo()
        .reset_main_to_origin()
        .expect("new remote main should become the local baseline");

    assert!(
        repo.list_tags()
            .expect("tags should be readable")
            .is_empty()
    );
    assert_eq!(
        repo.raw_repo()
            .list_branches()
            .expect("branches should be readable"),
        vec!["main"]
    );
    assert_eq!(git(&checkout, &["show", "main:new.txt"]), "new remote");
    assert_ne!(
        git(&checkout, &["rev-parse", "refs/heads/main"]),
        git(&old_source, &["rev-parse", "refs/heads/main"])
    );
}

#[tokio::test]
async fn local_main_ahead_of_origin_is_preserved_for_publish_retry() {
    let temp = TempDir::new().expect("temporary directory should be created");
    let origin = temp.path().join("origin.git");
    let source = temp.path().join("source");
    let checkout = temp.path().join("checkout");
    fs::create_dir_all(&source).expect("source directory should be created");
    for (path, args) in [
        (&origin, vec!["init", "--bare", "--initial-branch=main"]),
        (&source, vec!["init", "--initial-branch=main"]),
    ] {
        let output = Command::new("git")
            .args(args)
            .arg(path)
            .output()
            .expect("git should be installed");
        assert!(output.status.success());
    }
    git(&source, &["config", "user.name", "Station Test"]);
    git(&source, &["config", "user.email", "station-test@localhost"]);
    fs::write(source.join("rule.wfl"), "base\n").expect("base file should be written");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-m", "base"]);
    git(
        &source,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&source, &["push", "-u", "origin", "main"]);

    let client = GitClient::new(GitConfig::new(String::new(), String::new()));
    let checkout_repo = client
        .clone_existing(origin.to_str().unwrap(), &checkout)
        .await
        .expect("origin should clone");
    git(&checkout, &["config", "user.name", "Station Test"]);
    git(
        &checkout,
        &["config", "user.email", "station-test@localhost"],
    );
    fs::write(checkout.join("rule.wfl"), "local publish commit\n")
        .expect("local publish file should be written");
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "-m", "prepared release"]);
    let local_main = git(&checkout, &["rev-parse", "refs/heads/main"]);

    checkout_repo
        .raw_repo()
        .fetch_all()
        .expect("unchanged origin should fetch");
    checkout_repo
        .raw_repo()
        .fast_forward_main_from_origin()
        .expect("local main ahead after a failed push must remain retryable");
    assert_eq!(
        git(&checkout, &["rev-parse", "refs/heads/main"]),
        local_main
    );
}

#[test]
fn legacy_wfusion_workspace_identifier_normalizes_to_sec() {
    let legacy = "wfusion"
        .parse::<SystemKind>()
        .expect("legacy value should parse");
    let canonical = "wfusion-sec"
        .parse::<SystemKind>()
        .expect("canonical value should parse");
    assert_eq!(legacy, SystemKind::WfusionSec);
    assert_eq!(legacy.as_ref(), "wfusion-sec");
    assert_eq!(canonical.as_ref(), "wfusion-sec");
}
