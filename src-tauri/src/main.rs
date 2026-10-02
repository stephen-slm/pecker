use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use clap::Parser;
use peeker::cli::{Cli, Command};
use peeker::diff::{ChangeStatus, ChangedFile, FilePatch, PatchLine, PatchLineKind};
use peeker::domain::{
    Anchor, AnchorContext, AnchorSource, Decision, DiffSide, FileIdentity, Finding,
    FindingCategory, FindingEvidence, FindingIntent, FindingKind, GitPath, ObjectId, ReviewContext,
    ReviewCoverage, ReviewResult, ReviewScope, ReviewStats,
};
use peeker::error::PeekerError;
use peeker::rounds::{self, RoundHandle, RoundInfo};
use peeker::vcs::git::GitBackend;
use peeker::vcs::gitbutler::{GitButlerBackend, GitButlerReviewRequest};
use peeker::vcs::{ReviewRequest, Snapshot, VcsBackend};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State, WindowEvent};
use uuid::Uuid;

#[derive(Serialize)]
struct SnapshotOutput<T> {
    snapshot: Snapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_patch: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    round: Option<RoundInfo>,
}

#[derive(Serialize)]
struct SessionResponse {
    snapshot: Snapshot,
    context: Option<ReviewContext>,
    persist_drafts: bool,
    round: Option<RoundInfo>,
}

#[derive(Debug, Deserialize)]
struct DiffScopeRequest {
    commit_oid: Option<String>,
}

#[derive(Serialize)]
struct ChangedFileResponse {
    #[serde(flatten)]
    file: ChangedFile,
    revision_oid: ObjectId,
}

#[derive(Serialize)]
struct ChangedFilesResponse {
    files: Vec<ChangedFileResponse>,
}

#[derive(Debug, Deserialize)]
struct FileDiffRequest {
    path: String,
    commit_oid: Option<String>,
}

#[derive(Serialize)]
struct FileDiffResponse {
    file: ChangedFileResponse,
    patch: FilePatch,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ContextDirection {
    Above,
    Below,
}

#[derive(Debug, Deserialize)]
struct FileContextRequest {
    path: String,
    commit_oid: Option<String>,
    hunk_index: usize,
    direction: ContextDirection,
    offset: u32,
    count: u32,
}

#[derive(Serialize)]
struct FileContextResponse {
    lines: Vec<PatchLine>,
    total_available: u32,
}

#[derive(Debug, Deserialize)]
struct FinalizeRequest {
    summary: Option<String>,
    findings: Vec<DraftFinding>,
    #[serde(default)]
    context: Option<ReviewContext>,
    #[serde(default)]
    coverage: Option<ReviewCoverage>,
}

#[derive(Debug, Deserialize)]
struct DraftFinding {
    id: Option<Uuid>,
    intent: FindingIntent,
    category: FindingCategory,
    title: String,
    observation: String,
    requested_change: String,
    anchor: Option<DraftAnchor>,
    #[serde(default)]
    acceptance_criteria: Vec<String>,
    #[serde(default)]
    evidence: Option<FindingEvidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DraftAnchor {
    path: String,
    side: DiffSide,
    start_line: u32,
    end_line: u32,
    hunk_header: String,
    commit_oid: Option<String>,
}

struct AppState {
    snapshot: Snapshot,
    review_id: Uuid,
    output: PathBuf,
    completed: AtomicBool,
    context: Option<ReviewContext>,
    persist_drafts: bool,
    round: Option<Mutex<RoundHandle>>,
}

fn main() {
    let code = match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("peeker: {error}");
            1
        }
    };
    if code != 0 {
        std::process::exit(code);
    }
}

