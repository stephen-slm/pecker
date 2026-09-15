use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use wait_timeout::ChildExt;

use crate::diff::{
    parse_unified_patch, ChangeStatus, ChangedFile, FilePatch, Hunk, PatchLine, PatchLineKind,
};
use crate::domain::{ObjectFormat, ObjectId, RepositorySnapshot, RevisionRange, VcsSnapshot};
use crate::error::{PeekerError, Result};
use crate::vcs::{CommitSummary, ReviewRequest, Snapshot, VcsBackend};

const GIT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Default, Clone, Copy)]
pub struct GitBackend;

impl GitBackend {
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

    pub fn changed_files_to_worktree(
        &self,
        repository: &Path,
        base: &ObjectId,
        paths: &[String],
    ) -> Result<Vec<ChangedFile>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let arguments = vec![
            OsString::from("--literal-pathspecs"),
            OsString::from("diff"),
            OsString::from("--name-status"),
            OsString::from("-z"),
            OsString::from("--find-renames=50%"),
            OsString::from(base.as_str()),
        ];
        let mut files = parse_changed_files(&run_git(repository, arguments)?)?;
        files.retain(|file| {
            paths
                .iter()
                .any(|path| path == &file.path || file.previous_path.as_ref() == Some(path))
        });

        let untracked = run_git(
            repository,
            ["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        for path in untracked
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            let path = parse_text(path, "untracked file path")?.to_owned();
            if !paths.contains(&path) {
                continue;
            }
            if !files.iter().any(|file| file.path == path) {
                files.push(ChangedFile {
                    path,
                    previous_path: None,
                    status: ChangeStatus::Added,
                });
            }
        }
        Ok(files)
    }

    pub fn diff_file_to_worktree(
        &self,
        repository: &Path,
        base: &ObjectId,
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
            OsString::from("--"),
            path.as_os_str().to_owned(),
        ];
        let output = run_git(repository, arguments)?;
        if !output.is_empty() {
            return parse_unified_patch(parse_text(&output, "worktree file patch")?);
        }

        let Some(full_path) = checked_worktree_file(repository, path)? else {
            return Ok(FilePatch {
                binary: false,
                hunks: Vec::new(),
            });
        };
        let bytes = fs::read(full_path).map_err(PeekerError::GitIo)?;
        if bytes.contains(&0) {
            return Ok(FilePatch {
                binary: true,
                hunks: Vec::new(),
            });
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| PeekerError::InvalidUtf8 {
            operation: "untracked file contents",
        })?;
        let lines = text.lines().map(str::to_owned).collect::<Vec<_>>();
        let line_count =
            u32::try_from(lines.len()).map_err(|_| PeekerError::MalformedGitOutput {
                operation: "untracked file contents",
                detail: "file has more than u32::MAX lines".to_owned(),
            })?;
        if line_count == 0 {
            return Ok(FilePatch {
                binary: false,
                hunks: Vec::new(),
            });
        }
        Ok(FilePatch {
            binary: false,
            hunks: vec![Hunk {
                header: format!("@@ -0,0 +1,{line_count} @@"),
                old_start: 0,
                old_lines: 0,
                new_start: 1,
                new_lines: line_count,
                lines: lines
                    .into_iter()
                    .enumerate()
                    .map(|(index, content)| PatchLine {
                        kind: PatchLineKind::Addition,
                        old_line: None,
                        new_line: u32::try_from(index + 1).ok(),
                        content,
                    })
                    .collect(),
            }],
        })
    }

    pub fn worktree_blob_oid(&self, repository: &Path, path: &Path) -> Result<Option<ObjectId>> {
        let Some(full_path) = checked_worktree_file(repository, path)? else {
            return Ok(None);
        };
        let output = run_git(
            repository,
            [
                OsStr::new("hash-object"),
                OsStr::new("--"),
                full_path.as_os_str(),
            ],
        )?;
        parse_oid(parse_text(&output, "worktree blob resolution")?.trim()).map(Some)
    }

    pub fn worktree_file_lines(&self, repository: &Path, path: &Path) -> Result<Vec<String>> {
        let full_path = checked_worktree_file(repository, path)?.ok_or_else(|| {
            PeekerError::UnsafeWorktreePath {
                path: path.to_path_buf(),
            }
        })?;
        let bytes = fs::read(full_path).map_err(PeekerError::GitIo)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| PeekerError::InvalidUtf8 {
            operation: "worktree file contents",
        })?;
        Ok(text.lines().map(str::to_owned).collect())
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
            .ok_or_else(|| PeekerError::MalformedGitOutput {
                operation: "commit parents",
                detail: "missing commit OID".to_owned(),
            })?;
        if returned_oid != oid.as_str() {
            return Err(PeekerError::MalformedGitOutput {
                operation: "commit parents",
                detail: format!("expected {}, found {returned_oid}", oid.as_str()),
            });
        }
        fields.next().map(parse_oid).transpose()
    }
}

