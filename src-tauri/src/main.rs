mod live;
mod mcp;

use std::collections::HashSet;
use std::error::Error;
use std::fs::{self, OpenOptions};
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
    FindingCategory, FindingIntent, FindingKind, GitPath, ObjectId, ReviewResult, ReviewScope,
    ReviewStats,
};
use peeker::error::PeekerError;
use peeker::vcs::git::GitBackend;
use peeker::vcs::gitbutler::{GitButlerBackend, GitButlerReviewRequest};
use peeker::vcs::{ReviewRequest, Snapshot, VcsBackend};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State, WindowEvent};
use uuid::Uuid;

#[derive(Serialize)]
struct SnapshotOutput<T> {
    snapshot: Snapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_patch: Option<T>,
}

#[derive(Serialize)]
struct SessionResponse {
    snapshot: Snapshot,
    live_session_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
struct DiffScopeRequest {
    commit_oid: Option<String>,
    updated_revision: Option<String>,
    #[serde(default)]
    workspace_paths: Vec<String>,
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
    updated_revision: Option<String>,
    #[serde(default)]
    workspace_paths: Vec<String>,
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
    updated_revision: Option<String>,
    #[serde(default)]
    workspace_paths: Vec<String>,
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
}

#[derive(Debug, Deserialize)]
struct LiveMessageRequest {
    feedback: String,
    anchor: Option<DraftAnchor>,
}

#[derive(Debug, Deserialize)]
struct LiveAnswerRequest {
    reply_to: Uuid,
    answer: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct LiveThreadMessageRequest {
    thread_id: Uuid,
    message: String,
}

#[derive(Debug, Deserialize)]
struct FeedbackBatchRequest {
    summary: Option<String>,
    #[serde(default)]
    findings: Vec<DraftFinding>,
    #[serde(default)]
    thread_messages: Vec<LiveThreadMessageRequest>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ThreadState {
    Open,
    Minimized,
    Closed,
}

#[derive(Debug, Deserialize)]
struct SetThreadStateRequest {
    thread_id: Uuid,
    state: ThreadState,
}

#[derive(Serialize)]
struct LiveTimelineResponse {
    session_id: Uuid,
    events: Vec<live::LiveEvent>,
}

#[derive(Debug, Deserialize)]
struct DraftFinding {
    thread_id: Option<Uuid>,
    intent: FindingIntent,
    category: FindingCategory,
    title: String,
    observation: String,
    requested_change: String,
    anchor: Option<DraftAnchor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DraftAnchor {
    path: String,
    side: DiffSide,
    start_line: u32,
    end_line: u32,
    hunk_header: String,
    commit_oid: Option<String>,
    updated_revision: Option<String>,
    #[serde(default)]
    workspace: bool,
}

struct AppState {
    snapshot: Snapshot,
    review_id: Uuid,
    output: PathBuf,
    completed: AtomicBool,
    live_session: Option<Mutex<live::LiveSession>>,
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
        Some(Command::Mcp) => {
            mcp::run_stdio_server()?;
            return Ok(0);
        }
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
            })?;
            return Ok(0);
        }
        Some(Command::Schema { output }) => {
            write_json(&output, &peeker::review_result_schema())?;
            return Ok(0);
        }
        None => {}
    }

    let snapshot = resolve_snapshot(&cli)?;
    if cli.dry_run || cli.no_open {
        write_stdout(&SnapshotOutput::<peeker::diff::FilePatch> {
            snapshot,
            file_patch: None,
        })?;
        return Ok(0);
    }