fn run() -> Result<i32, Box<dyn Error>> {
    let cli = Cli::parse();
    if cli.skills {
        print_skill_installations(&peeker::skills::install_skills(&cli.agent)?);
        return Ok(0);
    }
    match cli.command {
        Some(Command::Snapshot {
            repo,
            base,
            head,
            file,
        }) => {
            let backend = GitBackend;
            let snapshot = backend.snapshot(&ReviewRequest {
                repository: repo,
                base,
                head,
            })?;
            let file_patch = file
                .as_deref()
                .map(|path| {
                    backend.diff_file(
                        Path::new(&snapshot.repository.worktree),
                        &snapshot.range.merge_base_oid,
                        &snapshot.range.tip_oid,
                        path,
                    )
                })
                .transpose()?;
            write_stdout(&SnapshotOutput {
                snapshot,
                file_patch,
                round: None,
            })?;
            return Ok(0);
        }
        Some(Command::Schema { output }) => {
            write_json(&output, &peeker::review_result_schema())?;
            return Ok(0);
        }
        Some(Command::RoundSchemas { kind, output }) => {
            write_json(&output, &rounds::schema(kind))?;
            return Ok(0);
        }
        None => {}
    }

    let snapshot = resolve_snapshot(&cli)?;
    let round_plan = rounds::plan_round(
        &rounds::default_session_directory()?,
        snapshot.clone(),
        GitBackend.review_branch_identity(&snapshot)?,
        cli.continue_review.as_deref(),
        cli.resolutions.as_deref(),
    )?;
    round_plan.validate_history()?;
    if cli.dry_run || cli.no_open {
        write_stdout(&SnapshotOutput::<peeker::diff::FilePatch> {
            snapshot,
            file_patch: None,
            round: Some(round_plan.info()),
        })?;
        return Ok(0);
    }

    let previous_context = round_plan
        .journal
        .rounds
        .iter()
        .rev()
        .filter_map(|round| round.result.as_ref())
        .find(|result| result.decision == Decision::Submit)
        .and_then(|result| result.context.clone());
    let context = cli
        .context
        .as_ref()
        .map(|path| {
            fs::read_to_string(path)
                .map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("could not read task context {}: {error}", path.display()),
                    )
                })
                .map(|request| ReviewContext {
                    request,
                    acceptance_criteria: Vec::new(),
                })
        })
        .transpose()?
        .or(previous_context);
    let round = round_plan.begin()?;
    let round_info = round.info();
    if cli.output != Path::new("-") {
        let output_parent = cli
            .output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let output_path = output_parent.canonicalize()?.join(
            cli.output
                .file_name()
                .ok_or_else(|| io::Error::other("output needs a filename"))?,
        );
        if output_path == round.path || output_path == round.path.with_extension("lock") {
            return Err(io::Error::other(
                "review output must not overwrite the session journal or its lock",
            )
            .into());
        }
    }
    eprintln!(
        "Review round {}; session journal: {}",
        round_info.number, round_info.journal_path
    );
    let state = AppState {
        snapshot,
        review_id: round_info.review_id,
        output: cli.output,
        completed: AtomicBool::new(false),
        context,
        persist_drafts: cli.persist_drafts,
        round: Some(Mutex::new(round)),
    };
    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_session,
            list_changed_files,
            get_file_diff,
            get_file_context,
            finalize_review,
            cancel_review
        ])
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                let state = window.state::<AppState>();
                if state
                    .completed
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    let result = build_result(&state, Decision::Cancel, None, vec![]);
                    if let Err(error) = persist_result(&state, &result) {
                        eprintln!("peeker: could not write cancellation result: {error}");
                        window.app_handle().exit(1);
                    } else {
                        window.app_handle().exit(2);
                    }
                }
            }
        })
        .run(tauri::generate_context!())?;
    Ok(0)
}

fn resolve_snapshot(cli: &Cli) -> Result<Snapshot, PeekerError> {
    match &cli.gitbutler_branch {
        Some(branch) => GitButlerBackend::default().snapshot(&GitButlerReviewRequest {
            repository: cli.repository.clone(),
            branch: branch.clone(),
            base: cli.base.clone(),
        }),
        None => GitBackend.snapshot(&ReviewRequest {
            repository: cli.repository.clone(),
            base: cli.base.clone().ok_or(PeekerError::MissingGitBase)?,
            head: cli.head.clone(),
        }),
    }
}

#[tauri::command]
fn get_session(state: State<'_, AppState>) -> SessionResponse {
    SessionResponse {
        snapshot: state.snapshot.clone(),
        context: state.context.clone(),
        persist_drafts: state.persist_drafts,
        round: state
            .round
            .as_ref()
            .map(|round| round.lock().unwrap().info()),
    }
}

fn changed_file_response(
    repository: &Path,
    base: &ObjectId,
    head: &ObjectId,
    file: ChangedFile,
) -> Result<ChangedFileResponse, String> {
    let (revision, path) = if file.status == ChangeStatus::Deleted {
        (base, file.previous_path.as_deref().unwrap_or(&file.path))
    } else {
        (head, file.path.as_str())
    };
    let revision_oid = GitBackend
        .blob_oid(repository, revision, path)
        .map_err(|error| error.to_string())?;
    Ok(ChangedFileResponse { file, revision_oid })
}

#[tauri::command]
fn list_changed_files(
    state: State<'_, AppState>,
    request: DiffScopeRequest,
) -> Result<ChangedFilesResponse, String> {
    let (base, head) = revisions_for_scope(&state, request.commit_oid.as_deref())?;
    let repository = Path::new(&state.snapshot.repository.worktree);
    let files = GitBackend
        .changed_files(repository, &base, &head)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|file| changed_file_response(repository, &base, &head, file))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ChangedFilesResponse { files })
}

