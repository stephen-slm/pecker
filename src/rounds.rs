use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use fs2::FileExt;
use schemars::{schema_for, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::{Decision, Finding, FindingIntent, ObjectId, RepositorySnapshot, ReviewResult};
use crate::private_storage;
use crate::vcs::Snapshot;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoundReference {
    pub session_id: Uuid,
    #[schemars(range(min = 1))]
    pub number: u32,
    pub journal_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProposedSnapshot {
    pub repository: RepositorySnapshot,
    pub branch_identity: String,
    pub base_oid: ObjectId,
    pub merge_base_oid: ObjectId,
    pub tip_oid: ObjectId,
}

impl ProposedSnapshot {
    pub fn new(snapshot: &Snapshot, branch_identity: &str) -> Self {
        Self {
            repository: snapshot.repository.clone(),
            branch_identity: branch_identity.to_owned(),
            base_oid: snapshot.range.base_oid.clone(),
            merge_base_oid: snapshot.range.merge_base_oid.clone(),
            tip_oid: snapshot.range.tip_oid.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionDisposition {
    FixProposed,
    Answered,
    CannotFix,
    Disputed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckSource {
    CommittedSnapshot,
    WorkingTree,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResolutionCheck {
    pub command: Vec<String>,
    pub working_directory: String,
    pub exit_code: i32,
    pub output: String,
    pub log_artifact: Option<String>,
    pub revision_oid: ObjectId,
    pub source: CheckSource,
    pub environment: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FindingResolution {
    pub finding_id: Uuid,
    pub disposition: ResolutionDisposition,
    pub explanation: String,
    pub changed_paths: Vec<String>,
    pub commit_oids: Vec<ObjectId>,
    pub checks: Vec<ResolutionCheck>,
    pub addressed_criteria: Vec<String>,
    pub unresolved_criteria: Vec<String>,
    pub next_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentResolutions {
    #[schemars(range(min = 1, max = 1))]
    pub schema_version: u32,
    pub session_id: Uuid,
    pub source_review_id: Uuid,
    pub agent: String,
    pub proposed_snapshot: ProposedSnapshot,
    pub findings: Vec<FindingResolution>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewRound {
    pub review_id: Uuid,
    pub number: u32,
    pub source_review_id: Option<Uuid>,
    pub snapshot: Snapshot,
    pub branch_identity: String,
    pub resolutions: Option<AgentResolutions>,
    pub result: Option<ReviewResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionJournal {
    #[schemars(range(min = 1, max = 1))]
    pub schema_version: u32,
    pub session_id: Uuid,
    pub revision: u64,
    pub rounds: Vec<ReviewRound>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingState {
    Open,
    FixProposed,
    NeedsReview,
}

#[derive(Debug, Clone, Serialize)]
pub struct CarriedFinding {
    pub finding: Finding,
    pub source_review_id: Uuid,
    pub state: FindingState,
    pub resolution: Option<FindingResolution>,
    pub proposed_tip_oid: Option<ObjectId>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoundInfo {
    pub session_id: Uuid,
    pub review_id: Uuid,
    pub number: u32,
    pub journal_path: String,
    pub proposed_snapshot: ProposedSnapshot,
    pub findings: Vec<CarriedFinding>,
}

#[derive(Debug)]
pub struct RoundPlan {
    pub path: PathBuf,
    pub journal: SessionJournal,
    expected_revision: Option<u64>,
}

#[derive(Debug)]
pub struct RoundHandle {
    pub path: PathBuf,
    pub journal: SessionJournal,
    expected_revision: u64,
}

pub fn schema(kind: crate::cli::RoundSchema) -> schemars::schema::RootSchema {
    match kind {
        crate::cli::RoundSchema::AgentResolutions => schema_for!(AgentResolutions),
        crate::cli::RoundSchema::SessionJournal => schema_for!(SessionJournal),
    }
}

pub fn default_session_directory() -> io::Result<PathBuf> {
    if let Some(state) = std::env::var_os("XDG_STATE_HOME").filter(|value| !value.is_empty()) {
        let state = PathBuf::from(state);
        if state.is_absolute() {
            return Ok(state.join("pecker/sessions"));
        }
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/state/pecker/sessions"))
        .ok_or_else(|| invalid("set HOME or XDG_STATE_HOME to store review sessions"))
}

pub fn plan_round(
    directory: &Path,
    snapshot: Snapshot,
    branch_identity: String,
    continuation: Option<&Path>,
    resolutions: Option<&Path>,
) -> io::Result<RoundPlan> {
    let (path, mut journal, source_review_id, expected_revision) = match continuation {
        Some(path) => {
            let value: serde_json::Value = read_json(path)?;
            let (journal_path, requested_review) = if value.get("rounds").is_some() {
                (path.to_owned(), None)
            } else {
                let result: ReviewResult = serde_json::from_value(value).map_err(invalid)?;
                let reference = result.round.as_ref().ok_or_else(|| {
                    invalid(
                        "this review predates durable rounds; continue a session journal instead",
                    )
                })?;
                let path = PathBuf::from(&reference.journal_path);
                let journal: SessionJournal = read_json(&path)?;
                validate_journal(&journal)?;
                if journal.session_id != reference.session_id
                    || !journal
                        .rounds
                        .iter()
                        .any(|round| round.result.as_ref() == Some(&result))
                {
                    return Err(invalid(
                        "review result does not match its immutable journal record",
                    ));
                }
                (path, Some(result.review_id))
            };
            let journal: SessionJournal = read_json(&journal_path)?;
            validate_journal(&journal)?;
            let source = journal
                .rounds
                .iter()
                .rev()
                .find(|round| {
                    round
                        .result
                        .as_ref()
                        .is_some_and(|result| result.decision == Decision::Submit)
                })
                .ok_or_else(|| invalid("session has no submitted round to continue"))?;
            if requested_review.is_some_and(|id| id != source.review_id) {
                return Err(invalid(
                    "that review has been superseded; continue the latest submitted round",
                ));
            }
            let original = &journal.rounds[0];
            if original.snapshot.repository != snapshot.repository
                || original.branch_identity != branch_identity
                || std::mem::discriminant(&original.snapshot.vcs)
                    != std::mem::discriminant(&snapshot.vcs)
            {
                return Err(invalid(
                    "continuation belongs to a different repository or branch",
                ));
            }
            let source_id = source.review_id;
            let revision = journal.revision;
            (journal_path, journal, Some(source_id), Some(revision))
        }
        None => {
            if resolutions.is_some() {
                return Err(invalid("resolution receipts require a continuation"));
            }
            let session_id = Uuid::now_v7();
            (
                directory.join(format!("{session_id}.json")),
                SessionJournal {
                    schema_version: 1,
                    session_id,
                    revision: 0,
                    rounds: vec![],
                },
                None,
                None,
            )
        }
    };
    let receipts = resolutions.map(read_json::<AgentResolutions>).transpose()?;
    if let Some(receipts) = &receipts {
        validate_receipts(
            receipts,
            &journal,
            source_review_id.unwrap(),
            &snapshot,
            &branch_identity,
        )?;
    }
    journal.rounds.push(ReviewRound {
        review_id: Uuid::now_v7(),
        number: journal.rounds.len() as u32 + 1,
        source_review_id,
        snapshot,
        branch_identity,
        resolutions: receipts,
        result: None,
    });
    Ok(RoundPlan {
        path: if path.is_absolute() {
            path
        } else {
            std::env::current_dir()?.join(path)
        },
        journal,
        expected_revision,
    })
}

impl RoundPlan {
    pub fn validate_history(&self) -> io::Result<()> {
        if self.expected_revision.is_none() {
            return Ok(());
        }
        let original = &self.journal.rounds[0].snapshot;
        let current = &self.journal.rounds.last().unwrap().snapshot;
        let shares_history = crate::vcs::git::GitBackend
            .shares_history(
                Path::new(&current.repository.worktree),
                &original.range.tip_oid,
                &current.range.tip_oid,
            )
            .map_err(invalid)?;
        if !shares_history {
            return Err(invalid(
                "review revisions have unrelated history; start a new session",
            ));
        }
        Ok(())
    }

    pub fn info(&self) -> RoundInfo {
        round_info(&self.path, &self.journal)
    }

    pub fn begin(mut self) -> io::Result<RoundHandle> {
        let repository = Path::new(
            &self
                .journal
                .rounds
                .last()
                .unwrap()
                .snapshot
                .repository
                .worktree,
        )
        .canonicalize()?;
        let parent = self
            .path
            .parent()
            .ok_or_else(|| invalid("journal needs a parent directory"))?;
        let prospective_parent = canonical_for_creation(parent)?;
        check_journal_directory(&prospective_parent, &repository)?;
        if let Some(directory) = managed_session_directory(parent, &prospective_parent) {
            private_storage::prepare_directory(directory.parent().unwrap(), &directory, true)?;
        } else {
            fs::create_dir_all(&prospective_parent)?;
        }
        let parent = parent.canonicalize()?;
        check_journal_directory(&parent, &repository)?;
        self.path = parent.join(self.path.file_name().unwrap());
        self.journal.revision = self.expected_revision.unwrap_or(0) + 1;
        persist(&self.path, &self.journal, self.expected_revision)?;
        Ok(RoundHandle {
            path: self.path,
            expected_revision: self.journal.revision,
            journal: self.journal,
        })
    }
}

fn canonical_for_creation(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let (parent, name) = path.parent().zip(path.file_name()).ok_or(error)?;
            Ok(canonical_for_creation(parent)?.join(name))
        }
        Err(error) => Err(error),
    }
}

fn check_journal_directory(directory: &Path, repository: &Path) -> io::Result<()> {
    if directory.starts_with(repository) {
        return Err(invalid(
            "session journals must be stored outside the source repository",
        ));
    }
    Ok(())
}

fn managed_session_directory(parent: &Path, canonical: &Path) -> Option<PathBuf> {
    let default = std::path::absolute(default_session_directory().ok()?).ok()?;
    if parent == default {
        return Some(default);
    }
    // An alias to the real default directory is still managed; symlinks at
    // `pecker` or `sessions` do not make their targets Pecker-owned.
    let base = default.parent()?.parent()?;
    let suffix = default.strip_prefix(base).ok()?;
    if canonical.ends_with(suffix)
        && canonical_for_creation(base).is_ok_and(|base| canonical == base.join(suffix))
    {
        return Some(default);
    }
    None
}

impl RoundHandle {
    pub fn info(&self) -> RoundInfo {
        round_info(&self.path, &self.journal)
    }

    pub fn reference(&self) -> RoundReference {
        RoundReference {
            session_id: self.journal.session_id,
            number: self.journal.rounds.last().unwrap().number,
            journal_path: self.path.to_string_lossy().into_owned(),
        }
    }

    pub fn finish(&mut self, result: &ReviewResult) -> io::Result<()> {
        if !result.validate().is_empty() {
            return Err(invalid("cannot journal an invalid review result"));
        }
        let round = self.journal.rounds.last().unwrap();
        if result.review_id != round.review_id
            || result.range != round.snapshot.range
            || result.repository != round.snapshot.repository
            || result.vcs != round.snapshot.vcs
            || result.round.as_ref() != Some(&self.reference())
        {
            return Err(invalid("review result does not match the current round"));
        }
        if let Some(saved) = &round.result {
            return if saved == result {
                Ok(())
            } else {
                Err(invalid("submitted round results are immutable"))
            };
        }
        let prior = carried_findings(&self.journal, &result.range.tip_oid);
        let mut ids: HashSet<_> = prior.iter().map(|entry| entry.finding.id).collect();
        if result
            .findings
            .iter()
            .any(|finding| !ids.insert(finding.id))
        {
            return Err(invalid(
                "new findings must use unique IDs; original findings are immutable",
            ));
        }
        let mut next = self.journal.clone();
        next.rounds.last_mut().unwrap().result = Some(result.clone());
        next.revision += 1;
        persist(&self.path, &next, Some(self.expected_revision))?;
        self.expected_revision = next.revision;
        self.journal = next;
        Ok(())
    }
}

fn round_info(path: &Path, journal: &SessionJournal) -> RoundInfo {
    let round = journal.rounds.last().unwrap();
    RoundInfo {
        session_id: journal.session_id,
        review_id: round.review_id,
        number: round.number,
        journal_path: path.to_string_lossy().into_owned(),
        proposed_snapshot: ProposedSnapshot::new(&round.snapshot, &round.branch_identity),
        findings: carried_findings(journal, &round.snapshot.range.tip_oid),
    }
}

pub fn carried_findings(journal: &SessionJournal, current_tip: &ObjectId) -> Vec<CarriedFinding> {
    let mut findings = Vec::<CarriedFinding>::new();
    let mut positions = HashMap::new();
    let mut thread_positions = HashMap::new();
    for round in &journal.rounds {
        if let Some(receipts) = &round.resolutions {
            for receipt in &receipts.findings {
                if let Some(&index) = positions.get(&receipt.finding_id) {
                    let entry: &mut CarriedFinding = &mut findings[index];
                    entry.resolution = Some(receipt.clone());
                    entry.proposed_tip_oid = Some(receipts.proposed_snapshot.tip_oid.clone());
                    entry.state = if &receipts.proposed_snapshot.tip_oid == current_tip
                        && matches!(
                            receipt.disposition,
                            ResolutionDisposition::FixProposed | ResolutionDisposition::Answered
                        ) {
                        FindingState::FixProposed
                    } else {
                        FindingState::NeedsReview
                    };
                }
            }
        }
        if let Some(result) = round
            .result
            .as_ref()
            .filter(|result| result.decision == Decision::Submit)
        {
            for finding in &result.findings {
                let thread_id = finding.thread_id.unwrap_or(finding.id);
                let index = *thread_positions.entry(thread_id).or_insert(findings.len());
                positions.insert(finding.id, index);
                let carried = CarriedFinding {
                    finding: finding.clone(),
                    source_review_id: result.review_id,
                    state: FindingState::Open,
                    resolution: None,
                    proposed_tip_oid: None,
                };
                if index == findings.len() {
                    findings.push(carried);
                } else {
                    findings[index] = carried;
                }
            }
        }
    }
    findings
}

fn validate_receipts(
    receipts: &AgentResolutions,
    journal: &SessionJournal,
    source_review_id: Uuid,
    snapshot: &Snapshot,
    branch_identity: &str,
) -> io::Result<()> {
    if receipts.schema_version != 1
        || receipts.session_id != journal.session_id
        || receipts.source_review_id != source_review_id
    {
        return Err(invalid(
            "receipts must reference this session and its latest submitted review",
        ));
    }
    if receipts.agent.trim().is_empty() {
        return Err(invalid("receipts need an agent identity"));
    }
    if receipts.proposed_snapshot != ProposedSnapshot::new(snapshot, branch_identity) {
        return Err(invalid(
            "receipt repository, branch, or revisions do not match the proposed snapshot",
        ));
    }
    let known = carried_findings(journal, &snapshot.range.tip_oid);
    let mut ids = HashSet::new();
    for receipt in &receipts.findings {
        if !ids.insert(receipt.finding_id) {
            return Err(invalid("duplicate finding ID in resolution receipts"));
        }
        let finding = known
            .iter()
            .find(|entry| entry.finding.id == receipt.finding_id)
            .ok_or_else(|| invalid(format!("unknown finding ID: {}", receipt.finding_id)))?;
        if receipt.explanation.trim().is_empty() || receipt.next_action.trim().is_empty() {
            return Err(invalid(
                "each resolution requires an explanation and next action",
            ));
        }
        if finding.finding.intent == FindingIntent::Question
            && receipt.disposition == ResolutionDisposition::FixProposed
        {
            return Err(invalid(
                "questions require an explicit answered, cannot_fix, or disputed receipt",
            ));
        }
        if receipt
            .changed_paths
            .iter()
            .chain(&receipt.addressed_criteria)
            .chain(&receipt.unresolved_criteria)
            .any(|value| value.trim().is_empty())
        {
            return Err(invalid("paths and acceptance criteria must not be blank"));
        }
        for oid in &receipt.commit_oids {
            validate_oid(oid)?;
            if oid != &snapshot.range.tip_oid
                && !snapshot.commits.iter().any(|commit| &commit.oid == oid)
            {
                return Err(invalid(
                    "receipt commit is outside the proposed review range",
                ));
            }
        }
        for check in &receipt.checks {
            validate_oid(&check.revision_oid)?;
            if check.source == CheckSource::CommittedSnapshot
                && check.revision_oid != snapshot.range.tip_oid
            {
                return Err(invalid(
                    "committed check evidence refers to a stale revision",
                ));
            }
            if check.command.is_empty()
                || check.command[0].trim().is_empty()
                || check.working_directory.trim().is_empty()
                || check.environment.trim().is_empty()
                || (check.output.trim().is_empty()
                    && check
                        .log_artifact
                        .as_ref()
                        .is_none_or(|path| path.trim().is_empty()))
            {
                return Err(invalid("check evidence requires a command, directory, environment, and output or log artifact"));
            }
        }
    }
    Ok(())
}

fn validate_journal(journal: &SessionJournal) -> io::Result<()> {
    if journal.schema_version != 1
        || journal.rounds.is_empty()
        || journal.revision < journal.rounds.len() as u64
    {
        return Err(invalid(
            "invalid session journal version, revision, or rounds",
        ));
    }
    let original = &journal.rounds[0];
    let mut previous = SessionJournal {
        rounds: vec![],
        ..journal.clone()
    };
    let mut review_ids = HashSet::new();
    let mut finding_ids = HashSet::new();
    for (index, round) in journal.rounds.iter().enumerate() {
        if round.number != index as u32 + 1
            || !review_ids.insert(round.review_id)
            || round.snapshot.repository != original.snapshot.repository
            || round.branch_identity != original.branch_identity
            || std::mem::discriminant(&round.snapshot.vcs)
                != std::mem::discriminant(&original.snapshot.vcs)
        {
            return Err(invalid("journal has inconsistent round identities"));
        }
        for oid in [
            &round.snapshot.range.base_oid,
            &round.snapshot.range.merge_base_oid,
            &round.snapshot.range.tip_oid,
        ] {
            validate_oid(oid)?;
        }
        let latest = previous
            .rounds
            .iter()
            .rev()
            .find(|round| {
                round
                    .result
                    .as_ref()
                    .is_some_and(|result| result.decision == Decision::Submit)
            })
            .map(|round| round.review_id);
        if round.source_review_id != latest {
            return Err(invalid("journal round has an invalid source review"));
        }
        if let Some(receipts) = &round.resolutions {
            validate_receipts(
                receipts,
                &previous,
                latest.ok_or_else(|| invalid("receipts have no source review"))?,
                &round.snapshot,
                &round.branch_identity,
            )?;
        }
        if let Some(result) = &round.result {
            if !result.validate().is_empty()
                || result.review_id != round.review_id
                || result.repository != round.snapshot.repository
                || result.range != round.snapshot.range
                || result.vcs != round.snapshot.vcs
                || result.round.as_ref().is_none_or(|reference| {
                    reference.session_id != journal.session_id || reference.number != round.number
                })
                || result
                    .findings
                    .iter()
                    .any(|finding| !finding_ids.insert(finding.id))
            {
                return Err(invalid(
                    "journal contains an invalid or inconsistent review result",
                ));
            }
        }
        previous.rounds.push(round.clone());
    }
    Ok(())
}

fn validate_oid(oid: &ObjectId) -> io::Result<()> {
    ObjectId::parse(oid.as_str()).map(|_| ()).map_err(invalid)
}

fn persist(
    path: &Path,
    journal: &SessionJournal,
    expected_revision: Option<u64>,
) -> io::Result<()> {
    let lock = private_storage::open_lock(&path.with_extension("lock"))?;
    lock.try_lock_exclusive().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("session is being updated by another process: {error}"),
        )
    })?;
    let current = if path.exists() {
        Some(read_json::<SessionJournal>(path)?.revision)
    } else {
        None
    };
    if current != expected_revision {
        return Err(invalid(
            "session changed in another review window; reopen its latest journal",
        ));
    }
    write_atomic(path, journal)
}

pub fn write_atomic(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temporary = parent.join(format!(".pecker-{}.tmp", Uuid::now_v7()));
    let mut file = private_storage::private_file_options()
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, value).map_err(invalid)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let file = File::open(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not read {}: {error}", path.display()),
        )
    })?;
    serde_json::from_reader(file)
        .map_err(|error| invalid(format!("invalid JSON in {}: {error}", path.display())))
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}
