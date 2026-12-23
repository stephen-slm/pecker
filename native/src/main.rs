#![deny(clippy::disallowed_methods)]

mod activity;
mod ayu;
mod context;
mod file_icons;
mod image_preview;
mod keys;
mod light;
mod model;
mod native_app;
mod navigation;
mod nord;
mod persistence;
mod presentation;
mod scope_cache;
mod search;
mod syntax;
mod threads;
mod ui;

use std::error::Error;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use clap::Parser;
use pecker::cli::{Cli, Command};
use pecker::domain::{Decision, ReviewContext};
use pecker::rounds;
use pecker::session::*;
use pecker::vcs::git::GitBackend;
use pecker::vcs::{ReviewRequest, VcsBackend};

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
    native_app::launch(state)
}
