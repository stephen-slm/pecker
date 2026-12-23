use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use pecker::diff::{PatchLine, PatchLineKind};
use pecker::domain::{CoverageFile, ReviewContext, ReviewCoverage};
use pecker::session::{ChangedFileResponse, DraftAnchor, DraftFinding, FileDiffResponse};
use pecker::vcs::Snapshot;
use pecker::{private_storage, rounds};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    #[serde(alias = "dark")]
    Nord,
    Ayu,
}

impl Appearance {
    pub fn is_light(self, system_light: bool) -> bool {
        match self {
            Self::System => system_light,
            Self::Light => true,
            Self::Nord | Self::Ayu => false,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Nord => "Nord",
            Self::Ayu => "Ayu",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorTheme {
    Nord,
    Ayu,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneLayout {
    #[default]
    Both,
    Navigation,
    Code,
    Top,
}

impl PaneLayout {
    pub const ALL: [Self; 4] = [Self::Both, Self::Navigation, Self::Code, Self::Top];

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "Navigation and code",
            Self::Navigation => "Navigation only",
            Self::Code => "Code only",
            Self::Top => "Navigation on top",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub light: bool,
    #[serde(default)]
    pub appearance: Option<Appearance>,
    pub split: bool,
    pub wrap: bool,
    pub word_highlights: bool,
    pub persist_drafts: bool,
    pub sidebar_width: f32,
    pub files_width: f32,
    pub navigation_height: f32,
    pub pane_layout: PaneLayout,
    pub top_navigation_height: f32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            light: false,
            appearance: Some(Appearance::System),
            split: false,
            wrap: true,
            word_highlights: true,
            persist_drafts: false,
            sidebar_width: 340.,
            files_width: 300.,
            navigation_height: 360.,
            pane_layout: PaneLayout::Both,
            top_navigation_height: 220.,
        }
    }
}

impl Preferences {
    pub fn appearance(&self) -> Appearance {
        self.appearance.unwrap_or(if self.light {
            Appearance::Light
        } else {
            Appearance::Nord
        })
    }

    pub fn color_theme(&self) -> ColorTheme {
        match self.appearance() {
            Appearance::Light => ColorTheme::Light,
            Appearance::Nord => ColorTheme::Nord,
            Appearance::Ayu => ColorTheme::Ayu,
            Appearance::System if self.light => ColorTheme::Light,
            Appearance::System => ColorTheme::Nord,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub findings: Vec<DraftFinding>,
    pub editing_id: Option<uuid::Uuid>,
    pub replying_id: Option<uuid::Uuid>,
    pub summary: String,
    pub context: ReviewContext,
    pub coverage: ReviewCoverage,
    pub feedback: String,
    pub criteria: String,
    pub scenario: String,
    pub sources: String,
    pub anchor: Option<DraftAnchor>,
    pub confidence: usize,
}

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    directory: PathBuf,
    review_key: String,
    branch_key: String,
}

impl Store {
    pub fn new(snapshot: &Snapshot) -> anyhow::Result<Self> {
        let sessions = rounds::default_session_directory()?;
        let branch = pecker::vcs::git::GitBackend.review_branch_identity(snapshot)?;
        Ok(Self::in_tree(
            sessions.parent().unwrap().to_owned(),
            sessions.with_file_name("native"),
            snapshot,
            &branch,
        ))
    }

    #[cfg(test)]
    pub(crate) fn at(directory: PathBuf, snapshot: &Snapshot, branch: &str) -> Self {
        Self::in_tree(directory.clone(), directory, snapshot, branch)
    }

    fn in_tree(root: PathBuf, directory: PathBuf, snapshot: &Snapshot, branch: &str) -> Self {
        let branch_key = digest(&(snapshot.repository.worktree.as_str(), branch));
        let review_key = digest(&(
            &branch_key,
            &snapshot.range.merge_base_oid,
            &snapshot.range.tip_oid,
        ));
        Self {
            root,
            directory,
            review_key,
            branch_key,
        }
    }

    pub fn preferences(&self) -> anyhow::Result<Preferences> {
        let mut preferences: Preferences = self.read("preferences.json")?.unwrap_or_default();
        preferences.sidebar_width = if preferences.sidebar_width.is_finite() {
            preferences.sidebar_width.clamp(200., 500.)
        } else {
            280.
        };
        preferences.files_width = if preferences.files_width.is_finite() {
            preferences.files_width.clamp(180., 520.)
        } else {
            240.
        };
        Ok(preferences)
    }

    pub fn save_preferences(&self, value: &Preferences) -> anyhow::Result<()> {
        self.write("preferences.json", value)
    }

    pub fn threads(&self) -> anyhow::Result<Vec<crate::threads::Thread>> {
        let directory = self.directory.join("threads").join(&self.branch_key);
        if !private_storage::prepare_directory(&self.root, &directory, false)? {
            return Ok(vec![]);
        }
        let files = match std::fs::read_dir(directory) {
            Ok(files) => files,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(error) => return Err(error.into()),
        };
        let mut threads = Vec::new();
        for file in files {
            let path = file?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let mut thread: crate::threads::Thread =
                    serde_json::from_slice(&std::fs::read(path)?)?;
                thread.normalize_replies();
                threads.push(thread);
            }
        }
        threads.sort_by_key(|thread: &crate::threads::Thread| thread.id);
        Ok(threads)
    }

    pub fn save_thread(
        &self,
        thread: &crate::threads::Thread,
    ) -> anyhow::Result<crate::threads::Thread> {
        let path = self
            .directory
            .join(format!("threads/{}/{}.json", self.branch_key, thread.id));
        private_storage::prepare_directory(&self.root, path.parent().unwrap(), true)?;
        let lock = private_storage::open_lock(&path.with_extension("lock"))?;
        fs2::FileExt::lock_exclusive(&lock)?;
        let existing = Self::read_file::<crate::threads::Thread>(&path)?;
        let previous_messages = existing.as_ref().map(|saved| saved.messages.clone());
        let mut merged = existing.unwrap_or_else(|| thread.clone());
        if merged.resolved() {
            let known: std::collections::HashSet<_> =
                merged.messages.iter().map(|message| message.id).collect();
            let mut reviewer_reply = false;
            let mut reopened = false;
            for message in thread
                .messages
                .iter()
                .filter(|message| !known.contains(&message.id))
            {
                reviewer_reply |= message.author == pecker::domain::ThreadAuthor::Reviewer;
                reopened |= message.resolved == Some(false);
            }
            if reviewer_reply && !reopened {
                anyhow::bail!(
                    "This thread was resolved in another session. Reopen it before replying."
                );
            }
        }
        merged.merge(thread);
        if previous_messages.as_ref() != Some(&merged.messages) {
            rounds::write_atomic(&path, &merged)?;
        }
        Ok(merged)
    }

    pub fn draft(&self) -> anyhow::Result<Option<Draft>> {
        self.read(&format!("drafts/{}.json", self.review_key))
    }

    pub fn save_draft(&self, value: &Draft) -> anyhow::Result<()> {
        self.write(&format!("drafts/{}.json", self.review_key), value)
    }

    pub fn clear_draft(&self) -> anyhow::Result<()> {
        let path = self
            .directory
            .join(format!("drafts/{}.json", self.review_key));
        if !private_storage::prepare_directory(&self.root, path.parent().unwrap(), false)? {
            return Ok(());
        }
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn mark_key(&self, file: &ChangedFileResponse, scope: Option<&str>) -> String {
        digest(&(&self.branch_key, scope, &file.file.path))
    }

    pub fn reviewed(
        &self,
        file: &ChangedFileResponse,
        scope: Option<&str>,
    ) -> anyhow::Result<bool> {
        let key = self.mark_key(file, scope);
        let saved: Option<String> = self.read(&format!("reviewed/{key}.json"))?;
        Ok(saved == Some(digest(&(&file.file, &file.revision_oid))))
    }

    pub fn mark_reviewed(
        &self,
        file: &ChangedFileResponse,
        scope: Option<&str>,
        reviewed: bool,
    ) -> anyhow::Result<()> {
        let key = self.mark_key(file, scope);
        // A tombstone clears only this file/scope and cannot lose other windows' marks.
        self.write(
            &format!("reviewed/{key}.json"),
            &if reviewed {
                digest(&(&file.file, &file.revision_oid))
            } else {
                String::new()
            },
        )
    }

    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> anyhow::Result<Option<T>> {
        let path = self.directory.join(name);
        if !private_storage::prepare_directory(&self.root, path.parent().unwrap(), false)? {
            return Ok(None);
        }
        Self::read_file(&path)
    }

    fn read_file<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&self, name: &str, value: &impl Serialize) -> anyhow::Result<()> {
        let path = self.directory.join(name);
        private_storage::prepare_directory(&self.root, path.parent().unwrap(), true)?;
        rounds::write_atomic(&path, value)?;
        Ok(())
    }
}

fn digest(value: &impl Serialize) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("serializable identity"))
    )
}

