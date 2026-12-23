use std::fs;
use std::path::{Path, PathBuf};

use pecker::domain::{Decision, FindingIntent, ReviewResult};
use pecker::rounds::*;
use pecker::vcs::Snapshot;
use uuid::Uuid;

struct Session {
    storage: tempfile::TempDir,
    repository: tempfile::TempDir,
    round: RoundHandle,
    first: ReviewResult,
}

impl Session {
    fn new() -> Self {
        Self::with_storage(tempfile::tempdir().unwrap())
    }

    fn with_storage(storage: tempfile::TempDir) -> Self {
        let repository = tempfile::tempdir().unwrap();
        let mut first: ReviewResult =
            serde_json::from_str(include_str!("fixtures/review-result-v1.json")).unwrap();
        first.repository.worktree = repository
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let snapshot = Snapshot {
            repository: first.repository.clone(),
            vcs: first.vcs.clone(),
            range: first.range.clone(),
            commits: vec![],
            warnings: vec![],
        };
        let mut round = plan_round(
            storage.path(),
            snapshot,
            "gitbutler:feature/retry-policy".into(),
            None,
            None,
        )
        .unwrap()
        .begin()
        .unwrap();
        first.review_id = round.info().review_id;
        first.round = Some(round.reference());
        round.finish(&first).unwrap();
        Self {
            storage,
            repository,
            round,
            first,
        }
    }

    fn snapshot(&self, tip: char) -> Snapshot {
        let mut snapshot = self.round.journal.rounds[0].snapshot.clone();
        snapshot.range.tip_oid =
            pecker::domain::ObjectId::parse(tip.to_string().repeat(40)).unwrap();
        snapshot
    }

    fn receipts(&self, tip: char) -> AgentResolutions {
        let snapshot = self.snapshot(tip);
        AgentResolutions {
            schema_version: 1,
            session_id: self.round.info().session_id,
            source_review_id: self.first.review_id,
            agent: "test coding agent".into(),
            proposed_snapshot: ProposedSnapshot::new(&snapshot, "gitbutler:feature/retry-policy"),
            findings: vec![FindingResolution {
                finding_id: self.first.findings[0].id,
                disposition: ResolutionDisposition::FixProposed,
                explanation: "Return before retrying cancellation".into(),
                changed_paths: vec!["src/client.rs".into()],
                commit_oids: vec![snapshot.range.tip_oid.clone()],
                checks: vec![ResolutionCheck {
                    command: vec!["cargo".into(), "test".into()],
                    working_directory: self.repository.path().to_string_lossy().into_owned(),
                    exit_code: 0,
                    output: "1 test passed".into(),
                    log_artifact: None,
                    revision_oid: snapshot.range.tip_oid,
                    source: CheckSource::CommittedSnapshot,
                    environment: "local test environment".into(),
                }],
                addressed_criteria: self.first.findings[0].acceptance_criteria.clone(),
                unresolved_criteria: vec![],
                next_action: "Recheck cancellation".into(),
            }],
        }
    }

    fn receipt_file(&self, receipts: &AgentResolutions) -> PathBuf {
        let path = self.storage.path().join("receipts.json");
        write_atomic(&path, receipts).unwrap();
        path
    }

    fn continue_plan(&self, tip: char, receipt: Option<&Path>) -> std::io::Result<RoundPlan> {
        plan_round(
            self.storage.path(),
            self.snapshot(tip),
            "gitbutler:feature/retry-policy".into(),
            Some(&self.round.path),
            receipt,
        )
    }
}

#[test]
fn continued_conversations_keep_a_stable_thread_without_reusing_finding_ids() {
    let session = Session::new();
    let mut round = session.continue_plan('d', None).unwrap().begin().unwrap();
    let mut result = session.first.clone();
    result.review_id = round.info().review_id;
    result.range = session.snapshot('d').range;
    result.round = Some(round.reference());
    result.findings[0].thread_id = Some(session.first.findings[0].id);
    result.findings[0].id = Uuid::now_v7();
    result.findings[0].anchor = None;
    result.findings[0].kind = pecker::domain::FindingKind::General;
    result.findings[0].conversation = vec![pecker::domain::ThreadMessage {
        id: Uuid::now_v7(),
        author: pecker::domain::ThreadAuthor::Reviewer,
        body: "Please verify the closed connection case as well.".into(),
        source: None,
        resolved: None,
    }];
    round.finish(&result).unwrap();
    let info = round.info();
    assert_eq!(info.findings.len(), 1);
    assert_eq!(info.findings[0].finding.id, result.findings[0].id);
    assert_eq!(
        info.findings[0].finding.thread_id,
        Some(session.first.findings[0].id)
    );
    assert_eq!(
        round.journal.rounds[0].result.as_ref(),
        Some(&session.first)
    );
}