#[tauri::command]
fn get_file_diff(
    state: State<'_, AppState>,
    request: FileDiffRequest,
) -> Result<FileDiffResponse, String> {
    let (base, head) = revisions_for_scope(&state, request.commit_oid.as_deref())?;
    let repository = Path::new(&state.snapshot.repository.worktree);
    let file = GitBackend
        .changed_files(repository, &base, &head)
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|file| file.path == request.path)
        .ok_or_else(|| {
            format!(
                "{} is not changed in the selected review scope",
                request.path
            )
        })?;
    let patch = GitBackend
        .diff_file(repository, &base, &head, Path::new(&file.path))
        .map_err(|error| error.to_string())?;
    Ok(FileDiffResponse {
        file: changed_file_response(repository, &base, &head, file)?,
        patch,
    })
}

#[tauri::command]
fn get_file_context(
    state: State<'_, AppState>,
    request: FileContextRequest,
) -> Result<FileContextResponse, String> {
    if request.count == 0 || request.count > 200 {
        return Err("context expansion count must be between 1 and 200".to_owned());
    }

    let (base, head) = revisions_for_scope(&state, request.commit_oid.as_deref())?;
    let repository = Path::new(&state.snapshot.repository.worktree);
    let file = GitBackend
        .changed_files(repository, &base, &head)
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|file| file.path == request.path)
        .ok_or_else(|| {
            format!(
                "{} is not changed in the selected review scope",
                request.path
            )
        })?;
    let patch = GitBackend
        .diff_file(repository, &base, &head, Path::new(&file.path))
        .map_err(|error| error.to_string())?;

    expand_file_context(
        repository,
        &base,
        &head,
        &file,
        &patch,
        request.hunk_index,
        request.direction,
        request.offset,
        request.count,
    )
}

#[allow(clippy::too_many_arguments)]
fn expand_file_context(
    repository: &Path,
    base: &ObjectId,
    head: &ObjectId,
    file: &ChangedFile,
    patch: &FilePatch,
    hunk_index: usize,
    direction: ContextDirection,
    offset: u32,
    count: u32,
) -> Result<FileContextResponse, String> {
    let hunk = patch
        .hunks
        .get(hunk_index)
        .ok_or_else(|| format!("hunk {hunk_index} does not exist for {}", file.path))?;
    let old_path = file.previous_path.as_deref().unwrap_or(&file.path);
    let old_lines = if file.status == ChangeStatus::Added {
        Vec::new()
    } else {
        GitBackend
            .file_lines(repository, base, old_path)
            .map_err(|error| error.to_string())?
    };
    let new_lines = if file.status == ChangeStatus::Deleted {
        Vec::new()
    } else {
        GitBackend
            .file_lines(repository, head, &file.path)
            .map_err(|error| error.to_string())?
    };

    let old_file_end = u32::try_from(old_lines.len())
        .map_err(|_| format!("{} has too many lines to expand", file.path))?
        .saturating_add(1);
    let new_file_end = u32::try_from(new_lines.len())
        .map_err(|_| format!("{} has too many lines to expand", file.path))?
        .saturating_add(1);
    let (old_boundary, new_boundary, total_available) = match direction {
        ContextDirection::Above => {
            let old_lower = hunk_index
                .checked_sub(1)
                .and_then(|index| patch.hunks.get(index))
                .map_or(1, |previous| previous.old_start + previous.old_lines);
            let new_lower = hunk_index
                .checked_sub(1)
                .and_then(|index| patch.hunks.get(index))
                .map_or(1, |previous| previous.new_start + previous.new_lines);
            (
                hunk.old_start,
                hunk.new_start,
                hunk.old_start
                    .saturating_sub(old_lower)
                    .min(hunk.new_start.saturating_sub(new_lower)),
            )
        }
        ContextDirection::Below => {
            let old_upper = patch
                .hunks
                .get(hunk_index + 1)
                .map_or(old_file_end, |next| next.old_start);
            let new_upper = patch
                .hunks
                .get(hunk_index + 1)
                .map_or(new_file_end, |next| next.new_start);
            let old_boundary = hunk.old_start + hunk.old_lines;
            let new_boundary = hunk.new_start + hunk.new_lines;
            (
                old_boundary,
                new_boundary,
                old_upper
                    .saturating_sub(old_boundary)
                    .min(new_upper.saturating_sub(new_boundary)),
            )
        }
    };

    let take = count.min(total_available.saturating_sub(offset));
    let (old_start, new_start) = match direction {
        ContextDirection::Above => (
            old_boundary.saturating_sub(offset + take),
            new_boundary.saturating_sub(offset + take),
        ),
        ContextDirection::Below => (old_boundary + offset, new_boundary + offset),
    };
    let mut lines = Vec::with_capacity(take as usize);
    for line_offset in 0..take {
        let old_line = old_start + line_offset;
        let new_line = new_start + line_offset;
        let old_content = old_line
            .checked_sub(1)
            .and_then(|index| old_lines.get(index as usize));
        let new_content = new_line
            .checked_sub(1)
            .and_then(|index| new_lines.get(index as usize));
        if let (Some(old_content), Some(new_content)) = (old_content, new_content) {
            if old_content != new_content {
                return Err(format!(
                    "expanded context differs between revisions at -{old_line},+{new_line}"
                ));
            }
        }
        let content = new_content.or(old_content).ok_or_else(|| {
            format!("expanded context line -{old_line},+{new_line} is outside the file")
        })?;
        lines.push(PatchLine {
            kind: PatchLineKind::Context,
            old_line: Some(old_line),
            new_line: Some(new_line),
            content: content.clone(),
        });
    }

    Ok(FileContextResponse {
        lines,
        total_available,
    })
}

