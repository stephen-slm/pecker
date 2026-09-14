use std::fs;
use std::path::Path;
use std::process::Command;

use peeker::domain::VcsSnapshot;
use peeker::vcs::gitbutler::{GitButlerBackend, GitButlerReviewRequest};
use tempfile::TempDir;

#[test]
fn resolves_one_branch_without_leaking_a_parallel_stack() {
    let fixture = fixture_repository();
    let status = status_json(&fixture);
    let status_before = git(fixture.directory.path(), ["status", "--porcelain"]);

    let snapshot = GitButlerBackend::default()
        .snapshot_from_status_json(
            &GitButlerReviewRequest {
                repository: fixture.directory.path().to_owned(),
                branch: "els-source-timestamp-drift".to_owned(),
                base: None,
            },
            &status,
        )
        .unwrap();

    assert_eq!(snapshot.commits.len(), 2);
    assert_eq!(snapshot.commits[0].oid.as_str(), fixture.selected_old);
    assert_eq!(snapshot.commits[1].oid.as_str(), fixture.selected_new);
    assert_eq!(
        snapshot.commits[0].gitbutler_change_id.as_deref(),
        Some("stable-change-old")
    );
    assert!(snapshot
        .commits
        .iter()
        .all(|commit| commit.oid.as_str() != fixture.parallel));
    assert_eq!(snapshot.range.base_oid.as_str(), fixture.base);
    assert_eq!(snapshot.warnings[0].code, "uncommitted_changes_excluded");
    assert_eq!(
        snapshot.vcs,
        VcsSnapshot::GitButler {
            workspace_ref: "gitbutler/workspace".to_owned(),
            stack_id: "h0".to_owned(),
            stack_name: "review-stack".to_owned(),
            branch_name: "els-source-timestamp-drift".to_owned(),
            applied: true,
        }
    );
    assert_eq!(
        git(fixture.directory.path(), ["status", "--porcelain"]),
        status_before
    );
}

#[test]
fn unknown_branch_error_lists_available_full_names() {
    let fixture = fixture_repository();
    let error = GitButlerBackend::default()
        .snapshot_from_status_json(
            &GitButlerReviewRequest {
                repository: fixture.directory.path().to_owned(),
                branch: "missing".to_owned(),
                base: None,
            },
            &status_json(&fixture),
        )
        .unwrap_err();

    let message = error.to_string();
    assert!(message.contains("els-source-timestamp-drift"));
    assert!(message.contains("parallel-work"));
}

struct Fixture {
    directory: TempDir,
    base: String,
    selected_old: String,
    selected_new: String,
    parallel: String,
}

fn fixture_repository() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    git(directory.path(), ["init", "-b", "main"]);
    git(directory.path(), ["config", "user.name", "Peeker Test"]);
    git(
        directory.path(),
        ["config", "user.email", "peeker@example.test"],
    );

    fs::write(directory.path().join("base.txt"), "base\n").unwrap();
    git(directory.path(), ["add", "base.txt"]);
    git(directory.path(), ["commit", "-m", "base"]);
    let base = git(directory.path(), ["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    fs::write(directory.path().join("selected.txt"), "first\n").unwrap();
    git(directory.path(), ["add", "selected.txt"]);
    git(directory.path(), ["commit", "-m", "selected old"]);
    let selected_old = git(directory.path(), ["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    fs::write(directory.path().join("selected.txt"), "first\nsecond\n").unwrap();
    git(directory.path(), ["add", "selected.txt"]);
    git(directory.path(), ["commit", "-m", "selected new"]);
    let selected_new = git(directory.path(), ["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    git(directory.path(), ["switch", "-c", "parallel", &base]);
    fs::write(directory.path().join("parallel.txt"), "parallel\n").unwrap();
    git(directory.path(), ["add", "parallel.txt"]);
    git(directory.path(), ["commit", "-m", "parallel"]);
    let parallel = git(directory.path(), ["rev-parse", "HEAD"])
        .trim()
        .to_owned();

    Fixture {
        directory,
        base,
        selected_old,
        selected_new,
        parallel,
    }
}

fn status_json(fixture: &Fixture) -> String {
    include_str!("fixtures/gitbutler-status.json")
        .replace("{{BASE}}", &fixture.base)
        .replace("{{SELECTED_OLD}}", &fixture.selected_old)
        .replace("{{SELECTED_NEW}}", &fixture.selected_new)
        .replace("{{PARALLEL}}", &fixture.parallel)
}

fn git<I, S>(repository: &Path, arguments: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