#[test]
fn original_result_survives_transport_cleanup_and_receipts_preserve_finding_ids() {
    let session = Session::new();
    let original_bytes = fs::read(&session.round.path).unwrap();
    let temporary_result = session.storage.path().join("result.json");
    write_atomic(&temporary_result, &session.first).unwrap();
    let receipts = session.receipts('d');
    let receipt = session.receipt_file(&receipts);
    let plan = plan_round(
        session.storage.path(),
        session.snapshot('d'),
        "gitbutler:feature/retry-policy".into(),
        Some(&temporary_result),
        Some(&receipt),
    )
    .unwrap();
    assert_eq!(
        fs::read(&session.round.path).unwrap(),
        original_bytes,
        "planning must not mutate the journal"
    );
    fs::remove_file(temporary_result).unwrap();
    let next = plan.begin().unwrap();
    assert_eq!(next.info().number, 2);
    assert_eq!(next.journal.rounds[0].result.as_ref(), Some(&session.first));
    assert_eq!(next.journal.rounds[1].resolutions.as_ref(), Some(&receipts));
    let carried = &next.info().findings[0];
    assert_eq!(carried.finding, session.first.findings[0]);
    assert_eq!(carried.state, FindingState::FixProposed);
    assert_eq!(carried.source_review_id, session.first.review_id);
    assert_eq!(
        carried.resolution.as_ref().unwrap().finding_id,
        carried.finding.id
    );
}

#[test]
fn partial_receipts_leave_missing_findings_open_and_failed_checks_visible() {
    let mut session = Session::new();
    // Start a fresh fixture with two findings.
    let snapshot = session.snapshot('b');
    let mut first = session.first.clone();
    let mut additional = first.findings[0].clone();
    additional.id = Uuid::now_v7();
    first.findings.push(additional.clone());
    first.stats.findings = 2;
    let mut round = plan_round(
        session.storage.path(),
        snapshot,
        "gitbutler:feature/retry-policy".into(),
        None,
        None,
    )
    .unwrap()
    .begin()
    .unwrap();
    first.review_id = round.info().review_id;
    first.round = Some(round.reference());
    round.finish(&first).unwrap();
    session.round = round;
    session.first = first;
    let mut receipts = session.receipts('d');
    receipts.findings[0].checks[0].exit_code = 1;
    receipts.findings[0].checks[0].output = "cancellation test failed".into();
    let path = session.receipt_file(&receipts);
    let next = session
        .continue_plan('d', Some(&path))
        .unwrap()
        .begin()
        .unwrap();
    let info = next.info();
    assert_eq!(info.findings[0].state, FindingState::FixProposed);
    assert_eq!(
        info.findings[0].resolution.as_ref().unwrap().checks[0].exit_code,
        1
    );
    assert_eq!(info.findings[1].finding.id, additional.id);
    assert_eq!(info.findings[1].state, FindingState::Open);
}

#[test]
fn imports_reject_wrong_identity_unknown_duplicate_and_stale_evidence() {
    let session = Session::new();
    let original = session.receipts('d');
    for mutate in [
        (|receipt: &mut AgentResolutions| receipt.session_id = Uuid::now_v7())
            as fn(&mut AgentResolutions),
        |receipt| receipt.source_review_id = Uuid::now_v7(),
        |receipt| receipt.proposed_snapshot.repository.worktree = "/another/repo".into(),
        |receipt| receipt.proposed_snapshot.branch_identity = "another-branch".into(),
        |receipt| receipt.findings[0].finding_id = Uuid::now_v7(),
        |receipt| receipt.findings.push(receipt.findings[0].clone()),
        |receipt| {
            receipt.findings[0].checks[0].revision_oid =
                pecker::domain::ObjectId::parse("e".repeat(40)).unwrap()
        },
        |receipt| receipt.findings[0].explanation.clear(),
        |receipt| receipt.findings[0].checks[0].output.clear(),
        |receipt| {
            receipt.findings[0].commit_oids =
                vec![pecker::domain::ObjectId::parse("f".repeat(40)).unwrap()]
        },
    ] {
        let mut receipt = original.clone();
        mutate(&mut receipt);
        let path = session.receipt_file(&receipt);
        assert!(session.continue_plan('d', Some(&path)).is_err());
    }
    let mut json = serde_json::to_value(&original).unwrap();
    json["findings"][0]["checks"][0]["revision_oid"] = serde_json::json!("not-an-oid");
    let path = session.storage.path().join("malformed.json");
    write_atomic(&path, &json).unwrap();
    assert!(session
        .continue_plan('d', Some(&path))
        .unwrap_err()
        .to_string()
        .contains("invalid Git object ID"));
}

