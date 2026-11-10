use std::path::Path;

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