#[derive(Clone, Default)]
pub struct ContextChunk {
    pub lines: Vec<PatchLine>,
    pub total: Option<u32>,
    pub loading: bool,
}

pub struct FileView {
    pub diff: FileDiffResponse,
    pub image: Option<crate::image_preview::Sources>,
    pub highlights: crate::syntax::Highlights,
    pub presentation: crate::presentation::FilePresentation,
    pub expanded: bool,
    pub context: BTreeMap<(usize, bool), ContextChunk>,
}

impl FileView {
    pub fn new(diff: FileDiffResponse) -> Self {
        let highlights = crate::syntax::highlight_patch(&diff.file.file.path, &diff.patch);
        let presentation = crate::presentation::FilePresentation::new(&diff.patch, &highlights);
        Self {
            diff,
            image: None,
            highlights,
            presentation,
            expanded: true,
            context: BTreeMap::new(),
        }
    }
}

pub fn prepare_files(files: Vec<FileDiffResponse>) -> Vec<FileView> {
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8)
        .min(files.len());
    if workers <= 1 {
        return files.into_iter().map(FileView::new).collect();
    }
    // Hand out files one at a time instead of fixed chunks: highlighting cost
    // scales with file size, so static chunking lets one large file strand its
    // worker while others idle. The lock is held only to pop the next index.
    let queue = std::sync::Mutex::new(files.into_iter().enumerate());
    let mut prepared: Vec<(usize, FileView)> = std::thread::scope(|scope| {
        let tasks = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let next = queue
                            .lock()
                            .expect("diff preparation queue poisoned")
                            .next();
                        match next {
                            Some((index, file)) => out.push((index, FileView::new(file))),
                            None => break,
                        }
                    }
                    out
                })
            })
            .collect::<Vec<_>>();
        tasks
            .into_iter()
            .flat_map(|task| task.join().expect("diff preparation worker panicked"))
            .collect()
    });
    prepared.sort_by_key(|(index, _)| *index);
    prepared.into_iter().map(|(_, file)| file).collect()
}

#[derive(Clone, PartialEq, Eq)]
pub enum DiffRow {
    File(usize),
    FileEnd,
    ScrollEnd,
    Hunk {
        file: usize,
        hunk: usize,
    },
    Gap {
        file: usize,
        hunk: usize,
        above: bool,
    },
    Code {
        file: usize,
        hunk: usize,
        old: Option<std::sync::Arc<PatchLine>>,
        new: Option<std::sync::Arc<PatchLine>>,
        anchorable: bool,
    },
    Image(usize),
    Message(String),
    Composer,
    Finding(usize),
}

pub fn rows(files: &[FileView], split: bool) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    for (file_index, file) in files.iter().enumerate() {
        rows.push(DiffRow::File(file_index));
        if !file.expanded {
            continue;
        }
        if file.image.is_some() {
            rows.push(DiffRow::Image(file_index));
        } else if file.diff.patch.binary {
            rows.push(DiffRow::Message(
                "Binary file — no text diff available".into(),
            ));
        } else if file.diff.patch.hunks.is_empty() {
            rows.push(DiffRow::Message(
                "No text changes (rename, mode change, or empty file)".into(),
            ));
        }
        for (hunk_index, hunk) in file.diff.patch.hunks.iter().enumerate() {
            rows.push(DiffRow::Hunk {
                file: file_index,
                hunk: hunk_index,
            });
            for above in [true, false] {
                let chunk = file.context.get(&(hunk_index, above));
                let more = gap_lines(file, hunk_index, above) != Some(0)
                    && chunk.is_none_or(|chunk| {
                        chunk
                            .total
                            .is_none_or(|total| chunk.lines.len() < total as usize)
                    });
                if above && more {
                    rows.push(DiffRow::Gap {
                        file: file_index,
                        hunk: hunk_index,
                        above,
                    });
                }
                if above {
                    if let Some(chunk) = chunk {
                        append_lines(
                            &mut rows,
                            file_index,
                            hunk_index,
                            &chunk.lines,
                            split,
                            false,
                        );
                    }
                    append_lines(&mut rows, file_index, hunk_index, &hunk.lines, split, true);
                } else {
                    if let Some(chunk) = chunk {
                        append_lines(
                            &mut rows,
                            file_index,
                            hunk_index,
                            &chunk.lines,
                            split,
                            false,
                        );
                    }
                    if more {
                        rows.push(DiffRow::Gap {
                            file: file_index,
                            hunk: hunk_index,
                            above,
                        });
                    }
                }
            }
        }
        rows.push(DiffRow::FileEnd);
    }
    rows
}

pub fn thread_file(files: &[FileView], path: &str) -> Option<usize> {
    files
        .iter()
        .position(|file| file.diff.file.file.path == path)
        .or_else(|| {
            files.iter().position(|file| {
                file.diff.file.file.status == pecker::diff::ChangeStatus::Renamed
                    && file.diff.file.file.previous_path.as_deref() == Some(path)
            })
        })
}

