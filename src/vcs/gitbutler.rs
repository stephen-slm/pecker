use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use wait_timeout::ChildExt;

use crate::diff::{ChangedFile, FilePatch};
use crate::domain::{ObjectId, VcsSnapshot, Warning};
use crate::error::{PeekerError, Result};
use crate::vcs::git::GitBackend;
use crate::vcs::{ReviewRequest, Snapshot, VcsBackend};

const BUT_TIMEOUT: Duration = Duration::from_secs(10);
const WORKSPACE_REF: &str = "gitbutler/workspace";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitButlerReviewRequest {
    pub repository: PathBuf,
    pub branch: String,
    pub base: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GitButlerBackend {
    executable: OsString,
}

impl Default for GitButlerBackend {
    fn default() -> Self {
        Self {
            executable: OsString::from("but"),
        }
    }
}

impl GitButlerBackend {
    pub fn snapshot_from_status_json(
        &self,
        request: &GitButlerReviewRequest,
        status_json: &str,
    ) -> Result<Snapshot> {
        let status: Status =
            serde_json::from_str(status_json).map_err(PeekerError::GitButlerJson)?;
        let selection = select_branch(&status, &request.branch)?;
        let git = GitBackend;

        let mut commits_by_oid = BTreeMap::new();
        for commit in &selection.branch.commits {
            let oid = parse_oid(&commit.commit_id)?;
            if commits_by_oid
                .insert(oid, commit.change_id.clone())
                .is_some()
            {
                return Err(PeekerError::GitButlerHistoryMismatch(format!(
                    "duplicate commit {} in status",
                    commit.commit_id
                )));
            }
        }
        if commits_by_oid.is_empty() {
            return Err(PeekerError::EmptyGitButlerBranch(request.branch.clone()));
        }

        let repository =
            request
                .repository
                .canonicalize()
                .map_err(|source| PeekerError::RepositoryPath {
                    path: request.repository.clone(),
                    source,
                })?;
        let mut parents = BTreeMap::new();
        for oid in commits_by_oid.keys() {
            parents.insert(oid.clone(), git.first_parent(&repository, oid)?);
        }
        let selected_oids: BTreeSet<_> = commits_by_oid.keys().cloned().collect();
        let internal_parents: BTreeSet<_> = parents
            .values()
            .filter_map(|parent| parent.as_ref())
            .filter(|parent| selected_oids.contains(*parent))
            .cloned()
            .collect();
        let tips: Vec<_> = selected_oids
            .difference(&internal_parents)
            .cloned()
            .collect();
        let roots: Vec<_> = parents
            .iter()
            .filter(|(_, parent)| {
                parent
                    .as_ref()
                    .map_or(true, |parent| !selected_oids.contains(parent))
            })
            .collect();
        if tips.len() != 1 || roots.len() != 1 {
            return Err(PeekerError::GitButlerHistoryMismatch(format!(
                "expected one linear branch tip and root, found {} tips and {} roots",
                tips.len(),
                roots.len()
            )));
        }

        let tip = tips[0].clone();
        let status_merge_base = status
            .merge_base
            .as_ref()
            .map(|commit| parse_oid(&commit.commit_id))
            .transpose()?;
        let inferred_base = roots[0].1.clone().or(status_merge_base).ok_or_else(|| {
            PeekerError::GitButlerHistoryMismatch(
                "root commit has no parent and status has no merge base".to_owned(),
            )
        })?;
        let base_argument = request
            .base
            .clone()
            .unwrap_or_else(|| inferred_base.to_string());
        let mut snapshot = git.snapshot(&ReviewRequest {
            repository,
            base: base_argument,
            head: tip.to_string(),
        })?;

        let actual_oids: BTreeSet<_> = snapshot
            .commits
            .iter()
            .map(|commit| commit.oid.clone())
            .collect();
        if actual_oids != selected_oids {
            let unexpected: Vec<_> = actual_oids
                .difference(&selected_oids)
                .map(ToString::to_string)
                .collect();
            let missing: Vec<_> = selected_oids
                .difference(&actual_oids)
                .map(ToString::to_string)
                .collect();
            return Err(PeekerError::GitButlerHistoryMismatch(format!(
                "selected branch would include unexpected commits {unexpected:?} or omit {missing:?}"
            )));
        }

        for commit in &mut snapshot.commits {
            commit.gitbutler_change_id = commits_by_oid.get(&commit.oid).cloned();
        }
        snapshot.range.base_ref = request
            .base
            .clone()
            .unwrap_or_else(|| format!("{} branch base", request.branch));
        snapshot.range.head_ref = request.branch.clone();
        snapshot.vcs = VcsSnapshot::GitButler {
            workspace_ref: WORKSPACE_REF.to_owned(),
            stack_id: selection.stack.cli_id.clone(),
            stack_name: selection
                .stack
                .name
                .clone()
                .unwrap_or_else(|| request.branch.clone()),
            branch_name: request.branch.clone(),
            applied: true,
        };
        if !status.uncommitted_changes.is_empty() {
            snapshot.warnings.push(Warning {
                code: "uncommitted_changes_excluded".to_owned(),
                message: format!(
                    "Excluded {} uncommitted GitButler change(s) from this review.",
                    status.uncommitted_changes.len()
                ),
            });
        }
        Ok(snapshot)
    }
}

impl VcsBackend for GitButlerBackend {
    type Request = GitButlerReviewRequest;

    fn snapshot(&self, request: &Self::Request) -> Result<Snapshot> {
        let status_json = run_but_status(&self.executable, &request.repository)?;
        self.snapshot_from_status_json(request, &status_json)
    }

    fn changed_files(
        &self,
        repository: &Path,
        base: &ObjectId,
        head: &ObjectId,
    ) -> Result<Vec<ChangedFile>> {
        GitBackend.changed_files(repository, base, head)
    }

    fn diff_file(
        &self,
        repository: &Path,
        base: &ObjectId,
        head: &ObjectId,
        path: &Path,
    ) -> Result<FilePatch> {
        GitBackend.diff_file(repository, base, head, path)
    }
}

struct Selection<'a> {
    stack: &'a Stack,
    branch: &'a Branch,
}

