use peeker::domain::{Finding, GitPath, ThreadAuthor, ThreadMessage};
use peeker::rounds::{AgentResolutions, FindingResolution};
use peeker::session::{DraftAnchor, DraftFinding};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub struct Thread {
    pub id: Uuid,
    pub finding: DraftFinding,
    pub origin_tip: String,
    pub messages: Vec<ThreadMessage>,
}

pub fn import_journal(
    threads: &mut BTreeMap<Uuid, Thread>,
    journal: &peeker::rounds::SessionJournal,
) {
    let mut finding_threads = BTreeMap::new();
    for round in &journal.rounds {
        if let Some(receipts) = &round.resolutions {
            for reply in &receipts.findings {
                if let Some(thread) = finding_threads
                    .get(&reply.finding_id)
                    .and_then(|id| threads.get_mut(id))
                {
                    thread.import_reply(receipts, reply);
                }
            }
        }
        if let Some(result) = round
            .result
            .as_ref()
            .filter(|result| result.decision == peeker::domain::Decision::Submit)
        {
            for finding in &result.findings {
                let thread = Thread::from_result(finding, result.range.tip_oid.as_str().into());
                finding_threads.insert(finding.id, thread.id);
                threads
                    .entry(thread.id)
                    .and_modify(|saved| saved.merge(&thread))
                    .or_insert(thread);
            }
        }
    }
}

impl Thread {
    pub fn new(mut finding: DraftFinding, tip: String) -> Self {
        let id = finding
            .thread_id
            .or(finding.id)
            .unwrap_or_else(Uuid::now_v7);
        finding.thread_id = Some(id);
        let messages = if finding.conversation.is_empty() {
            vec![ThreadMessage {
                id,
                author: ThreadAuthor::Reviewer,
                body: finding.observation.clone(),
                source: None,
                resolved: None,
            }]
        } else {
            finding.conversation.clone()
        };
        finding.conversation.clear();
        let mut thread = Self {
            id,
            finding,
            origin_tip: tip,
            messages,
        };
        thread.normalize_replies();
        thread
    }

    pub fn from_result(finding: &Finding, tip: String) -> Self {
        Self::new(
            DraftFinding {
                id: Some(finding.id),
                thread_id: finding.thread_id,
                conversation: finding.conversation.clone(),
                intent: finding.intent,
                category: finding.category,
                title: finding.title.clone(),
                observation: finding.observation.clone(),
                requested_change: finding.requested_change.clone(),
                anchor: finding.anchor.as_ref().and_then(|anchor| {
                    let path = match anchor
                        .file
                        .new_path
                        .as_ref()
                        .or(anchor.file.old_path.as_ref())?
                    {
                        GitPath::Utf8(path) => path.clone(),
                        _ => return None,
                    };
                    Some(DraftAnchor {
                        path,
                        side: anchor.side,
                        start_line: anchor.start_line,
                        end_line: anchor.end_line,
                        hunk_header: anchor.hunk_header.clone(),
                        commit_oid: anchor.origin_commit_oid.as_ref().map(ToString::to_string),
                    })
                }),
                acceptance_criteria: finding.acceptance_criteria.clone(),
                evidence: finding.evidence.clone(),
            },
            tip,
        )
    }

    pub fn resolved(&self) -> bool {
        self.messages
            .iter()
            .rev()
            .find_map(|message| message.resolved)
            .unwrap_or(false)
    }

    pub fn reply(&mut self, body: String) {
        self.messages.push(ThreadMessage {
            id: Uuid::now_v7(),
            author: ThreadAuthor::Reviewer,
            body,
            source: None,
            resolved: None,
        });
    }

    pub fn set_resolved(&mut self, resolved: bool) {
        self.messages.push(ThreadMessage {
            id: Uuid::now_v7(),
            author: ThreadAuthor::System,
            body: if resolved {
                "Thread resolved"
            } else {
                "Thread reopened"
            }
            .into(),
            source: None,
            resolved: Some(resolved),
        });
    }