fn revisions_for_scope(
    state: &AppState,
    commit_oid: Option<&str>,
) -> Result<(ObjectId, ObjectId), String> {
    let Some(commit_oid) = commit_oid else {
        return Ok((
            state.snapshot.range.merge_base_oid.clone(),
            state.snapshot.range.tip_oid.clone(),
        ));
    };
    let commit = state
        .snapshot
        .commits
        .iter()
        .find(|commit| commit.oid.as_str() == commit_oid)
        .ok_or_else(|| format!("commit {commit_oid} is not part of this review"))?;
    let parent = commit
        .parent_oids
        .first()
        .cloned()
        .ok_or_else(|| format!("commit {commit_oid} has no parent to diff against"))?;
    Ok((parent, commit.oid.clone()))
}

fn build_anchor(state: &AppState, draft: DraftAnchor) -> Result<Anchor, String> {
    if draft.start_line == 0 || draft.end_line < draft.start_line {
        return Err("the selected line range is invalid".to_owned());
    }

    let repository = Path::new(&state.snapshot.repository.worktree);
    let (diff_base_oid, diff_head_oid) = revisions_for_scope(state, draft.commit_oid.as_deref())?;
    let file = GitBackend
        .changed_files(repository, &diff_base_oid, &diff_head_oid)
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|file| file.path == draft.path)
        .ok_or_else(|| format!("{} is not changed in the selected review scope", draft.path))?;
    let patch = GitBackend
        .diff_file(
            repository,
            &diff_base_oid,
            &diff_head_oid,
            Path::new(&file.path),
        )
        .map_err(|error| error.to_string())?;

    let (hunk_header, context) = patch
        .hunks
        .iter()
        .filter(|hunk| hunk.header == draft.hunk_header)
        .find_map(|hunk| {
            let lines = hunk
                .lines
                .iter()
                .filter_map(|line| {
                    let number = match draft.side {
                        DiffSide::Old => line.old_line,
                        DiffSide::New => line.new_line,
                    }?;
                    Some((number, line.content.as_str()))
                })
                .collect::<Vec<_>>();
            let start = lines
                .iter()
                .position(|(number, _)| *number == draft.start_line)?;
            let end = lines
                .iter()
                .position(|(number, _)| *number == draft.end_line)?;
            if end < start
                || lines[start..=end]
                    .iter()
                    .enumerate()
                    .any(|(offset, (number, _))| {
                        *number != draft.start_line.saturating_add(offset as u32)
                    })
            {
                return None;
            }

            let before = lines[start.saturating_sub(3)..start]
                .iter()
                .map(|(_, content)| (*content).to_owned())
                .collect::<Vec<_>>();
            let target = lines[start..=end]
                .iter()
                .map(|(_, content)| (*content).to_owned())
                .collect::<Vec<_>>();
            let after = lines[end + 1..usize::min(lines.len(), end + 4)]
                .iter()
                .map(|(_, content)| (*content).to_owned())
                .collect::<Vec<_>>();
            let mut hasher = Sha256::new();
            hasher.update(b"peeker-anchor-v1\0before\0");
            for line in &before {
                hasher.update(line.as_bytes());
                hasher.update(b"\0");
            }
            hasher.update(b"target\0");
            for line in &target {
                hasher.update(line.as_bytes());
                hasher.update(b"\0");
            }
            hasher.update(b"after\0");
            for line in &after {
                hasher.update(line.as_bytes());
                hasher.update(b"\0");
            }
            Some((
                hunk.header.clone(),
                AnchorContext {
                    before,
                    target,
                    after,
                    fingerprint: format!("sha256:{:x}", hasher.finalize()),
                },
            ))
        })
        .ok_or_else(|| "the selected lines no longer match the reviewed diff".to_owned())?;

    let (old_path, new_path) = match file.status {
        ChangeStatus::Added => (None, Some(file.path.as_str())),
        ChangeStatus::Deleted => (Some(file.path.as_str()), None),
        ChangeStatus::Renamed | ChangeStatus::Copied => {
            (file.previous_path.as_deref(), Some(file.path.as_str()))
        }
        _ => (Some(file.path.as_str()), Some(file.path.as_str())),
    };
    let old_blob_oid = old_path
        .map(|path| GitBackend.blob_oid(repository, &diff_base_oid, path))
        .transpose()
        .map_err(|error| error.to_string())?;
    let new_blob_oid = new_path
        .map(|path| GitBackend.blob_oid(repository, &diff_head_oid, path))
        .transpose()
        .map_err(|error| error.to_string())?;

    let origin = draft.commit_oid.as_deref().and_then(|oid| {
        state
            .snapshot
            .commits
            .iter()
            .find(|commit| commit.oid.as_str() == oid)
    });
    Ok(Anchor {
        source: if origin.is_some() {
            AnchorSource::CommitDetail
        } else {
            AnchorSource::AllCommitsDiff
        },
        origin_commit_oid: origin.map(|commit| commit.oid.clone()),
        origin_change_id: origin.and_then(|commit| commit.gitbutler_change_id.clone()),
        diff_base_oid,
        diff_head_oid,
        file: FileIdentity {
            old_path: old_path.map(|path| GitPath::Utf8(path.to_owned())),
            new_path: new_path.map(|path| GitPath::Utf8(path.to_owned())),
            old_blob_oid,
            new_blob_oid,
        },
        side: draft.side,
        start_line: draft.start_line,
        end_line: draft.end_line,
        hunk_header,
        context,
    })
}

