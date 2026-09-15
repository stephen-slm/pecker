export type ThreadIntent = "must_fix" | "should_fix" | "question" | "suggestion" | "nit"
export type ThreadCategory = "correctness" | "security" | "reliability" | "performance" | "maintainability" | "tests" | "documentation" | "style" | "other"
export type ThreadAnchor = { path: string; side: "old" | "new"; start_line: number; end_line: number; hunk_header: string; commit_oid: string | null; updated_revision?: string | null; workspace?: boolean }
export type ThreadFinding = { key: string; intent: ThreadIntent; category: ThreadCategory; title: string; observation: string; anchor: ThreadAnchor | null }
export type ThreadEvent = { seq: number; event_id: string; created_at_ms: number; type: string; reply_to: string | null; payload: Record<string, unknown> }
export type ReviewThread = {
  id: string
  anchor: ThreadAnchor | null
  title: string
  intent: ThreadIntent | null
  category: ThreadCategory | null
  state: "open" | "minimized" | "closed"
  delivery: "staged" | "sent" | "acknowledged" | "changes_ready" | "failed"
  messages: Array<{ id: string; author: "reviewer" | "agent"; text: string; seq: number; createdAtMs: number | null }>
  staged: boolean
}

function recordValue(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : null
}

function pathValue(value: unknown) {
  if (typeof value === "string") return value
  const record = recordValue(value)
  return typeof record?.display === "string" ? record.display : null
}

function eventAnchor(value: unknown): ThreadAnchor | null {
  const anchor = recordValue(value)
  if (!anchor) return null
  if (typeof anchor.path === "string" && (anchor.side === "old" || anchor.side === "new") && typeof anchor.start_line === "number" && typeof anchor.end_line === "number" && typeof anchor.hunk_header === "string") {
    return { path: anchor.path, side: anchor.side, start_line: anchor.start_line, end_line: anchor.end_line, hunk_header: anchor.hunk_header, commit_oid: typeof anchor.commit_oid === "string" ? anchor.commit_oid : null, updated_revision: typeof anchor.updated_revision === "string" ? anchor.updated_revision : null, workspace: Boolean(anchor.workspace) }
  }
  const file = recordValue(anchor.file)
  const path = pathValue(file?.new_path) ?? pathValue(file?.old_path)
  if (!path || (anchor.side !== "old" && anchor.side !== "new") || typeof anchor.start_line !== "number" || typeof anchor.end_line !== "number" || typeof anchor.hunk_header !== "string") return null
  return { path, side: anchor.side, start_line: anchor.start_line, end_line: anchor.end_line, hunk_header: anchor.hunk_header, commit_oid: typeof anchor.origin_commit_oid === "string" ? anchor.origin_commit_oid : null }
}

function deriveTitle(observation: string) {
  const first = observation.split(/\r?\n/).map((line) => line.trim()).find(Boolean) ?? "Review finding"
  return first.length <= 96 ? first : `${first.slice(0, 95).trimEnd()}…`
}

function threadEventText(event: ThreadEvent) {
  if (event.type === "agent.acknowledged") return "Acknowledged"
  if (event.type === "agent.plan.proposed") {
    const actions = Array.isArray(event.payload.actions) ? event.payload.actions.map((action, index) => `${index + 1}. ${String(action)}`) : []
    return actions.length ? `Action plan\n${actions.join("\n")}` : "Action plan proposed"
  }
  if (event.type === "agent.changes.ready") {
    const revision = typeof event.payload.revision === "string" ? ` at ${event.payload.revision.slice(0, 12)}` : " with pending worktree changes"
    return `Changes ready${revision}`
  }
  for (const key of ["message", "question", "answer", "feedback"]) if (typeof event.payload[key] === "string") return event.payload[key] as string
  return null
}

