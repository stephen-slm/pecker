use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use clap::Parser;
use pecker::cli::{Cli, Command};
use pecker::error::PeckerError;
use pecker::vcs::git::GitBackend;
use pecker::vcs::gitbutler::{GitButlerBackend, GitButlerReviewRequest};
use pecker::vcs::{ReviewRequest, Snapshot, VcsBackend};
use serde::Serialize;

#[derive(Serialize)]
struct SnapshotOutput<T> {
    snapshot: Snapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_patch: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    round: Option<pecker::rounds::RoundInfo>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("pecker: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    if cli.skills {
        print_skill_installations(&pecker::skills::install_skills(&cli.agent)?);
        return Ok(());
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
        }
        Some(Command::Schema { output }) => {
            let schema = pecker::review_result_schema();
            let json = serde_json::to_vec_pretty(&schema)?;
            if output == Path::new("-") {
                io::stdout().write_all(&json)?;
                io::stdout().write_all(b"\n")?;
            } else {
                fs::write(output, json)?;
            }
        }
        Some(Command::RoundSchemas { kind, output }) => {
            let value = pecker::rounds::schema(kind);
            if output == Path::new("-") {
                write_stdout(&value)?;
            } else {
                pecker::rounds::write_atomic(&output, &value)?;
            }
        }
        None => {
            let snapshot = match cli.gitbutler_branch {
                Some(branch) => GitButlerBackend::default().snapshot(&GitButlerReviewRequest {
                    repository: cli.repository,
                    branch,
                    base: cli.base,
                })?,
                None => GitBackend.snapshot(&ReviewRequest {
                    repository: cli.repository,
                    base: cli.base.ok_or(PeckerError::MissingGitBase)?,
                    head: cli.head,
                })?,
            };

            if cli.dry_run || cli.no_open {
                let round = pecker::rounds::plan_round(
                    &pecker::rounds::default_session_directory()?,
                    snapshot.clone(),
                    GitBackend.review_branch_identity(&snapshot)?,
                    cli.continue_review.as_deref(),
                    cli.resolutions.as_deref(),
                )?;
                round.validate_history()?;
                write_stdout(&SnapshotOutput::<pecker::diff::FilePatch> {
                    snapshot,
                    file_patch: None,
                    round: Some(round.info()),
                })?;
            } else {
                let _future_launch_options = cli.output;
                eprintln!(
                    "Resolved {} commit(s) against immutable Git objects.",
                    snapshot.commits.len()
                );
                return Err(PeckerError::ReviewServerUnavailable.into());
            }
        }
    }
    Ok(())
}

fn print_skill_installations(installations: &[pecker::skills::SkillInstallation]) {
    println!("Pecker skill installed successfully.");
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
    serde_json::to_writer_pretty(io::stdout().lock(), value)?;
    println!();
    Ok(())
}
