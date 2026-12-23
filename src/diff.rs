use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{PeckerError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedFile {
    pub path: String,
    pub previous_path: Option<String>,
    pub status: ChangeStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FilePatch {
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hunk {
    pub header: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<PatchLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatchLineKind {
    Context,
    Addition,
    Deletion,
    NoNewlineMarker,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PatchLine {
    pub kind: PatchLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub content: String,
}

pub fn parse_unified_patch(input: &str) -> Result<FilePatch> {
    let binary = input.lines().any(|line| {
        line == "GIT binary patch"
            || (line.starts_with("Binary files ") && line.ends_with(" differ"))
    });
    let mut hunks = Vec::new();
    let mut current: Option<HunkBuilder> = None;

    for line in input.lines() {
        if line.starts_with("diff --git ") {
            if let Some(builder) = current.take() {
                hunks.push(builder.finish()?);
            }
            continue;
        }
        if line.starts_with("@@ ") {
            if let Some(builder) = current.take() {
                hunks.push(builder.finish()?);
            }
            current = Some(HunkBuilder::from_header(line)?);
            continue;
        }

        let Some(builder) = current.as_mut() else {
            continue;
        };
        builder.push(line)?;
    }

    if let Some(builder) = current {
        hunks.push(builder.finish()?);
    }

    Ok(FilePatch { binary, hunks })
}

struct HunkBuilder {
    hunk: Hunk,
    next_old: u32,
    next_new: u32,
    seen_old: u32,
    seen_new: u32,
}

impl HunkBuilder {
    fn from_header(header: &str) -> Result<Self> {
        let remainder = header
            .strip_prefix("@@ -")
            .ok_or_else(|| malformed(header))?;
        let (old_range, remainder) = remainder
            .split_once(" +")
            .ok_or_else(|| malformed(header))?;
        let (new_range, _) = remainder
            .split_once(" @@")
            .ok_or_else(|| malformed(header))?;
        let (old_start, old_lines) = parse_range(old_range, header)?;
        let (new_start, new_lines) = parse_range(new_range, header)?;

        Ok(Self {
            hunk: Hunk {
                header: header.to_owned(),
                old_start,
                old_lines,
                new_start,
                new_lines,
                lines: Vec::new(),
            },
            next_old: old_start,
            next_new: new_start,
            seen_old: 0,
            seen_new: 0,
        })
    }

    fn push(&mut self, line: &str) -> Result<()> {
        let (kind, old_line, new_line, content) = match line.as_bytes().first().copied() {
            Some(b' ') => {
                let old = self.next_old;
                let new = self.next_new;
                self.next_old += 1;
                self.next_new += 1;
                self.seen_old += 1;
                self.seen_new += 1;
                (PatchLineKind::Context, Some(old), Some(new), &line[1..])
            }
            Some(b'+') => {
                let new = self.next_new;
                self.next_new += 1;
                self.seen_new += 1;
                (PatchLineKind::Addition, None, Some(new), &line[1..])
            }
            Some(b'-') => {
                let old = self.next_old;
                self.next_old += 1;
                self.seen_old += 1;
                (PatchLineKind::Deletion, Some(old), None, &line[1..])
            }
            Some(b'\\') if line == "\\ No newline at end of file" => {
                (PatchLineKind::NoNewlineMarker, None, None, line)
            }
            _ => {
                return Err(PeckerError::MalformedGitOutput {
                    operation: "unified patch",
                    detail: format!("unexpected hunk line: {line:?}"),
                })
            }
        };

        self.hunk.lines.push(PatchLine {
            kind,
            old_line,
            new_line,
            content: content.to_owned(),
        });
        Ok(())
    }

    fn finish(self) -> Result<Hunk> {
        if self.seen_old != self.hunk.old_lines || self.seen_new != self.hunk.new_lines {
            return Err(PeckerError::MalformedGitOutput {
                operation: "unified patch",
                detail: format!(
                    "hunk count mismatch in {:?}: expected -{},+{}; read -{},+{}",
                    self.hunk.header,
                    self.hunk.old_lines,
                    self.hunk.new_lines,
                    self.seen_old,
                    self.seen_new
                ),
            });
        }
        Ok(self.hunk)
    }
}

fn parse_range(value: &str, header: &str) -> Result<(u32, u32)> {
    let (start, lines) = match value.split_once(',') {
        Some((start, lines)) => (start, lines),
        None => (value, "1"),
    };
    let start = start.parse().map_err(|_| malformed(header))?;
    let lines = lines.parse().map_err(|_| malformed(header))?;
    Ok((start, lines))
}

fn malformed(header: &str) -> PeckerError {
    PeckerError::MalformedGitOutput {
        operation: "unified patch",
        detail: format!("invalid hunk header: {header:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_line_numbers_for_a_replacement() {
        let patch = "diff --git a/demo.txt b/demo.txt\n--- a/demo.txt\n+++ b/demo.txt\n@@ -1,3 +1,4 @@\n one\n-two\n+second\n+three\n four\n";

        let parsed = parse_unified_patch(patch).unwrap();

        assert_eq!(parsed.hunks.len(), 1);
        let lines = &parsed.hunks[0].lines;
        assert_eq!((lines[1].old_line, lines[1].new_line), (Some(2), None));
        assert_eq!((lines[2].old_line, lines[2].new_line), (None, Some(2)));
        assert_eq!((lines[3].old_line, lines[3].new_line), (None, Some(3)));
        assert_eq!((lines[4].old_line, lines[4].new_line), (Some(3), Some(4)));
    }

    #[test]
    fn rejects_hunks_with_incorrect_counts() {
        let error = parse_unified_patch("@@ -1,2 +1,2 @@\n one\n").unwrap_err();
        assert!(error.to_string().contains("hunk count mismatch"));
    }
}
