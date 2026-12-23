use peeker::{
    diff::ChangedFile,
    domain::ObjectId,
    session::{
        self, AppState, FileContextRequest, FileContextResponse, FileContextSource,
        FileDiffResponse,
    },
};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
};

const MAX_SOURCES: usize = 4;
const MAX_BYTES: usize = 16 * 1024 * 1024;
type Key = (ObjectId, ObjectId, ChangedFile);

struct Entry {
    key: Key,
    source: Arc<FileContextSource>,
    bytes: usize,
}

/// File contents pinned to immutable revisions, shared by context expansion workers.
#[derive(Clone, Default)]
pub struct ContextCache {
    entries: Arc<Mutex<VecDeque<Entry>>>,
}

impl ContextCache {
    pub fn expand(
        &self,
        state: &AppState,
        diff: &FileDiffResponse,
        request: &FileContextRequest,
    ) -> Result<FileContextResponse, String> {
        if request.path != diff.file.file.path {
            return Err("context request does not match the loaded file".into());
        }
        if request.count == 0 || request.count > 200 {
            return Err("context expansion count must be between 1 and 200".into());
        }
        if request.hunk_index >= diff.patch.hunks.len() {
            return Err(format!(
                "hunk {} does not exist for {}",
                request.hunk_index, request.path
            ));
        }
        let (base, head) = session::revisions_for_scope(state, request.commit_oid.as_deref())?;
        let key = (base.clone(), head.clone(), diff.file.file.clone());
        let source = self.source(key, || {
            FileContextSource::load(
                Path::new(&state.snapshot.repository.worktree),
                &base,
                &head,
                &diff.file.file,
            )
        })?;
        source.expand(
            &request.path,
            &diff.patch,
            request.hunk_index,
            request.direction,
            request.offset,
            request.count,
        )
    }

