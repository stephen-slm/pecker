use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use wait_timeout::ChildExt;

use crate::diff::{parse_unified_patch, ChangeStatus, ChangedFile, FilePatch};
use crate::domain::{ObjectFormat, ObjectId, RepositorySnapshot, RevisionRange, VcsSnapshot};
use crate::error::{PeckerError, Result};
use crate::vcs::{CommitSummary, ReviewRequest, Snapshot, VcsBackend};

const GIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Default, Clone, Copy)]
pub struct GitBackend;

#[derive(Debug)]
pub struct GitFileDiff {
    pub file: ChangedFile,
    pub revision_oid: ObjectId,
    pub patch: FilePatch,
}

impl GitBackend {
    /// Read metadata, blob identities and patches together for an immutable range.
    pub fn diff_files(
        &self,
        repository: &Path,
        base: &ObjectId,
        head: &ObjectId,
    ) -> Result<Vec<GitFileDiff>> {
        let output = run_git(
            repository,
            [
                "diff",
                "--raw",
                "-z",
                "--no-abbrev",
                "--patch",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-relative",
                "--submodule=short",
                "--find-renames=50%",
                "--unified=3",
                base.as_str(),
                head.as_str(),
                "--",
            ],
        )?;
        parse_diff_files(&output)
    }

