pub mod git;
pub mod gitbutler;

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diff::{ChangedFile, FilePatch};
use crate::domain::{ObjectId, RepositorySnapshot, RevisionRange, VcsSnapshot, Warning};
use crate::error::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRequest {
    pub repository: PathBuf,
    pub base: String,
    pub head: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommitSummary {
    pub oid: ObjectId,
    pub gitbutler_change_id: Option<String>,
    pub parent_oids: Vec<ObjectId>,
    pub author_name: String,
    pub author_email: String,
    pub authored_at: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Snapshot {
    pub repository: RepositorySnapshot,
    pub vcs: VcsSnapshot,
    pub range: RevisionRange,
    pub commits: Vec<CommitSummary>,
    pub warnings: Vec<Warning>,
}

pub trait VcsBackend {
    type Request;

    fn snapshot(&self, request: &Self::Request) -> Result<Snapshot>;
    fn changed_files(
        &self,
        repository: &std::path::Path,
        base: &ObjectId,
        head: &ObjectId,
    ) -> Result<Vec<ChangedFile>>;
    fn diff_file(
        &self,
        repository: &std::path::Path,
        base: &ObjectId,
        head: &ObjectId,
        path: &std::path::Path,
    ) -> Result<FilePatch>;
}
