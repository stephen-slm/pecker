use std::fs;
use std::path::Path;
use std::process::Command;

use peeker::domain::VcsSnapshot;
use peeker::error::PeekerError;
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

#[test]
fn rejects_gaps_duplicates_and_parallel_commits_after_bulk_history_loading() {
    let fixture = fixture_repository();
    let commits = long_history(&fixture, 3);
    for (name, selected) in [
        ("gap", vec![commits[0].as_str(), commits[2].as_str()]),
        ("duplicate", vec![commits[0].as_str(), commits[0].as_str()]),
        (
            "parallel",
            vec![
                fixture.selected_new.as_str(),
                fixture.parallel.as_str(),
                fixture.selected_old.as_str(),
            ],
        ),
        (
            "reversed boundaries",
            vec![fixture.selected_old.as_str(), fixture.selected_new.as_str()],
        ),
    ] {
        let error = GitButlerBackend::default()
            .snapshot_from_status_json(
                &GitButlerReviewRequest {
                    repository: fixture.directory.path().to_owned(),
                    branch: "els-source-timestamp-drift".into(),
                    base: None,
                },
                &status_with_commits(&fixture, &selected),
            )
            .unwrap_err();
        assert!(
            matches!(error, PeekerError::GitButlerHistoryMismatch(_)),
            "{name}: {error}"
        );
    }
}

#[cfg(unix)]
#[test]
fn large_branch_startup_uses_constant_git_processes() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = fixture_repository();
    let commits = long_history(&fixture, 256);
    let scripts = tempfile::tempdir().unwrap();
    let status_path = scripts.path().join("status.json");
    let calls_path = scripts.path().join("git-calls.log");
    fs::write(
        &status_path,
        status_with_commits(
            &fixture,
            &commits.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
    )
    .unwrap();
    let original_path = std::env::var_os("PATH").unwrap();
    let real_git = std::env::split_paths(&original_path)
        .map(|path| path.join("git"))
        .find(|path| path.is_file())
        .unwrap();
    for (name, script) in [
        ("but", "#!/bin/sh\ncat \"$PEEKER_BUT_STATUS_FIXTURE\"\n"),
        ("git", "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$PEEKER_GIT_CALLS\"\nexec \"$PEEKER_REAL_GIT\" \"$@\"\n"),
    ] {
        let path = scripts.path().join(name);
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = std::env::join_paths(
        std::iter::once(scripts.path().to_path_buf()).chain(std::env::split_paths(&original_path)),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_peeker-core"))
        .arg(fixture.directory.path())
        .args(["--but", "els-source-timestamp-drift", "--dry-run"])
        .env("PATH", path)
        .env("PEEKER_BUT_STATUS_FIXTURE", status_path)
        .env("PEEKER_REAL_GIT", real_git)
        .env("PEEKER_GIT_CALLS", &calls_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let review: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(review["snapshot"]["commits"].as_array().unwrap().len(), 256);
    assert_eq!(review["snapshot"]["range"]["tip_oid"], commits[0]);
    assert_eq!(review["snapshot"]["range"]["base_oid"], fixture.base);
    let calls = fs::read_to_string(calls_path).unwrap();
    assert_eq!(
        calls
            .lines()
            .filter(|line| line.contains("rev-list --parents -n 1"))
            .count(),
        1
    );
    assert!(
        calls.lines().count() <= 10,
        "startup must not spawn Git per commit:\n{calls}"
    );
}

fn long_history(fixture: &Fixture, count: usize) -> Vec<String> {
    use std::io::Write;
    use std::process::Stdio;

    let mut input = String::new();
    for index in 0..count {
        let message = format!("review commit {index}\n");
        let parent = if index == 0 {
            fixture.base.clone()
        } else {
            format!(":{index}")
        };
        input.push_str(&format!("commit refs/heads/long-review\nmark :{}\ncommitter Peeker Test <peeker@example.test> 1700000000 +0000\ndata {}\n{message}from {parent}\n\n", index + 1, message.len()));
    }
    let mut child = Command::new("git")
        .arg("-C")
        .arg(fixture.directory.path())
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    git(
        fixture.directory.path(),
        [
            "log",
            "--format=%H",
            &format!("{}..long-review", fixture.base),
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

fn status_with_commits(fixture: &Fixture, commits: &[&str]) -> String {
    let mut status: serde_json::Value = serde_json::from_str(&status_json(fixture)).unwrap();
    status["stacks"][0]["branches"][0]["commits"] = commits.iter().enumerate().map(|(index, oid)| {
        serde_json::json!({ "commitId": oid, "changeId": format!("stable-change-{index}") })
    }).collect();
    status.to_string()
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