    pub fn shares_history(
        &self,
        repository: &Path,
        old_tip: &ObjectId,
        new_tip: &ObjectId,
    ) -> Result<bool> {
        match run_git(
            repository,
            ["merge-base", old_tip.as_str(), new_tip.as_str()],
        ) {
            Ok(_) => Ok(true),
            Err(PeckerError::GitCommand {
                status: 1, stderr, ..
            }) if stderr.trim().is_empty() => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn review_branch_identity(&self, snapshot: &Snapshot) -> Result<String> {
        if let VcsSnapshot::GitButler { branch_name, .. } = &snapshot.vcs {
            return Ok(format!("gitbutler:{branch_name}"));
        }
        let output = run_git(
            Path::new(&snapshot.repository.worktree),
            [
                "rev-parse",
                "--verify",
                "--symbolic-full-name",
                "--end-of-options",
                &snapshot.range.head_ref,
            ],
        )?;
        let reference = parse_text(&output, "review branch identity")?.trim();
        if reference.is_empty() || reference == "HEAD" {
            Ok(format!("git:detached:{}", snapshot.range.tip_oid))
        } else {
            Ok(format!("git:{reference}"))
        }
    }

    pub fn blob_oid(&self, repository: &Path, revision: &ObjectId, path: &str) -> Result<ObjectId> {
        let expression = format!("{}:{path}", revision.as_str());
        let output = run_git(
            repository,
            [
                OsStr::new("rev-parse"),
                OsStr::new("--verify"),
                OsStr::new(&expression),
            ],
        )?;
        parse_oid(parse_text(&output, "blob resolution")?.trim())
    }

    /// Read a blob from a pinned revision, unless its size exceeds the caller's limit.
    pub fn bounded_blob(
        &self,
        repository: &Path,
        revision: &ObjectId,
        path: &str,
        max_bytes: usize,
    ) -> Result<Option<Vec<u8>>> {
        let expression = format!("{revision}:{path}");
        let size = run_git(repository, ["cat-file", "-s", &expression])?;
        let size = parse_text(&size, "blob size")?
            .trim()
            .parse::<usize>()
            .map_err(|_| PeckerError::MalformedGitOutput {
                operation: "blob size",
                detail: "expected a byte count".to_owned(),
            })?;
        if size > max_bytes {
            return Ok(None);
        }
        run_git(repository, ["cat-file", "blob", &expression]).map(Some)
    }

    pub fn file_lines(
        &self,
        repository: &Path,
        revision: &ObjectId,
        path: &str,
    ) -> Result<Vec<String>> {
        let expression = format!("{}:{path}", revision.as_str());
        let output = run_git(repository, [OsStr::new("show"), OsStr::new(&expression)])?;
        Ok(parse_text(&output, "file contents")?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub fn changed_files(
        &self,
        repository: &Path,
        base: &ObjectId,
        head: &ObjectId,
    ) -> Result<Vec<ChangedFile>> {
        let output = run_git(
            repository,
            [
                OsStr::new("diff"),
                OsStr::new("--name-status"),
                OsStr::new("-z"),
                OsStr::new("--find-renames=50%"),
                OsStr::new(base.as_str()),
                OsStr::new(head.as_str()),
            ],
        )?;
        parse_changed_files(&output)
    }

    pub fn first_parent(&self, repository: &Path, oid: &ObjectId) -> Result<Option<ObjectId>> {
        let output = run_git(
            repository,
            [
                OsStr::new("rev-list"),
                OsStr::new("--parents"),
                OsStr::new("-n"),
                OsStr::new("1"),
                OsStr::new(oid.as_str()),
            ],
        )?;
        let text = parse_text(&output, "commit parents")?;
        let mut fields = text.split_whitespace();
        let returned_oid = fields
            .next()
            .ok_or_else(|| PeckerError::MalformedGitOutput {
                operation: "commit parents",
                detail: "missing commit OID".to_owned(),
            })?;
        if returned_oid != oid.as_str() {
            return Err(PeckerError::MalformedGitOutput {
                operation: "commit parents",
                detail: format!("expected {}, found {returned_oid}", oid.as_str()),
            });
        }
        fields.next().map(parse_oid).transpose()
    }
}

impl VcsBackend for GitBackend {
    type Request = ReviewRequest;

    fn snapshot(&self, request: &Self::Request) -> Result<Snapshot> {
        let requested_path =
            request
                .repository
                .canonicalize()
                .map_err(|source| PeckerError::RepositoryPath {
                    path: request.repository.clone(),
                    source,
                })?;
        let worktree_output = run_git(&requested_path, ["rev-parse", "--show-toplevel"])?;
        let worktree = PathBuf::from(parse_text(&worktree_output, "repository root")?.trim());
        let worktree = worktree
            .canonicalize()
            .map_err(|source| PeckerError::RepositoryPath {
                path: worktree,
                source,
            })?;

        let object_format_output = run_git(&worktree, ["rev-parse", "--show-object-format"])?;
        let object_format = match parse_text(&object_format_output, "object format")?.trim() {
            "sha1" => ObjectFormat::Sha1,
            "sha256" => ObjectFormat::Sha256,
            value => return Err(PeckerError::UnsupportedObjectFormat(value.to_owned())),
        };

        let base_oid = resolve_commit(&worktree, &request.base)?;
        let tip_oid = resolve_commit(&worktree, &request.head)?;
        let merge_base_output = run_git(
            &worktree,
            [
                OsStr::new("merge-base"),
                OsStr::new("--all"),
                OsStr::new(base_oid.as_str()),
                OsStr::new(tip_oid.as_str()),
            ],
        )?;
        let merge_bases: Vec<_> = parse_text(&merge_base_output, "merge base")?
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| parse_oid(line.trim()))
            .collect::<Result<_>>()?;
        if merge_bases.len() != 1 {
            return Err(PeckerError::AmbiguousMergeBase {
                count: merge_bases.len(),
            });
        }
        let merge_base_oid = merge_bases.into_iter().next().unwrap();
        let commits = read_commits(&worktree, &merge_base_oid, &tip_oid)?;

        Ok(Snapshot {
            repository: RepositorySnapshot {
                worktree: worktree.to_string_lossy().into_owned(),
                object_format,
            },
            vcs: VcsSnapshot::Git,
            range: RevisionRange {
                base_ref: request.base.clone(),
                base_oid,
                head_ref: request.head.clone(),
                tip_oid,
                merge_base_oid,
            },
            commits,
            warnings: Vec::new(),
        })
    }

    fn changed_files(
        &self,
        repository: &Path,
        base: &ObjectId,
        head: &ObjectId,
    ) -> Result<Vec<ChangedFile>> {
        GitBackend::changed_files(self, repository, base, head)
    }

    fn diff_file(
        &self,
        repository: &Path,
        base: &ObjectId,
        head: &ObjectId,
        path: &Path,
    ) -> Result<FilePatch> {
        let arguments = vec![
            OsString::from("--literal-pathspecs"),
            OsString::from("diff"),
            OsString::from("--no-ext-diff"),
            OsString::from("--no-textconv"),
            OsString::from("--no-color"),
            OsString::from("--find-renames=50%"),
            OsString::from("--unified=3"),
            OsString::from(base.as_str()),
            OsString::from(head.as_str()),
            OsString::from("--"),
            path.as_os_str().to_owned(),
        ];
        let output = run_git(repository, arguments)?;
        let patch = parse_text(&output, "file patch")?;
        parse_unified_patch(patch)
    }
}

fn resolve_commit(repository: &Path, revision: &str) -> Result<ObjectId> {
    let expression = format!("{revision}^{{commit}}");
    let output = run_git(
        repository,
        [
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new(&expression),
        ],
    )?;
    parse_oid(parse_text(&output, "commit resolution")?.trim())
}

fn read_commits(repository: &Path, base: &ObjectId, tip: &ObjectId) -> Result<Vec<CommitSummary>> {
    let range = format!("{}..{}", base.as_str(), tip.as_str());
    let output = run_git(
        repository,
        [
            OsStr::new("log"),
            OsStr::new("--reverse"),
            OsStr::new("--first-parent"),
            OsStr::new("--format=%H%x00%P%x00%an%x00%ae%x00%aI%x00%s%x1e"),
            OsStr::new(&range),
        ],
    )?;
    let text = parse_text(&output, "commit metadata")?;
    text.split('\u{1e}')
        .filter_map(|record| {
            let record = record.trim_matches('\n');
            (!record.is_empty()).then_some(record)
        })
        .map(parse_commit)
        .collect()
}

fn parse_commit(record: &str) -> Result<CommitSummary> {
    let mut fields = record.split('\0');
    let oid = parse_oid(required_field(&mut fields, "OID")?)?;
    let parents = required_field(&mut fields, "parents")?;
    let parent_oids = parents
        .split_whitespace()
        .map(parse_oid)
        .collect::<Result<Vec<_>>>()?;
    let author_name = required_field(&mut fields, "author name")?.to_owned();
    let author_email = required_field(&mut fields, "author email")?.to_owned();
    let authored_at = required_field(&mut fields, "author date")?.to_owned();
    let subject = required_field(&mut fields, "subject")?.to_owned();

    if fields.next().is_some() {
        return Err(PeckerError::MalformedGitOutput {
            operation: "commit metadata",
            detail: "unexpected extra fields".to_owned(),
        });
    }

    Ok(CommitSummary {
        oid,
        gitbutler_change_id: None,
        parent_oids,
        author_name,
        author_email,
        authored_at,
        subject,
    })
}

fn required_field<'a>(fields: &mut impl Iterator<Item = &'a str>, name: &str) -> Result<&'a str> {
    fields
        .next()
        .ok_or_else(|| PeckerError::MalformedGitOutput {
            operation: "commit metadata",
            detail: format!("missing {name}"),
        })
}

fn parse_oid(value: &str) -> Result<ObjectId> {
    ObjectId::parse(value).map_err(PeckerError::InvalidObjectId)
}

fn parse_text<'a>(output: &'a [u8], operation: &'static str) -> Result<&'a str> {
    std::str::from_utf8(output).map_err(|_| PeckerError::InvalidUtf8 { operation })
}

fn parse_changed_files(output: &[u8]) -> Result<Vec<ChangedFile>> {
    let mut fields = output.split(|byte| *byte == 0);
    let mut files = Vec::new();

    while let Some(status_bytes) = fields.next() {
        if status_bytes.is_empty() {
            break;
        }
        let status_text = parse_text(status_bytes, "changed file status")?;
        let status_code = status_text.as_bytes().first().copied().ok_or_else(|| {
            PeckerError::MalformedGitOutput {
                operation: "changed files",
                detail: "missing change status".to_owned(),
            }
        })?;
        let status = change_status(status_code);

        let first_path = next_changed_path(&mut fields)?;
        let (path, previous_path) =
            if matches!(status, ChangeStatus::Renamed | ChangeStatus::Copied) {
                (next_changed_path(&mut fields)?, Some(first_path))
            } else {
                (first_path, None)
            };
        files.push(ChangedFile {
            path,
            previous_path,
            status,
        });
    }

    Ok(files)
}

fn parse_diff_files(output: &[u8]) -> Result<Vec<GitFileDiff>> {
    if output.is_empty() {
        return Ok(Vec::new());
    }
    let malformed = || PeckerError::MalformedGitOutput {
        operation: "range diff",
        detail: "raw metadata and patches do not match".to_owned(),
    };
    let mut remaining = output;
    let mut next_field = || {
        let end = remaining.iter().position(|byte| *byte == 0)?;
        let field = &remaining[..end];
        remaining = &remaining[end + 1..];
        Some(field)
    };
    let mut files = Vec::new();
    loop {
        let header = next_field().ok_or_else(malformed)?;
        if header.is_empty() {
            break;
        }
        let header = parse_text(header, "raw diff metadata")?;
        let fields: Vec<_> = header.split_whitespace().collect();
        if fields.len() != 5 || !fields[0].starts_with(':') {
            return Err(malformed());
        }
        let path = parse_text(next_field().ok_or_else(malformed)?, "changed file path")?;
        let renamed = fields[4].starts_with(['R', 'C']);
        let (path, previous_path) = if renamed {
            (
                parse_text(next_field().ok_or_else(malformed)?, "changed file path")?,
                Some(path.to_owned()),
            )
        } else {
            (path, None)
        };
        let status = change_status(fields[4].as_bytes()[0]);
        let revision_oid = parse_oid(if status == ChangeStatus::Deleted {
            fields[2]
        } else {
            fields[3]
        })?;
        // Git emits a deletion and an addition when the object's type changes.
        let sections = if status == ChangeStatus::TypeChanged {
            2
        } else {
            1
        };
        files.push((
            ChangedFile {
                path: path.to_owned(),
                previous_path,
                status,
            },
            revision_oid,
            sections,
        ));
    }

    let patches = parse_text(remaining, "range patches")?;
    let mut boundaries: Vec<_> = patches
        .match_indices("diff --git ")
        .filter(|(index, _)| *index == 0 || patches.as_bytes()[index - 1] == b'\n')
        .map(|(index, _)| index)
        .collect();
    if boundaries.first() != Some(&0) {
        return Err(malformed());
    }
    boundaries.push(patches.len());
    let mut section = 0;
    let result = files
        .into_iter()
        .map(|(file, revision_oid, sections)| {
            let start = *boundaries.get(section).ok_or_else(malformed)?;
            section += sections;
            let end = *boundaries.get(section).ok_or_else(malformed)?;
            Ok(GitFileDiff {
                file,
                revision_oid,
                patch: parse_unified_patch(&patches[start..end])?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if section + 1 != boundaries.len() {
        return Err(malformed());
    }
    Ok(result)
}

fn change_status(code: u8) -> ChangeStatus {
    match code {
        b'A' => ChangeStatus::Added,
        b'M' => ChangeStatus::Modified,
        b'D' => ChangeStatus::Deleted,
        b'R' => ChangeStatus::Renamed,
        b'C' => ChangeStatus::Copied,
        b'T' => ChangeStatus::TypeChanged,
        b'U' => ChangeStatus::Unmerged,
        _ => ChangeStatus::Unknown,
    }
}

fn next_changed_path<'a>(fields: &mut impl Iterator<Item = &'a [u8]>) -> Result<String> {
    let path = fields
        .next()
        .ok_or_else(|| PeckerError::MalformedGitOutput {
            operation: "changed files",
            detail: "missing path after change status".to_owned(),
        })?;
    if path.is_empty() {
        return Err(PeckerError::MalformedGitOutput {
            operation: "changed files",
            detail: "empty changed path".to_owned(),
        });
    }
    Ok(parse_text(path, "changed file path")?.to_owned())
}

fn run_git<I, S>(repository: &Path, arguments: I) -> Result<Vec<u8>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let arguments: Vec<OsString> = arguments
        .into_iter()
        .map(|argument| argument.as_ref().to_owned())
        .collect();
    let display_arguments = arguments
        .iter()
        .map(|argument| argument.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");

    let mut child = Command::new("git")
        .arg("--no-pager")
        .arg("-c")
        .arg("color.ui=false")
        .arg("-C")
        .arg(repository)
        .args(&arguments)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(PeckerError::GitIo)?;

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
        .wait_timeout(GIT_TIMEOUT)
        .map_err(PeckerError::GitIo)?
    {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(PeckerError::GitTimeout {
                arguments: display_arguments,
                timeout: GIT_TIMEOUT,
            });
        }
    };
    let stdout = stdout_reader
        .join()
        .expect("git stdout reader panicked")
        .map_err(PeckerError::GitIo)?;
    let stderr = stderr_reader
        .join()
        .expect("git stderr reader panicked")
        .map_err(PeckerError::GitIo)?;

    if !status.success() {
        return Err(PeckerError::GitCommand {
            arguments: display_arguments,
            status: status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
        });
    }

    Ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_changed_files_and_rename_paths() {
        let files =
            parse_changed_files(b"M\0src/main.rs\0A\0src/new.rs\0R097\0old name.rs\0new name.rs\0")
                .unwrap();

        assert_eq!(
            files,
            vec![
                ChangedFile {
                    path: "src/main.rs".to_owned(),
                    previous_path: None,
                    status: ChangeStatus::Modified,
                },
                ChangedFile {
                    path: "src/new.rs".to_owned(),
                    previous_path: None,
                    status: ChangeStatus::Added,
                },
                ChangedFile {
                    path: "new name.rs".to_owned(),
                    previous_path: Some("old name.rs".to_owned()),
                    status: ChangeStatus::Renamed,
                },
            ]
        );
    }

    #[test]
    fn rejects_truncated_changed_file_output() {
        let error = parse_changed_files(b"M\0").unwrap_err();
        assert!(error.to_string().contains("empty changed path"));
    }
}
