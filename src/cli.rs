use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

use crate::skills::SkillAgent;

#[derive(Debug, Parser)]
#[command(
    name = "peeker",
    version,
    about = "Open a blocking one-shot code review and return structured feedback",
    long_about = "Open a blocking one-shot code review and write structured feedback to a JSON file or stdout.",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true,
    after_help = "Examples:\n  peeker . --but my-feature --output /tmp/review.json\n  peeker ../repo --base main --head HEAD --output /tmp/review.json\n  peeker . --but my-feature --dry-run\n  peeker --skills --install\n  peeker --skills --install --agent codex --agent claude-code"
)]
pub struct Cli {
    /// Repository or worktree to review.
    #[arg(value_name = "REPOSITORY", default_value = ".")]
    pub repository: PathBuf,

    /// Manage Peeker's coding-agent skill.
    #[arg(long, requires = "install")]
    pub skills: bool,

    /// Install the embedded skill globally for the detected agent and Claude Code.
    #[arg(long, requires = "skills")]
    pub install: bool,

    /// Install only for these agents; repeat to select multiple targets.
    #[arg(long, value_enum, requires = "install")]
    pub agent: Vec<SkillAgent>,

    /// Review exactly this GitButler branch and infer its branch boundary.
    #[arg(long = "but", value_name = "BRANCH")]
    pub gitbutler_branch: Option<String>,

    /// Explicit base override. Required for Git; inferred for GitButler.
    #[arg(long, value_name = "REVISION")]
    pub base: Option<String>,

    /// Git head revision. Ignored when --but is used.
    #[arg(long, default_value = "HEAD", value_name = "REVISION")]
    pub head: String,

    /// Final one-shot review result path, or `-` for stdout.
    #[arg(long, default_value = "-", value_name = "PATH")]
    pub output: PathBuf,

    /// Read the original task or ticket from a UTF-8 text file.
    #[arg(long, value_name = "PATH")]
    pub context: Option<PathBuf>,

    /// Save review drafts on this device and recover them for the same snapshot.
    #[arg(long)]
    pub persist_drafts: bool,

    /// Continue a durable session journal or a review result carrying its journal path.
    #[arg(long = "continue", value_name = "PATH")]
    pub continue_review: Option<PathBuf>,

    /// Import agent resolution receipts for the previous round and this exact snapshot.
    #[arg(long, value_name = "PATH", requires = "continue_review")]
    pub resolutions: Option<PathBuf>,

    /// Legacy alias for --dry-run.
    #[arg(long, hide = true)]
    pub no_open: bool,

    /// Resolve and print the immutable snapshot without starting a review.
    #[arg(long)]
    pub dry_run: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Inspect an immutable Git revision range (legacy Phase 0 diagnostic).
    Snapshot {
        /// Repository or worktree to inspect.
        #[arg(long, default_value = ".")]
        repo: PathBuf,

        /// Explicit base revision.
        #[arg(long)]
        base: String,

        /// Head revision.
        #[arg(long, default_value = "HEAD")]
        head: String,

        /// Optionally include the merge-base-to-tip patch for one file.
        #[arg(long)]
        file: Option<PathBuf>,
    },

    /// Print the canonical review-result v1 JSON Schema.
    Schema {
        /// Output path, or `-` for stdout.
        #[arg(long, default_value = "-")]
        output: PathBuf,
    },

    /// Print the versioned session-journal and agent-resolutions JSON Schemas.
    RoundSchemas {
        #[arg(long, value_enum, default_value = "agent-resolutions")]
        kind: RoundSchema,
        #[arg(long, default_value = "-", value_name = "PATH")]
        output: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RoundSchema {
    AgentResolutions,
    SessionJournal,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_continuation_and_requires_it_for_receipts() {
        let cli = Cli::try_parse_from([
            "peeker",
            ".",
            "--base",
            "main",
            "--continue",
            "review.json",
            "--resolutions",
            "receipts.json",
        ])
        .unwrap();
        assert_eq!(cli.continue_review, Some(PathBuf::from("review.json")));
        assert_eq!(cli.resolutions, Some(PathBuf::from("receipts.json")));
        assert!(Cli::try_parse_from(["peeker", "--resolutions", "receipts.json"]).is_err());
        assert!(matches!(
            Cli::try_parse_from(["peeker", "round-schemas"])
                .unwrap()
                .command,
            Some(Command::RoundSchemas { .. })
        ));
    }

    #[test]
    fn direct_invocation_defaults_to_one_shot_review() {
        let cli =
            Cli::try_parse_from(["peeker", ".", "--but", "els-source-timestamp-drift"]).unwrap();

        assert_eq!(cli.repository, PathBuf::from("."));
        assert_eq!(
            cli.gitbutler_branch.as_deref(),
            Some("els-source-timestamp-drift")
        );
        assert!(cli.base.is_none());
        assert_eq!(cli.output, PathBuf::from("-"));
        assert!(cli.command.is_none());
    }

    #[test]
    fn accepts_task_context_and_opt_in_draft_recovery() {
        let cli = Cli::try_parse_from([
            "peeker",
            ".",
            "--base",
            "main",
            "--context",
            "task.md",
            "--persist-drafts",
        ])
        .unwrap();
        assert_eq!(cli.context, Some(PathBuf::from("task.md")));
        assert!(cli.persist_drafts);
        let default = Cli::try_parse_from(["peeker", ".", "--base", "main"]).unwrap();
        assert!(!default.persist_drafts);
    }

    #[test]
    fn keeps_schema_subcommand_compatible() {
        let cli = Cli::try_parse_from(["peeker", "schema", "--output", "schema.json"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Schema { .. })));
    }

    #[test]
    fn parses_skill_install_for_selected_agents() {
        let cli = Cli::try_parse_from([
            "peeker",
            "--skills",
            "--install",
            "--agent",
            "codex",
            "--agent",
            "claude-code",
        ])
        .unwrap();

        assert!(cli.skills);
        assert!(cli.install);
        assert_eq!(cli.agent, vec![SkillAgent::Codex, SkillAgent::ClaudeCode]);
    }

    #[test]
    fn skill_flags_require_the_exact_install_pair() {
        assert!(Cli::try_parse_from(["peeker", "--skills"]).is_err());
        assert!(Cli::try_parse_from(["peeker", "--install"]).is_err());
    }
}
