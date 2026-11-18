use std::{ops::Range, path::Path};

use peeker::{
    domain::VcsSnapshot,
    vcs::{CommitSummary, Snapshot},
};

#[derive(Clone, Default)]
pub struct Filter {
    terms: Vec<String>,
}

impl Filter {
    pub fn new(value: &str) -> Self {
        Self {
            terms: value.split_whitespace().map(str::to_lowercase).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn matches(&self, fields: &[&str]) -> bool {
        if self.is_empty() {
            return true;
        }
        let text = fields.join("\n").to_lowercase();
        self.terms.iter().all(|term| text.contains(term))
    }

    pub fn matches_commit(&self, commit: &CommitSummary) -> bool {
        self.matches(&[
            &commit.subject,
            commit.oid.as_str(),
            &commit.author_name,
            &commit.author_email,
            commit.gitbutler_change_id.as_deref().unwrap_or_default(),
        ])
    }

    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        if self.is_empty() {
            return Vec::new();
        }
        let folded = text.to_lowercase();
        let mut original = Vec::new();
        for (start, ch) in text.char_indices() {
            for lower in ch.to_lowercase() {
                original.extend(std::iter::repeat_n(
                    start..start + ch.len_utf8(),
                    lower.len_utf8(),
                ));
            }
        }
        let mut found = Vec::new();
        for term in &self.terms {
            for (start, _) in folded.match_indices(term) {
                found.push(original[start].start..original[start + term.len() - 1].end);
            }
        }
        found.sort_by_key(|range| range.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for range in found {
            if let Some(last) = merged.last_mut().filter(|last| last.end >= range.start) {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        merged
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guide {
    Line,
    Last,
    Blank,
}

pub fn tree_guides(depths: &[usize]) -> Vec<Vec<Guide>> {
    let mut followed = Vec::new();
    let mut rows = Vec::with_capacity(depths.len());
    for &depth in depths.iter().rev() {
        rows.push(
            (0..depth)
                .map(|level| {
                    if followed.get(level + 1).copied().unwrap_or(false) {
                        Guide::Line
                    } else if level + 1 == depth {
                        Guide::Last
                    } else {
                        Guide::Blank
                    }
                })
                .collect(),
        );
        followed.resize(depth + 1, false);
        followed[depth] = true;
    }
    rows.reverse();
    rows
}

pub fn repository_name(snapshot: &Snapshot) -> String {
    Path::new(&snapshot.repository.worktree)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Repository")
        .to_owned()
}

pub fn branch_name(snapshot: &Snapshot) -> String {
    match &snapshot.vcs {
        VcsSnapshot::GitButler { branch_name, .. } => branch_name.clone(),
        VcsSnapshot::Git => snapshot.range.head_ref.clone(),
    }
}

#[derive(Clone)]
pub enum CrumbTarget {
    AllCommits,
    Commit(String),
    File(usize),
}

pub struct Crumb {
    pub label: String,
    pub tooltip: String,
    pub target: CrumbTarget,
}

pub fn breadcrumbs(
    snapshot: &Snapshot,
    scope: Option<&str>,
    file: Option<(usize, &str)>,
) -> Vec<Crumb> {
    let branch = branch_name(snapshot);
    let mut crumbs = vec![
        Crumb {
            label: repository_name(snapshot),
            tooltip: snapshot.repository.worktree.clone(),
            target: CrumbTarget::AllCommits,
        },
        Crumb {
            label: "Main worktree".into(),
            tooltip: "Review all commits in this worktree".into(),
            target: CrumbTarget::AllCommits,
        },
        Crumb {
            label: branch.clone(),
            tooltip: format!("Combined diff · {branch}"),
            target: CrumbTarget::AllCommits,
        },
    ];
    if let Some(oid) = scope {
        let title = snapshot
            .commits
            .iter()
            .find(|commit| commit.oid.as_str() == oid)
            .map(|commit| commit.subject.as_str())
            .unwrap_or(oid);
        crumbs.push(Crumb {
            label: oid.chars().take(8).collect(),
            tooltip: format!("{title} · {oid}"),
            target: CrumbTarget::Commit(oid.into()),
        });
    }
    if let Some((index, path)) = file {
        crumbs.push(Crumb {
            label: Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(path)
                .into(),
            tooltip: path.into(),
            target: CrumbTarget::File(index),
        });
    }
    crumbs
}

#[cfg(test)]
mod tests {
    use super::*;
    use peeker::domain::{ObjectId, ReviewResult};

    fn commit() -> CommitSummary {
        CommitSummary {
            oid: ObjectId::parse("b".repeat(40)).unwrap(),
            gitbutler_change_id: Some("stable-change-id".into()),
            parent_oids: vec![],
            author_name: "Älice".into(),
            author_email: "alice@example.com".into(),
            authored_at: "2026-11-10T12:00:00Z".into(),
            subject: "Retry cancellation safely".into(),
        }
    }

    #[test]
    fn filter_matches_case_insensitive_terms_across_commit_metadata() {
        let commit = commit();
        for text in [
            "  ÄLICE RETRY ",
            "BBBB",
            "STABLE-change",
            "alice@example.com cancellation",
        ] {
            assert!(Filter::new(text).matches_commit(&commit), "{text}");
        }
        assert!(!Filter::new("retry missing").matches_commit(&commit));
        assert!(Filter::new("  ").matches(&[]));
    }

    #[test]
    fn highlights_preserve_unicode_byte_ranges_and_merge_overlaps() {
        assert_eq!(
            Filter::new("ÄLICE rs").ranges("Älice/Älice.rs"),
            [0..6, 7..13, 14..16]
        );
        assert_eq!(Filter::new("i").ranges("İ.rs"), [0..2]);
        assert_eq!(Filter::new("ος").ranges("ΟΣ/file.rs"), [0..4]);
        assert_eq!(Filter::new("heal health").ranges("health.rs"), [0..6]);
        assert!(Filter::default().ranges("health.rs").is_empty());
    }

    #[test]
    fn guides_end_at_the_last_sibling_and_skip_finished_ancestors() {
        use Guide::*;
        assert_eq!(
            tree_guides(&[0, 1, 2, 2, 1, 2, 0]),
            vec![
                vec![],
                vec![Line],
                vec![Line, Line],
                vec![Line, Last],
                vec![Last],
                vec![Blank, Last],
                vec![],
            ]
        );
    }

    #[test]
    fn crumbs_track_scope_and_preserve_the_selected_files_identity() {
        let result: ReviewResult =
            serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                .unwrap();
        let snapshot = Snapshot {
            repository: result.repository,
            vcs: result.vcs,
            range: result.range,
            commits: vec![commit()],
            warnings: vec![],
        };
        let all = breadcrumbs(&snapshot, None, Some((7, "src/venue/health_test.go")));
        assert_eq!(
            all.iter()
                .map(|crumb| crumb.label.as_str())
                .collect::<Vec<_>>(),
            [
                "peeker",
                "Main worktree",
                "feature/retry-policy",
                "health_test.go"
            ]
        );
        assert!(matches!(all[2].target, CrumbTarget::AllCommits));
        assert!(matches!(all[3].target, CrumbTarget::File(7)));
        assert_eq!(all[3].tooltip, "src/venue/health_test.go");
        let selected = breadcrumbs(&snapshot, Some(snapshot.commits[0].oid.as_str()), None);
        assert_eq!(selected[3].label, "bbbbbbbb");
        assert!(selected[3].tooltip.contains("Retry cancellation safely"));
        assert!(
            matches!(&selected[3].target, CrumbTarget::Commit(oid) if oid == snapshot.commits[0].oid.as_str())
        );
    }
}