pub fn review_rows(
    files: &[FileView],
    split: bool,
    draft: &Draft,
    composer_open: bool,
    scope: Option<&str>,
    locations: &[Option<DraftAnchor>],
) -> Vec<DiffRow> {
    #[derive(PartialEq, Eq)]
    enum Placement {
        Hidden,
        General,
        After(usize),
    }
    let location = |index: usize| {
        locations
            .get(index)
            .and_then(Option::as_ref)
            .or(draft.findings[index].anchor.as_ref())
    };
    let base = rows(files, split);
    let targets: Vec<_> = draft
        .findings
        .iter()
        .enumerate()
        .map(|(index, finding)| {
            if composer_open && draft.editing_id.is_some() && finding.id == draft.editing_id {
                return Placement::Hidden;
            }
            let Some(anchor) = location(index) else {
                return Placement::General;
            };
            if anchor.commit_oid.as_deref() != scope {
                return Placement::Hidden;
            }
            let Some(file) = thread_file(files, &anchor.path) else {
                return Placement::General;
            };
            if !files[file].expanded {
                return Placement::Hidden;
            }
            let target = base
                .iter()
                .position(|row| match row {
                    DiffRow::Code {
                        file: row_file,
                        old,
                        new,
                        ..
                    } => {
                        *row_file == file
                            && match anchor.side {
                                pecker::domain::DiffSide::Old => {
                                    old.as_ref().and_then(|line| line.old_line)
                                }
                                pecker::domain::DiffSide::New => {
                                    new.as_ref().and_then(|line| line.new_line)
                                }
                            } == Some(anchor.end_line)
                    }
                    _ => false,
                })
                .or_else(|| {
                    base.iter()
                        .position(|row| matches!(row, DiffRow::File(index) if *index == file))
                });
            target.map(Placement::After).unwrap_or(Placement::Hidden)
        })
        .collect();
    let mut output = Vec::new();
    for (index, finding) in draft.findings.iter().enumerate() {
        if targets[index] == Placement::General {
            output.push(DiffRow::Finding(index));
            if composer_open && draft.replying_id == finding.id {
                output.push(DiffRow::Composer);
            }
        }
    }
    if composer_open && draft.anchor.is_none() && draft.replying_id.is_none() {
        output.push(DiffRow::Composer);
    }
    for (row_index, row) in base.into_iter().enumerate() {
        let mut composer = false;
        if let DiffRow::Code {
            file,
            hunk,
            old,
            new,
            anchorable: true,
        } = &row
        {
            let matches = |anchor: &DraftAnchor| {
                anchor.commit_oid.as_deref() == scope
                    && anchor.path == files[*file].diff.file.file.path
                    && anchor.hunk_header == files[*file].diff.patch.hunks[*hunk].header
                    && match anchor.side {
                        pecker::domain::DiffSide::Old => {
                            old.as_ref().and_then(|line| line.old_line)
                        }
                        pecker::domain::DiffSide::New => {
                            new.as_ref().and_then(|line| line.new_line)
                        }
                    } == Some(anchor.end_line)
            };
            composer = composer_open
                && draft.replying_id.is_none()
                && draft.anchor.as_ref().is_some_and(matches);
        }
        output.push(row);
        for index in
            (0..draft.findings.len()).filter(|index| targets[*index] == Placement::After(row_index))
        {
            output.push(DiffRow::Finding(index));
            if composer_open && draft.replying_id == draft.findings[index].id {
                output.push(DiffRow::Composer);
            }
        }
        if composer {
            output.push(DiffRow::Composer);
        }
    }
    if !files.is_empty() {
        output.push(DiffRow::ScrollEnd);
    }
    output
}

fn append_lines(
    rows: &mut Vec<DiffRow>,
    file: usize,
    hunk: usize,
    lines: &[PatchLine],
    split: bool,
    anchorable: bool,
) {
    let mut index = 0;
    while index < lines.len() {
        let line = &lines[index];
        if split && matches!(line.kind, PatchLineKind::Addition | PatchLineKind::Deletion) {
            let start = index;
            while index < lines.len()
                && matches!(
                    lines[index].kind,
                    PatchLineKind::Addition | PatchLineKind::Deletion
                )
            {
                index += 1;
            }
            let old: Vec<_> = lines[start..index]
                .iter()
                .filter(|line| line.kind == PatchLineKind::Deletion)
                .collect();
            let new: Vec<_> = lines[start..index]
                .iter()
                .filter(|line| line.kind == PatchLineKind::Addition)
                .collect();
            for i in 0..old.len().max(new.len()) {
                rows.push(DiffRow::Code {
                    file,
                    hunk,
                    old: old.get(i).map(|line| std::sync::Arc::new((*line).clone())),
                    new: new.get(i).map(|line| std::sync::Arc::new((*line).clone())),
                    anchorable,
                });
            }
        } else {
            rows.push(DiffRow::Code {
                file,
                hunk,
                old: line.old_line.map(|_| std::sync::Arc::new(line.clone())),
                new: if line.new_line.is_some() || line.kind == PatchLineKind::NoNewlineMarker {
                    Some(std::sync::Arc::new(line.clone()))
                } else {
                    None
                },
                anchorable,
            });
            index += 1;
        }
    }
}

pub fn coverage_file(file: &ChangedFileResponse, scope: Option<&str>) -> CoverageFile {
    CoverageFile {
        path: file.file.path.clone(),
        revision_oid: file.revision_oid.clone(),
        commit_oid: scope.map(|oid| pecker::domain::ObjectId::parse(oid).expect("snapshot commit")),
    }
}