#[test]
fn continuation_checks_repository_branch_and_backend() {
    let session = Session::new();
    let mut snapshot = session.snapshot('d');
    snapshot.repository.worktree = "/another/repo".into();
    assert!(plan_round(
        session.storage.path(),
        snapshot,
        "gitbutler:feature/retry-policy".into(),
        Some(&session.round.path),
        None
    )
    .is_err());
    assert!(plan_round(
        session.storage.path(),
        session.snapshot('d'),
        "gitbutler:different-branch".into(),
        Some(&session.round.path),
        None
    )
    .is_err());
    let mut snapshot = session.snapshot('d');
    snapshot.vcs = pecker::domain::VcsSnapshot::Git;
    assert!(plan_round(
        session.storage.path(),
        snapshot,
        "gitbutler:feature/retry-policy".into(),
        Some(&session.round.path),
        None
    )
    .is_err());
}

#[test]
fn interrupted_and_cancelled_rounds_keep_history_without_approval() {
    let session = Session::new();
    let receipts = session.receipts('d');
    let path = session.receipt_file(&receipts);
    let interrupted = session
        .continue_plan('d', Some(&path))
        .unwrap()
        .begin()
        .unwrap();
    assert!(interrupted.journal.rounds[1].result.is_none());
    drop(interrupted);
    let mut recovered = session.continue_plan('d', None).unwrap().begin().unwrap();
    assert_eq!(recovered.info().number, 3);
    assert_eq!(
        recovered.info().findings[0].state,
        FindingState::FixProposed
    );
    let mut cancelled = session.first.clone();
    cancelled.review_id = recovered.info().review_id;
    cancelled.range = session.snapshot('d').range;
    cancelled.round = Some(recovered.reference());
    cancelled.decision = Decision::Cancel;
    cancelled.findings.clear();
    cancelled.stats.findings = 0;
    recovered.finish(&cancelled).unwrap();
    let following = session.continue_plan('e', None).unwrap();
    assert_eq!(
        following.info().findings[0].state,
        FindingState::NeedsReview
    );
    assert_eq!(
        following.journal.rounds.last().unwrap().source_review_id,
        Some(session.first.review_id)
    );
}

#[test]
fn concurrent_windows_cannot_overwrite_each_others_updates() {
    let mut session = Session::new();
    let first_plan = session.continue_plan('d', None).unwrap();
    let stale_plan = session.continue_plan('e', None).unwrap();
    first_plan.begin().unwrap();
    assert!(stale_plan
        .begin()
        .err()
        .unwrap()
        .to_string()
        .contains("another review window"));
    // Rewriting a saved result is also rejected, even by its original handle.
    session.first.summary = Some("changed after submission".into());
    assert!(session
        .round
        .finish(&session.first)
        .unwrap_err()
        .to_string()
        .contains("immutable"));
}

#[test]
fn submitting_a_later_round_rejects_superseded_reviews_and_receipts() {
    let session = Session::new();
    let old_result = session.storage.path().join("old-result.json");
    write_atomic(&old_result, &session.first).unwrap();
    let mut round = session.continue_plan('d', None).unwrap().begin().unwrap();
    let mut result = session.first.clone();
    result.review_id = round.info().review_id;
    result.range = session.snapshot('d').range;
    result.round = Some(round.reference());
    result.findings.clear();
    result.stats.findings = 0;
    round.finish(&result).unwrap();
    assert!(plan_round(
        session.storage.path(),
        session.snapshot('e'),
        "gitbutler:feature/retry-policy".into(),
        Some(&old_result),
        None
    )
    .is_err());
    let old_receipt = session.receipt_file(&session.receipts('e'));
    assert!(session.continue_plan('e', Some(&old_receipt)).is_err());
    let new_result = session.storage.path().join("new-result.json");
    write_atomic(&new_result, &result).unwrap();
    let mut receipts = session.receipts('e');
    receipts.source_review_id = result.review_id;
    let receipt = session.receipt_file(&receipts);
    let continued = plan_round(
        session.storage.path(),
        session.snapshot('e'),
        "gitbutler:feature/retry-policy".into(),
        Some(&new_result),
        Some(&receipt),
    )
    .unwrap();
    assert_eq!(
        continued.info().findings[0].finding.id,
        session.first.findings[0].id
    );
    assert_eq!(
        continued.info().findings[0].state,
        FindingState::FixProposed
    );
}

