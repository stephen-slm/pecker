use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use directories::ProjectDirs;
use peeker::domain::ObjectId;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{ServerCapabilities, ServerInfo};
use rmcp::{tool, tool_handler, tool_router, Json, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::live::{append_agent_event, read_events, AgentInboxEvent, LiveEvent, PROTOCOL_VERSION};

const DEFAULT_WAIT_MS: u64 = 15_000;
const MAX_WAIT_MS: u64 = 300_000;
const MAX_EVENTS_PER_POLL: usize = 50;
const COMPLETED_SESSION_RETENTION: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub struct PeekerMcp {
    tool_router: ToolRouter<Self>,
    sessions: Arc<RwLock<HashMap<Uuid, Arc<BrokerSession>>>>,
}

struct BrokerSession {
    directory: PathBuf,
    repository: PathBuf,
    child: Mutex<Child>,
    inbox_writer: Mutex<()>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartReviewInput {
    /// Repository or worktree to review.
    pub repository: String,
    /// Exact GitButler branch name. Omit for ordinary Git.
    pub gitbutler_branch: Option<String>,
    /// Explicit Git base. Required for ordinary Git and optional for GitButler.
    pub base: Option<String>,
    /// Git head revision. Defaults to HEAD.
    pub head: Option<String>,
    /// Final ReviewResult v1 path. Defaults to the private session directory.
    pub output: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartReviewOutput {
    pub session_id: Uuid,
    pub output: String,
    /// Pass this startup cursor as `after_seq` on the first `wait_for_events` call.
    pub first_event_seq: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitForEventsInput {
    pub session_id: Uuid,
    /// Return only events with a sequence greater than this cursor.
    #[serde(default)]
    pub after_seq: u64,
    /// Long-poll duration. Defaults to 15000 and is capped at 300000.
    pub wait_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LiveEventOutput {
    pub seq: u64,
    pub event_id: Uuid,
    pub created_at_ms: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub reply_to: Option<Uuid>,
    pub payload: Value,
}

impl From<LiveEvent> for LiveEventOutput {
    fn from(event: LiveEvent) -> Self {
        Self {
            seq: event.seq,
            event_id: event.event_id,
            created_at_ms: event.created_at_ms,
            kind: event.kind,
            reply_to: event.reply_to,
            payload: event.payload,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WaitForEventsOutput {
    pub session_id: Uuid,
    pub events: Vec<LiveEventOutput>,
    /// Pass this cursor as `after_seq` on the next poll.
    pub next_seq: u64,
    /// An empty timeout is a heartbeat, not completion; poll again immediately.
    pub timed_out: bool,
    pub process_exited: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AcknowledgeInput {
    pub session_id: Uuid,
    pub event_id: Uuid,
    /// Optional stable idempotency key for this acknowledgement.
    pub idempotency_key: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PlanQuestion {
    pub question: String,
    #[serde(default)]
    pub blocking: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PostPlanInput {
    pub session_id: Uuid,
    /// Event or thread being addressed. For a batch with multiple findings, use one finding's unique `id`, never the batch event ID.
    pub reply_to: Uuid,
    pub actions: Vec<String>,
    #[serde(default)]
    pub questions: Vec<PlanQuestion>,
    pub idempotency_key: Option<Uuid>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PostPlanOutput {
    pub session_id: Uuid,
    pub event_id: Uuid,
    pub accepted: bool,
    pub question_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskQuestionInput {
    pub session_id: Uuid,
    /// Event or thread being addressed. For a batch with multiple findings, use one finding's unique `id`, never the batch event ID.
    pub reply_to: Uuid,
    pub question: String,
    #[serde(default)]
    pub blocking: bool,
    pub idempotency_key: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PostUpdateInput {
    pub session_id: Uuid,
    /// Event or thread being addressed. For a batch with multiple findings, use one finding's unique `id`, never the batch event ID.
    pub reply_to: Option<Uuid>,
    pub message: String,
    pub idempotency_key: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReportFailureInput {
    pub session_id: Uuid,
    /// Event or thread being addressed. For a batch with multiple findings, use one finding's unique `id`, never the batch event ID.
    pub reply_to: Option<Uuid>,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
    pub idempotency_key: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChangesReadyInput {
    pub session_id: Uuid,
    /// Event or thread being addressed. For a batch with multiple findings, use one finding's unique `id`, never the batch event ID.
    pub reply_to: Option<Uuid>,
    /// Immutable Git commit OID containing the updated work. Omit for pending worktree changes.
    pub revision: Option<String>,
    /// True when the reported paths include pending, uncommitted worktree changes.
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub changed_paths: Vec<String>,
    #[serde(default)]
    pub verification: Vec<String>,
    pub warning: Option<String>,
    pub idempotency_key: Option<Uuid>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AcceptedEventOutput {
    pub session_id: Uuid,
    pub event_id: Uuid,
    pub accepted: bool,
}

#[tool_router(router = tool_router)]
impl PeekerMcp {
    pub fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    #[tool(
        description = "Open a local Peeker review window and create a live feedback session. Pass the returned first_event_seq as after_seq on the first wait_for_events call so the poll waits for actionable reviewer input. This does not modify the repository.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn start_review(
        &self,
        Parameters(input): Parameters<StartReviewInput>,
    ) -> Result<Json<StartReviewOutput>, String> {
        if input.gitbutler_branch.is_none() && input.base.is_none() {
            return Err("base is required for an ordinary Git review".to_owned());
        }
        let requested_repository =
            PathBuf::from(&input.repository)
                .canonicalize()
                .map_err(|error| {
                    format!("could not access repository {}: {error}", input.repository)
                })?;
        let repository_output = Command::new("git")
            .arg("-C")
            .arg(&requested_repository)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .await
            .map_err(|error| {
                format!("could not inspect repository {}: {error}", input.repository)
            })?;
        if !repository_output.status.success() {
            return Err(format!(
                "could not resolve repository {}: {}",
                input.repository,
                String::from_utf8_lossy(&repository_output.stderr).trim()
            ));
        }
        let repository = PathBuf::from(
            String::from_utf8(repository_output.stdout)
                .map_err(|_| "repository path was not valid UTF-8".to_owned())?
                .trim(),
        )
        .canonicalize()
        .map_err(|error| format!("could not resolve repository {}: {error}", input.repository))?;
        let session_id = Uuid::now_v7();
        let directory = session_directory(session_id)?;
        create_private_directory(&directory)?;
        let output = input
            .output
            .map(PathBuf::from)
            .unwrap_or_else(|| directory.join("review-result.json"));
        if output == Path::new("-") {
            return Err("live MCP reviews require a file output path".to_owned());
        }

        let executable = std::env::current_exe()
            .map_err(|error| format!("could not locate the peeker executable: {error}"))?;
        let mut command = Command::new(executable);
        command
            .arg(&repository)
            .arg("--head")
            .arg(input.head.as_deref().unwrap_or("HEAD"))
            .arg("--output")
            .arg(&output)
            .arg("--live-session-dir")
            .arg(&directory)
            .arg("--live-session-id")
            .arg(session_id.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        if let Some(branch) = &input.gitbutler_branch {
            command.arg("--but").arg(branch);
        }
        if let Some(base) = &input.base {
            command.arg("--base").arg(base);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("could not start the Peeker window: {error}"))?;

        let started = wait_for_session_start(&directory, &mut child).await?;
        let first_event_seq = started.first().map_or(0, |event| event.seq);
        let session = Arc::new(BrokerSession {
            directory,
            repository,
            child: Mutex::new(child),
            inbox_writer: Mutex::new(()),
        });
        self.sessions
            .write()
            .await
            .insert(session_id, Arc::clone(&session));
        self.watch_session_exit(session_id, session);
        Ok(Json(StartReviewOutput {
            session_id,
            output: output.to_string_lossy().into_owned(),
            first_event_seq,
        }))
    }

    #[tool(
        description = "Wait for new reviewer messages, feedback batches, answers, or session lifecycle events. Pass the last next_seq as after_seq on the next call. An empty timed-out response is a heartbeat: poll again immediately and continue until a terminal session event.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn wait_for_events(
        &self,
        Parameters(input): Parameters<WaitForEventsInput>,
        cancellation: CancellationToken,
    ) -> Result<Json<WaitForEventsOutput>, String> {
        let session = self.session(input.session_id).await?;
        let wait_ms = input.wait_ms.unwrap_or(DEFAULT_WAIT_MS).min(MAX_WAIT_MS);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
        loop {
            let events = read_events_async(session.directory.clone()).await?;
            let next = events
                .into_iter()
                .filter(|event| event.seq > input.after_seq && event.is_for_agent())
                .take(MAX_EVENTS_PER_POLL)
                .collect::<Vec<_>>();
            if !next.is_empty() {
                let next_seq = next.last().map_or(input.after_seq, |event| event.seq);
                let terminal = next.iter().any(|event| {
                    matches!(
                        event.kind.as_str(),
                        "session.finished" | "session.cancelled"
                    )
                });
                let process_exited = process_exited(&session).await?;
                let output = WaitForEventsOutput {
                    session_id: input.session_id,
                    events: next.into_iter().map(Into::into).collect(),
                    next_seq,
                    timed_out: false,
                    process_exited,
                };
                if terminal {
                    self.sessions.write().await.remove(&input.session_id);
                }
                return Ok(Json(output));
            }
            let exited = process_exited(&session).await?;
            if exited {
                let final_events = read_events_async(session.directory.clone()).await?;
                if final_events
                    .iter()
                    .any(|event| event.seq > input.after_seq && event.is_for_agent())
                {
                    continue;
                }
            }
            let timed_out = tokio::time::Instant::now() >= deadline;
            if exited || timed_out {
                if exited {
                    self.sessions.write().await.remove(&input.session_id);
                }
                return Ok(Json(WaitForEventsOutput {
                    session_id: input.session_id,
                    events: Vec::new(),
                    next_seq: input.after_seq,
                    timed_out,
                    process_exited: exited,
                }));
            }
            tokio::select! {
                _ = cancellation.cancelled() => return Err("wait_for_events was cancelled".to_owned()),
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
        }
    }

    #[tool(description = "Acknowledge one reviewer event by its stable event ID.")]
    async fn acknowledge(
        &self,
        Parameters(input): Parameters<AcknowledgeInput>,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        self.write_agent_event(
            input.session_id,
            input.idempotency_key,
            "agent.acknowledged",
            Some(input.event_id),
            json!({ "event_id": input.event_id }),
        )
        .await
    }

    #[tool(
        description = "Reply to reviewer feedback with an ordered action plan and numbered blocking or non-blocking questions."
    )]
    async fn post_plan(
        &self,
        Parameters(input): Parameters<PostPlanInput>,
    ) -> Result<Json<PostPlanOutput>, String> {
        if input.actions.is_empty() {
            return Err("a plan must contain at least one action".to_owned());
        }
        let event_id = input.idempotency_key.unwrap_or_else(Uuid::now_v7);
        let questions = input
            .questions
            .into_iter()
            .enumerate()
            .map(|(index, question)| {
                let question_id = plan_question_id(event_id, index);
                (
                    question_id,
                    json!({
                        "question_id": question_id,
                        "question": question.question,
                        "blocking": question.blocking,
                    }),
                )
            })
            .collect::<Vec<_>>();
        let question_ids = questions.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let questions = questions
            .into_iter()
            .map(|(_, question)| question)
            .collect::<Vec<_>>();
        let Json(accepted) = self
            .write_agent_event_with_id(
                input.session_id,
                event_id,
                "agent.plan.proposed",
                Some(input.reply_to),
                json!({ "actions": input.actions, "questions": questions }),
            )
            .await?;
        Ok(Json(PostPlanOutput {
            session_id: accepted.session_id,
            event_id: accepted.event_id,
            accepted: accepted.accepted,
            question_ids,
        }))
    }

    #[tool(description = "Ask the reviewer one question correlated to an earlier feedback event.")]
    async fn ask_question(
        &self,
        Parameters(input): Parameters<AskQuestionInput>,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        if input.question.trim().is_empty() {
            return Err("question must not be blank".to_owned());
        }
        self.write_agent_event(
            input.session_id,
            input.idempotency_key,
            "agent.question.asked",
            Some(input.reply_to),
            json!({ "question": input.question.trim(), "blocking": input.blocking }),
        )
        .await
    }

    #[tool(
        description = "Send a concise answer, investigation result, or implementation note to the reviewer."
    )]
    async fn post_message(
        &self,
        Parameters(input): Parameters<PostUpdateInput>,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        if input.message.trim().is_empty() {
            return Err("message must not be blank".to_owned());
        }
        self.write_agent_event(
            input.session_id,
            input.idempotency_key,
            "agent.message.sent",
            input.reply_to,
            json!({ "message": input.message.trim() }),
        )
        .await
    }

    #[tool(
        description = "Post a concise implementation or progress update to the Peeker timeline."
    )]
    async fn post_update(
        &self,
        Parameters(input): Parameters<PostUpdateInput>,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        if input.message.trim().is_empty() {
            return Err("message must not be blank".to_owned());
        }
        self.write_agent_event(
            input.session_id,
            input.idempotency_key,
            "agent.progress.updated",
            input.reply_to,
            json!({ "message": input.message.trim() }),
        )
        .await
    }

    #[tool(description = "Report an actionable failure tied to reviewer feedback.")]
    async fn report_failure(
        &self,
        Parameters(input): Parameters<ReportFailureInput>,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        if input.message.trim().is_empty() {
            return Err("failure message must not be blank".to_owned());
        }
        self.write_agent_event(
            input.session_id,
            input.idempotency_key,
            "agent.failed",
            input.reply_to,
            json!({ "message": input.message.trim(), "retryable": input.retryable }),
        )
        .await
    }

    #[tool(
        description = "Report committed or pending code changes. Peeker automatically refreshes the reported paths in the open review."
    )]
    async fn changes_ready(
        &self,
        Parameters(input): Parameters<ChangesReadyInput>,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        let revision = input
            .revision
            .as_deref()
            .map(str::trim)
            .filter(|revision| !revision.is_empty());
        if revision.is_none() && !input.pending {
            return Err("provide an immutable revision or set pending to true".to_owned());
        }
        if input.changed_paths.is_empty() {
            return Err("changes_ready must include at least one changed path".to_owned());
        }
        validate_changed_paths(&input.changed_paths)?;
        let session = self.session(input.session_id).await?;
        if input.pending {
            validate_changed_path_targets(&session.repository, &input.changed_paths)?;
        }
        if let Some(revision) = revision {
            validate_immutable_revision(&session.repository, revision).await?;
        }
        self.write_agent_event(
            input.session_id,
            input.idempotency_key,
            "agent.changes.ready",
            input.reply_to,
            json!({
                "revision": revision,
                "pending": input.pending,
                "changed_paths": input.changed_paths,
                "verification": input.verification,
                "warning": input.warning,
            }),
        )
        .await
    }

    fn watch_session_exit(&self, session_id: Uuid, session: Arc<BrokerSession>) {
        let sessions = Arc::clone(&self.sessions);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let exited = match session.child.lock().await.try_wait() {
                    Ok(status) => status.is_some(),
                    Err(_) => true,
                };
                if exited {
                    break;
                }
            }
            tokio::time::sleep(COMPLETED_SESSION_RETENTION).await;
            let mut sessions = sessions.write().await;
            if sessions
                .get(&session_id)
                .is_some_and(|current| Arc::ptr_eq(current, &session))
            {
                sessions.remove(&session_id);
            }
        });
    }

    async fn session(&self, session_id: Uuid) -> Result<Arc<BrokerSession>, String> {
        self.sessions
            .read()
            .await
            .get(&session_id)
            .cloned()
            .ok_or_else(|| format!("live review session {session_id} was not found"))
    }

    async fn write_agent_event(
        &self,
        session_id: Uuid,
        idempotency_key: Option<Uuid>,
        kind: &str,
        reply_to: Option<Uuid>,
        payload: Value,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        self.write_agent_event_with_id(
            session_id,
            idempotency_key.unwrap_or_else(Uuid::now_v7),
            kind,
            reply_to,
            payload,
        )
        .await
    }

    async fn write_agent_event_with_id(
        &self,
        session_id: Uuid,
        event_id: Uuid,
        kind: &str,
        reply_to: Option<Uuid>,
        payload: Value,
    ) -> Result<Json<AcceptedEventOutput>, String> {
        let session = self.session(session_id).await?;
        let _writer = session.inbox_writer.lock().await;
        if kind != "agent.acknowledged" {
            let events = read_events_async(session.directory.clone()).await?;
            validate_unambiguous_thread_reply(&events, reply_to)?;
        }
        let event = AgentInboxEvent {
            protocol_version: PROTOCOL_VERSION,
            session_id,
            event_id,
            kind: kind.to_owned(),
            reply_to,
            payload,
        };
        let directory = session.directory.clone();
        tokio::task::spawn_blocking(move || append_agent_event(&directory, &event))
            .await
            .map_err(|error| format!("agent event writer stopped unexpectedly: {error}"))?
            .map_err(|error| error.to_string())?;
        Ok(Json(AcceptedEventOutput {
            session_id,
            event_id,
            accepted: true,
        }))
    }

    async fn report_transport_closed(&self) {
        let sessions = self
            .sessions
            .read()
            .await
            .iter()
            .map(|(session_id, session)| (*session_id, Arc::clone(session)))
            .collect::<Vec<_>>();
        for (session_id, session) in sessions {
            if matches!(process_exited(&session).await, Ok(false)) {
                let _ = self
                    .write_agent_event(
                        session_id,
                        None,
                        "agent.failed",
                        None,
                        json!({
                            "message": "The MCP transport disconnected. This review window remains open, but live agent replies are unavailable until a new session is started.",
                            "retryable": true,
                        }),
                    )
                    .await;
            }
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl rmcp::ServerHandler for PeekerMcp {
    fn get_info(&self) -> ServerInfo {
        let mut info = ServerInfo::new(
            ServerCapabilities::builder().enable_tools().build(),
        )
        .with_instructions(
            "Open Peeker reviews, start wait_for_events with after_seq set to the first_event_seq returned by start_review, keep exactly one poll active until a terminal session event, treat empty timeouts as heartbeats and immediately repoll after every response or agent event, acknowledge every reviewer event, return an ordered action plan with questions, and keep each originating thread updated at meaningful phase boundaries during long-running work. Report an updated immutable revision when changes are ready. Peeker never authorizes repository mutation; use the coding agent's normal tools for edits and verification."
                .to_owned(),
        );
        info.server_info.name = "peeker".to_owned();
        info.server_info.version = env!("CARGO_PKG_VERSION").to_owned();
        info.server_info.title = Some("Peeker Live Review".to_owned());
        info
    }
}

pub fn run_stdio_server() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(serve_stdio())
}

async fn serve_stdio() -> Result<(), Box<dyn std::error::Error>> {
    let server = PeekerMcp::new();
    let service = server.clone().serve(rmcp::transport::stdio()).await?;
    let result = service.waiting().await;
    server.report_transport_closed().await;
    result?;
    Ok(())
}

async fn wait_for_session_start(
    directory: &Path,
    child: &mut Child,
) -> Result<Vec<LiveEvent>, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let events = read_events_async(directory.to_owned()).await?;
        if events.iter().any(|event| event.kind == "session.started") {
            return Ok(events);
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("could not inspect the Peeker process: {error}"))?
        {
            return Err(format!(
                "Peeker exited before the live session started: {status}"
            ));
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = child.start_kill();
            return Err("Peeker did not start the live session within 10 seconds".to_owned());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn read_events_async(directory: PathBuf) -> Result<Vec<LiveEvent>, String> {
    tokio::task::spawn_blocking(move || read_events(&directory))
        .await
        .map_err(|error| format!("event reader stopped unexpectedly: {error}"))?
        .map_err(|error| error.to_string())
}

async fn process_exited(session: &BrokerSession) -> Result<bool, String> {
    session
        .child
        .lock()
        .await
        .try_wait()
        .map(|status| status.is_some())
        .map_err(|error| format!("could not inspect the Peeker process: {error}"))
}

fn validate_unambiguous_thread_reply(
    events: &[LiveEvent],
    reply_to: Option<Uuid>,
) -> Result<(), String> {
    let Some(mut target) = reply_to else {
        return Ok(());
    };
    for _ in 0..=events.len() {
        let Some(event) = events.iter().find(|event| event.event_id == target) else {
            return Ok(());
        };
        if event.kind == "human.batch.sent" {
            let mut thread_ids = event
                .payload
                .get("findings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|finding| finding.get("id").and_then(Value::as_str))
                .filter_map(|id| Uuid::parse_str(id).ok())
                .collect::<Vec<_>>();
            for thread_id in event
                .payload
                .get("thread_messages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|message| message.get("thread_id").and_then(Value::as_str))
                .filter_map(|id| Uuid::parse_str(id).ok())
            {
                if !thread_ids.contains(&thread_id) {
                    thread_ids.push(thread_id);
                }
            }
            if thread_ids.len() > 1 {
                let ids = thread_ids
                    .iter()
                    .map(Uuid::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "reply_to {target} identifies a batch with multiple threads; send one thread-facing event per thread using its unique ID: {ids}"
                ));
            }
            return Ok(());
        }
        let Some(parent) = event.reply_to else {
            return Ok(());
        };
        target = parent;
    }
    Ok(())
}

fn validate_changed_paths(paths: &[String]) -> Result<(), String> {
    for path in paths {
        let path = Path::new(path);
        let normalized = path.components().collect::<PathBuf>();
        if path.as_os_str().is_empty()
            || normalized.as_os_str() != path.as_os_str()
            || path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )
            })
        {
            return Err(format!(
                "changed path {} must be repository-relative",
                path.display()
            ));
        }
    }
    Ok(())
}

async fn validate_immutable_revision(repository: &Path, revision: &str) -> Result<(), String> {
    let revision = ObjectId::parse(revision).map_err(|error| error.to_string())?;
    let expression = format!("{}^{{commit}}", revision.as_str());
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["cat-file", "-e", &expression])
        .output()
        .await
        .map_err(|error| format!("could not verify revision {revision}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "revision {revision} is not a commit in this repository: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn validate_changed_path_targets(repository: &Path, paths: &[String]) -> Result<(), String> {
    let repository = repository
        .canonicalize()
        .map_err(|error| format!("could not resolve repository root: {error}"))?;
    for path in paths {
        let path = Path::new(path);
        match std::fs::symlink_metadata(repository.join(path)) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
                let resolved = repository.join(path).canonicalize().map_err(|error| {
                    format!("could not resolve changed path {}: {error}", path.display())
                })?;
                if !resolved.starts_with(&repository) {
                    return Err(format!(
                        "changed path {} must stay inside the repository",
                        path.display()
                    ));
                }
            }
            Ok(_) => {
                return Err(format!(
                    "changed path {} must identify one regular file",
                    path.display()
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "could not inspect changed path {}: {error}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

fn plan_question_id(plan_event_id: Uuid, index: usize) -> Uuid {
    Uuid::new_v5(&plan_event_id, &index.to_be_bytes())
}

fn session_directory(session_id: Uuid) -> Result<PathBuf, String> {
    let project = ProjectDirs::from("dev", "Peeker", "Peeker")
        .ok_or_else(|| "could not resolve the Peeker user-state directory".to_owned())?;
    Ok(project
        .data_local_dir()
        .join("sessions")
        .join(session_id.to_string()))
}

fn create_private_directory(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|error| format!("could not create {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("could not secure {}: {error}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_question_ids_are_stable_and_distinct() {
        let plan_id = Uuid::now_v7();
        assert_eq!(plan_question_id(plan_id, 0), plan_question_id(plan_id, 0));
        assert_ne!(plan_question_id(plan_id, 0), plan_question_id(plan_id, 1));
    }

    #[test]
    fn multi_finding_batch_requires_a_specific_thread_reply_target() {
        let session_id = Uuid::now_v7();
        let batch_id = Uuid::now_v7();
        let first_finding = Uuid::now_v7();
        let second_finding = Uuid::now_v7();
        let acknowledgement_id = Uuid::now_v7();
        let events = vec![
            test_event(
                session_id,
                batch_id,
                "human.batch.sent",
                None,
                json!({ "findings": [{ "id": first_finding }, { "id": second_finding }] }),
            ),
            test_event(
                session_id,
                acknowledgement_id,
                "agent.acknowledged",
                Some(batch_id),
                json!({ "event_id": batch_id }),
            ),
        ];

        assert!(validate_unambiguous_thread_reply(&events, Some(first_finding)).is_ok());
        assert!(validate_unambiguous_thread_reply(&events, Some(second_finding)).is_ok());
        assert!(validate_unambiguous_thread_reply(&events, Some(batch_id)).is_err());
        assert!(validate_unambiguous_thread_reply(&events, Some(acknowledgement_id)).is_err());
    }

    #[test]
    fn multi_thread_message_batch_requires_a_specific_thread_reply_target() {
        let session_id = Uuid::now_v7();
        let batch_id = Uuid::now_v7();
        let first_thread = Uuid::now_v7();
        let second_thread = Uuid::now_v7();
        let events = vec![test_event(
            session_id,
            batch_id,
            "human.batch.sent",
            None,
            json!({ "findings": [], "thread_messages": [
                { "thread_id": first_thread, "message": "First reply" },
                { "thread_id": second_thread, "message": "Second reply" }
            ] }),
        )];

        assert!(validate_unambiguous_thread_reply(&events, Some(first_thread)).is_ok());
        assert!(validate_unambiguous_thread_reply(&events, Some(second_thread)).is_ok());
        assert!(validate_unambiguous_thread_reply(&events, Some(batch_id)).is_err());
    }

    #[test]
    fn one_finding_batch_can_use_its_batch_event_as_the_reply_target() {
        let session_id = Uuid::now_v7();
        let batch_id = Uuid::now_v7();
        let finding_id = Uuid::now_v7();
        let events = vec![test_event(
            session_id,
            batch_id,
            "human.batch.sent",
            None,
            json!({ "findings": [{ "id": finding_id }] }),
        )];

        assert!(validate_unambiguous_thread_reply(&events, Some(batch_id)).is_ok());
    }

    #[test]
    fn wait_duration_is_bounded_by_the_public_contract() {
        assert_eq!(DEFAULT_WAIT_MS, 15_000);
        assert_eq!(MAX_WAIT_MS, 300_000);
        assert_eq!(MAX_EVENTS_PER_POLL, 50);
    }

    #[test]
    fn changed_paths_must_stay_inside_the_repository() {
        assert!(validate_changed_paths(&["src/main.rs".to_owned()]).is_ok());
        assert!(validate_changed_paths(&["../outside.rs".to_owned()]).is_err());
        assert!(validate_changed_paths(&["/tmp/outside.rs".to_owned()]).is_err());
        assert!(validate_changed_paths(&[String::new()]).is_err());
        assert!(validate_changed_paths(&["./src/main.rs".to_owned()]).is_err());
        assert!(validate_changed_paths(&["src//main.rs".to_owned()]).is_err());
    }

    #[tokio::test]
    async fn immutable_revision_must_be_a_commit_in_the_repository() {
        let repository = tempfile::tempdir().unwrap();
        git(repository.path(), ["init", "-b", "main"]);
        git(repository.path(), ["config", "user.name", "Peeker Test"]);
        git(
            repository.path(),
            ["config", "user.email", "peeker@example.test"],
        );
        std::fs::write(repository.path().join("demo.txt"), "demo\n").unwrap();
        git(repository.path(), ["add", "demo.txt"]);
        git(repository.path(), ["commit", "-m", "base"]);
        let revision = git(repository.path(), ["rev-parse", "HEAD"]);

        assert!(validate_immutable_revision(repository.path(), &revision)
            .await
            .is_ok());
        assert!(
            validate_immutable_revision(repository.path(), &"0".repeat(40))
                .await
                .is_err()
        );
        assert!(validate_immutable_revision(repository.path(), "main")
            .await
            .is_err());
    }

    #[test]
    fn changed_paths_must_identify_files_not_directories() {
        let repository = tempfile::tempdir().unwrap();
        std::fs::create_dir(repository.path().join("src")).unwrap();
        std::fs::write(repository.path().join("src/main.rs"), "fn main() {}\n").unwrap();

        assert!(
            validate_changed_path_targets(repository.path(), &["src/main.rs".to_owned()]).is_ok()
        );
        assert!(
            validate_changed_path_targets(repository.path(), &["deleted.rs".to_owned()]).is_ok()
        );
        assert!(validate_changed_path_targets(repository.path(), &["src".to_owned()]).is_err());
    }

    fn test_event(
        session_id: Uuid,
        event_id: Uuid,
        kind: &str,
        reply_to: Option<Uuid>,
        payload: Value,
    ) -> LiveEvent {
        LiveEvent {
            protocol_version: PROTOCOL_VERSION,
            session_id,
            seq: 1,
            event_id,
            created_at_ms: 0,
            kind: kind.to_owned(),
            reply_to,
            payload,
        }
    }

    fn git<const N: usize>(repository: &Path, arguments: [&str; N]) -> String {
        let output = std::process::Command::new("git")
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
