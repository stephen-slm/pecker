use std::error::Error;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use clap::Parser;
use pecker::cli::{Cli, Command};
use pecker::domain::{Decision, ReviewContext, ReviewResult};
use pecker::rounds;
use pecker::session::*;
use pecker::vcs::git::GitBackend;
use pecker::vcs::{ReviewRequest, VcsBackend};
use tauri::{AppHandle, Manager, State, WindowEvent};

fn main() {
    let code = match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("pecker: {error}");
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
        print_skill_installations(&pecker::skills::install_skills(&cli.agent)?);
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
            write_json(&output, &pecker::review_result_schema())?;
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
        write_stdout(&SnapshotOutput::<pecker::diff::FilePatch> {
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
                        eprintln!("pecker: could not write cancellation result: {error}");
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

#[tauri::command]
fn get_session(state: State<'_, AppState>) -> SessionResponse {
    pecker::session::get_session(&state)
}

#[tauri::command]
fn list_changed_files(
    state: State<'_, AppState>,
    request: DiffScopeRequest,
) -> Result<ChangedFilesResponse, String> {
    pecker::session::list_changed_files(&state, request)
}

#[tauri::command]
fn get_file_diff(
    state: State<'_, AppState>,
    request: FileDiffRequest,
) -> Result<FileDiffResponse, String> {
    pecker::session::get_file_diff(&state, request)
}

#[tauri::command]
fn get_file_context(
    state: State<'_, AppState>,
    request: FileContextRequest,
) -> Result<FileContextResponse, String> {
    pecker::session::get_file_context(&state, request)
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
