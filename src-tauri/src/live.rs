use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use peeker::domain::Finding;
use peeker::vcs::Snapshot;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use uuid::Uuid;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_EVENT_BYTES: usize = 1024 * 1024;
const EVENTS_FILE: &str = "events.ndjson";
const AGENT_INBOX_FILE: &str = "agent-inbox.ndjson";

#[derive(Debug, Error)]
pub enum LiveSessionError {
    #[error("live-session I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("live-session event is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("live-session event exceeds the {MAX_EVENT_BYTES}-byte limit")]
    EventTooLarge,
    #[error("live-session protocol version {0} is unsupported")]
    UnsupportedVersion(u32),
    #[error("live-session event belongs to session {actual}, expected {expected}")]
    WrongSession { expected: Uuid, actual: Uuid },
    #[error("agent event type {0:?} is not allowed")]
    InvalidAgentEvent(String),
}

pub type Result<T> = std::result::Result<T, LiveSessionError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveEvent {
    pub protocol_version: u32,
    pub session_id: Uuid,
    pub seq: u64,
    pub event_id: Uuid,
    pub created_at_ms: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub reply_to: Option<Uuid>,
    pub payload: Value,
}

impl LiveEvent {
    pub fn is_for_agent(&self) -> bool {
        self.kind.starts_with("human.")
            || self.kind.starts_with("snapshot.")
            || (self.kind.starts_with("session.") && self.kind != "session.started")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentInboxEvent {
    pub protocol_version: u32,
    pub session_id: Uuid,
    pub event_id: Uuid,
    #[serde(rename = "type")]
    pub kind: String,
    pub reply_to: Option<Uuid>,
    pub payload: Value,
}

pub struct LiveSession {
    session_id: Uuid,
    directory: PathBuf,
    events: Vec<LiveEvent>,
    inbox_event_ids: HashSet<Uuid>,
    inbox_offset: u64,
    sent_findings: Vec<Finding>,
    next_seq: u64,
}

impl LiveSession {
    pub fn create(directory: PathBuf, session_id: Uuid, snapshot: &Snapshot) -> Result<Self> {
        create_private_directory(&directory)?;
        ensure_private_file(&directory.join(EVENTS_FILE))?;
        ensure_private_file(&directory.join(AGENT_INBOX_FILE))?;
        let existing = read_events(&directory)?;
        let next_seq = existing.last().map_or(1, |event| event.seq + 1);
        let inbox_event_ids = existing
            .iter()
            .filter(|event| event.kind.starts_with("agent."))
            .map(|event| event.event_id)
            .collect();
        let mut session = Self {
            session_id,
            directory,
            events: existing,
            inbox_event_ids,
            inbox_offset: 0,
            sent_findings: Vec::new(),
            next_seq,
        };
        if session.events.is_empty() {
            session.append(
                "session.started",
                None,
                json!({
                    "repository": snapshot.repository,
                    "vcs": snapshot.vcs,
                    "range": snapshot.range,
                    "commits": snapshot.commits,
                }),
            )?;
        }
        Ok(session)
    }

    pub fn session_id(&self) -> Uuid {
        self.session_id
    }

    pub fn events(&mut self) -> Result<Vec<LiveEvent>> {
        self.ingest_agent_inbox()?;
        Ok(self.events.clone())
    }

    pub fn append_human(
        &mut self,
        kind: &str,
        reply_to: Option<Uuid>,
        payload: Value,
    ) -> Result<LiveEvent> {
        debug_assert!(kind.starts_with("human.") || kind.starts_with("session."));
        self.ingest_agent_inbox()?;
        self.append(kind, reply_to, payload)
    }

    pub fn remember_sent_findings(&mut self, findings: &[Finding]) {
        self.sent_findings.extend_from_slice(findings);
    }

    pub fn sent_findings(&self) -> &[Finding] {
        &self.sent_findings
    }

    pub fn append_terminal(&mut self, kind: &str, payload: Value) -> Result<LiveEvent> {
        self.ingest_agent_inbox()?;
        self.append(kind, None, payload)
    }

    fn ingest_agent_inbox(&mut self) -> Result<()> {
        let path = self.directory.join(AGENT_INBOX_FILE);
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(self.inbox_offset))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;

        for framed_line in bytes
            .split_inclusive(|byte| *byte == b'\n')
            .filter(|line| line.ends_with(b"\n"))
        {
            let framed_len = framed_line.len() as u64;
            let line = &framed_line[..framed_line.len() - 1];
            if line.len() > MAX_EVENT_BYTES {
                self.inbox_offset += framed_len;
                return Err(LiveSessionError::EventTooLarge);
            }
            if line.is_empty() {
                self.inbox_offset += framed_len;
                continue;
            }
            let inbound: AgentInboxEvent = match serde_json::from_slice(line) {
                Ok(inbound) => inbound,
                Err(error) => {
                    self.inbox_offset += framed_len;
                    return Err(error.into());
                }
            };
            if let Err(error) = self.validate_agent_event(&inbound) {
                self.inbox_offset += framed_len;
                return Err(error);
            }
            if !self.inbox_event_ids.contains(&inbound.event_id) {
                self.append_with_id(
                    inbound.event_id,
                    &inbound.kind,
                    inbound.reply_to,
                    inbound.payload,
                )?;
                self.inbox_event_ids.insert(inbound.event_id);
            }
            self.inbox_offset += framed_len;
        }
        Ok(())
    }

    fn validate_agent_event(&self, event: &AgentInboxEvent) -> Result<()> {
        if event.protocol_version != PROTOCOL_VERSION {
            return Err(LiveSessionError::UnsupportedVersion(event.protocol_version));
        }
        if event.session_id != self.session_id {
            return Err(LiveSessionError::WrongSession {
                expected: self.session_id,
                actual: event.session_id,
            });
        }
        if !matches!(
            event.kind.as_str(),
            "agent.acknowledged"
                | "agent.plan.proposed"
                | "agent.question.asked"
                | "agent.message.sent"
                | "agent.progress.updated"
                | "agent.changes.ready"
                | "agent.failed"
        ) {
            return Err(LiveSessionError::InvalidAgentEvent(event.kind.clone()));
        }
        Ok(())
    }

    fn append(&mut self, kind: &str, reply_to: Option<Uuid>, payload: Value) -> Result<LiveEvent> {
        self.append_with_id(Uuid::now_v7(), kind, reply_to, payload)
    }

    fn append_with_id(
        &mut self,
        event_id: Uuid,
        kind: &str,
        reply_to: Option<Uuid>,
        payload: Value,
    ) -> Result<LiveEvent> {
        let event = LiveEvent {
            protocol_version: PROTOCOL_VERSION,
            session_id: self.session_id,
            seq: self.next_seq,
            event_id,
            created_at_ms: now_ms(),
            kind: kind.to_owned(),
            reply_to,
            payload,
        };
        append_json_line(&self.directory.join(EVENTS_FILE), &event)?;
        self.next_seq += 1;
        self.events.push(event.clone());
        Ok(event)
    }
}

pub fn read_events(directory: &Path) -> Result<Vec<LiveEvent>> {
    let path = directory.join(EVENTS_FILE);
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    complete_lines(&bytes)
        .map(|line| {
            if line.len() > MAX_EVENT_BYTES {
                Err(LiveSessionError::EventTooLarge)
            } else {
                Ok(serde_json::from_slice(line)?)
            }
        })
        .collect()
}

pub fn append_agent_event(directory: &Path, event: &AgentInboxEvent) -> Result<()> {
    if event.protocol_version != PROTOCOL_VERSION {
        return Err(LiveSessionError::UnsupportedVersion(event.protocol_version));
    }
    append_json_line(&directory.join(AGENT_INBOX_FILE), event)
}

fn append_json_line(path: &Path, value: &impl Serialize) -> Result<()> {
    let serialized = serde_json::to_vec(value)?;
    if serialized.len() > MAX_EVENT_BYTES {
        return Err(LiveSessionError::EventTooLarge);
    }
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    set_private_file_permissions(&file)?;
    recover_incomplete_tail(&mut file)?;
    file.seek(SeekFrom::End(0))?;
    file.write_all(&serialized)?;
    file.write_all(b"\n")?;
    file.sync_data()?;
    Ok(())
}

fn recover_incomplete_tail(file: &mut File) -> io::Result<()> {
    let length = file.metadata()?.len();
    if length == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0_u8; 1];
    file.read_exact(&mut last)?;
    if last[0] == b'\n' {
        return Ok(());
    }