#[test]
fn journal_lock_is_released_after_a_crash_or_dropped_handle() {
    use fs2::FileExt;
    let session = Session::new();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(session.round.path.with_extension("lock"))
        .unwrap();
    lock.lock_exclusive().unwrap();
    assert!(session.continue_plan('d', None).unwrap().begin().is_err());
    drop(lock);
    assert!(session.continue_plan('d', None).unwrap().begin().is_ok());
}

#[test]
fn journals_inside_source_repository_are_rejected() {
    let session = Session::new();
    let in_worktree = session.repository.path().join("uncreated/sessions");
    assert!(plan_round(
        &in_worktree,
        session.snapshot('d'),
        "gitbutler:feature/retry-policy".into(),
        None,
        None
    )
    .unwrap()
    .begin()
    .err()
    .unwrap()
    .to_string()
    .contains("outside"));
    assert!(!in_worktree.parent().unwrap().exists());
}

#[cfg(unix)]
mod private_storage {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn journal_and_result_stay_private_in_an_explicit_public_parent() {
        let storage = tempfile::tempdir().unwrap();
        set_mode(storage.path(), 0o755);
        let session = Session::with_storage(storage);
        let journal = &session.round.path;
        let lock = journal.with_extension("lock");
        assert_eq!(mode(journal), 0o600);
        assert_eq!(mode(&lock), 0o600);
        assert_eq!(mode(session.storage.path()), 0o755);

        set_mode(journal, 0o644);
        set_mode(&lock, 0o644);
        let lock_inode = fs::metadata(&lock).unwrap().ino();
        let continued = session.continue_plan('d', None).unwrap().begin().unwrap();
        assert_eq!(continued.info().number, 2);
        assert_eq!(mode(journal), 0o600);
        assert_eq!(mode(&lock), 0o600);
        assert_eq!(fs::metadata(&lock).unwrap().ino(), lock_inode);

        let export = session.storage.path().join("result.json");
        fs::write(&export, b"previous export").unwrap();
        set_mode(&export, 0o644);
        let mut previous = fs::File::open(&export).unwrap();
        pecker::session::write_result(&export, &session.first).unwrap();
        let result: ReviewResult = serde_json::from_slice(&fs::read(&export).unwrap()).unwrap();
        assert_eq!(result, session.first);
        assert_eq!(mode(&export), 0o600);
        assert_eq!(mode(session.storage.path()), 0o755);
        let mut text = String::new();
        previous.read_to_string(&mut text).unwrap();
        assert_eq!(text, "previous export");
    }