export function buildReviewThreads(findings: ThreadFinding[], events: ThreadEvent[]) {
  const threads = new Map<string, ReviewThread>()
  const eventThreads = new Map<string, string[]>()
  const batchThreads = new Map<string, string[]>()
  for (const finding of findings) threads.set(finding.key, { id: finding.key, anchor: finding.anchor, title: finding.title, intent: finding.intent, category: finding.category, state: "open", delivery: "staged", messages: [{ id: `${finding.key}:draft`, author: "reviewer", text: finding.observation, seq: Number.MAX_SAFE_INTEGER, createdAtMs: null }], staged: true })

  for (const event of events) {
    if (event.type === "human.message.sent") {
      const feedback = typeof event.payload.feedback === "string" ? event.payload.feedback : "Review feedback"
      threads.set(event.event_id, { id: event.event_id, anchor: eventAnchor(event.payload.display_anchor) ?? eventAnchor(event.payload.anchor), title: deriveTitle(feedback), intent: null, category: null, state: "open", delivery: "sent", messages: [{ id: event.event_id, author: "reviewer", text: feedback, seq: event.seq, createdAtMs: event.created_at_ms }], staged: false })
      eventThreads.set(event.event_id, [event.event_id])
    }
    if (event.type === "human.batch.sent") {
      const ids: string[] = []
      if (Array.isArray(event.payload.findings)) for (const item of event.payload.findings) {
        const finding = recordValue(item)
        if (!finding || typeof finding.id !== "string") continue
        const text = typeof finding.observation === "string" ? finding.observation : "Review finding"
        threads.set(finding.id, { id: finding.id, anchor: eventAnchor(finding.anchor), title: typeof finding.title === "string" ? finding.title : deriveTitle(text), intent: typeof finding.intent === "string" ? finding.intent as ThreadIntent : null, category: typeof finding.category === "string" ? finding.category as ThreadCategory : null, state: "open", delivery: "sent", messages: [{ id: `${event.event_id}:${finding.id}`, author: "reviewer", text, seq: event.seq, createdAtMs: event.created_at_ms }], staged: false })
        eventThreads.set(finding.id, [finding.id])
        ids.push(finding.id)
      }
      if (Array.isArray(event.payload.thread_messages)) for (const item of event.payload.thread_messages) {
        const message = recordValue(item)
        if (!message || typeof message.thread_id !== "string" || typeof message.message !== "string") continue
        const thread = threads.get(message.thread_id)
        if (!thread) continue
        thread.messages.push({ id: `${event.event_id}:${message.thread_id}`, author: "reviewer", text: message.message, seq: event.seq, createdAtMs: event.created_at_ms })
        if (!ids.includes(message.thread_id)) ids.push(message.thread_id)
      }
      batchThreads.set(event.event_id, ids)
    }
  }

  for (const event of events) {
    const directBatchThreads = event.reply_to ? batchThreads.get(event.reply_to) : undefined
    const ambiguousBatchReply = Boolean(directBatchThreads && directBatchThreads.length > 1)
    const parentThreads = ambiguousBatchReply
      ? event.type === "agent.acknowledged" ? directBatchThreads! : []
      : event.reply_to ? directBatchThreads ?? eventThreads.get(event.reply_to) ?? (threads.has(event.reply_to) ? [event.reply_to] : []) : []
    if (parentThreads.length > 0 && !ambiguousBatchReply) {
      eventThreads.set(event.event_id, parentThreads)
      if (event.type === "agent.plan.proposed" && Array.isArray(event.payload.questions)) for (const item of event.payload.questions) {
        const question = recordValue(item)
        if (typeof question?.question_id === "string") eventThreads.set(question.question_id, parentThreads)
      }
    }
    for (const parentThread of parentThreads) {
      const thread = threads.get(parentThread)
      if (!thread) continue
      if (event.type === "human.thread.state.changed") {
        if (event.payload.state === "open" || event.payload.state === "minimized" || event.payload.state === "closed") thread.state = event.payload.state
        continue
      }
      if (event.type === "agent.acknowledged") thread.delivery = "acknowledged"
      if (event.type === "agent.changes.ready") thread.delivery = "changes_ready"
      if (event.type === "agent.failed") thread.delivery = "failed"
      const text = threadEventText(event)
      if (text && !ambiguousBatchReply && event.type !== "human.message.sent" && event.type !== "human.batch.sent") thread.messages.push({ id: `${event.event_id}:${parentThread}`, author: event.type.startsWith("agent.") ? "agent" : "reviewer", text, seq: event.seq, createdAtMs: event.created_at_ms })
    }
  }
  for (const thread of threads.values()) thread.messages.sort((left, right) => left.seq - right.seq)
  return [...threads.values()].sort((left, right) => Math.min(...left.messages.map((message) => message.seq)) - Math.min(...right.messages.map((message) => message.seq)))
}