fn build_findings(state: &AppState, drafts: Vec<DraftFinding>) -> Result<Vec<Finding>, String> {
    let mut finding_ids = HashSet::with_capacity(drafts.len());
    drafts
        .into_iter()
        .map(|draft| {
            let finding_id = draft.id.unwrap_or_else(Uuid::now_v7);
            if !finding_ids.insert(finding_id) {
                return Err(format!("duplicate finding ID: {finding_id}"));
            }
            let anchor = draft
                .anchor
                .map(|anchor| build_anchor(state, anchor))
                .transpose()?;
            let kind = match &anchor {
                Some(anchor) if anchor.start_line == anchor.end_line => FindingKind::Line,
                Some(_) => FindingKind::Range,
                None => FindingKind::General,
            };
            Ok(Finding {
                id: finding_id,
                kind,
                intent: draft.intent,
                category: draft.category,
                title: draft.title.trim().to_owned(),
                observation: draft.observation.trim().to_owned(),
                requested_change: draft.requested_change.trim().to_owned(),
                rationale: None,
                acceptance_criteria: draft
                    .acceptance_criteria
                    .into_iter()
                    .map(|criterion| criterion.trim().to_owned())
                    .filter(|criterion| !criterion.is_empty())
                    .collect(),
                anchor,
                suggested_replacement: None,
                evidence: draft.evidence,
            })
        })
        .collect()
}

fn normalized_summary(summary: Option<String>) -> Option<String> {
    summary
        .map(|summary| summary.trim().to_owned())
        .filter(|summary| !summary.is_empty())
}

fn validation_message(issues: Vec<peeker::domain::ValidationIssue>) -> String {
    issues
        .into_iter()
        .map(|issue| format!("{}: {}", issue.path, issue.message))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tauri::command]
fn finalize_review(
    app: AppHandle,
    state: State<'_, AppState>,
    request: FinalizeRequest,
) -> Result<(), String> {
    let result = submission_result(&state, request)?;
    complete(&app, &state, result, 0)
}

