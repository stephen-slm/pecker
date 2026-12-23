use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use pecker::diff::PatchLineKind;
use pecker::session::{self, AppState, DiffScopeRequest, FileDiffRequest};
use pecker::vcs::git::GitBackend;
use pecker::vcs::{ReviewRequest, VcsBackend};

#[test]
fn bulk_diff_preserves_paths_blobs_and_patches_from_the_pinned_range() {
    let repository = repository();
    for (path, content) in [
        ("deleted.txt", "removed\n"),
        ("modified.txt", "before\n"),
        ("old name.txt", "unchanged\n"),
        ("old edited.txt", "one\ntwo\nthree\nfour\nfive\n"),
        ("type.txt", "regular file\n"),
        ("mode.txt", "executable\n"),
        ("binary.dat", "before\0binary"),
        ("odd\n\t\"é.txt", "before\n"),
    ] {
        fs::write(repository.path().join(path), content).unwrap();
    }
    commit(repository.path(), "base");
    fs::remove_file(repository.path().join("deleted.txt")).unwrap();
    fs::write(repository.path().join("modified.txt"), "after\n").unwrap();
    fs::rename(
        repository.path().join("old name.txt"),
        repository.path().join("new name.txt"),
    )
    .unwrap();
    fs::rename(
        repository.path().join("old edited.txt"),
        repository.path().join("new edited.txt"),
    )
    .unwrap();
    fs::write(
        repository.path().join("new edited.txt"),
        "one\ntwo\nchanged\nfour\nfive\n",
    )
    .unwrap();
    fs::write(repository.path().join("added.txt"), "added without newline").unwrap();
    fs::write(repository.path().join("binary.dat"), "after\0binary").unwrap();
    fs::write(repository.path().join("odd\n\t\"é.txt"), "after\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        fs::remove_file(repository.path().join("type.txt")).unwrap();
        symlink("modified.txt", repository.path().join("type.txt")).unwrap();
        fs::set_permissions(
            repository.path().join("mode.txt"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    commit(repository.path(), "changes");
    let state = state(repository.path());
    let expected = session::list_changed_files(&state, scope()).unwrap();

    // Neither moving HEAD nor editing the worktree may change this review.
    fs::write(
        repository.path().join("modified.txt"),
        "later committed content\n",
    )
    .unwrap();
    commit(repository.path(), "later");
    fs::write(repository.path().join("added.txt"), "dirty worktree\n").unwrap();
    git(repository.path(), &["config", "diff.noprefix", "true"]);
    git(repository.path(), &["config", "diff.relative", "true"]);
    let files = session::get_scope_diff(&state, scope()).unwrap();
    assert_eq!(files.len(), expected.files.len());
    for (actual, expected) in files.iter().zip(expected.files) {
        assert_eq!(actual.file.file, expected.file);
        assert_eq!(actual.file.revision_oid, expected.revision_oid);
        let single = session::get_file_diff(
            &state,
            FileDiffRequest {
                path: actual.file.file.path.clone(),
                commit_oid: None,
            },
        )
        .unwrap();
        assert_eq!(actual.patch, single.patch, "{}", actual.file.file.path);
    }
    let renamed = files
        .iter()
        .find(|diff| diff.file.file.path == "new edited.txt")
        .unwrap();
    assert_eq!(
        renamed.file.file.previous_path.as_deref(),
        Some("old edited.txt")
    );
    assert!(renamed.patch.hunks[0]
        .lines
        .iter()
        .any(|line| line.kind == PatchLineKind::Deletion && line.content == "three"));
    for (side, target) in [
        (pecker::domain::DiffSide::Old, "three"),
        (pecker::domain::DiffSide::New, "changed"),
    ] {
        let anchor = session::build_anchor(
            &state,
            session::DraftAnchor {
                path: renamed.file.file.path.clone(),
                side,
                start_line: 3,
                end_line: 3,
                hunk_header: renamed.patch.hunks[0].header.clone(),
                commit_oid: None,
            },
        )
        .unwrap();
        assert_eq!(anchor.context.target, [target]);
    }
    assert!(files
        .iter()
        .find(|diff| diff.file.file.path == "new name.txt")
        .unwrap()
        .patch
        .hunks
        .is_empty());
    assert!(
        files
            .iter()
            .find(|diff| diff.file.file.path == "binary.dat")
            .unwrap()
            .patch
            .binary
    );
    let commit_scope = session::get_scope_diff(
        &state,
        DiffScopeRequest {
            commit_oid: Some(state.snapshot.range.tip_oid.to_string()),
        },
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&files).unwrap(),
        serde_json::to_value(&commit_scope).unwrap()
    );
    assert!(session::get_scope_diff(
        &state,
        DiffScopeRequest {
            commit_oid: Some("HEAD".into())
        }
    )
    .is_err());
    assert!(GitBackend
        .diff_files(
            repository.path(),
            &state.snapshot.range.tip_oid,
            &state.snapshot.range.tip_oid
        )
        .unwrap()
        .is_empty());
}

#[test]
#[ignore = "manual before/after diff loading benchmark"]
fn profile_immutable_diff_loading() {
    let repository = repository();
    let source = (0..100)
        .map(|line| format!("let value_{line} = {line};\n"))
        .collect::<String>();
    for index in 0..200 {
        fs::write(
            repository.path().join(format!("file-{index:03}.rs")),
            &source,
        )
        .unwrap();
    }
    commit(repository.path(), "base");
    for index in 0..200 {
        fs::write(
            repository.path().join(format!("file-{index:03}.rs")),
            source.replace("= 50;", "= 500;"),
        )
        .unwrap();
    }
    commit(repository.path(), "changes");
    let state = state(repository.path());
    let started = Instant::now();
    let previous = session::list_changed_files(&state, scope())
        .unwrap()
        .files
        .into_iter()
        .map(|file| {
            session::get_file_diff(
                &state,
                FileDiffRequest {
                    path: file.file.path,
                    commit_oid: None,
                },
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let before = started.elapsed();
    let started = Instant::now();
    let bulk = session::get_scope_diff(&state, scope()).unwrap();
    let after = started.elapsed();
    assert_eq!(
        serde_json::to_value(&previous).unwrap(),
        serde_json::to_value(&bulk).unwrap()
    );
    eprintln!(
        "200 files: previous {before:?}; bulk {after:?}; {:.1}x faster",
        before.as_secs_f64() / after.as_secs_f64()
    );
}

fn scope() -> DiffScopeRequest {
    DiffScopeRequest { commit_oid: None }
}

fn state(repository: &Path) -> AppState {
    AppState {
        snapshot: GitBackend
            .snapshot(&ReviewRequest {
                repository: repository.into(),
                base: "HEAD~1".into(),
                head: "HEAD".into(),
            })
            .unwrap(),
        review_id: uuid::Uuid::now_v7(),
        output: repository.join("result.json"),
        completed: AtomicBool::new(false),
        context: None,
        persist_drafts: false,
        round: None,
    }
}

fn repository() -> tempfile::TempDir {
    let repository = tempfile::tempdir().unwrap();
    git(repository.path(), &["init", "-b", "main"]);
    git(repository.path(), &["config", "user.name", "Pecker Test"]);
    git(
        repository.path(),
        &["config", "user.email", "pecker@example.test"],
    );
    repository
}

fn commit(repository: &Path, message: &str) {
    git(repository, &["add", "--all"]);
    git(repository, &["commit", "-m", message]);
}

fn git(repository: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