    fn source(
        &self,
        key: Key,
        load: impl FnOnce() -> Result<FileContextSource, String>,
    ) -> Result<Arc<FileContextSource>, String> {
        {
            let mut entries = self
                .entries
                .lock()
                .map_err(|_| "context cache lock failed")?;
            if let Some(index) = entries.iter().position(|entry| entry.key == key) {
                let entry = entries.remove(index).unwrap();
                let source = entry.source.clone();
                entries.push_back(entry);
                return Ok(source);
            }
        }
        // Never hold the cache lock while Git reads the blobs.
        let source = Arc::new(load()?);
        let entry = Entry {
            key,
            bytes: source.estimated_bytes(),
            source: source.clone(),
        };
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| "context cache lock failed")?;
        Self::insert(&mut entries, entry);
        Ok(source)
    }

    fn insert(entries: &mut VecDeque<Entry>, entry: Entry) {
        if entry.bytes > MAX_BYTES {
            return;
        }
        entries.retain(|saved| saved.key != entry.key);
        while entries.len() >= MAX_SOURCES
            || entries.iter().map(|saved| saved.bytes).sum::<usize>() + entry.bytes > MAX_BYTES
        {
            entries.pop_front();
        }
        entries.push_back(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peeker::{
        session::{self, AppState, ContextDirection, DiffScopeRequest, FileContextRequest},
        vcs::{ReviewRequest, VcsBackend, git::GitBackend},
    };
    use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};

    fn key(index: usize) -> Key {
        (
            ObjectId::parse(format!("{index:040x}")).unwrap(),
            ObjectId::parse("f".repeat(40)).unwrap(),
            ChangedFile {
                path: "file.rs".into(),
                previous_path: None,
                status: peeker::diff::ChangeStatus::Modified,
            },
        )
    }

    #[test]
    fn context_sources_are_reused_only_for_the_same_revisions_and_file_identity() {
        let cache = ContextCache::default();
        let first = cache
            .source(key(1), || {
                assert!(
                    cache.entries.try_lock().is_ok(),
                    "the loader must run outside the cache lock"
                );
                Ok(FileContextSource::default())
            })
            .unwrap();
        let again = cache
            .source(key(1), || panic!("cached source must not reload"))
            .unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        let different = cache
            .source(key(2), || Ok(FileContextSource::default()))
            .unwrap();
        assert!(!Arc::ptr_eq(&first, &different));
        let mut renamed = key(1);
        renamed.2.previous_path = Some("old.rs".into());
        let renamed = cache
            .source(renamed, || Ok(FileContextSource::default()))
            .unwrap();
        assert!(!Arc::ptr_eq(&first, &renamed));
    }

    #[test]
    fn context_cache_enforces_lru_and_memory_limits() {
        let mut entries = VecDeque::new();
        let source = Arc::new(FileContextSource::default());
        for index in 0..=MAX_SOURCES {
            ContextCache::insert(
                &mut entries,
                Entry {
                    key: key(index),
                    source: source.clone(),
                    bytes: 1,
                },
            );
        }
        assert_eq!(entries.len(), MAX_SOURCES);
        assert_eq!(entries.front().unwrap().key, key(1));
        ContextCache::insert(
            &mut entries,
            Entry {
                key: key(10),
                source: source.clone(),
                bytes: MAX_BYTES + 1,
            },
        );
        assert!(!entries.iter().any(|entry| entry.key == key(10)));
        entries.clear();
        for index in 0..2 {
            ContextCache::insert(
                &mut entries,
                Entry {
                    key: key(index),
                    source: source.clone(),
                    bytes: MAX_BYTES / 2 + 1,
                },
            );
        }
        assert_eq!(entries.len(), 1);
        assert_eq!(entries.front().unwrap().key, key(1));
    }

    #[test]
    #[ignore = "manual context expansion benchmark; set PEEKER_PROFILE_REPO/BASE/HEAD"]
    fn context_expansion_round_two_workload() {
        let repository =
            PathBuf::from(std::env::var_os("PEEKER_PROFILE_REPO").expect("profile repository"));
        let snapshot = GitBackend
            .snapshot(&ReviewRequest {
                repository,
                base: std::env::var("PEEKER_PROFILE_BASE").unwrap(),
                head: std::env::var("PEEKER_PROFILE_HEAD").unwrap(),
            })
            .unwrap();
        let state = AppState {
            snapshot,
            review_id: uuid::Uuid::now_v7(),
            output: "unused-profile-output".into(),
            completed: AtomicBool::new(false),
            context: None,
            persist_drafts: false,
            round: None,
        };
        let files = session::get_scope_diff(&state, DiffScopeRequest { commit_oid: None }).unwrap();
        let (file, hunk_index) = files
            .iter()
            .find_map(|file| {
                file.patch
                    .hunks
                    .iter()
                    .enumerate()
                    .find_map(|(index, hunk)| {
                        let previous = index.checked_sub(1).and_then(|i| file.patch.hunks.get(i));
                        let old_lower = previous.map_or(1, |hunk| hunk.old_start + hunk.old_lines);
                        let new_lower = previous.map_or(1, |hunk| hunk.new_start + hunk.new_lines);
                        (hunk
                            .old_start
                            .saturating_sub(old_lower)
                            .min(hunk.new_start.saturating_sub(new_lower))
                            >= 40)
                            .then_some((file, index))
                    })
            })
            .expect("a changed file with 40 unchanged lines before a hunk");
        let started = Instant::now();
        let responses: Vec<_> = [0, 20, 0, 20]
            .into_iter()
            .map(|offset| {
                session::get_file_context(
                    &state,
                    FileContextRequest {
                        path: file.file.file.path.clone(),
                        commit_oid: None,
                        hunk_index,
                        direction: ContextDirection::Above,
                        offset,
                        count: 20,
                    },
                )
                .unwrap()
            })
            .collect();
        eprintln!(
            "four context requests for {}: {:?}",
            file.file.file.path,
            started.elapsed()
        );
        let cache = super::ContextCache::default();
        let started = Instant::now();
        let cached: Vec<_> = [0, 20, 0, 20]
            .into_iter()
            .map(|offset| {
                cache
                    .expand(
                        &state,
                        file,
                        &FileContextRequest {
                            path: file.file.file.path.clone(),
                            commit_oid: None,
                            hunk_index,
                            direction: ContextDirection::Above,
                            offset,
                            count: 20,
                        },
                    )
                    .unwrap()
            })
            .collect();
        eprintln!(
            "four prepared/cached context requests: {:?}",
            started.elapsed()
        );
        assert_eq!(
            serde_json::to_value(&responses).unwrap(),
            serde_json::to_value(&cached).unwrap()
        );
        std::hint::black_box(cached);
    }
}