fn checked_worktree_file(repository: &Path, path: &Path) -> Result<Option<PathBuf>> {
    let full_path = repository.join(path);
    match fs::symlink_metadata(&full_path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            let repository = repository.canonicalize().map_err(PeekerError::GitIo)?;
            let resolved = full_path.canonicalize().map_err(PeekerError::GitIo)?;
            if !resolved.starts_with(&repository) {
                return Err(PeekerError::UnsafeWorktreePath {
                    path: path.to_path_buf(),
                });
            }
            Ok(Some(resolved))
        }
        Ok(_) => Err(PeekerError::UnsafeWorktreePath {
            path: path.to_path_buf(),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PeekerError::GitIo(error)),
    }
}

impl VcsBackend for GitBackend {
    type Request = ReviewRequest;

    fn snapshot(&self, request: &Self::Request) -> Result<Snapshot> {
        let requested_path =
            request
                .repository
                .canonicalize()
                .map_err(|source| PeekerError::RepositoryPath {
                    path: request.repository.clone(),
                    source,
                })?;
        let worktree_output = run_git(&requested_path, ["rev-parse", "--show-toplevel"])?;
        let worktree = PathBuf::from(parse_text(&worktree_output, "repository root")?.trim());
        let worktree = worktree
            .canonicalize()
            .map_err(|source| PeekerError::RepositoryPath {
                path: worktree,
                source,
            })?;

        let object_format_output = run_git(&worktree, ["rev-parse", "--show-object-format"])?;
        let object_format = match parse_text(&object_format_output, "object format")?.trim() {
            "sha1" => ObjectFormat::Sha1,
            "sha256" => ObjectFormat::Sha256,
            value => return Err(PeekerError::UnsupportedObjectFormat(value.to_owned())),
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
            return Err(PeekerError::AmbiguousMergeBase {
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
        return Err(PeekerError::MalformedGitOutput {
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
        .ok_or_else(|| PeekerError::MalformedGitOutput {
            operation: "commit metadata",
            detail: format!("missing {name}"),
        })
}

fn parse_oid(value: &str) -> Result<ObjectId> {
    ObjectId::parse(value).map_err(PeekerError::InvalidObjectId)
}

fn parse_text<'a>(output: &'a [u8], operation: &'static str) -> Result<&'a str> {
    std::str::from_utf8(output).map_err(|_| PeekerError::InvalidUtf8 { operation })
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
            PeekerError::MalformedGitOutput {
                operation: "changed files",
                detail: "missing change status".to_owned(),
            }
        })?;
        let status = match status_code {
            b'A' => ChangeStatus::Added,
            b'M' => ChangeStatus::Modified,
            b'D' => ChangeStatus::Deleted,
            b'R' => ChangeStatus::Renamed,
            b'C' => ChangeStatus::Copied,
            b'T' => ChangeStatus::TypeChanged,
            b'U' => ChangeStatus::Unmerged,
            _ => ChangeStatus::Unknown,
        };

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

fn next_changed_path<'a>(fields: &mut impl Iterator<Item = &'a [u8]>) -> Result<String> {
    let path = fields
        .next()
        .ok_or_else(|| PeekerError::MalformedGitOutput {
            operation: "changed files",
            detail: "missing path after change status".to_owned(),
        })?;
    if path.is_empty() {
        return Err(PeekerError::MalformedGitOutput {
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
        .map_err(PeekerError::GitIo)?;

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
        .map_err(PeekerError::GitIo)?
    {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(PeekerError::GitTimeout {
                arguments: display_arguments,
                timeout: GIT_TIMEOUT,
            });
        }
    };
    let stdout = stdout_reader
        .join()
        .expect("git stdout reader panicked")
        .map_err(PeekerError::GitIo)?;
    let stderr = stderr_reader
        .join()
        .expect("git stderr reader panicked")
        .map_err(PeekerError::GitIo)?;

    if !status.success() {
        return Err(PeekerError::GitCommand {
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

    #[test]
    fn reads_reported_tracked_and_untracked_worktree_changes() {
        let repository = tempfile::tempdir().unwrap();
        git(repository.path(), ["init", "-b", "main"]);
        git(repository.path(), ["config", "user.name", "Peeker Test"]);
        git(
            repository.path(),
            ["config", "user.email", "peeker@example.test"],
        );
        fs::write(repository.path().join("tracked.txt"), "before\n").unwrap();
        git(repository.path(), ["add", "tracked.txt"]);
        git(repository.path(), ["commit", "-m", "base"]);
        let base = ObjectId::parse(git(repository.path(), ["rev-parse", "HEAD"])).unwrap();

        fs::write(repository.path().join("tracked.txt"), "after\n").unwrap();
        fs::write(repository.path().join("new.txt"), "one\ntwo\n").unwrap();
        let backend = GitBackend;
        let paths = vec!["tracked.txt".to_owned(), "new.txt".to_owned()];
        let files = backend
            .changed_files_to_worktree(repository.path(), &base, &paths)
            .unwrap();

        assert!(files
            .iter()
            .any(|file| { file.path == "tracked.txt" && file.status == ChangeStatus::Modified }));
        assert!(files
            .iter()
            .any(|file| file.path == "new.txt" && file.status == ChangeStatus::Added));

        let patch = backend
            .diff_file_to_worktree(repository.path(), &base, Path::new("new.txt"))
            .unwrap();
        assert_eq!(patch.hunks.len(), 1);
        assert_eq!(patch.hunks[0].header, "@@ -0,0 +1,2 @@");
        assert_eq!(patch.hunks[0].lines[1].content, "two");
        assert_eq!(
            backend
                .worktree_file_lines(repository.path(), Path::new("tracked.txt"))
                .unwrap(),
            ["after"]
        );
        assert!(backend
            .worktree_blob_oid(repository.path(), Path::new("tracked.txt"))
            .unwrap()
            .is_some());
    }

    #[test]
    fn keeps_reported_moves_and_later_deletions_visible() {
        let repository = tempfile::tempdir().unwrap();
        git(repository.path(), ["init", "-b", "main"]);
        git(repository.path(), ["config", "user.name", "Peeker Test"]);
        git(
            repository.path(),
            ["config", "user.email", "peeker@example.test"],
        );
        fs::write(repository.path().join("old.txt"), "one\ntwo\nthree\n").unwrap();
        git(repository.path(), ["add", "old.txt"]);
        git(repository.path(), ["commit", "-m", "base"]);
        let base = ObjectId::parse(git(repository.path(), ["rev-parse", "HEAD"])).unwrap();
        let paths = vec!["old.txt".to_owned(), "new.txt".to_owned()];

        fs::rename(
            repository.path().join("old.txt"),
            repository.path().join("new.txt"),
        )
        .unwrap();
        fs::write(repository.path().join("new.txt"), "one\nchanged\nthree\n").unwrap();
        let renamed = GitBackend
            .changed_files_to_worktree(repository.path(), &base, &paths)
            .unwrap();
        assert!(renamed
            .iter()
            .any(|file| file.path == "old.txt" && file.status == ChangeStatus::Deleted));
        assert!(renamed
            .iter()
            .any(|file| file.path == "new.txt" && file.status == ChangeStatus::Added));

        fs::remove_file(repository.path().join("new.txt")).unwrap();
        let deleted = GitBackend
            .changed_files_to_worktree(repository.path(), &base, &paths)
            .unwrap();
        assert!(deleted
            .iter()
            .any(|file| file.path == "old.txt" && file.status == ChangeStatus::Deleted));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_worktree_symlinks_instead_of_following_them() {
        use std::os::unix::fs::symlink;

        let repository = tempfile::tempdir().unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        fs::write(outside.path(), "private\n").unwrap();
        symlink(outside.path(), repository.path().join("link.txt")).unwrap();

        let error = GitBackend
            .worktree_file_lines(repository.path(), Path::new("link.txt"))
            .unwrap_err();
        assert!(error.to_string().contains("not a regular repository file"));

        let outside_directory = tempfile::tempdir().unwrap();
        fs::write(outside_directory.path().join("nested.txt"), "private\n").unwrap();
        symlink(
            outside_directory.path(),
            repository.path().join("linked-dir"),
        )
        .unwrap();
        let error = GitBackend
            .worktree_file_lines(repository.path(), Path::new("linked-dir/nested.txt"))
            .unwrap_err();
        assert!(error.to_string().contains("not a regular repository file"));
    }

    fn git<const N: usize>(repository: &Path, arguments: [&str; N]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(repository)
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }
}