fn select_branch<'a>(status: &'a Status, branch_name: &str) -> Result<Selection<'a>> {
    let matches: Vec<_> = status
        .stacks
        .iter()
        .flat_map(|stack| {
            stack
                .branches
                .iter()
                .filter(move |branch| branch.name == branch_name)
                .map(move |branch| Selection { stack, branch })
        })
        .collect();
    match matches.len() {
        1 => Ok(matches.into_iter().next().unwrap()),
        0 => {
            let available = status
                .stacks
                .iter()
                .flat_map(|stack| stack.branches.iter())
                .map(|branch| branch.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(PeekerError::GitButlerBranchNotFound {
                branch: branch_name.to_owned(),
                available: if available.is_empty() {
                    "none".to_owned()
                } else {
                    available
                },
            })
        }
        _ => Err(PeekerError::AmbiguousGitButlerBranch(
            branch_name.to_owned(),
        )),
    }
}

fn parse_oid(value: &str) -> Result<ObjectId> {
    ObjectId::parse(value).map_err(PeekerError::InvalidObjectId)
}

fn run_but_status(executable: &OsString, repository: &Path) -> Result<String> {
    let mut child = Command::new(executable)
        .arg("-C")
        .arg(repository)
        .arg("status")
        .arg("--json")
        .arg("--no-hint")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(PeekerError::GitButlerIo)?;

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let stdout_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).map(|_| bytes)
    });

    let status = match child
        .wait_timeout(BUT_TIMEOUT)
        .map_err(PeekerError::GitButlerIo)?
    {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(PeekerError::GitButlerTimeout {
                timeout: BUT_TIMEOUT,
            });
        }
    };
    let stdout = stdout_reader
        .join()
        .expect("GitButler stdout reader panicked")
        .map_err(PeekerError::GitButlerIo)?;
    let stderr = stderr_reader
        .join()
        .expect("GitButler stderr reader panicked")
        .map_err(PeekerError::GitButlerIo)?;
    if !status.success() {
        return Err(PeekerError::GitButlerCommand {
            status: status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
        });
    }
    String::from_utf8(stdout).map_err(|_| PeekerError::InvalidUtf8 {
        operation: "GitButler status",
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    #[serde(default)]
    uncommitted_changes: Vec<serde_json::Value>,
    #[serde(default)]
    stacks: Vec<Stack>,
    merge_base: Option<MergeBase>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stack {
    cli_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    branches: Vec<Branch>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Branch {
    name: String,
    #[serde(default)]
    commits: Vec<StatusCommit>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StatusCommit {
    change_id: String,
    commit_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeBase {
    commit_id: String,
}