pub fn set_coverage(entries: &mut Vec<CoverageFile>, file: CoverageFile, included: bool) {
    entries.retain(|entry| entry.path != file.path || entry.commit_oid != file.commit_oid);
    if included {
        entries.push(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pecker::diff::{ChangeStatus, ChangedFile, parse_unified_patch};
    use pecker::domain::ObjectId;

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
            patch: parse_unified_patch("@@ -1,3 +1,4 @@\n one\n-two\n+second\n+extra\n three\n")
                .unwrap(),
        })
    }

    #[test]
    fn appearance_preserves_legacy_choices_and_round_trips_system_mode() {
        for light in [true, false] {
            let preferences: Preferences =
                serde_json::from_str(&format!(r#"{{"light":{light}}}"#)).unwrap();
            assert_eq!(preferences.appearance().is_light(!light), light);
        }
        let fresh = Preferences::default();
        assert_eq!(fresh.appearance(), Appearance::System);
        let restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&fresh).unwrap()).unwrap();
        assert_eq!(restored.appearance(), Appearance::System);
        assert!(restored.appearance().is_light(true));
        assert!(!restored.appearance().is_light(false));
    }

    #[test]
    fn word_highlights_default_on_for_existing_preferences_and_round_trip_disabled() {
        let existing: Preferences = serde_json::from_str(r#"{"wrap":false}"#).unwrap();
        assert!(existing.word_highlights);
        assert!(!existing.wrap);
        let disabled = Preferences {
            word_highlights: false,
            ..Default::default()
        };
        let restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&disabled).unwrap()).unwrap();
        assert!(!restored.word_highlights);
    }

    #[test]
    fn legacy_dark_appearance_maps_to_nord() {
        let preferences: Preferences =
            serde_json::from_str(r#"{"appearance":"dark","light":false}"#).unwrap();
        assert_eq!(preferences.appearance(), Appearance::Nord);
        assert_eq!(preferences.color_theme(), ColorTheme::Nord);
    }

    #[test]
    fn named_themes_survive_reopening_the_preferences_store() {
        let directory = tempfile::tempdir().unwrap();
        let result: pecker::domain::ReviewResult =
            serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                .unwrap();
        let snapshot = Snapshot {
            repository: result.repository,
            vcs: result.vcs,
            range: result.range,
            commits: vec![],
            warnings: vec![],
        };
        for (appearance, theme) in [
            (Appearance::Nord, ColorTheme::Nord),
            (Appearance::Ayu, ColorTheme::Ayu),
            (Appearance::Light, ColorTheme::Light),
        ] {
            let store = Store::at(directory.path().into(), &snapshot, "feature");
            store
                .save_preferences(&Preferences {
                    appearance: Some(appearance),
                    ..Default::default()
                })
                .unwrap();
            let reopened = Store::at(directory.path().into(), &snapshot, "other-branch");
            let restored = reopened.preferences().unwrap();
            assert_eq!(restored.appearance(), appearance);
            assert_eq!(restored.color_theme(), theme);
            assert_eq!(
                restored.appearance().is_light(true),
                theme == ColorTheme::Light
            );
            assert_eq!(
                restored.appearance().is_light(false),
                theme == ColorTheme::Light
            );
        }
    }

    #[test]
    fn split_diff_pairs_replacements_without_losing_coordinates() {
        let rows = rows(&[file()], true);
        let code: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                if let DiffRow::Code { old, new, .. } = row {
                    Some((
                        old.as_ref().and_then(|line| line.old_line),
                        new.as_ref().and_then(|line| line.new_line),
                    ))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            code,
            [
                (Some(1), Some(1)),
                (Some(2), Some(2)),
                (None, Some(3)),
                (Some(3), Some(4))
            ]
        );
    }

    #[test]
    fn collapsed_files_have_no_searchable_code_rows() {
        let mut file = file();
        file.expanded = false;
        assert!(matches!(
            rows(&[file], false).as_slice(),
            [DiffRow::File(0)]
        ));
    }

    #[cfg(unix)]
    mod private_storage_tests {
        use super::*;
        use std::fs;
        use std::os::unix::fs::{PermissionsExt, symlink};

        fn fixture() -> (Snapshot, pecker::domain::ReviewResult) {
            let result: pecker::domain::ReviewResult =
                serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                    .unwrap();
            (
                Snapshot {
                    repository: result.repository.clone(),
                    vcs: result.vcs.clone(),
                    range: result.range.clone(),
                    commits: vec![],
                    warnings: vec![],
                },
                result,
            )
        }

        fn mode(path: &Path) -> u32 {
            fs::metadata(path).unwrap().permissions().mode() & 0o777
        }

        #[test]
        fn native_state_files_and_legacy_directories_are_private() {
            let parent = tempfile::tempdir().unwrap();
            let root = parent.path().join("pecker");
            let directory = root.join("native");
            fs::create_dir_all(&directory).unwrap();
            for path in [parent.path(), &root, &directory] {
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let preferences = directory.join("preferences.json");
            fs::write(&preferences, br#"{"sidebar_width":350.0}"#).unwrap();
            fs::set_permissions(&preferences, fs::Permissions::from_mode(0o644)).unwrap();

            let (snapshot, result) = fixture();
            let store = Store::in_tree(root.clone(), directory.clone(), &snapshot, "feature");
            let mut saved = store.preferences().unwrap();
            assert_eq!(saved.sidebar_width, 350.);
            assert_eq!(mode(&root), 0o700);
            assert_eq!(mode(&directory), 0o700);
            saved.sidebar_width = 400.;
            store.save_preferences(&saved).unwrap();
            assert_eq!(mode(&preferences), 0o600);
            assert_eq!(store.preferences().unwrap().sidebar_width, 400.);

            store
                .save_draft(&Draft {
                    summary: "Keep this private".into(),
                    ..Draft::default()
                })
                .unwrap();
            let drafts = directory.join("drafts");
            assert_eq!(mode(&drafts), 0o700);
            assert_eq!(
                mode(&drafts.join(format!("{}.json", store.review_key))),
                0o600
            );

            let file = file().diff.file;
            store.mark_reviewed(&file, None, true).unwrap();
            let marks = directory.join("reviewed");
            let mark = marks.join(format!("{}.json", store.mark_key(&file, None)));
            assert_eq!(mode(&marks), 0o700);
            assert_eq!(mode(&mark), 0o600);

            let thread = crate::threads::Thread::from_result(
                &result.findings[0],
                result.range.tip_oid.as_str().into(),
            );
            store.save_thread(&thread).unwrap();
            let threads = directory.join("threads");
            let branch = threads.join(&store.branch_key);
            let thread = branch.join(format!("{}.json", thread.id));
            assert_eq!(mode(&threads), 0o700);
            assert_eq!(mode(&branch), 0o700);
            assert_eq!(mode(&thread), 0o600);
            assert_eq!(mode(&thread.with_extension("lock")), 0o600);
            assert_eq!(mode(parent.path()), 0o755);
        }

        #[test]
        fn native_state_does_not_follow_symlinked_private_directories() {
            let parent = tempfile::tempdir().unwrap();
            let root = parent.path().join("pecker");
            let directory = root.join("native");
            fs::create_dir_all(&directory).unwrap();
            let external = parent.path().join("external");
            fs::create_dir(&external).unwrap();
            fs::set_permissions(&external, fs::Permissions::from_mode(0o755)).unwrap();
            symlink(&external, directory.join("drafts")).unwrap();

            let (snapshot, _) = fixture();
            let store = Store::in_tree(root, directory, &snapshot, "feature");
            assert!(store.save_draft(&Draft::default()).is_err());
            assert!(store.draft().is_err());
            assert_eq!(mode(&external), 0o755);
            assert!(fs::read_dir(external).unwrap().next().is_none());
        }
    }

    #[test]
    fn marks_survive_unrelated_tips_but_reset_for_content_status_and_rename() {
        let temp = tempfile::tempdir().unwrap();
        let result: pecker::domain::ReviewResult =
            serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                .unwrap();
        let mut snapshot = Snapshot {
            repository: result.repository,
            vcs: result.vcs,
            range: result.range,
            commits: vec![],
            warnings: vec![],
        };
        let store = Store::at(
            temp.path().to_owned(),
            &snapshot,
            "gitbutler:feature/retry-policy",
        );
        let mut file = file().diff.file;
        store.mark_reviewed(&file, None, true).unwrap();
        snapshot.range.tip_oid = ObjectId::parse("c".repeat(40)).unwrap();
        let next = Store::at(
            temp.path().to_owned(),
            &snapshot,
            "gitbutler:feature/retry-policy",
        );
        assert!(next.reviewed(&file, None).unwrap());
        assert!(!next.reviewed(&file, Some(&"b".repeat(40))).unwrap());
        file.revision_oid = ObjectId::parse("d".repeat(40)).unwrap();
        assert!(!next.reviewed(&file, None).unwrap());
        file.revision_oid = ObjectId::parse("a".repeat(40)).unwrap();
        file.file.status = ChangeStatus::Renamed;
        file.file.previous_path = Some("before.rs".into());
        assert!(!next.reviewed(&file, None).unwrap());
    }

    #[test]
    fn draft_recovery_is_bound_to_both_exact_revisions() {
        let temp = tempfile::tempdir().unwrap();
        let result: pecker::domain::ReviewResult =
            serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                .unwrap();
        let mut snapshot = Snapshot {
            repository: result.repository,
            vcs: result.vcs,
            range: result.range,
            commits: vec![],
            warnings: vec![],
        };
        let store = Store::at(
            temp.path().to_owned(),
            &snapshot,
            "gitbutler:feature/retry-policy",
        );
        store
            .save_draft(&Draft {
                feedback: "unsaved feedback".into(),
                ..Draft::default()
            })
            .unwrap();
        snapshot.range.tip_oid = ObjectId::parse("f".repeat(40)).unwrap();
        assert!(
            Store::at(
                temp.path().to_owned(),
                &snapshot,
                "gitbutler:feature/retry-policy"
            )
            .draft()
            .unwrap()
            .is_none()
        );
        assert_eq!(store.draft().unwrap().unwrap().feedback, "unsaved feedback");
    }

    fn anchored_draft(side: pecker::domain::DiffSide, end_line: u32) -> Draft {
        Draft {
            anchor: Some(DraftAnchor {
                path: "demo.rs".into(),
                side,
                start_line: 2,
                end_line,
                hunk_header: file().diff.patch.hunks[0].header.clone(),
                commit_oid: None,
            }),
            ..Draft::default()
        }
    }

    fn finding(anchor: Option<DraftAnchor>) -> DraftFinding {
        DraftFinding {
            id: Some(uuid::Uuid::now_v7()),
            thread_id: None,
            conversation: vec![],
            intent: pecker::domain::FindingIntent::ShouldFix,
            category: pecker::domain::FindingCategory::Other,
            title: "Feedback".into(),
            observation: "Explain the change".into(),
            requested_change: "Explain the change".into(),
            anchor,
            acceptance_criteria: vec![],
            evidence: None,
        }
    }

    #[test]
    fn inline_prompt_follows_the_end_of_the_selected_range() {
        let draft = anchored_draft(pecker::domain::DiffSide::New, 3);
        let rows = review_rows(&[file()], false, &draft, true, None, &[]);
        let composer = rows
            .iter()
            .position(|row| matches!(row, DiffRow::Composer))
            .unwrap();
        assert!(
            matches!(&rows[composer - 1], DiffRow::Code { new: Some(line), .. } if line.new_line == Some(3))
        );
        assert_eq!(
            rows.iter()
                .filter(|row| matches!(row, DiffRow::Composer))
                .count(),
            1
        );
    }

    #[test]
    fn split_prompt_anchors_to_the_old_side_of_a_replacement() {
        let draft = anchored_draft(pecker::domain::DiffSide::Old, 2);
        let rows = review_rows(&[file()], true, &draft, true, None, &[]);
        let composer = rows
            .iter()
            .position(|row| matches!(row, DiffRow::Composer))
            .unwrap();
        assert!(
            matches!(&rows[composer - 1], DiffRow::Code { old: Some(line), .. } if line.old_line == Some(2))
        );
    }

    #[test]
    fn saved_threads_stay_with_their_commit_and_general_feedback_stays_visible() {
        let mut draft = anchored_draft(pecker::domain::DiffSide::New, 2);
        draft.anchor.as_mut().unwrap().commit_oid = Some("a".repeat(40));
        draft.findings = vec![finding(draft.anchor.clone()), finding(None)];
        let files = [file()];
        let other = review_rows(&files, false, &draft, false, Some(&"b".repeat(40)), &[]);
        assert!(!other.iter().any(|row| matches!(row, DiffRow::Finding(0))));
        assert!(matches!(other[0], DiffRow::Finding(1)));
        let matching = review_rows(&files, false, &draft, false, Some(&"a".repeat(40)), &[]);
        let thread = matching
            .iter()
            .position(|row| matches!(row, DiffRow::Finding(0)))
            .unwrap();
        assert!(
            matches!(&matching[thread - 1], DiffRow::Code { new: Some(line), .. } if line.new_line == Some(2))
        );
    }

    #[test]
    fn restored_locations_follow_lines_even_when_the_hunk_header_changes() {
        for split in [false, true] {
            for side in [pecker::domain::DiffSide::Old, pecker::domain::DiffSide::New] {
                let mut anchor = anchored_draft(side, 2).anchor.unwrap();
                anchor.hunk_header = "@@ -1,3 +1,3 @@ old context".into();
                let locations = [Some(anchor)];
                let draft = Draft {
                    findings: vec![finding(None)],
                    ..Draft::default()
                };
                let rows = review_rows(&[file()], split, &draft, false, None, &locations);
                let thread = rows
                    .iter()
                    .position(|row| matches!(row, DiffRow::Finding(0)))
                    .unwrap();
                assert!(matches!(&rows[thread - 1], DiffRow::Code { old, new, .. }
                    if match side {
                        pecker::domain::DiffSide::Old => old.as_ref().and_then(|line| line.old_line),
                        pecker::domain::DiffSide::New => new.as_ref().and_then(|line| line.new_line),
                    } == Some(2)));
                assert_eq!(
                    rows.iter()
                        .filter(|row| matches!(row, DiffRow::Finding(0)))
                        .count(),
                    1
                );
                assert!(
                    draft.findings[0].anchor.is_none(),
                    "display must not revive a stale submission anchor"
                );
            }
        }
    }

    #[test]
    fn missing_lines_keep_restored_threads_under_their_file_header() {
        let locations = [anchored_draft(pecker::domain::DiffSide::New, 99).anchor];
        let mut draft = Draft {
            findings: vec![finding(None)],
            ..Draft::default()
        };
        draft.replying_id = draft.findings[0].id;
        let mut renamed = file();
        renamed.diff.file.file.status = ChangeStatus::Renamed;
        renamed.diff.file.file.previous_path = Some("demo.rs".into());
        renamed.diff.file.file.path = "renamed.rs".into();
        let rows = review_rows(&[renamed], false, &draft, true, None, &locations);
        assert!(matches!(rows[0], DiffRow::File(0)));
        assert!(matches!(rows[1], DiffRow::Finding(0)));
        assert!(matches!(rows[2], DiffRow::Composer));
        let mut collapsed = file();
        collapsed.expanded = false;
        let rows = review_rows(&[collapsed], false, &draft, true, None, &locations);
        assert!(
            !rows
                .iter()
                .any(|row| matches!(row, DiffRow::Finding(_) | DiffRow::Composer))
        );
    }

    #[test]
    fn replying_keeps_the_original_thread_before_the_new_editor() {
        let mut draft = anchored_draft(pecker::domain::DiffSide::New, 2);
        draft.findings.push(finding(draft.anchor.clone()));
        draft.replying_id = draft.findings[0].id;
        let rows = review_rows(&[file()], false, &draft, true, None, &[]);
        let thread = rows
            .iter()
            .position(|row| matches!(row, DiffRow::Finding(0)))
            .unwrap();
        assert!(matches!(rows[thread + 1], DiffRow::Composer));
        assert_eq!(
            rows.iter()
                .filter(|row| matches!(row, DiffRow::Composer))
                .count(),
            1
        );
        assert_eq!(draft.findings[0].observation, "Explain the change");
    }

    #[test]
    fn editing_replaces_a_thread_with_a_prompt_without_losing_the_original() {
        let mut draft = anchored_draft(pecker::domain::DiffSide::New, 2);
        draft.findings.push(finding(draft.anchor.clone()));
        draft.editing_id = draft.findings[0].id;
        let files = [file()];
        let editing = review_rows(&files, false, &draft, true, None, &[]);
        assert!(editing.iter().any(|row| matches!(row, DiffRow::Composer)));
        assert!(!editing.iter().any(|row| matches!(row, DiffRow::Finding(0))));
        let cancelled = review_rows(&files, false, &draft, false, None, &[]);
        assert!(
            cancelled
                .iter()
                .any(|row| matches!(row, DiffRow::Finding(0)))
        );
        assert_eq!(draft.findings.len(), 1);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeStats {
    pub added: usize,
    pub removed: usize,
}

impl ChangeStats {
    pub fn for_patch(patch: &pecker::diff::FilePatch) -> Self {
        let mut stats = Self::default();
        for line in patch.hunks.iter().flat_map(|hunk| &hunk.lines) {
            match line.kind {
                PatchLineKind::Addition => stats.added += 1,
                PatchLineKind::Deletion => stats.removed += 1,
                _ => {}
            }
        }
        stats
    }
    pub fn total(self) -> usize {
        self.added + self.removed
    }
    pub fn blocks(self) -> [i8; 5] {
        let total = self.total();
        let mut blocks = [0; 5];
        if total == 0 {
            return blocks;
        }
        let filled = total.min(5);
        let added = if self.removed == 0 {
            filled
        } else if self.added == 0 {
            0
        } else {
            ((self.added as f32 / total as f32 * filled as f32).round() as usize)
                .clamp(1, filled.saturating_sub(1).max(1))
        };
        for (index, block) in blocks.iter_mut().enumerate().take(filled) {
            *block = if index < added { 1 } else { -1 };
        }
        blocks
    }
    fn add(&mut self, other: Self) {
        self.added += other.added;
        self.removed += other.removed;
    }
}

#[derive(Default)]
struct Directory {
    path: String,
    directories: BTreeMap<String, Directory>,
    files: Vec<usize>,
    stats: ChangeStats,
}

#[derive(Clone)]
pub enum TreeRow {
    Directory {
        path: String,
        label: String,
        depth: usize,
        stats: ChangeStats,
        collapsed: bool,
    },
    File {
        index: usize,
        depth: usize,
    },
}

pub fn file_tree(
    files: &[FileView],
    collapsed: &std::collections::HashSet<String>,
) -> (ChangeStats, Vec<TreeRow>) {
    filtered_file_tree(files, collapsed, &crate::navigation::Filter::default())
}

pub fn filtered_file_tree(
    files: &[FileView],
    collapsed: &std::collections::HashSet<String>,
    filter: &crate::navigation::Filter,
) -> (ChangeStats, Vec<TreeRow>) {
    let mut root = Directory::default();
    for (index, file) in files.iter().enumerate() {
        if !filter.matches(&[&file.diff.file.file.path]) {
            continue;
        }
        let stats = file.presentation.stats;
        let mut node = &mut root;
        node.stats.add(stats);
        let mut path = String::new();
        let components: Vec<_> = file.diff.file.file.path.split('/').collect();
        for component in &components[..components.len().saturating_sub(1)] {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(component);
            node = node
                .directories
                .entry((*component).into())
                .or_insert_with(|| Directory {
                    path: path.clone(),
                    ..Default::default()
                });
            node.stats.add(stats);
        }
        node.files.push(index);
    }
    let mut rows = Vec::new();
    fn visit(
        node: &Directory,
        depth: usize,
        collapsed: &std::collections::HashSet<String>,
        rows: &mut Vec<TreeRow>,
    ) {
        for (name, directory) in &node.directories {
            let mut directory = directory;
            let mut label = name.clone();
            while directory.files.is_empty()
                && directory.directories.len() == 1
                && !collapsed.contains(&directory.path)
            {
                let (name, child) = directory.directories.first_key_value().unwrap();
                label.push('/');
                label.push_str(name);
                directory = child;
            }
            let is_collapsed = collapsed.contains(&directory.path);
            rows.push(TreeRow::Directory {
                path: directory.path.clone(),
                label,
                depth,
                stats: directory.stats,
                collapsed: is_collapsed,
            });
            if !is_collapsed {
                visit(directory, depth + 1, collapsed, rows);
            }
        }
        for &index in &node.files {
            rows.push(TreeRow::File { index, depth });
        }
    }
    if filter.is_empty() {
        visit(&root, 0, collapsed, &mut rows);
    } else {
        visit(&root, 0, &Default::default(), &mut rows);
    }
    (root.stats, rows)
}

pub fn gap_lines(file: &FileView, hunk: usize, above: bool) -> Option<u32> {
    if let Some(total) = file
        .context
        .get(&(hunk, above))
        .and_then(|chunk| chunk.total)
    {
        return Some(total.saturating_sub(file.context[&(hunk, above)].lines.len() as u32));
    }
    let current = &file.diff.patch.hunks[hunk];
    let (old, new) = if above {
        let previous = hunk
            .checked_sub(1)
            .and_then(|index| file.diff.patch.hunks.get(index));
        let old_start = previous.map_or(1, |hunk| hunk.old_start.saturating_add(hunk.old_lines));
        let new_start = previous.map_or(1, |hunk| hunk.new_start.saturating_add(hunk.new_lines));
        (
            current.old_start.saturating_sub(old_start),
            current.new_start.saturating_sub(new_start),
        )
    } else {
        let next = file.diff.patch.hunks.get(hunk + 1)?;
        (
            next.old_start
                .saturating_sub(current.old_start.saturating_add(current.old_lines)),
            next.new_start
                .saturating_sub(current.new_start.saturating_add(current.new_lines)),
        )
    };
    let revealed = file
        .context
        .get(&(hunk, above))
        .map_or(0, |chunk| chunk.lines.len() as u32);
    Some(old.min(new).saturating_sub(revealed))
}

#[cfg(test)]
pub fn word_change(
    hunk: &pecker::diff::Hunk,
    side: pecker::domain::DiffSide,
    number: u32,
) -> Option<std::ops::Range<usize>> {
    let patch = pecker::diff::FilePatch {
        binary: false,
        hunks: vec![hunk.clone()],
    };
    let changes = word_changes(&patch);
    let ranges = changes.get(&(side == pecker::domain::DiffSide::Old, number))?;
    Some(ranges.first()?.start..ranges.last()?.end)
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use pecker::diff::{ChangeStatus, ChangedFile, parse_unified_patch};
    use pecker::domain::{DiffSide, ObjectId};
    use pecker::session::{ChangedFileResponse, FileDiffResponse};

    fn file(path: &str, patch: &str) -> FileView {
        FileView::new(FileDiffResponse {
            file: ChangedFileResponse {
                file: ChangedFile {
                    path: path.into(),
                    previous_path: None,
                    status: ChangeStatus::Modified,
                },
                revision_oid: ObjectId::parse("a".repeat(40)).unwrap(),
            },
            patch: parse_unified_patch(patch).unwrap(),
        })
    }

    #[test]
    fn parallel_preparation_keeps_file_order_and_all_themes_identical() {
        let files: Vec<_> = (0..19).map(|index| {
            file(&format!("src/file-{index}.rs"), &format!(
                "@@ -1,3 +1,3 @@\n /* comment\n  * continued */\n-let café = {index};\n+let coffee = {};\n", index + 1
            ))
        }).collect();
        let parallel = prepare_files(files.iter().map(|file| file.diff.clone()).collect());
        assert_eq!(files.len(), parallel.len());
        for (serial, parallel) in files.iter().zip(parallel) {
            assert_eq!(serial.diff.file.file, parallel.diff.file.file);
            assert_eq!(serial.presentation.stats, parallel.presentation.stats);
            assert_eq!(
                serial.presentation.max_columns,
                parallel.presentation.max_columns
            );
            assert_eq!(
                serial.presentation.lines.len(),
                parallel.presentation.lines.len()
            );
            for (key, serial) in &serial.presentation.lines {
                let parallel = &parallel.presentation.lines[key];
                assert_eq!(serial.text, parallel.text);
                assert_eq!(serial.dark, parallel.dark);
                assert_eq!(serial.ayu, parallel.ayu);
                assert_eq!(serial.light, parallel.light);
            }
        }
        assert!(prepare_files(vec![]).is_empty());
    }

    #[test]
    fn nested_file_tree_rolls_line_totals_up_to_each_directory() {
        let files = [
            file("pkg/venue/a.rs", "@@ -1 +1,2 @@\n-old\n+new\n+extra\n"),
            file("pkg/health/b.rs", "@@ -1 +1 @@\n-before\n+after\n"),
        ];
        let (stats, rows) = file_tree(&files, &Default::default());
        assert_eq!(
            stats,
            ChangeStats {
                added: 3,
                removed: 2
            }
        );
        assert!(
            matches!(&rows[0], TreeRow::Directory { label, stats: ChangeStats { added: 3, removed: 2 }, .. } if label == "pkg")
        );
        assert_eq!(
            rows.iter()
                .filter(|row| matches!(row, TreeRow::File { .. }))
                .count(),
            2
        );
        let collapsed = std::collections::HashSet::from(["pkg".into()]);
        let (_, hidden) = file_tree(&files, &collapsed);
        assert_eq!(hidden.len(), 1);
    }

    #[test]
    fn filtering_reveals_matching_files_without_changing_collapsed_folders() {
        let patch = "@@ -1 +1 @@\n-before\n+after\n";
        let files = [
            file("pkg/venue/health.rs", patch),
            file("pkg/models/health.rs", patch),
            file("pkg/venue/risk.rs", patch),
        ];
        let collapsed = std::collections::HashSet::from(["pkg/venue".into()]);
        let (stats, rows) = filtered_file_tree(
            &files,
            &collapsed,
            &crate::navigation::Filter::new("VENUE health"),
        );
        assert_eq!(
            stats,
            ChangeStats {
                added: 1,
                removed: 1
            }
        );
        assert!(
            matches!(&rows[0], TreeRow::Directory { path, collapsed: false, .. } if path == "pkg/venue")
        );
        assert_eq!(
            rows.iter()
                .filter_map(|row| match row {
                    TreeRow::File { index, .. } => Some(*index),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [0]
        );
        let (_, restored) = file_tree(&files, &collapsed);
        assert!(
            restored
                .iter()
                .any(|row| matches!(row, TreeRow::File { index: 1, .. }))
        );
        assert!(
            !restored
                .iter()
                .any(|row| matches!(row, TreeRow::File { index: 0 | 2, .. }))
        );
        assert!(collapsed.contains("pkg/venue"));
    }

    #[test]
    fn line_statistics_exclude_context_and_change_blocks_preserve_the_signs() {
        let patch =
            parse_unified_patch("@@ -1,2 +1,3 @@\n unchanged\n-old\n+new\n+extra\n").unwrap();
        let stats = ChangeStats::for_patch(&patch);
        assert_eq!(
            stats,
            ChangeStats {
                added: 2,
                removed: 1
            }
        );
        assert_eq!(stats.blocks(), [1, 1, -1, 0, 0]);
        assert_eq!(ChangeStats::default().blocks(), [0; 5]);
    }

    #[test]
    fn word_highlights_preserve_utf8_and_isolate_the_changed_name() {
        let patch = parse_unified_patch("@@ -1 +1 @@\n-let café = 1;\n+let coffee = 1;\n").unwrap();
        let old = word_change(&patch.hunks[0], DiffSide::Old, 1).unwrap();
        let new = word_change(&patch.hunks[0], DiffSide::New, 1).unwrap();
        assert_eq!(&patch.hunks[0].lines[0].content[old], "café");
        assert_eq!(&patch.hunks[0].lines[1].content[new], "coffee");
    }
}

#[cfg(test)]
mod scroll_profile {
    use super::*;
    use pecker::{
        diff::{Hunk, PatchLine, PatchLineKind},
        domain::DiffSide,
    };
    use std::{hint::black_box, time::Instant};

    #[test]
    #[ignore = "manual immutable diff and presentation benchmark; set PECKER_PROFILE_REPO/BASE/HEAD"]
    fn immutable_diff_loading_workload() {
        use pecker::vcs::{ReviewRequest, VcsBackend, git::GitBackend};
        let repository = std::env::var_os("PECKER_PROFILE_REPO")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".."));
        let snapshot = GitBackend
            .snapshot(&ReviewRequest {
                repository: repository.clone(),
                base: std::env::var("PECKER_PROFILE_BASE").unwrap_or_else(|_| "HEAD~1".into()),
                head: std::env::var("PECKER_PROFILE_HEAD").unwrap_or_else(|_| "HEAD".into()),
            })
            .unwrap();
        let started = Instant::now();
        let files = GitBackend
            .diff_files(
                &repository,
                &snapshot.range.merge_base_oid,
                &snapshot.range.tip_oid,
            )
            .unwrap()
            .into_iter()
            .map(|diff| FileDiffResponse {
                file: ChangedFileResponse {
                    file: diff.file,
                    revision_oid: diff.revision_oid,
                },
                patch: diff.patch,
            })
            .collect::<Vec<_>>();
        let git = started.elapsed();
        if let Some(file) = files.first() {
            black_box(FileView::new(file.clone()));
        }
        let serial_files = files.clone();
        let started = Instant::now();
        let serial: Vec<_> = serial_files.into_iter().map(FileView::new).collect();
        let before = started.elapsed();
        let started = Instant::now();
        let parallel = prepare_files(files);
        let after = started.elapsed();
        assert_eq!(serial.len(), parallel.len());
        eprintln!(
            "{} files: Git {git:?}; serial preparation {before:?}; parallel preparation {after:?}",
            serial.len()
        );
        let mut cache = crate::scope_cache::ScopeCache::default();
        eprintln!(
            "estimated scope cache weight: {} KiB",
            crate::scope_cache::estimated_bytes(&parallel) / 1024
        );
        cache.insert(None, parallel);
        let started = Instant::now();
        let restored = cache.take(None);
        let elapsed = started.elapsed();
        if restored.is_some() {
            eprintln!("cached scope restoration {elapsed:?} (before UI row rebuilding)");
        } else {
            eprintln!("scope exceeds the cache budget");
        }
        black_box(restored);
    }

    #[test]
    #[ignore = "manual scrolling workload measurement"]
    fn word_highlight_scrolling_workload() {
        let count = 10_000;
        let mut lines = Vec::new();
        for (kind, side) in [
            (PatchLineKind::Deletion, true),
            (PatchLineKind::Addition, false),
        ] {
            for number in 1..=count {
                lines.push(PatchLine {
                    kind,
                    old_line: side.then_some(number),
                    new_line: (!side).then_some(number),
                    content: format!(
                        "let value_{number} = {};",
                        if side { "before" } else { "after" }
                    ),
                });
            }
        }
        let hunk = Hunk {
            header: String::new(),
            old_start: 1,
            old_lines: count,
            new_start: 1,
            new_lines: count,
            lines,
        };
        let start = Instant::now();
        for _ in 0..20 {
            for number in 500..540 {
                black_box(word_change(black_box(&hunk), DiffSide::New, number));
            }
        }
        eprintln!(
            "highlight workload, 20 frames × 40 visible lines: {:?}",
            start.elapsed()
        );
        let patch = pecker::diff::FilePatch {
            binary: false,
            hunks: vec![hunk],
        };
        let prepare = Instant::now();
        let cached = word_changes(&patch);
        eprintln!("prepare word highlights once: {:?}", prepare.elapsed());
        let start = Instant::now();
        for _ in 0..20 {
            for number in 500..540 {
                black_box(cached.get(black_box(&(false, number))));
            }
        }
        eprintln!(
            "cached workload, 20 frames × 40 visible lines: {:?}",
            start.elapsed()
        );
    }
}

struct WordToken<'a> {
    text: &'a str,
    line: u32,
    range: std::ops::Range<usize>,
}

fn word_tokens<'a>(lines: &[&'a pecker::diff::PatchLine], old: bool) -> Vec<WordToken<'a>> {
    let mut tokens = Vec::new();
    for line in lines {
        if line.kind
            != if old {
                PatchLineKind::Deletion
            } else {
                PatchLineKind::Addition
            }
        {
            continue;
        }
        let Some(number) = (if old { line.old_line } else { line.new_line }) else {
            continue;
        };
        let mut chars = line.content.char_indices().peekable();
        while let Some((start, ch)) = chars.next() {
            if ch.is_whitespace() {
                continue;
            }
            let mut end = start + ch.len_utf8();
            if ch.is_alphanumeric() || ch == '_' {
                while let Some(&(index, next)) = chars.peek() {
                    if !next.is_alphanumeric() && next != '_' {
                        break;
                    }
                    end = index + next.len_utf8();
                    chars.next();
                }
            }
            tokens.push(WordToken {
                text: &line.content[start..end],
                line: number,
                range: start..end,
            });
        }
    }
    tokens
}