fn submission_result(state: &AppState, request: FinalizeRequest) -> Result<ReviewResult, String> {
    let findings = build_findings(state, request.findings)?;
    let mut result = build_result(
        state,
        Decision::Submit,
        normalized_summary(request.summary),
        findings,
    );
    result.context = request.context.or_else(|| state.context.clone());
    let repository = Path::new(&state.snapshot.repository.worktree);
    let aggregate_files = GitBackend
        .changed_files(
            repository,
            &state.snapshot.range.merge_base_oid,
            &state.snapshot.range.tip_oid,
        )
        .map_err(|error| error.to_string())?;
    result.stats.files_in_scope = aggregate_files.len() as u32;
    if let Some(coverage) = request.coverage {
        let mut scopes = std::collections::HashMap::new();
        for entry in coverage.viewed_files.iter().chain(&coverage.reviewed_files) {
            let scope = entry.commit_oid.as_ref().map(ToString::to_string);
            if !scopes.contains_key(&scope) {
                let (base, head) = revisions_for_scope(state, scope.as_deref())?;
                let files = GitBackend
                    .changed_files(repository, &base, &head)
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .map(|file| changed_file_response(repository, &base, &head, file))
                    .collect::<Result<Vec<_>, _>>()?;
                scopes.insert(scope.clone(), files);
            }
            if !scopes[&scope]
                .iter()
                .any(|file| file.file.path == entry.path && file.revision_oid == entry.revision_oid)
            {
                return Err(format!(
                    "coverage for {} does not match the reviewed snapshot",
                    entry.path
                ));
            }
        }
        result.stats.files_viewed = coverage
            .viewed_files
            .iter()
            .map(|file| &file.path)
            .collect::<HashSet<_>>()
            .len() as u32;
        result.stats.commits_reviewed = state
            .snapshot
            .commits
            .iter()
            .filter(|commit| {
                let scope = Some(commit.oid.to_string());
                scopes.get(&scope).is_some_and(|files| {
                    !files.is_empty()
                        && files.iter().all(|file| {
                            coverage.reviewed_files.iter().any(|entry| {
                                entry.commit_oid.as_ref() == Some(&commit.oid)
                                    && entry.path == file.file.path
                                    && entry.revision_oid == file.revision_oid
                            })
                        })
                })
            })
            .count() as u32;
        result.coverage = Some(coverage);
    }
    Ok(result)
}

#[tauri::command]
fn cancel_review(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let result = build_result(&state, Decision::Cancel, None, vec![]);
    complete(&app, &state, result, 2)
}

fn complete(
    app: &AppHandle,
    state: &AppState,
    result: ReviewResult,
    exit_code: i32,
) -> Result<(), String> {
    if state
        .completed
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(());
    }

    let issues = result.validate();
    if !issues.is_empty() {
        state.completed.store(false, Ordering::SeqCst);
        return Err(validation_message(issues));
    }
    if let Err(error) = persist_result(state, &result) {
        state.completed.store(false, Ordering::SeqCst);
        return Err(error.to_string());
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        app.exit(exit_code);
    });
    Ok(())
}

fn build_result(
    state: &AppState,
    decision: Decision,
    summary: Option<String>,
    findings: Vec<Finding>,
) -> ReviewResult {
    ReviewResult {
        schema_version: 1,
        review_id: state.review_id,
        decision,
        repository: state.snapshot.repository.clone(),
        vcs: state.snapshot.vcs.clone(),
        range: state.snapshot.range.clone(),
        scope: ReviewScope::AllCommits,
        summary,
        stats: ReviewStats {
            commits_reviewed: 0,
            files_viewed: 0,
            files_in_scope: 0,
            findings: findings.len() as u32,
        },
        findings,
        warnings: state.snapshot.warnings.clone(),
        context: state.context.clone(),
        coverage: None,
        round: state
            .round
            .as_ref()
            .map(|round| round.lock().unwrap().reference()),
    }
}

fn write_result(output: &Path, result: &ReviewResult) -> Result<(), Box<dyn Error>> {
    write_json(output, result)
}

fn persist_result(state: &AppState, result: &ReviewResult) -> Result<(), Box<dyn Error>> {
    if let Some(round) = &state.round {
        round
            .lock()
            .map_err(|_| io::Error::other("session journal lock failed"))?
            .finish(result)?;
    }
    write_result(&state.output, result)
}

fn write_json(output: &Path, value: &impl Serialize) -> Result<(), Box<dyn Error>> {
    if output == Path::new("-") {
        write_stdout(value)
    } else {
        rounds::write_atomic(output, value)?;
        Ok(())
    }
}

fn print_skill_installations(installations: &[peeker::skills::SkillInstallation]) {
    println!("Peeker skill installed successfully.");
    for installation in installations {
        println!(
            "  {}: {}",
            installation.agent.display_name(),
            installation.path.display()
        );
    }
    if let Some(first) = installations.first() {
        println!(
            "To use it in this session, read {} now; future sessions load it automatically.",
            first.path.join("SKILL.md").display()
        );
    }
}

