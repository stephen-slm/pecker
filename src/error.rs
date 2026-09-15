use std::path::PathBuf;
use std::time::Duration;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PeekerError {
    #[error("cannot access repository at {path}: {source}")]
    RepositoryPath {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("failed to start git: {0}")]
    GitIo(#[source] std::io::Error),

    #[error("git command timed out after {timeout:?}: git {arguments}")]
    GitTimeout {
        arguments: String,
        timeout: Duration,
    },

    #[error("git {arguments} failed with status {status}: {stderr}")]
    GitCommand {
        arguments: String,
        status: i32,
        stderr: String,
    },

    #[error("git returned invalid UTF-8 for {operation}")]
    InvalidUtf8 { operation: &'static str },

    #[error("git returned an invalid object ID: {0}")]
    InvalidObjectId(String),

    #[error("expected one merge base, found {count}; pass an explicit base commit")]
    AmbiguousMergeBase { count: usize },

    #[error("malformed git output while reading {operation}: {detail}")]
    MalformedGitOutput {
        operation: &'static str,
        detail: String,
    },

    #[error("worktree path {path} is not a regular repository file")]
    UnsafeWorktreePath { path: PathBuf },

    #[error("unsupported Git object format: {0}")]
    UnsupportedObjectFormat(String),

    #[error("failed to start GitButler CLI: {0}")]
    GitButlerIo(#[source] std::io::Error),

    #[error("GitButler status timed out after {timeout:?}")]
    GitButlerTimeout { timeout: Duration },

    #[error("GitButler status failed with status {status}: {stderr}")]
    GitButlerCommand { status: i32, stderr: String },

    #[error("could not parse GitButler status JSON: {0}")]
    GitButlerJson(#[source] serde_json::Error),

    #[error("GitButler branch {branch:?} was not found; available branches: {available}")]
    GitButlerBranchNotFound { branch: String, available: String },

    #[error("GitButler branch {0:?} appears in more than one stack")]
    AmbiguousGitButlerBranch(String),

    #[error("GitButler branch {0:?} has no committed changes to review")]
    EmptyGitButlerBranch(String),

    #[error("GitButler branch metadata does not match its immutable Git history: {0}")]
    GitButlerHistoryMismatch(String),

    #[error("--base is required for ordinary Git reviews (for example, --base main)")]
    MissingGitBase,

    #[error("the interactive review server is not implemented yet; rerun with --dry-run to verify this launch")]
    ReviewServerUnavailable,
}

pub type Result<T> = std::result::Result<T, PeekerError>;