// Align whole change blocks so reflow and inserted lines don't shift subsequent matches.
// Ignore whitespace for alignment; line backgrounds still show whitespace-only edits.
pub fn word_changes(
    patch: &pecker::diff::FilePatch,
) -> BTreeMap<(bool, u32), Vec<std::ops::Range<usize>>> {
    const MAX_ALIGNMENT_CELLS: usize = 250_000;
    let mut result: BTreeMap<_, Vec<std::ops::Range<usize>>> = BTreeMap::new();
    for hunk in &patch.hunks {
        let lines: Vec<_> = hunk
            .lines
            .iter()
            .filter(|line| line.kind != PatchLineKind::NoNewlineMarker)
            .collect();
        for block in lines
            .split(|line| !matches!(line.kind, PatchLineKind::Addition | PatchLineKind::Deletion))
        {
            let old = word_tokens(block, true);
            let new = word_tokens(block, false);
            let prefix = old
                .iter()
                .zip(&new)
                .take_while(|(a, b)| a.text == b.text)
                .count();
            let suffix = old[prefix..]
                .iter()
                .rev()
                .zip(new[prefix..].iter().rev())
                .take_while(|(a, b)| a.text == b.text)
                .count();
            let old = &old[prefix..old.len() - suffix];
            let new = &new[prefix..new.len() - suffix];
            let mut old_changed = vec![true; old.len()];
            let mut new_changed = vec![true; new.len()];
            let width = new.len() + 1;
            // Bound quadratic work on generated/minified files, retaining prefix/suffix matches.
            if (old.len() + 1).saturating_mul(width) <= MAX_ALIGNMENT_CELLS {
                let mut lengths = vec![0u32; (old.len() + 1) * width];
                for i in (0..old.len()).rev() {
                    for j in (0..new.len()).rev() {
                        lengths[i * width + j] = if old[i].text == new[j].text {
                            1 + lengths[(i + 1) * width + j + 1]
                        } else {
                            lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
                        };
                    }
                }
                let (mut i, mut j) = (0, 0);
                while i < old.len() && j < new.len() {
                    if old[i].text == new[j].text {
                        old_changed[i] = false;
                        new_changed[j] = false;
                        i += 1;
                        j += 1;
                    } else if lengths[(i + 1) * width + j] >= lengths[i * width + j + 1] {
                        i += 1;
                    } else {
                        j += 1;
                    }
                }
            }
            for (is_old, tokens, changed) in [(true, old, old_changed), (false, new, new_changed)] {
                for (token, changed) in tokens.iter().zip(changed) {
                    if !changed {
                        continue;
                    }
                    let ranges = result.entry((is_old, token.line)).or_default();
                    if let Some(last) = ranges
                        .last_mut()
                        .filter(|range| range.end == token.range.start)
                    {
                        last.end = token.range.end;
                    } else {
                        ranges.push(token.range.clone());
                    }
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod word_change_tests {
    use super::*;
    use pecker::diff::parse_unified_patch;

    fn changed_text(patch: &pecker::diff::FilePatch, old: bool, number: u32) -> Vec<String> {
        let changes = word_changes(patch);
        let line = patch
            .hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .find(|line| if old { line.old_line } else { line.new_line } == Some(number))
            .unwrap();
        changes
            .get(&(old, number))
            .into_iter()
            .flatten()
            .map(|range| line.content[range.clone()].to_owned())
            .collect()
    }

    #[test]
    fn separates_multiple_edits_and_preserves_the_middle_of_the_line() {
        let patch = parse_unified_patch("@@ -1 +1 @@\n-let red = keep(3);\n+let blue = keep(4);\n")
            .unwrap();
        assert_eq!(changed_text(&patch, true, 1), ["red", "3"]);
        assert_eq!(changed_text(&patch, false, 1), ["blue", "4"]);
    }

    #[test]
    fn aligns_tokens_across_joined_and_split_lines() {
        let joined =
            parse_unified_patch("@@ -1,2 +1 @@\n-call(alpha,\n-    beta);\n+call(alpha, gamma);\n")
                .unwrap();
        assert!(changed_text(&joined, true, 1).is_empty());
        assert_eq!(changed_text(&joined, true, 2), ["beta"]);
        assert_eq!(changed_text(&joined, false, 1), ["gamma"]);
        let split =
            parse_unified_patch("@@ -1 +1,2 @@\n-call(alpha, beta);\n+call(alpha,\n+    gamma);\n")
                .unwrap();
        assert!(changed_text(&split, false, 1).is_empty());
        assert_eq!(changed_text(&split, false, 2), ["gamma"]);
    }

    #[test]
    fn inserted_lines_do_not_shift_unchanged_matches() {
        let patch = parse_unified_patch(
            "@@ -1,2 +1,3 @@\n-first();\n-second();\n+inserted();\n+first();\n+second();\n",
        )
        .unwrap();
        assert!(changed_text(&patch, true, 1).is_empty());
        assert!(changed_text(&patch, true, 2).is_empty());
        assert_eq!(changed_text(&patch, false, 1), ["inserted();"]);
        assert!(changed_text(&patch, false, 2).is_empty());
        assert!(changed_text(&patch, false, 3).is_empty());
    }

    #[test]
    fn reflow_and_whitespace_changes_need_no_word_highlights() {
        let patch = parse_unified_patch(
            "@@ -1,2 +1 @@\n-call(alpha,\n-    beta);\n+  call(alpha, beta);\n",
        )
        .unwrap();
        assert!(word_changes(&patch).is_empty());
    }

    #[test]
    fn unicode_ranges_and_missing_final_newlines_keep_alignment() {
        let patch = parse_unified_patch("@@ -1 +1 @@\n-α café keep\n\\ No newline at end of file\n+α coffee keep\n\\ No newline at end of file\n").unwrap();
        assert_eq!(changed_text(&patch, true, 1), ["café"]);
        assert_eq!(changed_text(&patch, false, 1), ["coffee"]);
        let additions = parse_unified_patch("@@ -0,0 +1 @@\n+αβ();\n").unwrap();
        assert_eq!(changed_text(&additions, false, 1), ["αβ();"]);
        let deletions = parse_unified_patch("@@ -1 +0,0 @@\n-αβ();\n").unwrap();
        assert_eq!(changed_text(&deletions, true, 1), ["αβ();"]);
    }

    #[test]
    fn oversized_blocks_bound_alignment_work_but_keep_common_edges() {
        let words = |prefix| {
            (0..600)
                .map(|i| format!("{prefix}{i}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let patch = parse_unified_patch(&format!(
            "@@ -1 +1 @@\n-start {} end\n+start {} end\n",
            words("old"),
            words("new")
        ))
        .unwrap();
        let old = changed_text(&patch, true, 1);
        assert_eq!(old.len(), 600);
        assert_eq!(old[0], "old0");
        assert_eq!(old[599], "old599");
    }
}