    #[test]
    fn continuing_repairs_legacy_default_state_only_when_started() {
        const TEST_STATE_HOME: &str = "PECKER_TEST_LEGACY_STATE_HOME";
        let Some(state_home) = std::env::var_os(TEST_STATE_HOME).map(PathBuf::from) else {
            // Give the child a permissive umask and isolated XDG configuration.
            let state_home = tempfile::tempdir().unwrap();
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", "umask 000; exec \"$@\"", "pecker-test"])
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "private_storage::continuing_repairs_legacy_default_state_only_when_started",
                ])
                .env(TEST_STATE_HOME, state_home.path())
                .env("XDG_STATE_HOME", state_home.path())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(mode(&state_home.path().join("pecker")), 0o700);
            return;
        };
        let sessions = default_session_directory().unwrap();
        let root = state_home.join("pecker");
        assert_eq!(sessions, root.join("sessions"));
        fs::create_dir_all(&sessions).unwrap();
        for path in [&state_home, &root, &sessions] {
            set_mode(path, 0o755);
        }

        let session = Session::new();
        let journal = sessions.join(session.round.path.file_name().unwrap());
        fs::copy(&session.round.path, &journal).unwrap();
        set_mode(&journal, 0o644);

        let plan = plan_round(
            &sessions,
            session.snapshot('d'),
            "gitbutler:feature/retry-policy".into(),
            Some(&journal),
            None,
        )
        .unwrap();
        assert_eq!(mode(&root), 0o755);
        assert_eq!(mode(&journal), 0o644);
        assert!(!journal.with_extension("lock").exists());
        let round = plan.begin().unwrap();
        assert_eq!(round.info().number, 2);
        assert_eq!(mode(&root), 0o700);
        assert_eq!(mode(&sessions), 0o700);
        assert_eq!(mode(&journal), 0o600);
        assert_eq!(mode(&journal.with_extension("lock")), 0o600);
        assert_eq!(mode(&state_home), 0o755);
    }

    #[test]
    fn journal_lock_migration_only_tightens_empty_unaliased_files() {
        let session = Session::new();
        let lock = session.round.path.with_extension("lock");
        let other = session.storage.path().join("unrelated");
        fs::write(&other, b"unrelated file").unwrap();
        set_mode(&other, 0o644);

        fs::remove_file(&lock).unwrap();
        symlink(&other, &lock).unwrap();
        assert!(session.continue_plan('d', None).unwrap().begin().is_err());
        assert_eq!(mode(&other), 0o644);

        fs::remove_file(&lock).unwrap();
        fs::hard_link(&other, &lock).unwrap();
        assert!(session.continue_plan('d', None).unwrap().begin().is_err());
        assert_eq!(mode(&other), 0o644);
        assert_eq!(fs::read(&other).unwrap().as_slice(), b"unrelated file");

        fs::remove_file(&lock).unwrap();
        fs::rename(&other, &lock).unwrap();
        assert!(session.continue_plan('d', None).unwrap().begin().is_err());
        assert_eq!(mode(&lock), 0o644);
        assert_eq!(fs::read(&lock).unwrap().as_slice(), b"unrelated file");
    }

    #[test]
    fn journal_creation_rejects_a_symlink_into_the_worktree() {
        let session = Session::new();
        let alias = session.storage.path().join("alias");
        symlink(session.repository.path(), &alias).unwrap();
        assert!(plan_round(
            &alias.join("sessions"),
            session.snapshot('d'),
            "gitbutler:feature/retry-policy".into(),
            None,
            None,
        )
        .unwrap()
        .begin()
        .err()
        .unwrap()
        .to_string()
        .contains("outside"));
        assert!(!session.repository.path().join("sessions").exists());
    }
}

#[test]
fn working_tree_evidence_remains_explicit_and_questions_need_an_answer() {
    let mut session = Session::new();
    let mut receipts = session.receipts('d');
    receipts.findings[0].checks[0].source = CheckSource::WorkingTree;
    receipts.findings[0].checks[0].revision_oid = session.first.range.tip_oid.clone();
    let path = session.receipt_file(&receipts);
    let round = session
        .continue_plan('d', Some(&path))
        .unwrap()
        .begin()
        .unwrap();
    assert_eq!(
        round.info().findings[0].resolution.as_ref().unwrap().checks[0].source,
        CheckSource::WorkingTree
    );
    // Use a fresh source round to create a question.
    session = Session::new();
    let mut round = session.continue_plan('d', None).unwrap().begin().unwrap();
    let mut result = session.first.clone();
    result.review_id = round.info().review_id;
    result.range = session.snapshot('d').range;
    result.round = Some(round.reference());
    result.findings[0].id = Uuid::now_v7();
    result.findings[0].intent = FindingIntent::Question;
    round.finish(&result).unwrap();
    session.first = result;
    session.round = round;
    let mut receipts = session.receipts('e');
    let path = session.receipt_file(&receipts);
    assert!(session.continue_plan('e', Some(&path)).is_err());
    receipts.findings[0].disposition = ResolutionDisposition::Answered;
    receipts.findings[0].explanation = "Cancellation is returned immediately".into();
    let path = session.receipt_file(&receipts);
    assert_eq!(
        session
            .continue_plan('e', Some(&path))
            .unwrap()
            .info()
            .findings
            .last()
            .unwrap()
            .state,
        FindingState::FixProposed
    );
}

#[test]
fn checked_in_round_schemas_match_the_rust_contract() {
    use pecker::cli::RoundSchema;
    for (kind, checked_in) in [
        (
            RoundSchema::AgentResolutions,
            include_str!("../schema/agent-resolutions-v1.schema.json"),
        ),
        (
            RoundSchema::SessionJournal,
            include_str!("../schema/session-journal-v1.schema.json"),
        ),
    ] {
        assert_eq!(
            serde_json::to_string_pretty(&schema(kind)).unwrap(),
            checked_in.trim()
        );
    }
}