fn write_stdout(value: &impl Serialize) -> Result<(), Box<dyn Error>> {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    serde_json::to_writer_pretty(&mut lock, value)?;
    lock.write_all(b"\n")?;
    lock.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command as ProcessCommand;

    #[test]
    fn journals_results_before_transport_output_and_retries_without_rewriting_history() {
        let storage = tempfile::tempdir().unwrap();
        let repository = tempfile::tempdir().unwrap();
        let original: ReviewResult =
            serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                .unwrap();
        let snapshot = Snapshot {
            repository: peeker::domain::RepositorySnapshot {
                worktree: repository
                    .path()
                    .canonicalize()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                ..original.repository
            },
            vcs: original.vcs,
            range: original.range,
            commits: vec![],
            warnings: vec![],
        };
        let round = rounds::plan_round(
            storage.path(),
            snapshot.clone(),
            "gitbutler:feature/retry-policy".into(),
            None,
            None,
        )
        .unwrap()
        .begin()
        .unwrap();
        let journal_path = round.path.clone();
        let mut state = AppState {
            snapshot,
            review_id: round.info().review_id,
            output: repository.path().join("missing/result.json"),
            completed: AtomicBool::new(false),
            context: Some(ReviewContext {
                request: "Preserve cancellation".into(),
                acceptance_criteria: vec![],
            }),
            persist_drafts: false,
            round: Some(Mutex::new(round)),
        };
        let result = build_result(&state, Decision::Submit, None, vec![]);
        assert!(persist_result(&state, &result).is_err());
        let saved: rounds::SessionJournal =
            serde_json::from_slice(&fs::read(&journal_path).unwrap()).unwrap();
        assert_eq!(saved.rounds[0].result.as_ref(), Some(&result));
        assert!(saved.rounds[0].result.as_ref().unwrap().context.is_some());
        state.output = repository.path().join("result.json");
        persist_result(&state, &result).unwrap();
        let retried: rounds::SessionJournal =
            serde_json::from_slice(&fs::read(&journal_path).unwrap()).unwrap();
        assert_eq!(saved, retried);
        let exported: ReviewResult =
            serde_json::from_slice(&fs::read(&state.output).unwrap()).unwrap();
        assert_eq!(exported, result);
    }

    #[test]
    fn expands_context_independently_above_and_below_a_hunk() {
        let repository = tempfile::tempdir().unwrap();
        git(repository.path(), ["init", "-b", "main"]);
        git(repository.path(), ["config", "user.name", "Peeker Test"]);
        git(
            repository.path(),
            ["config", "user.email", "peeker@example.test"],
        );
        let original = (1..=80)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(repository.path().join("demo.txt"), original).unwrap();
        git(repository.path(), ["add", "demo.txt"]);
        git(repository.path(), ["commit", "-m", "base"]);
        let base = ObjectId::parse(git(repository.path(), ["rev-parse", "HEAD"])).unwrap();
        let changed = (1..=80)
            .map(|line| {
                if line == 40 {
                    "changed line 40\n".to_owned()
                } else {
                    format!("line {line}\n")
                }
            })
            .collect::<String>();
        fs::write(repository.path().join("demo.txt"), changed).unwrap();
        git(repository.path(), ["add", "demo.txt"]);
        git(repository.path(), ["commit", "-m", "change"]);
        let head = ObjectId::parse(git(repository.path(), ["rev-parse", "HEAD"])).unwrap();
        let file = GitBackend
            .changed_files(repository.path(), &base, &head)
            .unwrap()
            .remove(0);
        let patch = GitBackend
            .diff_file(repository.path(), &base, &head, Path::new("demo.txt"))
            .unwrap();

        let above = expand_file_context(
            repository.path(),
            &base,
            &head,
            &file,
            &patch,
            0,
            ContextDirection::Above,
            0,
            20,
        )
        .unwrap();
        let below = expand_file_context(
            repository.path(),
            &base,
            &head,
            &file,
            &patch,
            0,
            ContextDirection::Below,
            0,
            20,
        )
        .unwrap();

        assert_eq!(above.total_available, 36);
        assert_eq!(above.lines.first().unwrap().old_line, Some(17));
        assert_eq!(above.lines.last().unwrap().new_line, Some(36));
        assert_eq!(below.total_available, 37);
        assert_eq!(below.lines.first().unwrap().old_line, Some(44));
        assert_eq!(below.lines.last().unwrap().new_line, Some(63));
    }

    #[test]
    fn rebuilds_a_gitbutler_line_anchor_from_the_reviewed_diff() {
        let repository = tempfile::tempdir().unwrap();
        git(repository.path(), ["init", "-b", "main"]);
        git(repository.path(), ["config", "user.name", "Peeker Test"]);
        git(
            repository.path(),
            ["config", "user.email", "peeker@example.test"],
        );
        fs::write(repository.path().join("demo.txt"), "one\ntwo\nthree\n").unwrap();
        git(repository.path(), ["add", "demo.txt"]);
        git(repository.path(), ["commit", "-m", "base"]);
        let base = git(repository.path(), ["rev-parse", "HEAD"]);
        fs::write(repository.path().join("demo.txt"), "one\nsecond\nthree\n").unwrap();
        git(repository.path(), ["add", "demo.txt"]);
        git(repository.path(), ["commit", "-m", "change"]);
        let tip = git(repository.path(), ["rev-parse", "HEAD"]);

        let mut snapshot = GitBackend
            .snapshot(&ReviewRequest {
                repository: repository.path().to_owned(),
                base: base.clone(),
                head: tip,
            })
            .unwrap();
        snapshot.vcs = peeker::domain::VcsSnapshot::GitButler {
            workspace_ref: "gitbutler/workspace".to_owned(),
            stack_id: "s0".to_owned(),
            stack_name: "review".to_owned(),
            branch_name: "review-branch".to_owned(),
            applied: true,
        };
        snapshot.commits[0].gitbutler_change_id = Some("stable-change-id".to_owned());
        let commit_oid = snapshot.commits[0].oid.clone();
        let patch = GitBackend
            .diff_file(
                repository.path(),
                &snapshot.range.merge_base_oid,
                &commit_oid,
                Path::new("demo.txt"),
            )
            .unwrap();
        let state = AppState {
            snapshot,
            review_id: Uuid::now_v7(),
            output: repository.path().join("result.json"),
            completed: AtomicBool::new(false),
            context: None,
            persist_drafts: false,
            round: None,
        };

        let anchor = build_anchor(
            &state,
            DraftAnchor {
                path: "demo.txt".to_owned(),
                side: DiffSide::New,
                start_line: 2,
                end_line: 2,
                hunk_header: patch.hunks[0].header.clone(),
                commit_oid: Some(commit_oid.to_string()),
            },
        )
        .unwrap();

        assert_eq!(anchor.source, AnchorSource::CommitDetail);
        assert_eq!(anchor.origin_commit_oid, Some(commit_oid));
        assert_eq!(anchor.origin_change_id.as_deref(), Some("stable-change-id"));
        assert_eq!(anchor.context.target, ["second"]);
        assert!(anchor.context.fingerprint.starts_with("sha256:"));
        assert_eq!(anchor.context.fingerprint.len(), 71);
        assert!(anchor.file.old_blob_oid.is_some());
        assert!(anchor.file.new_blob_oid.is_some());

        let revision_oid = anchor.file.new_blob_oid.clone().unwrap();
        let coverage_file = peeker::domain::CoverageFile {
            path: "demo.txt".to_owned(),
            revision_oid,
            commit_oid: anchor.origin_commit_oid.clone(),
        };
        let context = ReviewContext {
            request: "Rename the second line".to_owned(),
            acceptance_criteria: vec!["The second line is updated".to_owned()],
        };
        let request = FinalizeRequest {
            summary: None,
            findings: vec![DraftFinding {
                id: Some(Uuid::now_v7()),
                intent: FindingIntent::ShouldFix,
                category: FindingCategory::Correctness,
                title: "Check wording".to_owned(),
                observation: "Second line changed".to_owned(),
                requested_change: "Use the requested wording".to_owned(),
                anchor: None,
                acceptance_criteria: vec![" Keep the intended wording ".to_owned()],
                evidence: Some(FindingEvidence {
                    confidence: peeker::domain::FindingConfidence::Likely,
                    failure_scenario: "The requested wording differs".to_owned(),
                    sources: vec!["Original task".to_owned()],
                }),
            }],
            context: Some(context.clone()),
            coverage: Some(ReviewCoverage {
                viewed_files: vec![coverage_file.clone(), coverage_file.clone()],
                reviewed_files: vec![coverage_file],
                ..ReviewCoverage::default()
            }),
        };
        let result = submission_result(&state, request).unwrap();
        assert_eq!(result.context, Some(context));
        assert_eq!(result.stats.files_in_scope, 1);
        assert_eq!(result.stats.files_viewed, 1);
        assert_eq!(result.stats.commits_reviewed, 1);
        assert_eq!(
            result.findings[0].acceptance_criteria,
            ["Keep the intended wording"]
        );
        assert!(result.findings[0].evidence.is_some());
        assert!(result.validate().is_empty());

        let mut stale = result.coverage.unwrap();
        stale.viewed_files[0].revision_oid = ObjectId::parse("f".repeat(40)).unwrap();
        let error = submission_result(
            &state,
            FinalizeRequest {
                summary: None,
                findings: vec![],
                context: None,
                coverage: Some(stale),
            },
        )
        .unwrap_err();
        assert!(error.contains("does not match the reviewed snapshot"));
    }

    fn git<I, S>(repository: &Path, arguments: I) -> String
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let output = ProcessCommand::new("git")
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
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }
}