    let review_id = cli.live_session_id.unwrap_or_else(Uuid::now_v7);
    let live_session = match cli.live_session_dir {
        Some(directory) => Some(Mutex::new(live::LiveSession::create(
            directory, review_id, &snapshot,
        )?)),
        None => None,
    };
    let state = AppState {
        snapshot,
        review_id,
        output: cli.output,
        completed: AtomicBool::new(false),
        live_session,
    };
    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_session,
            list_changed_files,
            get_file_diff,
            get_file_context,
            get_live_timeline,
            send_live_message,
            send_live_answer,
            send_live_thread_message,
            set_thread_state,
            send_feedback_batch,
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
                    if let Err(error) = write_result(&state.output, &result) {
                        eprintln!("peeker: could not write cancellation result: {error}");
                        window.app_handle().exit(1);
                    } else {
                        append_live_terminal(
                            &state,
                            "session.cancelled",
                            json!({ "decision": "cancel", "findings": result.findings.len() }),
                        );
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
        live_session_id: state
            .live_session
            .as_ref()
            .and_then(|session| session.lock().ok().map(|session| session.session_id())),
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

fn worktree_changed_file_response(
    repository: &Path,
    base: &ObjectId,
    file: ChangedFile,
) -> Result<ChangedFileResponse, String> {
    let revision_oid = if file.status == ChangeStatus::Deleted {
        let path = file.previous_path.as_deref().unwrap_or(&file.path);
        GitBackend
            .blob_oid(repository, base, path)
            .map_err(|error| error.to_string())?
    } else {
        GitBackend
            .worktree_blob_oid(repository, Path::new(&file.path))
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("{} no longer exists in the worktree", file.path))?
    };
    Ok(ChangedFileResponse { file, revision_oid })
}

fn validate_workspace_paths(
    repository: &Path,
    paths: &[String],
    require_worktree_files: bool,
) -> Result<(), String> {
    let repository = repository
        .canonicalize()
        .map_err(|error| format!("could not resolve repository root: {error}"))?;
    for path in paths {
        let path = Path::new(path);
        let normalized = path.components().collect::<PathBuf>();
        if path.as_os_str().is_empty()
            || normalized.as_os_str() != path.as_os_str()
            || path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )
            })
        {
            return Err(format!(
                "workspace path {} must be repository-relative",
                path.display()
            ));
        }
        if !require_worktree_files {
            continue;
        }
        match fs::symlink_metadata(repository.join(path)) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
                let resolved = repository.join(path).canonicalize().map_err(|error| {
                    format!(
                        "could not resolve workspace path {}: {error}",
                        path.display()
                    )
                })?;
                if !resolved.starts_with(&repository) {
                    return Err(format!(
                        "workspace path {} must stay inside the repository",
                        path.display()
                    ));
                }
            }
            Ok(_) => {
                return Err(format!(
                    "workspace path {} must identify one regular file",
                    path.display()
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "could not inspect workspace path {}: {error}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn list_changed_files(
    state: State<'_, AppState>,
    request: DiffScopeRequest,
) -> Result<ChangedFilesResponse, String> {
    let (base, head) = revisions_for_scope(&state, request.commit_oid.as_deref())?;
    let updated_head = updated_revision_for_scope(
        request.commit_oid.as_deref(),
        request.updated_revision.as_deref(),
    )?;
    let repository = Path::new(&state.snapshot.repository.worktree);
    validate_workspace_paths(repository, &request.workspace_paths, updated_head.is_none())?;
    let mut files = GitBackend
        .changed_files(repository, &base, &head)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|file| changed_file_response(repository, &base, &head, file))
        .collect::<Result<Vec<_>, _>>()?;
    if request.commit_oid.is_none() && !request.workspace_paths.is_empty() {
        files.retain(|file| {
            !request.workspace_paths.iter().any(|path| {
                path == &file.file.path || file.file.previous_path.as_ref() == Some(path)
            })
        });
        let workspace_files = if let Some(updated_head) = &updated_head {
            GitBackend
                .changed_files(repository, &base, updated_head)
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|file| {
                    request
                        .workspace_paths
                        .iter()
                        .any(|path| path == &file.path || file.previous_path.as_ref() == Some(path))
                })
                .map(|file| changed_file_response(repository, &base, updated_head, file))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            GitBackend
                .changed_files_to_worktree(repository, &base, &request.workspace_paths)
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|file| worktree_changed_file_response(repository, &base, file))
                .collect::<Result<Vec<_>, _>>()?
        };
        for workspace_file in workspace_files {
            if let Some(index) = files
                .iter()
                .position(|file| file.file.path == workspace_file.file.path)
            {
                files[index] = workspace_file;
            } else {
                files.push(workspace_file);
            }
        }
    }
    Ok(ChangedFilesResponse { files })
}

