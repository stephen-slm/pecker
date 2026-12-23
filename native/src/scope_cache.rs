use std::{collections::VecDeque, mem::size_of};

use crate::{model::FileView, presentation::PreparedLine, syntax::Span};

const MAX_SCOPES: usize = 4;
const MAX_BYTES: usize = 64 * 1024 * 1024;

struct Entry {
    scope: Option<String>,
    files: Vec<FileView>,
    bytes: usize,
}

/// Inactive views of one immutable review snapshot, moved rather than cloned.
#[derive(Default)]
pub struct ScopeCache {
    entries: VecDeque<Entry>,
    bytes: usize,
}

impl ScopeCache {
    pub fn take(&mut self, scope: Option<&str>) -> Option<Vec<FileView>> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.scope.as_deref() == scope)?;
        let entry = self.entries.remove(index)?;
        self.bytes -= entry.bytes;
        Some(entry.files)
    }

    pub fn insert(&mut self, scope: Option<String>, mut files: Vec<FileView>) {
        self.take(scope.as_deref());
        let bytes = estimated_bytes(&files);
        if files.is_empty() || bytes > MAX_BYTES {
            return;
        }
        // A previous scope's pending context requests are discarded by the generation check.
        // Retain completed context, allowing any interrupted expansion to be retried.
        for file in &mut files {
            file.expanded = true;
            for chunk in file.context.values_mut() {
                chunk.loading = false;
            }
        }
        while self.entries.len() >= MAX_SCOPES || self.bytes + bytes > MAX_BYTES {
            if let Some(entry) = self.entries.pop_front() {
                self.bytes -= entry.bytes;
            }
        }
        self.bytes += bytes;
        self.entries.push_back(Entry {
            scope,
            files,
            bytes,
        });
    }
}

pub(crate) fn estimated_bytes(files: &[FileView]) -> usize {
    files
        .iter()
        .map(|file| {
            let source = file
                .diff
                .patch
                .hunks
                .iter()
                .flat_map(|hunk| &hunk.lines)
                .chain(file.context.values().flat_map(|chunk| &chunk.lines))
                .map(|line| size_of::<pecker::diff::PatchLine>() + line.content.capacity())
                .sum::<usize>();
            let syntax = file
                .highlights
                .values()
                .map(|spans| spans.capacity() * size_of::<Span>())
                .sum::<usize>();
            let presentation = file
                .presentation
                .lines
                .values()
                .map(|line| {
                    size_of::<PreparedLine>()
                        + line.text.len()
                        + (line.dark.capacity() + line.ayu.capacity() + line.light.capacity())
                            * size_of::<(std::ops::Range<usize>, gpui::HighlightStyle)>()
                })
                .sum::<usize>();
            // Include tree-node and metadata overhead in the cache's approximate heap budget.
            2 * (size_of::<FileView>() + source + syntax + presentation)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pecker::{
        diff::{ChangeStatus, ChangedFile, parse_unified_patch},
        domain::ObjectId,
        session::{ChangedFileResponse, FileDiffResponse},
    };

    fn file() -> FileView {
        FileView::new(FileDiffResponse {
            file: ChangedFileResponse {
                file: ChangedFile {
                    path: "demo.rs".into(),
                    previous_path: None,
                    status: ChangeStatus::Modified,
                },
                revision_oid: ObjectId::parse("a".repeat(40)).unwrap(),
            },
            patch: parse_unified_patch("@@ -1 +1 @@\n-before\n+after\n").unwrap(),
        })
    }

    #[test]
    fn moves_prepared_data_without_copying_and_distinguishes_combined_scope() {
        let files = vec![file()];
        let text = files[0].presentation.lines[&(false, 1)].text.as_ptr();
        let mut cache = ScopeCache::default();
        cache.insert(None, files);
        cache.insert(Some("commit".into()), vec![file()]);
        let restored = cache.take(None).unwrap();
        assert_eq!(
            restored[0].presentation.lines[&(false, 1)].text.as_ptr(),
            text
        );
        assert!(cache.take(None).is_none());
        assert!(cache.take(Some("commit")).is_some());
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn evicts_least_recently_used_scopes_and_replaces_duplicates() {
        let mut cache = ScopeCache::default();
        for index in 0..MAX_SCOPES {
            cache.insert(Some(index.to_string()), vec![file()]);
        }
        let files = cache.take(Some("0")).unwrap();
        cache.insert(Some("0".into()), files);
        cache.insert(Some("new".into()), vec![file()]);
        assert!(cache.take(Some("1")).is_none());
        assert!(cache.take(Some("0")).is_some());
        let bytes = estimated_bytes(&[file()]);
        cache.insert(Some("new".into()), vec![file()]);
        assert_eq!(
            cache
                .entries
                .iter()
                .filter(|entry| entry.scope.as_deref() == Some("new"))
                .count(),
            1
        );
        assert_eq!(cache.bytes, cache.entries.len() * bytes);
    }

    #[test]
    fn evicts_views_when_the_memory_budget_is_reached() {
        let mut cache = ScopeCache::default();
        for name in ["first", "second"] {
            let mut view = file();
            view.diff.patch.hunks[0].lines[0]
                .content
                .reserve(MAX_BYTES / 4);
            cache.insert(Some(name.into()), vec![view]);
        }
        assert!(cache.take(Some("first")).is_none());
        assert!(cache.take(Some("second")).is_some());
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn rejects_oversized_views_and_allows_interrupted_context_to_retry() {
        let mut cache = ScopeCache::default();
        let mut large = file();
        large.diff.patch.hunks[0].lines[0].content = "x".repeat(MAX_BYTES / 2);
        cache.insert(Some("large".into()), vec![large]);
        assert!(cache.take(Some("large")).is_none());
        assert_eq!(cache.bytes, 0);
        let mut pending = file();
        pending.context.insert(
            (0, true),
            crate::model::ContextChunk {
                loading: true,
                ..Default::default()
            },
        );
        cache.insert(None, vec![pending]);
        assert!(!cache.take(None).unwrap()[0].context[&(0, true)].loading);
    }
}