    pub fn import_reply(&mut self, receipts: &AgentResolutions, response: &FindingResolution) {
        let body = response.explanation.trim().to_owned();
        let source = format!(
            "reply:{:x}",
            Sha256::digest(
                serde_json::to_vec(&(
                    receipts.source_review_id,
                    &receipts.proposed_snapshot.tip_oid,
                    response.finding_id,
                    &body,
                ))
                .expect("serializable reply")
            )
        );
        let legacy_source = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&(
                    receipts.source_review_id,
                    &receipts.proposed_snapshot.tip_oid,
                    response,
                ))
                .expect("serializable receipt")
            )
        );
        if let Some(message) = self.messages.iter_mut().find(|message| {
            message.author == ThreadAuthor::Agent
                && message
                    .source
                    .as_ref()
                    .is_some_and(|saved| saved == &source || saved == &legacy_source)
        }) {
            message.body = body;
            message.source = Some(source);
            return;
        }
        self.messages.push(ThreadMessage {
            id: Uuid::now_v7(),
            author: ThreadAuthor::Agent,
            body,
            source: Some(source),
            resolved: None,
        });
    }

    pub fn normalize_replies(&mut self) {
        for message in &mut self.messages {
            // Earlier native releases appended this generated receipt trailer to AI replies.
            // Its evidence remains in the journal's Round details.
            let legacy = message.author == ThreadAuthor::Agent
                && message.source.as_ref().is_some_and(|source| {
                    source.len() == 64 && source.bytes().all(|byte| byte.is_ascii_hexdigit())
                });
            if legacy {
                let boundary = ["FixProposed", "Answered", "CannotFix", "Disputed"]
                    .into_iter()
                    .filter_map(|status| message.body.find(&format!("\n\n{status} · ")))
                    .min();
                if let Some(boundary) = boundary {
                    message.body.truncate(boundary);
                }
            }
        }
    }

    pub fn merge(&mut self, other: &Self) {
        let mut ids = HashMap::new();
        let mut sources: HashMap<String, BTreeSet<usize>> = HashMap::new();
        for (index, message) in self.messages.iter().enumerate() {
            ids.entry(message.id).or_insert(index);
            if let Some(source) = &message.source {
                sources.entry(source.clone()).or_default().insert(index);
            }
        }
        for message in &other.messages {
            let by_id = ids.get(&message.id).copied();
            let by_source = message
                .source
                .as_ref()
                .and_then(|source| sources.get(source))
                .and_then(BTreeSet::first)
                .copied();
            // Preserve the original first matching message when ID and source name different entries.
            let index = match (by_id, by_source) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            if let Some(index) = index {
                let saved = &mut self.messages[index];
                if saved.author == ThreadAuthor::Agent
                    && message.author == ThreadAuthor::Agent
                    && message.source.is_some()
                    && (message
                        .source
                        .as_ref()
                        .is_some_and(|source| source.starts_with("reply:"))
                        || !saved
                            .source
                            .as_ref()
                            .is_some_and(|source| source.starts_with("reply:")))
                {
                    let previous_source = saved.source.clone();
                    saved.body = message.body.clone();
                    saved.source = message.source.clone();
                    if previous_source != saved.source {
                        if let Some(previous) = previous_source
                            && let Some(positions) = sources.get_mut(&previous)
                        {
                            positions.remove(&index);
                            if positions.is_empty() {
                                sources.remove(&previous);
                            }
                        }
                        sources
                            .entry(message.source.as_ref().unwrap().clone())
                            .or_default()
                            .insert(index);
                    }
                }
            } else {
                let index = self.messages.len();
                ids.entry(message.id).or_insert(index);
                if let Some(source) = &message.source {
                    sources.entry(source.clone()).or_default().insert(index);
                }
                self.messages.push(message.clone());
            }
        }
        self.messages.sort_by_key(|message| message.id);
        self.normalize_replies();
    }

    pub fn projection(&self, tip: &str) -> DraftFinding {
        let mut finding = self.finding.clone();
        finding.id = Some(Uuid::now_v7());
        finding.thread_id = Some(self.id);
        if self.origin_tip != tip {
            finding.anchor = None;
        }
        finding
    }

    pub fn payload(&self, mut finding: DraftFinding) -> DraftFinding {
        finding.thread_id = Some(self.id);
        finding.conversation = self.messages.clone();
        if let Some(latest) = self
            .messages
            .iter()
            .rev()
            .find(|message| message.author == ThreadAuthor::Reviewer)
        {
            finding.requested_change = latest.body.clone();
        }
        finding
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Store;
    use peeker::domain::{ObjectId, ReviewResult};
    use peeker::rounds::{ProposedSnapshot, ResolutionDisposition, ReviewRound, SessionJournal};
    use peeker::vcs::Snapshot;

    fn fixture() -> (Snapshot, ReviewResult) {
        let result: ReviewResult =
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

    #[test]
    #[ignore = "manual conversation reopening and merge benchmark"]
    fn conversation_round_two_workload() {
        use std::{hint::black_box, time::Instant};
        let directory = tempfile::tempdir().unwrap();
        let (snapshot, result) = fixture();
        let store = Store::at(directory.path().into(), &snapshot, "profile");
        for _ in 0..100 {
            let mut finding = result.findings[0].clone();
            finding.id = Uuid::now_v7();
            finding.thread_id = Some(finding.id);
            finding.conversation.clear();
            let mut thread = Thread::from_result(&finding, snapshot.range.tip_oid.as_str().into());
            for i in 0..20 {
                thread.reply(format!("review reply {i}"));
            }
            store.save_thread(&thread).unwrap();
        }
        let started = Instant::now();
        for thread in store.threads().unwrap() {
            black_box(store.save_thread(&thread).unwrap());
        }
        eprintln!("reopen 100 conversations: {:?}", started.elapsed());
        let mut thread = store.threads().unwrap().pop().unwrap();
        for i in 0..3000 {
            thread.reply(format!("extended history {i}"));
        }
        store.save_thread(&thread).unwrap();
        let started = Instant::now();
        black_box(store.save_thread(&thread).unwrap());
        eprintln!(
            "resave unchanged 3,021-message conversation: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn unchanged_conversations_keep_the_existing_file_and_new_replies_are_durable() {
        let directory = tempfile::tempdir().unwrap();
        let (snapshot, result) = fixture();
        let store = Store::at(directory.path().into(), &snapshot, "feature");
        let original =
            Thread::from_result(&result.findings[0], snapshot.range.tip_oid.as_str().into());
        let saved = store.save_thread(&original).unwrap();
        let folder = std::fs::read_dir(directory.path().join("threads"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let path = folder.join(format!("{}.json", saved.id));
        let before = std::fs::metadata(&path).unwrap();
        store.save_thread(&saved).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(before.ino(), std::fs::metadata(&path).unwrap().ino());
        }
        assert_eq!(
            before.modified().unwrap(),
            std::fs::metadata(&path).unwrap().modified().unwrap()
        );
        let mut reply = saved;
        reply.reply("A new durable reply".into());
        store.save_thread(&reply).unwrap();
        assert_eq!(
            store.threads().unwrap()[0].messages.last().unwrap().body,
            "A new durable reply"
        );
    }

    #[test]
    fn indexed_merges_preserve_first_match_and_legacy_source_changes() {
        let (snapshot, result) = fixture();
        let mut saved =
            Thread::from_result(&result.findings[0], snapshot.range.tip_oid.as_str().into());
        let agent = |id, source: &str, body: &str| ThreadMessage {
            id: Uuid::from_u128(id),
            author: ThreadAuthor::Agent,
            body: body.into(),
            source: Some(source.into()),
            resolved: None,
        };
        saved.messages = vec![
            agent(2, "legacy", "A"),
            agent(4, "reply:two", "B"),
            agent(6, "legacy", "C"),
        ];
        let mut incoming = saved.clone();
        incoming.messages = vec![
            agent(4, "legacy", "first"),
            agent(2, "reply:new", "upgraded"),
            agent(10, "legacy", "second legacy"),
            agent(4, "reply:new", "stable"),
        ];
        saved.merge(&incoming);
        assert_eq!(
            saved
                .messages
                .iter()
                .map(|message| message.id.as_u128())
                .collect::<Vec<_>>(),
            [2, 4, 6]
        );
        assert_eq!(
            saved
                .messages
                .iter()
                .map(|message| message.body.as_str())
                .collect::<Vec<_>>(),
            ["stable", "B", "second legacy"]
        );
        assert_eq!(saved.messages[0].source.as_deref(), Some("reply:new"));
    }

    #[test]
    fn conversations_survive_new_revisions_and_preserve_concurrent_replies() {
        let directory = tempfile::tempdir().unwrap();
        let (snapshot, result) = fixture();
        let original =
            Thread::from_result(&result.findings[0], snapshot.range.tip_oid.as_str().into());
        let store = Store::at(directory.path().into(), &snapshot, "feature");
        store.save_thread(&original).unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        std::thread::scope(|scope| {
            for text in [
                "Keep cancellation immediate",
                "Also test a closed connection",
            ] {
                let mut thread = original.clone();
                let snapshot = snapshot.clone();
                let directory = directory.path();
                let barrier = barrier.clone();
                scope.spawn(move || {
                    thread.reply(text.into());
                    barrier.wait();
                    Store::at(directory.into(), &snapshot, "feature")
                        .save_thread(&thread)
                        .unwrap();
                });
            }
        });
        let mut next = snapshot.clone();
        next.range.tip_oid = ObjectId::parse("f".repeat(40)).unwrap();
        let next_store = Store::at(directory.path().into(), &next, "feature");
        let mut saved = next_store.threads().unwrap().pop().unwrap();
        assert_eq!(saved.messages.len(), 3);
        assert!(
            saved
                .messages
                .iter()
                .any(|message| message.body == "Keep cancellation immediate")
        );
        assert!(
            saved
                .messages
                .iter()
                .any(|message| message.body == "Also test a closed connection")
        );
        assert!(
            saved
                .projection(next.range.tip_oid.as_str())
                .anchor
                .is_none()
        );
        assert!(
            saved.finding.anchor.is_some(),
            "the original location remains in history"
        );
        saved.set_resolved(true);
        next_store.save_thread(&saved).unwrap();
        assert!(store.threads().unwrap()[0].resolved());
        let mut stale_reply = original.clone();
        stale_reply.reply("A reply from an older window".into());
        assert!(store.save_thread(&stale_reply).is_err());
        assert!(
            Store::at(directory.path().into(), &next, "other-branch")
                .threads()
                .unwrap()
                .is_empty()
        );
        next.repository.worktree = "/another/repository".into();
        assert!(
            Store::at(directory.path().into(), &next, "feature")
                .threads()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn agent_receipts_append_once_and_only_the_reviewer_resolves() {
        let (snapshot, result) = fixture();
        let reply = FindingResolution {
            finding_id: result.findings[0].id,
            disposition: ResolutionDisposition::FixProposed,
            explanation: "Cancellation now returns without retrying.".into(),
            changed_paths: vec![],
            commit_oids: vec![],
            checks: vec![],
            addressed_criteria: vec![],
            unresolved_criteria: vec![],
            next_action: "Verify the new cancellation path.".into(),
        };
        let receipts = AgentResolutions {
            schema_version: 1,
            session_id: Uuid::now_v7(),
            source_review_id: result.review_id,
            agent: "coding agent".into(),
            proposed_snapshot: ProposedSnapshot::new(&snapshot, "feature"),
            findings: vec![reply],
        };
        let journal = SessionJournal {
            schema_version: 1,
            session_id: receipts.session_id,
            revision: 2,
            rounds: vec![
                ReviewRound {
                    review_id: result.review_id,
                    number: 1,
                    source_review_id: None,
                    snapshot: snapshot.clone(),
                    branch_identity: "feature".into(),
                    resolutions: None,
                    result: Some(result.clone()),
                },
                ReviewRound {
                    review_id: Uuid::now_v7(),
                    number: 2,
                    source_review_id: Some(result.review_id),
                    snapshot: snapshot.clone(),
                    branch_identity: "feature".into(),
                    resolutions: Some(receipts),
                    result: None,
                },
            ],
        };
        let mut threads = BTreeMap::new();
        import_journal(&mut threads, &journal);
        import_journal(&mut threads, &journal);
        let id = result.findings[0].id;
        let thread = threads.get_mut(&id).unwrap();
        assert_eq!(thread.messages.len(), 2);
        assert_eq!(thread.messages[1].author, ThreadAuthor::Agent);
        assert_eq!(
            thread.messages[1].body,
            "Cancellation now returns without retrying."
        );
        assert!(
            !thread.resolved(),
            "a proposed fix is not reviewer approval"
        );
        thread.set_resolved(true);
        import_journal(&mut threads, &journal);
        assert!(threads[&id].resolved());
        let payload =
            threads[&id].payload(threads[&id].projection(snapshot.range.tip_oid.as_str()));
        assert_eq!(payload.thread_id, Some(id));
        assert_ne!(
            payload.id,
            Some(id),
            "each review keeps a distinct finding ID"
        );
        assert_eq!(payload.conversation.len(), 3);
    }

    #[test]
    fn legacy_generated_bulk_is_removed_without_touching_explicit_or_reviewer_text() {
        let (snapshot, result) = fixture();
        let mut thread =
            Thread::from_result(&result.findings[0], snapshot.range.tip_oid.as_str().into());
        let bulk = "Direct answer.\n\nFixProposed · coding agent\n\ncargo test · exit 0\n// implementation comments and logs\n\nNext: review";
        thread.messages.push(ThreadMessage {
            id: Uuid::now_v7(),
            author: ThreadAuthor::Agent,
            body: bulk.into(),
            source: Some("ab".repeat(32)),
            resolved: None,
        });
        thread.messages.push(ThreadMessage {
            id: Uuid::now_v7(),
            author: ThreadAuthor::Reviewer,
            body: bulk.into(),
            source: None,
            resolved: None,
        });
        thread.messages.push(ThreadMessage {
            id: Uuid::now_v7(),
            author: ThreadAuthor::Agent,
            body: bulk.into(),
            source: Some("reply:explicit".into()),
            resolved: None,
        });
        let stale = thread.clone();
        thread.normalize_replies();
        thread.merge(&stale);
        assert_eq!(thread.messages[1].body, "Direct answer.");
        assert_eq!(thread.messages[2].body, bulk);
        assert_eq!(thread.messages[3].body, bulk);
        assert_eq!(thread.messages.len(), 4);
    }

    use std::sync::Arc;
}