#[tauri::command]
fn get_file_diff(
    state: State<'_, AppState>,
    request: FileDiffRequest,
) -> Result<FileDiffResponse, String> {
    let (base, head) = revisions_for_scope(&state, request.commit_oid.as_deref())?;
    let updated_head = updated_revision_for_scope(
        request.commit_oid.as_deref(),
        request.updated_revision.as_deref(),
    )?;
    let repository = Path::new(&state.snapshot.repository.worktree);
    validate_workspace_paths(repository, &request.workspace_paths, updated_head.is_none())?;
    let is_reported = request.commit_oid.is_none()
        && request
            .workspace_paths
            .iter()
            .any(|path| path == &request.path);
    let use_worktree = is_reported && updated_head.is_none();
    if use_worktree {
        let file = GitBackend
            .changed_files_to_worktree(repository, &base, &request.workspace_paths)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|file| file.path == request.path)
            .ok_or_else(|| format!("{} is not changed in the live worktree", request.path))?;
        let patch = GitBackend
            .diff_file_to_worktree(repository, &base, Path::new(&file.path))
            .map_err(|error| error.to_string())?;
        let file = worktree_changed_file_response(repository, &base, file)?;
        return Ok(FileDiffResponse { file, patch });
    }

    let immutable_head = updated_head
        .as_ref()
        .filter(|_| is_reported)
        .unwrap_or(&head);
    let file = GitBackend
        .changed_files(repository, &base, immutable_head)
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
        .diff_file(repository, &base, immutable_head, Path::new(&file.path))
        .map_err(|error| error.to_string())?;
    let file = changed_file_response(repository, &base, immutable_head, file)?;
    Ok(FileDiffResponse { file, patch })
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
    let updated_head = updated_revision_for_scope(
        request.commit_oid.as_deref(),
        request.updated_revision.as_deref(),
    )?;
    let repository = Path::new(&state.snapshot.repository.worktree);
    validate_workspace_paths(repository, &request.workspace_paths, updated_head.is_none())?;
    let is_reported = request.commit_oid.is_none()
        && request
            .workspace_paths
            .iter()
            .any(|path| path == &request.path);
    let use_worktree = is_reported && updated_head.is_none();
    let immutable_head = updated_head
        .as_ref()
        .filter(|_| is_reported)
        .unwrap_or(&head);
    let (file, patch) = if use_worktree {
        let file = GitBackend
            .changed_files_to_worktree(repository, &base, &request.workspace_paths)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|file| file.path == request.path)
            .ok_or_else(|| format!("{} is not changed in the live worktree", request.path))?;
        let patch = GitBackend
            .diff_file_to_worktree(repository, &base, Path::new(&file.path))
            .map_err(|error| error.to_string())?;
        (file, patch)
    } else {
        let file = GitBackend
            .changed_files(repository, &base, immutable_head)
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
            .diff_file(repository, &base, immutable_head, Path::new(&file.path))
            .map_err(|error| error.to_string())?;
        (file, patch)
    };

    expand_file_context(
        repository,
        &base,
        immutable_head,
        &file,
        &patch,
        use_worktree,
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
    use_worktree: bool,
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
    } else if use_worktree {
        GitBackend
            .worktree_file_lines(repository, Path::new(&file.path))
            .map_err(|error| error.to_string())?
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

fn updated_revision_for_scope(
    commit_oid: Option<&str>,
    updated_revision: Option<&str>,
) -> Result<Option<ObjectId>, String> {
    if commit_oid.is_some() && updated_revision.is_some() {
        return Err("updated revisions are only valid in the all-commit scope".to_owned());
    }
    updated_revision
        .map(ObjectId::parse)
        .transpose()
        .map_err(|error| error.to_string())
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
    validate_workspace_paths(
        repository,
        std::slice::from_ref(&draft.path),
        draft.workspace,
    )?;
    if draft.workspace && draft.commit_oid.is_some() {
        return Err("worktree anchors are only valid in the all-commit scope".to_owned());
    }
    if draft.workspace && draft.updated_revision.is_some() {
        return Err(
            "an anchor cannot use the worktree and an immutable update revision".to_owned(),
        );
    }
    let (diff_base_oid, scope_head_oid) = revisions_for_scope(state, draft.commit_oid.as_deref())?;
    let updated_head = updated_revision_for_scope(
        draft.commit_oid.as_deref(),
        draft.updated_revision.as_deref(),
    )?;
    let diff_head_oid = updated_head.unwrap_or(scope_head_oid);
    let (file, patch) = if draft.workspace {
        let file = GitBackend
            .changed_files_to_worktree(
                repository,
                &diff_base_oid,
                std::slice::from_ref(&draft.path),
            )
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|file| file.path == draft.path)
            .ok_or_else(|| format!("{} is not changed in the live worktree", draft.path))?;
        let patch = GitBackend
            .diff_file_to_worktree(repository, &diff_base_oid, Path::new(&file.path))
            .map_err(|error| error.to_string())?;
        (file, patch)
    } else {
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
        (file, patch)
    };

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
    let new_blob_oid = if draft.workspace {
        new_path
            .map(|path| GitBackend.worktree_blob_oid(repository, Path::new(path)))
            .transpose()
            .map_err(|error| error.to_string())?
            .flatten()
    } else {
        new_path
            .map(|path| GitBackend.blob_oid(repository, &diff_head_oid, path))
            .transpose()
            .map_err(|error| error.to_string())?
    };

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

#[tauri::command]
fn get_live_timeline(state: State<'_, AppState>) -> Result<LiveTimelineResponse, String> {
    let session = state
        .live_session
        .as_ref()
        .ok_or_else(|| "this review was not opened through the Peeker MCP server".to_owned())?;
    let mut session = session
        .lock()
        .map_err(|_| "the live-session state is unavailable".to_owned())?;
    Ok(LiveTimelineResponse {
        session_id: session.session_id(),
        events: session.events().map_err(|error| error.to_string())?,
    })
}

#[tauri::command]
fn send_live_message(
    state: State<'_, AppState>,
    request: LiveMessageRequest,
) -> Result<live::LiveEvent, String> {
    let feedback = request.feedback.trim();
    if feedback.is_empty() {
        return Err("feedback must not be blank".to_owned());
    }
    let display_anchor = request.anchor.clone();
    let anchor = request
        .anchor
        .map(|anchor| build_anchor(&state, anchor))
        .transpose()?;
    let session = state
        .live_session
        .as_ref()
        .ok_or_else(|| "this review was not opened through the Peeker MCP server".to_owned())?;
    session
        .lock()
        .map_err(|_| "the live-session state is unavailable".to_owned())?
        .append_human(
            "human.message.sent",
            None,
            json!({ "feedback": feedback, "anchor": anchor, "display_anchor": display_anchor }),
        )
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn send_live_answer(
    state: State<'_, AppState>,
    request: LiveAnswerRequest,
) -> Result<live::LiveEvent, String> {
    let answer = request.answer.trim();
    if answer.is_empty() {
        return Err("answer must not be blank".to_owned());
    }
    let session = state
        .live_session
        .as_ref()
        .ok_or_else(|| "this review was not opened through the Peeker MCP server".to_owned())?;
    session
        .lock()
        .map_err(|_| "the live-session state is unavailable".to_owned())?
        .append_human(
            "human.answer.sent",
            Some(request.reply_to),
            json!({ "answer": answer }),
        )
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn send_live_thread_message(
    state: State<'_, AppState>,
    request: LiveThreadMessageRequest,
) -> Result<live::LiveEvent, String> {
    let message = request.message.trim();
    if message.is_empty() {
        return Err("thread message must not be blank".to_owned());
    }
    let session = state
        .live_session
        .as_ref()
        .ok_or_else(|| "this review was not opened through the Peeker MCP server".to_owned())?;
    session
        .lock()
        .map_err(|_| "the live-session state is unavailable".to_owned())?
        .append_human(
            "human.thread.message.sent",
            Some(request.thread_id),
            json!({ "message": message }),
        )
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn set_thread_state(
    state: State<'_, AppState>,
    request: SetThreadStateRequest,
) -> Result<live::LiveEvent, String> {
    let session = state
        .live_session
        .as_ref()
        .ok_or_else(|| "this review was not opened through the Peeker MCP server".to_owned())?;
    session
        .lock()
        .map_err(|_| "the live-session state is unavailable".to_owned())?
        .append_human(
            "human.thread.state.changed",
            Some(request.thread_id),
            json!({ "state": request.state }),
        )
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn send_feedback_batch(
    state: State<'_, AppState>,
    request: FeedbackBatchRequest,
) -> Result<live::LiveEvent, String> {
    let findings = build_findings(&state, request.findings)?;
    let thread_messages = request
        .thread_messages
        .into_iter()
        .map(|message| {
            let text = message.message.trim();
            if text.is_empty() {
                return Err("thread messages in a batch must not be blank".to_owned());
            }
            Ok(LiveThreadMessageRequest {
                thread_id: message.thread_id,
                message: text.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if findings.is_empty() && thread_messages.is_empty() {
        return Err("add at least one finding or thread reply before sending a batch".to_owned());
    }
    let summary = normalized_summary(request.summary);
    if !findings.is_empty() {
        let candidate = build_result(&state, Decision::Submit, summary.clone(), findings.clone());
        let issues = candidate.validate();
        if !issues.is_empty() {
            return Err(validation_message(issues));
        }
    }
    let session = state
        .live_session
        .as_ref()
        .ok_or_else(|| "this review was not opened through the Peeker MCP server".to_owned())?;
    let mut session = session
        .lock()
        .map_err(|_| "the live-session state is unavailable".to_owned())?;
    let event = session
        .append_human(
            "human.batch.sent",
            None,
            json!({ "summary": summary, "findings": findings, "thread_messages": thread_messages }),
        )
        .map_err(|error| error.to_string())?;
    session.remember_sent_findings(&findings);
    Ok(event)
}

fn build_findings(state: &AppState, drafts: Vec<DraftFinding>) -> Result<Vec<Finding>, String> {
    let mut thread_ids = HashSet::with_capacity(drafts.len());
    drafts
        .into_iter()
        .map(|draft| {
            let thread_id = draft.thread_id.unwrap_or_else(Uuid::now_v7);
            if !thread_ids.insert(thread_id) {
                return Err(format!(
                    "duplicate thread ID in feedback batch: {thread_id}"
                ));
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
                id: thread_id,
                kind,
                intent: draft.intent,
                category: draft.category,
                title: draft.title.trim().to_owned(),
                observation: draft.observation.trim().to_owned(),
                requested_change: draft.requested_change.trim().to_owned(),
                rationale: None,
                acceptance_criteria: Vec::new(),
                anchor,
                suggested_replacement: None,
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
    let findings = build_findings(&state, request.findings)?;
    complete(
        &app,
        &state,
        Decision::Submit,
        normalized_summary(request.summary),
        findings,
        0,
    )
}

#[tauri::command]
fn cancel_review(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    complete(&app, &state, Decision::Cancel, None, vec![], 2)
}

fn complete(
    app: &AppHandle,
    state: &AppState,
    decision: Decision,
    summary: Option<String>,
    findings: Vec<Finding>,
    exit_code: i32,
) -> Result<(), String> {
    if state
        .completed
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(());
    }

    let result = build_result(state, decision, summary, findings);
    let issues = result.validate();
    if !issues.is_empty() {
        state.completed.store(false, Ordering::SeqCst);
        return Err(validation_message(issues));
    }
    if let Err(error) = write_result(&state.output, &result) {
        state.completed.store(false, Ordering::SeqCst);
        return Err(error.to_string());
    }
    let terminal_kind = match decision {
        Decision::Submit => "session.finished",
        Decision::Cancel | Decision::Incomplete => "session.cancelled",
    };
    append_live_terminal(
        state,
        terminal_kind,
        json!({ "decision": decision, "findings": result.findings.len(), "output": state.output }),
    );

    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        app.exit(exit_code);
    });
    Ok(())
}

fn append_live_terminal(state: &AppState, kind: &str, payload: serde_json::Value) {
    let Some(session) = &state.live_session else {
        return;
    };
    match session.lock() {
        Ok(mut session) => {
            if let Err(error) = session.append_terminal(kind, payload) {
                eprintln!("peeker: could not journal {kind}: {error}");
            }
        }
        Err(_) => eprintln!("peeker: could not journal {kind}: live-session state is unavailable"),
    }
}

fn build_result(
    state: &AppState,
    decision: Decision,
    summary: Option<String>,
    mut findings: Vec<Finding>,
) -> ReviewResult {
    if let Some(session) = &state.live_session {
        if let Ok(session) = session.lock() {
            let mut all_findings = session.sent_findings().to_vec();
            all_findings.append(&mut findings);
            findings = all_findings;
        }
    }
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
            commits_reviewed: state.snapshot.commits.len() as u32,
            files_viewed: 0,
            files_in_scope: 0,
            findings: findings.len() as u32,
        },
        findings,
        warnings: state.snapshot.warnings.clone(),
    }
}

fn write_result(output: &Path, result: &ReviewResult) -> Result<(), Box<dyn Error>> {
    write_json(output, result)
}

fn write_json(output: &Path, value: &impl Serialize) -> Result<(), Box<dyn Error>> {
    if output == Path::new("-") {
        write_stdout(value)
    } else {
        let parent = output.parent().unwrap_or_else(|| Path::new("."));
        let name = output
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("review-result.json");
        let temporary = parent.join(format!(".{name}.{}.tmp", Uuid::now_v7()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        if let Err(error) = fs::rename(&temporary, output) {
            let _ = fs::remove_file(&temporary);
            return Err(error.into());
        }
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
    fn workspace_paths_must_identify_files_not_directories() {
        let repository = tempfile::tempdir().unwrap();
        fs::create_dir(repository.path().join("src")).unwrap();
        fs::write(repository.path().join("src/main.rs"), "fn main() {}\n").unwrap();

        assert!(
            validate_workspace_paths(repository.path(), &["src/main.rs".to_owned()], true).is_ok()
        );
        assert!(
            validate_workspace_paths(repository.path(), &["deleted.rs".to_owned()], true).is_ok()
        );
        assert!(validate_workspace_paths(repository.path(), &["src".to_owned()], true).is_err());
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
            false,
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
            false,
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
            live_session: None,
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
                updated_revision: None,
                workspace: false,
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
