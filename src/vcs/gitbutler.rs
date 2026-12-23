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
use crate::error::{PeckerError, Result};
use crate::vcs::git::GitBackend;
use crate::vcs::{ReviewRequest, Snapshot, VcsBackend};

// Workspace status can take tens of seconds in a monorepo, even for a small branch.
const BUT_TIMEOUT: Duration = Duration::from_secs(60);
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
            serde_json::from_str(status_json).map_err(PeckerError::GitButlerJson)?;
        let selection = select_branch(&status, &request.branch)?;
        let git = GitBackend;

        let mut commits_by_oid = BTreeMap::new();
        for commit in &selection.branch.commits {
            let oid = parse_oid(&commit.commit_id)?;
            if commits_by_oid
                .insert(oid, commit.change_id.clone())
                .is_some()
            {
                return Err(PeckerError::GitButlerHistoryMismatch(format!(
                    "duplicate commit {} in status",
                    commit.commit_id
                )));
            }
        }
        if commits_by_oid.is_empty() {
            return Err(PeckerError::EmptyGitButlerBranch(request.branch.clone()));
        }

        let repository =
            request
                .repository
                .canonicalize()
                .map_err(|source| PeckerError::RepositoryPath {
                    path: request.repository.clone(),
                    source,
                })?;
        let selected_oids: BTreeSet<_> = commits_by_oid.keys().cloned().collect();
        // Status lists each branch newest first. Read only the oldest commit's parent;
        // snapshot() loads the entire range in bulk and the exact-set check below
        // rejects gaps, non-linear selections, and commits from parallel stacks.
        let tip = parse_oid(&selection.branch.commits[0].commit_id)?;
        let oldest = parse_oid(&selection.branch.commits.last().unwrap().commit_id)?;
        let status_merge_base = status
            .merge_base
            .as_ref()
            .map(|commit| parse_oid(&commit.commit_id))
            .transpose()?;
        let inferred_base = git
            .first_parent(&repository, &oldest)?
            .or(status_merge_base)
            .ok_or_else(|| {
                PeckerError::GitButlerHistoryMismatch(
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
            return Err(PeckerError::GitButlerHistoryMismatch(format!(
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
        let status_json = run_but_status(&self.executable, &request.repository, BUT_TIMEOUT)?;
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
            Err(PeckerError::GitButlerBranchNotFound {
                branch: branch_name.to_owned(),
                available: if available.is_empty() {
                    "none".to_owned()
                } else {
                    available
                },
            })
        }
        _ => Err(PeckerError::AmbiguousGitButlerBranch(
            branch_name.to_owned(),
        )),
    }
}

fn parse_oid(value: &str) -> Result<ObjectId> {
    ObjectId::parse(value).map_err(PeckerError::InvalidObjectId)
}

fn run_but_status(executable: &OsString, repository: &Path, timeout: Duration) -> Result<String> {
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
        .map_err(PeckerError::GitButlerIo)?;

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
        .wait_timeout(timeout)
        .map_err(PeckerError::GitButlerIo)?
    {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(PeckerError::GitButlerTimeout { timeout });
        }
    };
    let stdout = stdout_reader
        .join()
        .expect("GitButler stdout reader panicked")
        .map_err(PeckerError::GitButlerIo)?;
    let stderr = stderr_reader
        .join()
        .expect("GitButler stderr reader panicked")
        .map_err(PeckerError::GitButlerIo)?;
    if !status.success() {
        return Err(PeckerError::GitButlerCommand {
            status: status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
        });
    }
    String::from_utf8(stdout).map_err(|_| PeckerError::InvalidUtf8 {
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn executable(script: &str) -> (tempfile::TempDir, OsString) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("but");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        (directory, path.into_os_string())
    }

    #[test]
    fn waits_for_delayed_status_within_the_budget() {
        let (directory, executable) = executable("sleep 0.05\nprintf '%s' '{\"stacks\":[]}'");
        let status = run_but_status(&executable, directory.path(), Duration::from_secs(2)).unwrap();
        assert_eq!(status, r#"{"stacks":[]}"#);
    }

    #[test]
    fn terminates_status_when_the_budget_is_exceeded() {
        let (directory, executable) = executable("exec sleep 2");
        let timeout = Duration::from_millis(20);
        let error = run_but_status(&executable, directory.path(), timeout).unwrap_err();
        assert!(
            matches!(error, PeckerError::GitButlerTimeout { timeout: actual } if actual == timeout)
        );
    }

    #[test]
    fn status_failure_preserves_the_diagnostic() {
        let (directory, executable) = executable("printf '%s' 'workspace unavailable' >&2\nexit 7");
        let error =
            run_but_status(&executable, directory.path(), Duration::from_secs(2)).unwrap_err();
        assert!(
            matches!(error, PeckerError::GitButlerCommand { status: 7, stderr } if stderr == "workspace unavailable")
        );
    }
}