    const SEARCH_CHUNK_BYTES: u64 = 8 * 1024;
    let mut end = length;
    while end > 0 {
        let start = end.saturating_sub(SEARCH_CHUNK_BYTES);
        let mut chunk = vec![0; (end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut chunk)?;
        if let Some(index) = chunk.iter().rposition(|byte| *byte == b'\n') {
            file.set_len(start + index as u64 + 1)?;
            return Ok(());
        }
        end = start;
    }
    file.set_len(0)?;
    Ok(())
}

fn complete_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| line.ends_with(b"\n"))
        .map(|line| &line[..line.len() - 1])
        .filter(|line| !line.is_empty())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn create_private_directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn ensure_private_file(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    set_private_file_permissions(&file)
}

fn set_private_file_permissions(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use peeker::domain::{ObjectFormat, ObjectId, RepositorySnapshot, RevisionRange, VcsSnapshot};

    fn snapshot() -> Snapshot {
        let oid = ObjectId::parse("1".repeat(40)).unwrap();
        Snapshot {
            repository: RepositorySnapshot {
                worktree: "/tmp/demo".to_owned(),
                object_format: ObjectFormat::Sha1,
            },
            vcs: VcsSnapshot::Git,
            range: RevisionRange {
                base_ref: "main".to_owned(),
                base_oid: oid.clone(),
                head_ref: "HEAD".to_owned(),
                tip_oid: oid.clone(),
                merge_base_oid: oid,
            },
            commits: Vec::new(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn startup_metadata_does_not_satisfy_agent_polls() {
        let event = |kind: &str| LiveEvent {
            protocol_version: PROTOCOL_VERSION,
            session_id: Uuid::now_v7(),
            seq: 1,
            event_id: Uuid::now_v7(),
            created_at_ms: 0,
            kind: kind.to_owned(),
            reply_to: None,
            payload: json!({}),
        };

        assert!(!event("session.started").is_for_agent());
        assert!(event("human.message.sent").is_for_agent());
        assert!(event("session.finished").is_for_agent());
    }

    #[test]
    fn journals_human_and_agent_events_in_one_sequence() {
        let directory = tempfile::tempdir().unwrap();
        let session_id = Uuid::now_v7();
        let mut session =
            LiveSession::create(directory.path().join("session"), session_id, &snapshot()).unwrap();
        session
            .append_human("human.message.sent", None, json!({ "text": "fix it" }))
            .unwrap();
        append_agent_event(
            &directory.path().join("session"),
            &AgentInboxEvent {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                event_id: Uuid::now_v7(),
                kind: "agent.acknowledged".to_owned(),
                reply_to: None,
                payload: json!({ "status": "accepted" }),
            },
        )
        .unwrap();

        let events = session.events().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].kind, "session.started");
        assert_eq!(events[1].kind, "human.message.sent");
        assert_eq!(events[2].kind, "agent.acknowledged");
        assert_eq!(
            events.iter().map(|event| event.seq).collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }

    #[test]
    fn waits_for_a_complete_inbox_frame_before_ingesting_it() {
        let directory = tempfile::tempdir().unwrap();
        let session_id = Uuid::now_v7();
        let session_path = directory.path().join("session");
        let mut session =
            LiveSession::create(session_path.clone(), session_id, &snapshot()).unwrap();
        let event = AgentInboxEvent {
            protocol_version: PROTOCOL_VERSION,
            session_id,
            event_id: Uuid::now_v7(),
            kind: "agent.message.sent".to_owned(),
            reply_to: None,
            payload: json!({ "message": "done" }),
        };
        let serialized = serde_json::to_vec(&event).unwrap();
        let split = serialized.len() / 2;
        let mut inbox = OpenOptions::new()
            .append(true)
            .open(session_path.join(AGENT_INBOX_FILE))
            .unwrap();
        inbox.write_all(&serialized[..split]).unwrap();
        inbox.flush().unwrap();
        assert_eq!(session.events().unwrap().len(), 1);

        inbox.write_all(&serialized[split..]).unwrap();
        inbox.write_all(b"\n").unwrap();
        inbox.flush().unwrap();
        assert_eq!(session.events().unwrap().len(), 2);
    }

    #[test]
    fn truncates_an_incomplete_tail_before_retrying_an_inbox_append() {
        let directory = tempfile::tempdir().unwrap();
        let session_id = Uuid::now_v7();
        let session_path = directory.path().join("session");
        let mut session =
            LiveSession::create(session_path.clone(), session_id, &snapshot()).unwrap();
        let event = |message: &str| AgentInboxEvent {
            protocol_version: PROTOCOL_VERSION,
            session_id,
            event_id: Uuid::now_v7(),
            kind: "agent.message.sent".to_owned(),
            reply_to: None,
            payload: json!({ "message": message }),
        };
        append_agent_event(&session_path, &event("first")).unwrap();
        OpenOptions::new()
            .append(true)
            .open(session_path.join(AGENT_INBOX_FILE))
            .unwrap()
            .write_all(b"{\"interrupted\":")
            .unwrap();
        append_agent_event(&session_path, &event("second")).unwrap();

        let events = session.events().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[1].payload["message"], "first");
        assert_eq!(events[2].payload["message"], "second");
    }

    #[test]
    fn rejects_agent_attempts_to_resolve_reviewer_threads() {
        let directory = tempfile::tempdir().unwrap();
        let session_id = Uuid::now_v7();
        let session_path = directory.path().join("session");
        let mut session =
            LiveSession::create(session_path.clone(), session_id, &snapshot()).unwrap();
        append_agent_event(
            &session_path,
            &AgentInboxEvent {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                event_id: Uuid::now_v7(),
                kind: "agent.thread.resolved".to_owned(),
                reply_to: Some(Uuid::now_v7()),
                payload: json!({ "summary": "done" }),
            },
        )
        .unwrap();

        assert!(matches!(
            session.events().unwrap_err(),
            LiveSessionError::InvalidAgentEvent(kind) if kind == "agent.thread.resolved"
        ));
    }

    #[test]
    fn invalid_complete_inbox_frame_does_not_block_later_events() {
        let directory = tempfile::tempdir().unwrap();
        let session_id = Uuid::now_v7();
        let session_path = directory.path().join("session");
        let mut session =
            LiveSession::create(session_path.clone(), session_id, &snapshot()).unwrap();
        OpenOptions::new()
            .append(true)
            .open(session_path.join(AGENT_INBOX_FILE))
            .unwrap()
            .write_all(b"{not-json}\n")
            .unwrap();
        append_agent_event(
            &session_path,
            &AgentInboxEvent {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                event_id: Uuid::now_v7(),
                kind: "agent.message.sent".to_owned(),
                reply_to: None,
                payload: json!({ "message": "still delivered" }),
            },
        )
        .unwrap();

        assert!(matches!(
            session.events().unwrap_err(),
            LiveSessionError::Json(_)
        ));
        let events = session.events().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].payload["message"], "still delivered");
    }

    #[test]
    fn ignores_duplicate_agent_event_ids() {
        let directory = tempfile::tempdir().unwrap();
        let session_id = Uuid::now_v7();
        let session_path = directory.path().join("session");
        let mut session =
            LiveSession::create(session_path.clone(), session_id, &snapshot()).unwrap();
        let event = AgentInboxEvent {
            protocol_version: PROTOCOL_VERSION,
            session_id,
            event_id: Uuid::now_v7(),
            kind: "agent.message.sent".to_owned(),
            reply_to: None,
            payload: json!({ "message": "done" }),
        };
        append_agent_event(&session_path, &event).unwrap();
        append_agent_event(&session_path, &event).unwrap();

        assert_eq!(session.events().unwrap().len(), 2);
        assert_eq!(session.events().unwrap().len(), 2);
    }
}
