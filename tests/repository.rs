use std::fs;
use std::path::Path;
use std::process::Command;

use pecker::diff::PatchLineKind;
use pecker::vcs::git::GitBackend;
use pecker::vcs::{ReviewRequest, VcsBackend};
use tempfile::TempDir;

#[test]
fn round_identity_survives_amends_and_detects_branch_switches_and_unrelated_history() {
    let repository = fixture_repository();
    let request = ReviewRequest {
        repository: repository.path().to_owned(),
        base: "HEAD~2".into(),
        head: "HEAD".into(),
    };
    let original = GitBackend.snapshot(&request).unwrap();
    let identity = GitBackend.review_branch_identity(&original).unwrap();
    assert_eq!(identity, "git:refs/heads/main");
    assert_eq!(
        identity,
        GitBackend
            .review_branch_identity(
                &GitBackend
                    .snapshot(&ReviewRequest {
                        head: "main".into(),
                        ..request.clone()
                    })
                    .unwrap()
            )
            .unwrap()
    );
    git(
        repository.path(),
        ["commit", "--amend", "-m", "amended notes"],
    );
    let amended = GitBackend.snapshot(&request).unwrap();
    assert_ne!(amended.range.tip_oid, original.range.tip_oid);
    assert_eq!(
        GitBackend.review_branch_identity(&amended).unwrap(),
        identity
    );
    assert!(GitBackend
        .shares_history(
            repository.path(),
            &original.range.tip_oid,
            &amended.range.tip_oid
        )
        .unwrap());
    git(repository.path(), ["checkout", "-b", "other"]);
    let other = GitBackend.snapshot(&request).unwrap();
    assert_ne!(GitBackend.review_branch_identity(&other).unwrap(), identity);
    git(repository.path(), ["checkout", "--orphan", "unrelated"]);
    git(repository.path(), ["commit", "-m", "new root"]);
    let unrelated_tip =
        pecker::domain::ObjectId::parse(git(repository.path(), ["rev-parse", "HEAD"]).trim())
            .unwrap();
    assert!(!GitBackend
        .shares_history(repository.path(), &original.range.tip_oid, &unrelated_tip)
        .unwrap());
}

#[test]
fn snapshots_linear_commits_and_parses_a_file_patch() {
    let repository = fixture_repository();
    let backend = GitBackend;

    let snapshot = backend
        .snapshot(&ReviewRequest {
            repository: repository.path().to_owned(),
            base: "HEAD~2".to_owned(),
            head: "HEAD".to_owned(),
        })
        .unwrap();

    assert_eq!(snapshot.commits.len(), 2);
    assert_eq!(snapshot.commits[0].subject, "update demo");
    assert_eq!(snapshot.commits[1].subject, "add notes");
    assert!(snapshot
        .commits
        .iter()
        .all(|commit| commit.oid.as_str().len() == 40));

    let patch = backend
        .diff_file(
            repository.path(),
            &snapshot.range.merge_base_oid,
            &snapshot.range.tip_oid,
            Path::new("demo.txt"),
        )
        .unwrap();

    assert_eq!(patch.hunks.len(), 1);
    assert!(patch.hunks[0]
        .lines
        .iter()
        .any(|line| line.kind == PatchLineKind::Deletion && line.content == "two"));
    assert!(patch.hunks[0]
        .lines
        .iter()
        .any(|line| line.kind == PatchLineKind::Addition && line.content == "second"));
}

#[test]
fn rejects_an_unknown_revision_without_mutating_the_repository() {
    let repository = fixture_repository();
    let status_before = git(repository.path(), ["status", "--porcelain"]);

    let error = GitBackend
        .snapshot(&ReviewRequest {
            repository: repository.path().to_owned(),
            base: "does-not-exist".to_owned(),
            head: "HEAD".to_owned(),
        })
        .unwrap_err();

    assert!(error.to_string().contains("rev-parse"));
    assert_eq!(
        git(repository.path(), ["status", "--porcelain"]),
        status_before
    );
}

fn fixture_repository() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    git(directory.path(), ["init", "-b", "main"]);
    git(directory.path(), ["config", "user.name", "Pecker Test"]);
    git(
        directory.path(),
        ["config", "user.email", "pecker@example.test"],
    );

    fs::write(directory.path().join("demo.txt"), "one\ntwo\nfour\n").unwrap();
    git(directory.path(), ["add", "demo.txt"]);
    git(directory.path(), ["commit", "-m", "initial"]);

    fs::write(
        directory.path().join("demo.txt"),
        "one\nsecond\nthree\nfour\n",
    )
    .unwrap();
    git(directory.path(), ["add", "demo.txt"]);
    git(directory.path(), ["commit", "-m", "update demo"]);

    fs::write(directory.path().join("notes.txt"), "fixture\n").unwrap();
    git(directory.path(), ["add", "notes.txt"]);
    git(directory.path(), ["commit", "-m", "add notes"]);
    directory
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
