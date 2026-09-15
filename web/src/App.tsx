import { Fragment, useEffect, useMemo, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import Prism from "prismjs"
import "prismjs/components/prism-bash"
import "prismjs/components/prism-c"
import "prismjs/components/prism-cpp"
import "prismjs/components/prism-css"
import "prismjs/components/prism-go"
import "prismjs/components/prism-java"
import "prismjs/components/prism-javascript"
import "prismjs/components/prism-json"
import "prismjs/components/prism-jsx"
import "prismjs/components/prism-markdown"
import "prismjs/components/prism-python"
import "prismjs/components/prism-ruby"
import "prismjs/components/prism-rust"
import "prismjs/components/prism-sql"
import "prismjs/components/prism-toml"
import "prismjs/components/prism-typescript"
import "prismjs/components/prism-tsx"
import "prismjs/components/prism-yaml"
import {
  AlertTriangle, Check, CheckCircle2, ChevronRight, ChevronsDown, ChevronsUp, CircleCheck,
  FileCode2, FileDiff, Folder, GitBranch, GitCommitHorizontal, LoaderCircle, MapPin, MessageSquare,
  Minus, Moon, RefreshCw, RotateCcw, Send, Sun, Trash2, X, XCircle,
} from "lucide-react"
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent,
  AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
  AlertDialogTitle, AlertDialogTrigger,
} from "@/components/ui/alert-dialog"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Label } from "@/components/ui/label"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Textarea } from "@/components/ui/textarea"
import { loadPreferences, loadSeenFiles, savePreferences, saveSeenFiles } from "@/preferences"

const INTENTS = ["must_fix", "should_fix", "question", "suggestion", "nit"] as const
const CATEGORIES = ["correctness", "security", "reliability", "performance", "maintainability", "tests", "documentation", "style", "other"] as const
const THEME_COLORS = { nord: "#2e3440", light: "#f7f8fa" } as const
const SIDEBAR_WIDTH = { min: 220, default: 280, max: 600 } as const
const CONTEXT_EXPANSION_STEP = 20
const clampSidebarWidth = (width: number) => Math.min(SIDEBAR_WIDTH.max, Math.max(SIDEBAR_WIDTH.min, Math.round(width)))
const STATUS_CODES: Record<FileStatus, string> = { added: "A", modified: "M", deleted: "D", renamed: "R", copied: "C", type_changed: "T", unmerged: "U", unknown: "?" }
const SYNTAX_BY_EXTENSION: Record<string, string> = {
  bash: "bash", c: "c", cc: "cpp", cpp: "cpp", css: "css", go: "go", h: "c", hpp: "cpp", html: "markup", java: "java", js: "javascript", json: "json", jsx: "jsx", md: "markdown", py: "python", rb: "ruby", rs: "rust", sh: "bash", sql: "sql", toml: "toml", ts: "typescript", tsx: "tsx", yaml: "yaml", yml: "yaml",
}
const syntaxCache = new Map<string, string>()

type Theme = keyof typeof THEME_COLORS
type Intent = (typeof INTENTS)[number]
type Category = (typeof CATEGORIES)[number]
type FileStatus = "added" | "modified" | "deleted" | "renamed" | "copied" | "type_changed" | "unmerged" | "unknown"
type DiffLineKind = "context" | "addition" | "deletion" | "no_newline_marker"
type Anchor = { path: string; side: "old" | "new"; start_line: number; end_line: number; hunk_header: string; commit_oid: string | null; updated_revision?: string | null; workspace?: boolean }
type Finding = { key: string; intent: Intent; category: Category; title: string; observation: string; requested_change: string; anchor: Anchor | null }
type ThreadState = "open" | "minimized" | "closed"
type ThreadDelivery = "staged" | "sent" | "acknowledged" | "changes_ready" | "failed"
type ThreadMessage = { id: string; author: "reviewer" | "agent"; text: string; seq: number }
type ReviewThread = { id: string; anchor: Anchor | null; title: string; intent: Intent | null; category: Category | null; state: ThreadState; delivery: ThreadDelivery; messages: ThreadMessage[]; staged: boolean }
type FindingDraft = Pick<Finding, "intent" | "category"> & { feedback: string }
type DiffData = { file: ChangedFile; patch: DiffPatch; commitColorIndexes?: (number | null)[][] }
type DiffGroup = { commit: Commit | null; colorIndex: number; diffs: DiffData[] }
type FileTreeDirectory = { name: string; path: string; directories: Map<string, FileTreeDirectory>; files: ChangedFile[] }
type DiffView = "unified" | "split"
type LineSelection = { path: string; commitOid: string | null; hunkIndex: number; startIndex: number; endIndex: number; preferredSide?: "old" | "new" }
type Commit = { oid: string; gitbutler_change_id: string | null; parent_oids: string[]; author_name: string; author_email: string; authored_at: string; subject: string }
type Snapshot = {
  repository: { worktree: string; object_format: "sha1" | "sha256" }
  vcs: { backend: "git" } | { backend: "gitbutler"; workspace_ref: string; stack_id: string; stack_name: string; branch_name: string; applied: boolean }
  range: { base_ref: string; base_oid: string; head_ref: string; tip_oid: string; merge_base_oid: string }
  commits: Commit[]
  warnings: Array<{ code: string; message: string }>
}
type ChangedFile = { path: string; previous_path: string | null; status: FileStatus; revision_oid: string }
type DiffLine = { kind: DiffLineKind; old_line: number | null; new_line: number | null; content: string }
type DiffHunk = { header: string; old_start: number; old_lines: number; new_start: number; new_lines: number; lines: DiffLine[] }
type DiffPatch = { binary: boolean; hunks: DiffHunk[] }
type ContextDirection = "above" | "below"
type ContextGap = { fromStart: DiffLine[]; fromEnd: DiffLine[]; totalAvailable: number | null; loading: ContextDirection | null; error: string | null }
type FileContextResponse = { lines: DiffLine[]; total_available: number }
type LoadState<T> = { status: "idle" | "loading" } | { status: "ready"; data: T } | { status: "error"; message: string }
type LiveEvent = { protocol_version: number; session_id: string; seq: number; event_id: string; created_at_ms: number; type: string; reply_to: string | null; payload: Record<string, unknown> }
type SessionState = { status: "loading" } | { status: "ready"; snapshot: Snapshot; liveSessionId: string | null } | { status: "error"; message: string }
type TerminalState = "submitted" | "cancelled" | null
type PanelTab = "findings" | "session" | "general" | "payload"

let findingSequence = 0
const emptyDraft = (): FindingDraft => ({ intent: "should_fix", category: "correctness", feedback: "" })
const uniqueKey = () => globalThis.crypto?.randomUUID?.() ?? `finding-${Date.now()}-${findingSequence++}`
const titleCase = (value: string) => value.split("_").map((word) => word.charAt(0).toUpperCase() + word.slice(1)).join(" ")
const shortOid = (oid: string) => oid.slice(0, 8)
const errorMessage = (error: unknown, fallback: string) => error instanceof Error ? error.message : typeof error === "string" && error.trim() ? error : fallback
const anchorLabel = (anchor: Anchor) => `${anchor.path}:${anchor.start_line === anchor.end_line ? anchor.start_line : `${anchor.start_line}–${anchor.end_line}`}`
const fileSectionId = (path: string, commitOid: string | null) => `file-${commitOid ?? "range"}-${encodeURIComponent(path)}`
const syntaxForPath = (path: string) => {
  const name = path.split("/").at(-1)?.toLowerCase() ?? ""
  if (["dockerfile", "makefile"].includes(name)) return "bash"
  return SYNTAX_BY_EXTENSION[name.split(".").at(-1) ?? ""] ?? null
}
const highlightCode = (path: string, code: string) => {
  const language = syntaxForPath(path)
  if (!language || !Prism.languages[language]) return null
  const cacheKey = `${language}\0${code}`
  const cached = syntaxCache.get(cacheKey); if (cached) return cached
  const highlighted = Prism.highlight(code || " ", Prism.languages[language], language)
  if (syntaxCache.size > 50_000) syntaxCache.clear()
  syntaxCache.set(cacheKey, highlighted)
  return highlighted
}
const deriveTitle = (observation: string) => {
  const first = observation.split(/\r?\n/).map((line) => line.trim()).find(Boolean) ?? "Review finding"
  return first.length <= 96 ? first : `${first.slice(0, 95).trimEnd()}…`
}
const attributionKey = (line: DiffLine) => line.kind === "addition" || line.kind === "deletion" ? `${line.kind}\0${line.content}` : null
const attributeAggregateDiffs = (aggregate: DiffData[], commitGroups: DiffGroup[]) => {
  const colorsByPath = new Map<string, Map<string, number>>()
  for (const group of commitGroups) {
    for (const data of group.diffs) {
      let colors = colorsByPath.get(data.file.path)
      if (!colors) { colors = new Map(); colorsByPath.set(data.file.path, colors) }
      for (const hunk of data.patch.hunks) for (const line of hunk.lines) {
        const key = attributionKey(line)
        if (key) colors.set(key, group.colorIndex)
      }
    }
  }
  return aggregate.map((data) => {
    const colors = colorsByPath.get(data.file.path)
    return { ...data, commitColorIndexes: data.patch.hunks.map((hunk) => hunk.lines.map((line) => { const key = attributionKey(line); return (key ? colors?.get(key) : null) ?? null })) }
  })
}

function recordValue(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : null
}

function pathValue(value: unknown) {
  if (typeof value === "string") return value
  const record = recordValue(value)
  return typeof record?.display === "string" ? record.display : null
}

function eventAnchor(value: unknown): Anchor | null {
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

function threadEventText(event: LiveEvent) {
  if (event.type === "agent.acknowledged") return "Acknowledged"
  if (event.type === "agent.plan.proposed") {
    const actions = Array.isArray(event.payload.actions) ? event.payload.actions.map((action, index) => `${index + 1}. ${String(action)}`) : []
    return actions.length ? `Action plan\n${actions.join("\n")}` : "Action plan proposed"
  }
  if (event.type === "agent.changes.ready") {
    const revision = typeof event.payload.revision === "string" ? ` at ${event.payload.revision.slice(0, 12)}` : " with pending worktree changes"
    return `Changes ready${revision}`
  }
  if (event.type === "agent.thread.resolved") return typeof event.payload.summary === "string" && event.payload.summary.trim() ? event.payload.summary : "Marked resolved"
  for (const key of ["message", "question", "answer", "feedback"]) if (typeof event.payload[key] === "string") return event.payload[key] as string
  return null
}

function buildReviewThreads(findings: Finding[], events: LiveEvent[]) {
  const threads = new Map<string, ReviewThread>()
  const eventThreads = new Map<string, string[]>()
  const batchThreads = new Map<string, string[]>()
  for (const finding of findings) threads.set(finding.key, { id: finding.key, anchor: finding.anchor, title: finding.title, intent: finding.intent, category: finding.category, state: "open", delivery: "staged", messages: [{ id: `${finding.key}:draft`, author: "reviewer", text: finding.observation, seq: Number.MAX_SAFE_INTEGER }], staged: true })

  for (const event of events) {
    if (event.type === "human.message.sent") {
      const feedback = typeof event.payload.feedback === "string" ? event.payload.feedback : "Review feedback"
      threads.set(event.event_id, { id: event.event_id, anchor: eventAnchor(event.payload.display_anchor) ?? eventAnchor(event.payload.anchor), title: deriveTitle(feedback), intent: null, category: null, state: "open", delivery: "sent", messages: [{ id: event.event_id, author: "reviewer", text: feedback, seq: event.seq }], staged: false })
      eventThreads.set(event.event_id, [event.event_id])
    }
    if (event.type === "human.batch.sent" && Array.isArray(event.payload.findings)) {
      const ids: string[] = []
      for (const item of event.payload.findings) {
        const finding = recordValue(item)
        if (!finding || typeof finding.id !== "string") continue
        const text = typeof finding.observation === "string" ? finding.observation : "Review finding"
        threads.set(finding.id, { id: finding.id, anchor: eventAnchor(finding.anchor), title: typeof finding.title === "string" ? finding.title : deriveTitle(text), intent: typeof finding.intent === "string" ? finding.intent as Intent : null, category: typeof finding.category === "string" ? finding.category as Category : null, state: "open", delivery: "sent", messages: [{ id: `${event.event_id}:${finding.id}`, author: "reviewer", text, seq: event.seq }], staged: false })
        eventThreads.set(finding.id, [finding.id])
        ids.push(finding.id)
      }
      batchThreads.set(event.event_id, ids)
    }
  }

  for (const event of events) {
    const parentThreads = event.reply_to ? batchThreads.get(event.reply_to) ?? eventThreads.get(event.reply_to) ?? (threads.has(event.reply_to) ? [event.reply_to] : []) : []
    if (parentThreads.length > 0) {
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
      if (event.type === "agent.thread.resolved") thread.state = "closed"
      if (event.type === "agent.acknowledged") thread.delivery = "acknowledged"
      if (event.type === "agent.changes.ready") thread.delivery = "changes_ready"
      if (event.type === "agent.failed") thread.delivery = "failed"
      const text = threadEventText(event)
      if (text && event.type !== "human.message.sent" && event.type !== "human.batch.sent") thread.messages.push({ id: `${event.event_id}:${parentThread}`, author: event.type.startsWith("agent.") ? "agent" : "reviewer", text, seq: event.seq })
    }
  }
  return [...threads.values()].sort((left, right) => Math.min(...left.messages.map((message) => message.seq)) - Math.min(...right.messages.map((message) => message.seq)))
}

function App() {
  const [theme, setTheme] = useState<Theme>(() => document.documentElement.dataset.theme === "light" ? "light" : "nord")
  const [session, setSession] = useState<SessionState>({ status: "loading" })
  const [sessionAttempt, setSessionAttempt] = useState(0)
  const [scopeOid, setScopeOid] = useState<string | null>(null)
  const [files, setFiles] = useState<LoadState<ChangedFile[]>>({ status: "idle" })
  const [filesAttempt, setFilesAttempt] = useState(0)
  const [selectedPath, setSelectedPath] = useState<string | null>(null)
  const [diffs, setDiffs] = useState<LoadState<DiffGroup[]>>({ status: "idle" })
  const [diffAttempt, setDiffAttempt] = useState(0)
  const [diffView, setDiffView] = useState<DiffView>(() => loadPreferences().diffView)
  const [sidebarWidth, setSidebarWidth] = useState(() => loadPreferences().sidebarWidth)
  const [seenFiles, setSeenFiles] = useState(() => loadSeenFiles())
  const [lineSelection, setLineSelection] = useState<LineSelection | null>(null)
  const [findings, setFindings] = useState<Finding[]>([])
  const [summary, setSummary] = useState("")
  const [liveEvents, setLiveEvents] = useState<LiveEvent[]>([])
  const [liveError, setLiveError] = useState<string | null>(null)
  const [liveSending, setLiveSending] = useState<"message" | "batch" | "thread" | "state" | null>(null)
  const [submitting, setSubmitting] = useState<"submit" | "cancel" | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const [terminal, setTerminal] = useState<TerminalState>(null)
  const threads = useMemo(() => buildReviewThreads(findings, liveEvents), [findings, liveEvents])
  const latestChange = useMemo(() => liveEvents.filter((event) => event.type === "agent.changes.ready").at(-1) ?? null, [liveEvents])
  const workspacePaths = useMemo(() => latestChange && Array.isArray(latestChange.payload.changed_paths) ? [...new Set(latestChange.payload.changed_paths.filter((path): path is string => typeof path === "string"))] : [], [latestChange])
  const updatedRevision = latestChange && latestChange.payload.pending !== true && typeof latestChange.payload.revision === "string" ? latestChange.payload.revision : null
  const workspaceRevision = latestChange?.event_id ?? ""

  useEffect(() => {
    let active = true
    setSession({ status: "loading" })
    invoke<{ snapshot: Snapshot; live_session_id?: string | null }>("get_session").then(({ snapshot, live_session_id }) => { if (active) setSession({ status: "ready", snapshot, liveSessionId: live_session_id ?? null }) }).catch((error) => {
      if (active) setSession({ status: "error", message: errorMessage(error, "Unable to load the review session.") })
    })
    return () => { active = false }
  }, [sessionAttempt])

  useEffect(() => {
    if (session.status !== "ready" || !session.liveSessionId) { setLiveEvents([]); setLiveError(null); return }
    let active = true
    let timer: number | null = null
    const refresh = async () => {
      try {
        const { events } = await invoke<{ events: LiveEvent[] }>("get_live_timeline")
        if (active) { setLiveEvents((current) => mergeLiveEvents(current, events)); setLiveError(null) }
      } catch (error) {
        if (active) setLiveError(errorMessage(error, "Unable to refresh the live session."))
      } finally {
        if (active) timer = window.setTimeout(() => void refresh(), 750)
      }
    }
    void refresh()
    return () => { active = false; if (timer !== null) window.clearTimeout(timer) }
  }, [session])

  useEffect(() => {
    if (session.status !== "ready") return
    let active = true
    setFiles({ status: "loading" }); setSelectedPath(null); setDiffs({ status: "idle" }); setLineSelection(null)
    invoke<{ files: ChangedFile[] }>("list_changed_files", { request: { commit_oid: scopeOid, updated_revision: scopeOid ? null : updatedRevision, workspace_paths: scopeOid ? [] : workspacePaths } }).then(({ files: next }) => {
      if (!active) return
      setFiles({ status: "ready", data: next }); setSelectedPath(next[0]?.path ?? null)
    }).catch((error) => { if (active) setFiles({ status: "error", message: errorMessage(error, "Unable to load changed files.") }) })
    return () => { active = false }
  }, [session, scopeOid, filesAttempt, workspaceRevision])

  useEffect(() => {
    setLineSelection(null)
    if (files.status !== "ready" || session.status !== "ready") return
    if (files.data.length === 0) { setDiffs({ status: "ready", data: [] }); return }
    let active = true
    setDiffs({ status: "loading" })
    const loadDiffs = async () => {
      const selectedCommit = scopeOid ? session.snapshot.commits.find((commit) => commit.oid === scopeOid) ?? null : null
      if (selectedCommit) {
        const results = await Promise.all(files.data.map((file) => invoke<DiffData>("get_file_diff", { request: { path: file.path, commit_oid: selectedCommit.oid, updated_revision: null, workspace_paths: [] } })))
        return [{ commit: selectedCommit, colorIndex: session.snapshot.commits.indexOf(selectedCommit) % 3, diffs: results }]
      }
      const aggregate = await Promise.all(files.data.map((file) => invoke<DiffData>("get_file_diff", { request: { path: file.path, commit_oid: null, updated_revision: updatedRevision, workspace_paths: workspacePaths } })))
      if (session.snapshot.commits.length === 0) return [{ commit: null, colorIndex: 0, diffs: aggregate }]
      const commitGroups = await Promise.all(session.snapshot.commits.map(async (commit, colorIndex) => {
        const { files: commitFiles } = await invoke<{ files: ChangedFile[] }>("list_changed_files", { request: { commit_oid: commit.oid, updated_revision: null, workspace_paths: [] } })
        const results = await Promise.all(commitFiles.map((file) => invoke<DiffData>("get_file_diff", { request: { path: file.path, commit_oid: commit.oid } })))
        return { commit, colorIndex: colorIndex % 3, diffs: results }
      }))
      return [{ commit: null, colorIndex: 0, diffs: attributeAggregateDiffs(aggregate, commitGroups) }]
    }
    loadDiffs().then((groups) => { if (active) setDiffs({ status: "ready", data: groups }) })
      .catch((error) => { if (active) setDiffs({ status: "error", message: errorMessage(error, "Unable to load changed-file diffs.") }) })
    return () => { active = false }
  }, [files, session, scopeOid, diffAttempt, workspaceRevision])

  function switchTheme() {
    const next: Theme = theme === "nord" ? "light" : "nord"
    setTheme(next); document.documentElement.dataset.theme = next; savePreferences({ theme: next })
    const meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]'); if (meta) meta.content = THEME_COLORS[next]
  }

  function changeDiffView(next: DiffView) {
    setDiffView(next)
    savePreferences({ diffView: next })
  }

  function resizeSidebar(width: number) {
    setSidebarWidth(clampSidebarWidth(width))
  }

  function saveSidebarWidth(width: number) {
    const next = clampSidebarWidth(width)
    setSidebarWidth(next)
    savePreferences({ sidebarWidth: next })
  }

  function fileSeenKey(file: ChangedFile) {
    const worktree = session.status === "ready" ? session.snapshot.repository.worktree : ""
    return `${worktree}\0${file.revision_oid}\0${file.path}`
  }

  function isFileSeen(file: ChangedFile) {
    return seenFiles.has(fileSeenKey(file))
  }

  function changeFileSeen(file: ChangedFile, seen: boolean) {
    const next = new Set(seenFiles)
    if (seen) next.add(fileSeenKey(file)); else next.delete(fileSeenKey(file))
    if (seen && lineSelection?.path === file.path) setLineSelection(null)
    setSeenFiles(next)
    saveSeenFiles(next)
  }

  function jumpToFile(path: string) {
    const file = files.status === "ready" ? files.data.find((item) => item.path === path) : null
    if (file && isFileSeen(file)) changeFileSeen(file, false)
    setSelectedPath(path)
    const section = [...document.querySelectorAll<HTMLElement>("[data-file-path]")].find((item) => item.dataset.filePath === path)
    section?.scrollIntoView({ block: "start" })
  }

  async function sendLiveMessage(feedback: string, anchor: Anchor | null) {
    if (session.status !== "ready" || !session.liveSessionId || liveSending !== null) return false
    setLiveError(null); setLiveSending("message")
    try {
      const event = await invoke<LiveEvent>("send_live_message", { request: { feedback, anchor } })
      setLiveEvents((events) => events.some((item) => item.event_id === event.event_id) ? events : [...events, event])
      return true
    } catch (error) {
      setLiveError(errorMessage(error, "Unable to send feedback to the agent.")); return false
    } finally { setLiveSending(null) }
  }

  async function sendThreadMessage(threadId: string, message: string) {
    if (session.status !== "ready" || !session.liveSessionId || liveSending !== null) return false
    setLiveError(null); setLiveSending("thread")
    try {
      const event = await invoke<LiveEvent>("send_live_thread_message", { request: { thread_id: threadId, message } })
      setLiveEvents((events) => mergeLiveEvents(events, [event]))
      return true
    } catch (error) {
      setLiveError(errorMessage(error, "Unable to send the thread reply.")); return false
    } finally { setLiveSending(null) }
  }

  async function changeThreadState(threadId: string, state: ThreadState) {
    if (session.status !== "ready" || !session.liveSessionId || liveSending !== null) return
    setLiveError(null); setLiveSending("state")
    try {
      const event = await invoke<LiveEvent>("set_thread_state", { request: { thread_id: threadId, state } })
      setLiveEvents((events) => mergeLiveEvents(events, [event]))
    } catch (error) { setLiveError(errorMessage(error, "Unable to update the thread.")) }
    finally { setLiveSending(null) }
  }

  async function sendBatch() {
    if (session.status !== "ready" || !session.liveSessionId || findings.length === 0 || liveSending !== null) return
    setLiveError(null); setLiveSending("batch")
    const sentFindings = findings
    const sentByKey = new Map(sentFindings.map((finding) => [finding.key, finding]))
    const sentSummary = summary
    try {
      const event = await invoke<LiveEvent>("send_feedback_batch", { request: { summary: sentSummary.trim() || null, findings: sentFindings.map(({ key, ...item }) => ({ ...item, thread_id: key })) } })
      setLiveEvents((events) => events.some((item) => item.event_id === event.event_id) ? events : [...events, event])
      setFindings((current) => current.filter((finding) => {
        const sent = sentByKey.get(finding.key)
        return !sent || JSON.stringify(finding) !== JSON.stringify(sent)
      }))
      setSummary((current) => current === sentSummary ? "" : current)
    } catch (error) { setLiveError(errorMessage(error, "Unable to send the feedback batch.")) }
    finally { setLiveSending(null) }
  }

  async function finalize() {
    setActionError(null)
    if (findings.some((item) => !item.title.trim() || !item.observation.trim() || !item.requested_change.trim())) {
      setActionError("Complete every observation and requested change before submitting."); return
    }
    setSubmitting("submit")
    try {
      await invoke("finalize_review", { request: { summary: summary.trim() || null, findings: findings.map(({ key, ...item }) => ({ ...item, thread_id: key })) } })
      setTerminal("submitted")
    } catch (error) { setActionError(errorMessage(error, "Unable to submit feedback. Try again.")) } finally { setSubmitting(null) }
  }

  async function cancelReview() {
    setActionError(null); setSubmitting("cancel")
    try { await invoke("cancel_review"); setTerminal("cancelled") }
    catch (error) { setActionError(errorMessage(error, "Unable to cancel the review. Try again.")) }
    finally { setSubmitting(null) }
  }

  if (terminal) return <TerminalView state={terminal} theme={theme} onTheme={switchTheme} />
  const snapshot = session.status === "ready" ? session.snapshot : null
  const liveSessionId = session.status === "ready" ? session.liveSessionId : null
  const selectedCommit = scopeOid ? snapshot?.commits.find((commit) => commit.oid === scopeOid) : null

  return <div className="app-shell">
    <a href="#diff-view" className="skip-link">Skip to Diff</a>
    <Header theme={theme} onTheme={switchTheme} snapshot={snapshot} />
    {session.status === "error" ? <main className="session-error"><InlineError message={session.message} onRetry={() => setSessionAttempt((n) => n + 1)} /></main> :
      <main className="workspace" aria-label="Code review workspace" style={{ "--sidebar-width": `${sidebarWidth}px` } as React.CSSProperties}>
        <ScopePane snapshot={snapshot} scopeOid={scopeOid} onScopeChange={setScopeOid} files={files} selectedPath={selectedPath} onFileChange={jumpToFile} onRetryFiles={() => setFilesAttempt((n) => n + 1)} threads={threads} isFileSeen={isFileSeen} width={sidebarWidth} onWidthChange={resizeSidebar} onWidthCommit={saveSidebarWidth} />
        <DiffPane scopeLabel={selectedCommit?.subject ?? "All-commit diff"} scopeOid={scopeOid} files={files} diffs={diffs} view={diffView} onViewChange={changeDiffView} isFileSeen={isFileSeen} onFileSeenChange={changeFileSeen} selection={lineSelection} onSelectionChange={setLineSelection} onFileVisible={setSelectedPath} onSave={(finding) => setFindings((items) => [...items, finding])} onSendNow={liveSessionId ? sendLiveMessage : null} threads={threads} workspacePaths={workspacePaths} updatedRevision={updatedRevision} updateGeneration={workspaceRevision} onThreadMessage={sendThreadMessage} onThreadState={changeThreadState} liveSending={liveSending !== null} onRetry={() => setDiffAttempt((n) => n + 1)} />
        <ReviewPane snapshot={snapshot} scopeOid={scopeOid} findings={findings} summary={summary} onSummaryChange={setSummary} onAdd={(finding) => setFindings((items) => [...items, finding])} onRemove={(key) => setFindings((items) => items.filter((item) => item.key !== key))} liveSessionId={liveSessionId} liveEvents={liveEvents} threads={threads} liveError={liveError} onSendNow={sendLiveMessage} onThreadMessage={sendThreadMessage} onThreadState={changeThreadState} liveSending={liveSending !== null} />
      </main>}
    <footer className="statusbar">
      {(actionError || liveError) && <span className="status-error" role="alert">{actionError || liveError}</span>}
      <span className="status-item"><strong>{files.status === "ready" ? files.data.length : 0}</strong> changed files</span>
      <span className="status-item"><span className="dot dot-red" /><strong>{findings.filter((f) => f.intent === "must_fix").length}</strong> must fix</span>
      <span className="status-item"><strong>{findings.length}</strong> findings</span>
      <span className="status-spacer" />
      <Badge variant="outline">{findings.every((f) => f.observation.trim() && f.requested_change.trim()) ? "Payload Valid" : "Drafts Open"}</Badge>
      {liveSessionId && <Button type="button" variant="outline" size="sm" onClick={() => void sendBatch()} disabled={findings.length === 0 || liveSending !== null || submitting !== null}>{liveSending === "batch" && <LoaderCircle className="icon-sm spin" />}Send Batch ({findings.length})</Button>}
      <AlertDialog>
        <AlertDialogTrigger asChild><Button type="button" variant="ghost" size="sm" disabled={submitting !== null}>Cancel Review</Button></AlertDialogTrigger>
        <AlertDialogContent><AlertDialogHeader><AlertDialogTitle>Cancel This Review?</AlertDialogTitle><AlertDialogDescription>{liveSessionId ? "This ends the live session. Feedback already sent to the agent remains delivered; staged findings will not be sent." : "Your findings will not be submitted. This ends the review session."}</AlertDialogDescription></AlertDialogHeader><AlertDialogFooter><AlertDialogCancel>Keep Reviewing</AlertDialogCancel><AlertDialogAction onClick={() => void cancelReview()}>Cancel Review</AlertDialogAction></AlertDialogFooter></AlertDialogContent>
      </AlertDialog>
      <Button type="button" size="sm" onClick={() => void finalize()} disabled={submitting !== null || liveSending !== null || session.status !== "ready"}>{submitting === "submit" ? <LoaderCircle className="icon-sm spin" /> : <Send className="icon-sm" />}{liveSessionId ? "Finish Session" : "Submit Feedback"} <ChevronRight className="icon-sm" /></Button>
    </footer>
  </div>
}

function Header({ theme, onTheme, snapshot }: { theme: Theme; onTheme: () => void; snapshot: Snapshot | null }) {
  const repository = snapshot?.repository.worktree.split("/").filter(Boolean).at(-1) ?? "Loading…"
  const branch = snapshot?.vcs.backend === "gitbutler" ? snapshot.vcs.branch_name : snapshot?.range.head_ref
  return <header className="topbar">
    <div className="brand" aria-label="Peeker"><span className="brand-mark" aria-hidden="true">P</span><span>Peeker</span></div>
    <span className="muted">/</span><div className="topbar-path"><span className="repo-name">{repository}</span><span className="muted">/</span>{branch && <Badge className="badge-blue"><GitBranch className="icon-sm" /><span className="mono truncate">{branch}</span></Badge>} {snapshot && <Badge variant="outline" className="mono">{snapshot.range.base_ref}…{shortOid(snapshot.range.tip_oid)}</Badge>}</div>
    <div className="topbar-actions">
      {snapshot?.vcs.backend === "gitbutler" && <Badge className="badge-gitbutler"><span className="gb-mark">GB</span>{snapshot.vcs.stack_name} · {snapshot.commits.length} commits</Badge>}
      {snapshot && <Badge className="badge-green"><span className="dot" />Snapshot stable</Badge>}
      <Button type="button" variant="ghost" size="sm" onClick={onTheme} aria-label={`Switch to ${theme === "nord" ? "Light" : "Nord"} theme`}>{theme === "nord" ? <Moon className="icon" /> : <Sun className="icon" />}{theme === "nord" ? "Nord" : "Light"}</Button>
    </div>
  </header>
}

function ScopePane({ snapshot, scopeOid, onScopeChange, files, selectedPath, onFileChange, onRetryFiles, threads, isFileSeen, width, onWidthChange, onWidthCommit }: {
  snapshot: Snapshot | null; scopeOid: string | null; onScopeChange: (oid: string | null) => void; files: LoadState<ChangedFile[]>; selectedPath: string | null; onFileChange: (path: string) => void; onRetryFiles: () => void; threads: ReviewThread[]; isFileSeen: (file: ChangedFile) => boolean; width: number; onWidthChange: (width: number) => void; onWidthCommit: (width: number) => void
}) {
  const scopes = [{ oid: null, subject: "All Commits" }, ...(snapshot?.commits ?? []).map((commit) => ({ oid: commit.oid, subject: commit.subject }))]
  return <aside className="sidebar" aria-label="Review scope and changed files">
    <div className="panel-heading"><span>Review Scope</span><Badge variant="outline">{snapshot?.commits.length ?? 0} commits</Badge></div>
    <div className="scope-control" role="tablist" aria-label="Commit scope"><Button role="tab" size="sm" variant={scopeOid === null ? "secondary" : "ghost"} aria-selected={scopeOid === null} onClick={() => onScopeChange(null)}>All Commits</Button><Button role="tab" size="sm" variant={scopeOid !== null ? "secondary" : "ghost"} aria-selected={scopeOid !== null} onClick={() => scopeOid === null && snapshot?.commits[0] && onScopeChange(snapshot.commits[0].oid)}>Selected</Button></div>
    <div className="scope-summary"><span>{scopeOid ? "Reviewing selected commit" : `Reviewing all ${snapshot?.commits.length ?? 0} commits`}</span></div>
    {snapshot?.warnings.map((warning) => <div className="warning" key={`${warning.code}:${warning.message}`}><AlertTriangle className="icon-sm" /><span><strong>{titleCase(warning.code)}:</strong> {warning.message}</span></div>)}
    <div className="commit-scroll">
      {snapshot ? scopes.map((scope, index) => <div className="commit-group" key={scope.oid ?? "all"}>
        <Button type="button" variant="ghost" className={`commit-row ${scopeOid === scope.oid ? "active" : ""}`} onClick={() => onScopeChange(scope.oid)} aria-pressed={scopeOid === scope.oid}>
          {scope.oid ? <GitCommitHorizontal className={`icon commit-${((index - 1) % 3) + 1}`} /> : <GitBranch className="icon" />}<span className={`commit-content ${scope.oid ? `commit-${((index - 1) % 3) + 1}` : ""}`}><span className="commit-title">{scope.subject}</span><span className="commit-meta">{scope.oid && <span className="commit-swatch" />}{scope.oid ? <><span className="mono">{shortOid(scope.oid)}</span><span>{snapshot.commits.find((c) => c.oid === scope.oid)?.author_name}</span></> : <span className="mono">{snapshot.range.head_ref}</span>}</span></span>
          <span className="comment-count">{threads.filter((thread) => thread.anchor?.commit_oid === scope.oid).length}</span>
        </Button>
      </div>) : <ListSkeleton rows={4} />}
      <div className="panel-heading files-heading"><span>Changed Files</span>{files.status === "ready" && <Badge variant="outline">{files.data.length}</Badge>}</div>
      {(files.status === "idle" || files.status === "loading") && <div className="file-tree"><ListSkeleton rows={6} /></div>}
      {files.status === "error" && <div className="file-tree"><InlineError message={files.message} onRetry={onRetryFiles} /></div>}
      {files.status === "ready" && <ChangedFileTree files={files.data} selectedPath={selectedPath} isFileSeen={isFileSeen} onFileChange={onFileChange} />}
    </div>
    <SidebarResizeHandle width={width} onWidthChange={onWidthChange} onWidthCommit={onWidthCommit} />
  </aside>
}

function SidebarResizeHandle({ width, onWidthChange, onWidthCommit }: { width: number; onWidthChange: (width: number) => void; onWidthCommit: (width: number) => void }) {
  function beginResize(event: React.PointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return
    event.preventDefault()
    const startX = event.clientX
    const startWidth = event.currentTarget.parentElement?.getBoundingClientRect().width ?? width
    let nextWidth = startWidth
    const move = (moveEvent: PointerEvent) => {
      nextWidth = clampSidebarWidth(startWidth + moveEvent.clientX - startX)
      onWidthChange(nextWidth)
    }
    const finish = () => {
      document.body.classList.remove("resizing-sidebar")
      window.removeEventListener("pointermove", move)
      window.removeEventListener("pointerup", finish)
      window.removeEventListener("pointercancel", finish)
      onWidthCommit(nextWidth)
    }
    document.body.classList.add("resizing-sidebar")
    window.addEventListener("pointermove", move)
    window.addEventListener("pointerup", finish)
    window.addEventListener("pointercancel", finish)
  }
  function resizeWithKeyboard(event: React.KeyboardEvent<HTMLDivElement>) {
    const step = event.shiftKey ? 48 : 16
    const next = event.key === "ArrowLeft" ? width - step : event.key === "ArrowRight" ? width + step : event.key === "Home" ? SIDEBAR_WIDTH.min : event.key === "End" ? SIDEBAR_WIDTH.max : null
    if (next === null) return
    event.preventDefault()
    onWidthCommit(next)
  }
  return <div className="sidebar-resize-handle" role="separator" aria-label="Resize changed-files sidebar" aria-orientation="vertical" aria-valuemin={SIDEBAR_WIDTH.min} aria-valuemax={SIDEBAR_WIDTH.max} aria-valuenow={width} tabIndex={0} onPointerDown={beginResize} onKeyDown={resizeWithKeyboard} onDoubleClick={() => onWidthCommit(SIDEBAR_WIDTH.default)} />
}

function buildFileTree(files: ChangedFile[]) {
  const root: FileTreeDirectory = { name: "", path: "", directories: new Map(), files: [] }
  for (const file of files) {
    const parts = file.path.split("/").filter(Boolean)
    let directory = root
    for (const name of parts.slice(0, -1)) {
      const path = directory.path ? `${directory.path}/${name}` : name
      let child = directory.directories.get(name)
      if (!child) {
        child = { name, path, directories: new Map(), files: [] }
        directory.directories.set(name, child)
      }
      directory = child
    }
    directory.files.push(file)
  }
  return root
}

function ChangedFileTree({ files, selectedPath, isFileSeen, onFileChange }: { files: ChangedFile[]; selectedPath: string | null; isFileSeen: (file: ChangedFile) => boolean; onFileChange: (path: string) => void }) {
  const tree = useMemo(() => buildFileTree(files), [files])
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set())
  const toggleDirectory = (path: string) => setCollapsed((current) => {
    const next = new Set(current)
    if (next.has(path)) next.delete(path); else next.add(path)
    return next
  })
  return <div className="file-tree" role="tree" aria-label="Changed files"><FileTreeEntries directory={tree} collapsed={collapsed} selectedPath={selectedPath} isFileSeen={isFileSeen} onToggle={toggleDirectory} onFileChange={onFileChange} /></div>
}

function FileTreeEntries({ directory, collapsed, selectedPath, isFileSeen, onToggle, onFileChange }: { directory: FileTreeDirectory; collapsed: Set<string>; selectedPath: string | null; isFileSeen: (file: ChangedFile) => boolean; onToggle: (path: string) => void; onFileChange: (path: string) => void }) {
  const directories = [...directory.directories.values()].sort((left, right) => left.name.localeCompare(right.name))
  const files = [...directory.files].sort((left, right) => left.path.localeCompare(right.path))
  return <>{directories.map((child) => {
    const expanded = !collapsed.has(child.path)
    return <div className="file-tree-directory" key={child.path}>
      <Button type="button" variant="ghost" className="file-folder-row" role="treeitem" aria-expanded={expanded} onClick={() => onToggle(child.path)} title={`${expanded ? "Collapse" : "Expand"} ${child.path}`}><ChevronRight className="icon-sm folder-chevron" /><Folder className="icon-sm" /><span className="mono truncate">{child.name}</span></Button>
      {expanded && <div className="file-tree-children" role="group"><FileTreeEntries directory={child} collapsed={collapsed} selectedPath={selectedPath} isFileSeen={isFileSeen} onToggle={onToggle} onFileChange={onFileChange} /></div>}
    </div>
  })}{files.map((file) => {
    const seen = isFileSeen(file)
    return <Button key={file.path} type="button" variant="ghost" className={`file-row ${selectedPath === file.path ? "active" : ""} ${seen ? "seen" : ""}`} role="treeitem" onClick={() => onFileChange(file.path)} aria-selected={selectedPath === file.path} title={`${file.previous_path ? `${file.previous_path} → ${file.path}` : file.path}${seen ? " — Seen; click to show" : ""}`}><span className={`file-status ${file.status}`}>{STATUS_CODES[file.status]}</span><span className="mono truncate">{file.path.split("/").at(-1)}</span>{seen && <Check className="icon-sm seen-check" aria-label="Seen" />}</Button>
  })}</>
}

function selectedRows(selection: LineSelection | null, diff: DiffData | null) {
  if (!selection || !diff || selection.path !== diff.file.path) return []
  const hunk = diff.patch.hunks[selection.hunkIndex]
  if (!hunk) return []
  const low = Math.min(selection.startIndex, selection.endIndex)
  const high = Math.max(selection.startIndex, selection.endIndex)
  return hunk.lines.slice(low, high + 1).filter((line) => line.kind !== "no_newline_marker")
}

function buildAnchor(selection: LineSelection | null, diff: DiffData | null, workspace: boolean, updatedRevision: string | null): Anchor | null {
  if (!selection || !diff || selection.path !== diff.file.path) return null
  const hunk = diff.patch.hunks[selection.hunkIndex]; if (!hunk) return null
  const rows = selectedRows(selection, diff)
  const origin = hunk.lines[selection.startIndex]
  const hasAddition = rows.some((line) => line.kind === "addition")
  const hasDeletion = rows.some((line) => line.kind === "deletion")
  const side: Anchor["side"] = selection.preferredSide ?? (origin?.kind === "deletion" || (hasDeletion && !hasAddition) ? "old" : "new")
  const numbers = rows.map((line) => side === "old" ? line.old_line : line.new_line).filter((n): n is number => n !== null)
  if (!numbers.length) return null
  return { path: diff.file.path, side, start_line: Math.min(...numbers), end_line: Math.max(...numbers), hunk_header: hunk.header, commit_oid: selection.commitOid, updated_revision: updatedRevision, workspace }
}

function selectionSideLabel(selection: LineSelection | null, diff: DiffData | null, anchor: Anchor | null) {
  if (selection?.preferredSide) return selection.preferredSide
  const rows = selectedRows(selection, diff)
  const hasAddition = rows.some((line) => line.kind === "addition")
  const hasDeletion = rows.some((line) => line.kind === "deletion")
  return hasAddition && hasDeletion ? "mixed" : anchor?.side ?? "new"
}

type IndexedLine = { line: DiffLine; index: number }
type SplitRow = { old: IndexedLine | null; new: IndexedLine | null }

function splitRows(lines: DiffLine[]): SplitRow[] {
  const rows: SplitRow[] = []
  for (let index = 0; index < lines.length;) {
    const line = lines[index]
    if (line.kind !== "addition" && line.kind !== "deletion") {
      const indexed = { line, index }; rows.push({ old: indexed, new: indexed }); index += 1; continue
    }
    const deletions: IndexedLine[] = []
    const additions: IndexedLine[] = []
    while (index < lines.length && (lines[index].kind === "addition" || lines[index].kind === "deletion")) {
      const indexed = { line: lines[index], index }
      if (indexed.line.kind === "deletion") deletions.push(indexed); else additions.push(indexed)
      index += 1
    }
    for (let pair = 0; pair < Math.max(deletions.length, additions.length); pair += 1) {
      rows.push({ old: deletions[pair] ?? null, new: additions[pair] ?? null })
    }
  }
  return rows
}

const emptyContextGap = (): ContextGap => ({ fromStart: [], fromEnd: [], totalAvailable: null, loading: null, error: null })
const contextGapKey = (commitOid: string | null, path: string, gapIndex: number) => `${commitOid ?? "range"}\0${path}\0${gapIndex}`
const contextBeforeHunk = (hunk: DiffHunk, previous?: DiffHunk) => {
  const oldLower = previous ? previous.old_start + previous.old_lines : 1
  const newLower = previous ? previous.new_start + previous.new_lines : 1
  return Math.min(Math.max(0, hunk.old_start - oldLower), Math.max(0, hunk.new_start - newLower))
}
const mayHaveContextAfter = (hunk: DiffHunk) => {
  let contextLines = 0
  for (let index = hunk.lines.length - 1; index >= 0; index -= 1) {
    if (hunk.lines[index].kind === "no_newline_marker") continue
    if (hunk.lines[index].kind !== "context") break
    contextLines += 1
  }
  return contextLines >= 3
}

function DiffPane({ scopeLabel, scopeOid, files, diffs, view, onViewChange, isFileSeen, onFileSeenChange, selection, onSelectionChange, onFileVisible, onSave, onSendNow, threads, workspacePaths, updatedRevision, updateGeneration, onThreadMessage, onThreadState, liveSending, onRetry }: {
  scopeLabel: string; scopeOid: string | null; files: LoadState<ChangedFile[]>; diffs: LoadState<DiffGroup[]>; view: DiffView; onViewChange: (view: DiffView) => void; isFileSeen: (file: ChangedFile) => boolean; onFileSeenChange: (file: ChangedFile, seen: boolean) => void; selection: LineSelection | null; onSelectionChange: (selection: LineSelection | null) => void; onFileVisible: (path: string) => void; onSave: (finding: Finding) => void; onSendNow: ((feedback: string, anchor: Anchor | null) => Promise<boolean>) | null; threads: ReviewThread[]; workspacePaths: string[]; updatedRevision: string | null; updateGeneration: string; onThreadMessage: (threadId: string, message: string) => Promise<boolean>; onThreadState: (threadId: string, state: ThreadState) => Promise<void>; liveSending: boolean; onRetry: () => void
}) {
  const [composerOpen, setComposerOpen] = useState(false)
  const [draft, setDraft] = useState<FindingDraft>(emptyDraft)
  const [draftError, setDraftError] = useState("")
  const [contextGaps, setContextGaps] = useState<Record<string, ContextGap>>({})
  const anchorRef = useRef<LineSelection | null>(null)
  const draggingRef = useRef(false)
  const contextGenerationRef = useRef(`${scopeOid ?? "all"}:${updateGeneration}`); contextGenerationRef.current = `${scopeOid ?? "all"}:${updateGeneration}`
  const selectionRef = useRef(selection); selectionRef.current = selection
  const selectedDiff = useMemo(() => selection && diffs.status === "ready" ? diffs.data.find((group) => (group.commit?.oid ?? null) === selection.commitOid)?.diffs.find((item) => item.file.path === selection.path) ?? null : null, [selection, diffs])
  const selectedAnchor = useMemo(() => {
    const reported = scopeOid === null && Boolean(selection && workspacePaths.includes(selection.path))
    return buildAnchor(selection, selectedDiff, reported && updatedRevision === null, reported ? updatedRevision : null)
  }, [selection, selectedDiff, scopeOid, workspacePaths, updatedRevision])
  const selectedSideLabel = useMemo(() => selectionSideLabel(selection, selectedDiff, selectedAnchor), [selection, selectedDiff, selectedAnchor])

  function closeComposer() { draggingRef.current = false; document.body.classList.remove("selecting-lines"); setComposerOpen(false); setDraft(emptyDraft()); setDraftError(""); onSelectionChange(null); anchorRef.current = null }
  function saveDraft() {
    const feedback = draft.feedback.trim()
    if (!selectedAnchor || !feedback) { setDraftError("Add feedback before saving."); return }
    onSave({ key: uniqueKey(), intent: draft.intent, category: draft.category, title: deriveTitle(feedback), observation: feedback, requested_change: feedback, anchor: selectedAnchor }); closeComposer()
  }
  async function sendDraftNow() {
    const feedback = draft.feedback.trim()
    if (!selectedAnchor || !feedback || !onSendNow) { setDraftError("Add feedback before sending."); return }
    if (await onSendNow(feedback, selectedAnchor)) closeComposer()
  }
  function beginSelection(path: string, commitOid: string | null, hunkIndex: number, lineIndex: number, shiftKey: boolean, preferredSide?: "old" | "new") {
    const current = selectionRef.current
    const extend = shiftKey && current?.path === path && current.commitOid === commitOid && current.hunkIndex === hunkIndex && current.preferredSide === preferredSide
    const next: LineSelection = extend ? { ...current, endIndex: lineIndex } : { path, commitOid, hunkIndex, startIndex: lineIndex, endIndex: lineIndex, preferredSide }
    anchorRef.current = { ...next, startIndex: next.startIndex, endIndex: lineIndex }
    selectionRef.current = next
    draggingRef.current = true
    onSelectionChange(next); setComposerOpen(false); document.body.classList.add("selecting-lines")
  }
  function extendSelection(path: string, commitOid: string | null, hunkIndex: number, lineIndex: number, preferredSide?: "old" | "new") {
    if (!draggingRef.current || !anchorRef.current || anchorRef.current.path !== path || anchorRef.current.commitOid !== commitOid || anchorRef.current.hunkIndex !== hunkIndex || anchorRef.current.preferredSide !== preferredSide) return
    const next = { ...anchorRef.current, endIndex: lineIndex }
    selectionRef.current = next
    onSelectionChange(next)
  }
  function selectByKeyboard(path: string, commitOid: string | null, hunkIndex: number, lineIndex: number, shiftKey: boolean, preferredSide?: "old" | "new") {
    const current = selectionRef.current
    const extend = shiftKey && current?.path === path && current.commitOid === commitOid && current.hunkIndex === hunkIndex && current.preferredSide === preferredSide
    const next: LineSelection = extend ? { ...current, endIndex: lineIndex } : { path, commitOid, hunkIndex, startIndex: lineIndex, endIndex: lineIndex, preferredSide }
    selectionRef.current = next; onSelectionChange(next); anchorRef.current = next; setComposerOpen(true)
  }
  useEffect(() => {
    const finish = () => {
      if (!draggingRef.current) return
      draggingRef.current = false
      document.body.classList.remove("selecting-lines")
      setComposerOpen(true)
    }
    window.addEventListener("pointerup", finish)
    window.addEventListener("pointercancel", finish)
    return () => {
      window.removeEventListener("pointerup", finish)
      window.removeEventListener("pointercancel", finish)
      document.body.classList.remove("selecting-lines")
    }
  }, [])
  useEffect(() => { if (composerOpen) document.getElementById("inline-feedback")?.focus() }, [composerOpen])
  useEffect(() => { draggingRef.current = false; document.body.classList.remove("selecting-lines"); setComposerOpen(false); setDraft(emptyDraft()); onSelectionChange(null) }, [scopeOid, view, updateGeneration])
  useEffect(() => { setContextGaps({}) }, [scopeOid, updateGeneration])
  useEffect(() => {
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape" && composerOpen) { event.preventDefault(); closeComposer() } }
    window.addEventListener("keydown", escape); return () => window.removeEventListener("keydown", escape)
  })

  async function expandContext(group: DiffGroup, data: DiffData, hunkIndex: number, direction: ContextDirection) {
    const gapIndex = direction === "above" ? hunkIndex : hunkIndex + 1
    const key = contextGapKey(group.commit?.oid ?? null, data.file.path, gapIndex)
    const current = contextGaps[key] ?? emptyContextGap()
    const revealed = current.fromStart.length + current.fromEnd.length
    const remaining = current.totalAvailable === null ? CONTEXT_EXPANSION_STEP : Math.max(0, current.totalAvailable - revealed)
    if (current.loading || remaining === 0) return
    const sideOffset = direction === "below" ? current.fromStart.length : current.fromEnd.length
    const count = Math.min(CONTEXT_EXPANSION_STEP, remaining)
    const generation = contextGenerationRef.current
    setContextGaps((gaps) => ({ ...gaps, [key]: { ...current, loading: direction, error: null } }))
    try {
      const response = await invoke<FileContextResponse>("get_file_context", { request: { path: data.file.path, commit_oid: group.commit?.oid ?? null, updated_revision: group.commit ? null : updatedRevision, workspace_paths: group.commit ? [] : workspacePaths, hunk_index: hunkIndex, direction, offset: sideOffset, count } })
      if (generation !== contextGenerationRef.current) return
      setContextGaps((gaps) => {
        const latest = gaps[key] ?? current
        return { ...gaps, [key]: {
          ...latest,
          fromStart: direction === "below" ? [...latest.fromStart, ...response.lines] : latest.fromStart,
          fromEnd: direction === "above" ? [...response.lines, ...latest.fromEnd] : latest.fromEnd,
          totalAvailable: response.total_available,
          loading: null,
          error: null,
        } }
      })
    } catch (error) {
      if (generation !== contextGenerationRef.current) return
      setContextGaps((gaps) => ({ ...gaps, [key]: { ...(gaps[key] ?? current), loading: null, error: errorMessage(error, "Unable to load more context.") } }))
    }
  }

  function updateVisibleFile(container: HTMLDivElement) {
    const sections = [...container.querySelectorAll<HTMLElement>("[data-file-path]")]
    let visible = sections[0]
    for (const section of sections) {
      if (section.offsetTop <= container.scrollTop + 56) visible = section; else break
    }
    if (visible?.dataset.filePath) onFileVisible(visible.dataset.filePath)
  }

  const renderRow = (group: DiffGroup, data: DiffData, hunkIndex: number, indexed: IndexedLine, preferredSide?: "old" | "new") => {
    const { line, index: lineIndex } = indexed
    const commitOid = group.commit?.oid ?? null
    const applies = selection?.path === data.file.path && selection.commitOid === commitOid && selection.hunkIndex === hunkIndex && selection.preferredSide === preferredSide
    const low = applies ? Math.min(selection.startIndex, selection.endIndex) : -1
    const high = applies ? Math.max(selection.startIndex, selection.endIndex) : -1
    const selected = lineIndex >= low && lineIndex <= high && line.kind !== "no_newline_marker"
    const colorIndex = data.commitColorIndexes?.[hunkIndex]?.[lineIndex] ?? (group.commit ? group.colorIndex : null)
    return <DiffRow path={data.file.path} line={line} side={preferredSide} colorIndex={colorIndex} selected={selected} rangeStart={selected && lineIndex === low} rangeEnd={selected && lineIndex === high} onPointerDown={(event) => { if (event.button !== 0 || line.kind === "no_newline_marker") return; event.preventDefault(); event.currentTarget.focus(); beginSelection(data.file.path, commitOid, hunkIndex, lineIndex, event.shiftKey, preferredSide) }} onPointerEnter={() => { if (line.kind !== "no_newline_marker") extendSelection(data.file.path, commitOid, hunkIndex, lineIndex, preferredSide) }} onKeyDown={(event) => { if (event.key !== "Enter" && event.key !== " ") return; event.preventDefault(); selectByKeyboard(data.file.path, commitOid, hunkIndex, lineIndex, event.shiftKey, preferredSide) }} />
  }

  const composerAfter = (group: DiffGroup, data: DiffData, hunkIndex: number, indices: number[]) => {
    if (!composerOpen || selection?.path !== data.file.path || selection.commitOid !== (group.commit?.oid ?? null) || selection.hunkIndex !== hunkIndex || !selectedAnchor) return null
    const high = Math.max(selection.startIndex, selection.endIndex)
    if (!indices.includes(high)) return null
    return <InlineComposer anchor={selectedAnchor} sideLabel={selectedSideLabel} count={selectedRows(selection, selectedDiff).length} draft={draft} error={draftError} onDraft={setDraft} onClose={closeComposer} onSave={saveDraft} onSendNow={onSendNow ? sendDraftNow : null} sending={liveSending} />
  }

  const threadsAfter = (group: DiffGroup, data: DiffData, hunkIndex: number, indices: number[]) => {
    const hunk = data.patch.hunks[hunkIndex]
    const commitOid = group.commit?.oid ?? null
    const matches = threads.filter((thread) => {
      const anchor = thread.anchor
      if (!anchor || !hunk || (anchor.path !== data.file.path && anchor.path !== data.file.previous_path) || anchor.commit_oid !== commitOid) return false
      const hunkStart = anchor.side === "old" ? hunk.old_start : hunk.new_start
      const hunkCount = anchor.side === "old" ? hunk.old_lines : hunk.new_lines
      const hunkEnd = hunkStart + Math.max(hunkCount, 1) - 1
      if (anchor.hunk_header !== hunk.header && (anchor.start_line > hunkEnd || anchor.end_line < hunkStart)) return false
      const exactIndex = hunk.lines.findIndex((line) => (anchor.side === "old" ? line.old_line : line.new_line) === anchor.end_line)
      const targetIndex = exactIndex >= 0 ? exactIndex : hunk.lines.length - 1
      return indices.includes(targetIndex)
    })
    if (!matches.length) return null
    return <div className="inline-thread-row">{matches.map((thread) => <CodeThread key={thread.id} thread={thread} onMessage={onThreadMessage} onState={onThreadState} sending={liveSending} />)}</div>
  }

  const renderExpandedContext = (path: string, lines: DiffLine[], keyPrefix: string) => view === "unified" ?
    <div className="diff-table expanded-context-lines">{lines.map((line) => <ExpandedContextRow key={`${keyPrefix}:${line.old_line}:${line.new_line}`} path={path} line={line} />)}</div> :
    <div className="split-diff-table expanded-context-lines">{lines.map((line) => <div className="split-diff-row" key={`${keyPrefix}:${line.old_line}:${line.new_line}`}><div className="split-diff-cell"><ExpandedContextRow path={path} line={line} side="old" /></div><div className="split-diff-cell"><ExpandedContextRow path={path} line={line} side="new" /></div></div>)}</div>

  const renderContextGap = (group: DiffGroup, data: DiffData, gapIndex: number) => {
    const beforeHunkIndex = gapIndex > 0 ? gapIndex - 1 : null
    const afterHunkIndex = gapIndex < data.patch.hunks.length ? gapIndex : null
    const beforeHunk = beforeHunkIndex === null ? undefined : data.patch.hunks[beforeHunkIndex]
    const afterHunk = afterHunkIndex === null ? undefined : data.patch.hunks[afterHunkIndex]
    const exactAvailable = afterHunk ? contextBeforeHunk(afterHunk, beforeHunk) : null
    const key = contextGapKey(group.commit?.oid ?? null, data.file.path, gapIndex)
    const gap = contextGaps[key] ?? emptyContextGap()
    const totalAvailable = gap.totalAvailable ?? exactAvailable
    const remaining = totalAvailable === null ? null : Math.max(0, totalAvailable - gap.fromStart.length - gap.fromEnd.length)
    const canRevealAbove = afterHunkIndex !== null && (remaining === null || remaining > 0) && (exactAvailable === null || exactAvailable > 0)
    const canRevealBelow = beforeHunkIndex !== null && (remaining === null || remaining > 0) && (afterHunk ? (exactAvailable ?? 0) > 0 : mayHaveContextAfter(beforeHunk!))
    if (!gap.fromStart.length && !gap.fromEnd.length && !canRevealAbove && !canRevealBelow && !gap.error) return null
    const lineCount = Math.min(CONTEXT_EXPANSION_STEP, remaining ?? CONTEXT_EXPANSION_STEP)
    return <div className="context-gap" role="rowgroup" aria-label="Collapsed unchanged lines">
      {gap.fromStart.length > 0 && renderExpandedContext(data.file.path, gap.fromStart, `${key}:start`)}
      {(canRevealAbove || canRevealBelow || gap.error) && <div className="context-expander" role="row">
        <div className="context-expander-cell" role="cell">
          <div className="context-expander-actions">
            {canRevealBelow && <Button type="button" variant="ghost" size="sm" disabled={gap.loading !== null} onClick={() => void expandContext(group, data, beforeHunkIndex!, "below")} aria-label={`Show ${lineCount} lines below`}><ChevronsDown className="icon-sm" />{gap.loading === "below" && <LoaderCircle className="icon-sm spin" />}Show {lineCount} Lines Below</Button>}
            <span className="context-hidden-count">{remaining === null ? "More context" : `${remaining} hidden ${remaining === 1 ? "line" : "lines"}`}</span>
            {canRevealAbove && <Button type="button" variant="ghost" size="sm" disabled={gap.loading !== null} onClick={() => void expandContext(group, data, afterHunkIndex!, "above")} aria-label={`Show ${lineCount} lines above`}><ChevronsUp className="icon-sm" />{gap.loading === "above" && <LoaderCircle className="icon-sm spin" />}Show {lineCount} Lines Above</Button>}
          </div>
          {gap.error && <span className="context-error" role="alert">{gap.error}</span>}
        </div>
      </div>}
      {gap.fromEnd.length > 0 && renderExpandedContext(data.file.path, gap.fromEnd, `${key}:end`)}
    </div>
  }

  return <section id="diff-view" className="diff-pane" aria-labelledby="diff-heading" tabIndex={-1}>
    <div className="diff-toolbar"><FileCode2 className="icon" /><strong id="diff-heading">All Changed Files</strong>{files.status === "ready" && <Badge variant="outline">{files.data.length}</Badge>}<span className="toolbar-spacer" /><div className="diff-view-toggle" role="group" aria-label="Diff layout"><Button type="button" size="sm" variant={view === "unified" ? "secondary" : "ghost"} aria-pressed={view === "unified"} onClick={() => onViewChange("unified")}>Merged</Button><Button type="button" size="sm" variant={view === "split" ? "secondary" : "ghost"} aria-pressed={view === "split"} onClick={() => onViewChange("split")}>Side by Side</Button></div></div>
    <div className="diff-context"><GitBranch className="icon-sm" /><strong>{scopeLabel}</strong><span>· Scroll all files · Click, drag, or Shift-click a line range</span>{scopeOid === null && workspacePaths.length > 0 && <Badge variant="outline" className="live-workspace-badge"><RefreshCw className="icon-sm" />{updatedRevision ? `Agent Revision ${shortOid(updatedRevision)}` : "Live Workspace"}</Badge>}</div>
    <div className="diff-scroll" onScroll={(event) => updateVisibleFile(event.currentTarget)}>
      {(diffs.status === "idle" || diffs.status === "loading") && <DiffSkeleton />}
      {diffs.status === "error" && <div className="center-state"><InlineError message={diffs.message} onRetry={onRetry} /></div>}
      {diffs.status === "ready" && diffs.data.length === 0 && <EmptyState title="No Changed Files" detail="This scope has no files to review." />}
      {diffs.status === "ready" && diffs.data.map((group) => <section className={`diff-commit-group ${group.commit ? `commit-${group.colorIndex + 1}` : ""}`} key={group.commit?.oid ?? "range"}>
        {group.commit && <header className={`diff-commit-heading commit-${group.colorIndex + 1}`}>
          <GitCommitHorizontal className="icon" /><div className="diff-commit-copy"><strong>{group.commit.subject}</strong><span><span className="mono">{shortOid(group.commit.oid)}</span>{group.commit.gitbutler_change_id && <span className="mono">Change-Id {group.commit.gitbutler_change_id}</span>}<span>{group.commit.author_name}</span></span></div><Badge variant="outline">{group.diffs.length} {group.diffs.length === 1 ? "file" : "files"}</Badge>
        </header>}
        {group.diffs.map((data) => {
          const commitOid = group.commit?.oid ?? null
          const sectionId = fileSectionId(data.file.path, commitOid)
          const seen = isFileSeen(data.file)
          return <section id={sectionId} data-file-path={data.file.path} className={`diff-file-section ${seen ? "seen" : ""}`} key={`${commitOid ?? "range"}:${data.file.path}`} aria-labelledby={`${sectionId}-heading`}>
            <div className={`diff-file-heading commit-${group.colorIndex + 1}`}><FileCode2 className="icon-sm" /><div className="breadcrumb"><span className="path-dim">{data.file.path.includes("/") ? `${data.file.path.slice(0, data.file.path.lastIndexOf("/"))}/` : ""}</span><strong id={`${sectionId}-heading`}>{data.file.path.split("/").at(-1)}</strong></div><span className="toolbar-spacer" />{seen ? <Badge variant="outline" className="seen-badge"><Check className="icon-sm" />Seen</Badge> : <Badge variant="outline">{titleCase(data.file.status)}</Badge>}<Button type="button" variant="ghost" size="sm" onClick={() => onFileSeenChange(data.file, !seen)}>{seen ? "Show File" : "Mark Seen"}</Button></div>
            {!seen && data.patch.binary && <EmptyState title="Binary File" detail="A text diff is not available for this file." />}
            {!seen && !data.patch.binary && data.patch.hunks.length === 0 && <EmptyState title="No Text Changes" detail="This scope has no displayable line changes." />}
            {!seen && !data.patch.binary && <div className={`file-diff ${view === "split" ? "split-diff" : ""}`} role="table" aria-label={`${view === "split" ? "Side-by-side" : "Merged"} diff for ${data.file.path}`}>
              {view === "split" && <div className="split-column-headings" role="row"><span role="columnheader">Before</span><span role="columnheader">After</span></div>}
              {renderContextGap(group, data, 0)}
              {data.patch.hunks.map((hunk, hunkIndex) => <Fragment key={`${hunk.header}-${hunkIndex}`}>
                <div role="rowgroup">
                  <div className="hunk-header" role="row"><span role="cell">{hunk.header}</span></div>
                  {view === "unified" ? <div className="diff-table">{hunk.lines.map((line, lineIndex) => <div key={`${hunkIndex}-${lineIndex}`}>{renderRow(group, data, hunkIndex, { line, index: lineIndex })}{composerAfter(group, data, hunkIndex, [lineIndex])}{threadsAfter(group, data, hunkIndex, [lineIndex])}</div>)}</div> :
                    <div className="split-diff-table">{splitRows(hunk.lines).map((row, rowIndex) => <div key={`${hunkIndex}-${rowIndex}`}><div className="split-diff-row"><div className="split-diff-cell">{row.old ? renderRow(group, data, hunkIndex, row.old, "old") : <div className="diff-row split-side empty" aria-hidden="true"><span className="line-no" /><span className="sign" /><span className="code-cell"> </span></div>}</div><div className="split-diff-cell">{row.new ? renderRow(group, data, hunkIndex, row.new, "new") : <div className="diff-row split-side empty" aria-hidden="true"><span className="line-no" /><span className="sign" /><span className="code-cell"> </span></div>}</div></div>{composerAfter(group, data, hunkIndex, [row.old?.index ?? -1, row.new?.index ?? -1])}{threadsAfter(group, data, hunkIndex, [row.old?.index ?? -1, row.new?.index ?? -1])}</div>)}</div>}
                </div>
                {renderContextGap(group, data, hunkIndex + 1)}
              </Fragment>)}
            </div>}
          </section>
        })}
      </section>)}
    </div>
  </section>
}

function DiffRow({ path, line, side, colorIndex, selected, rangeStart, rangeEnd, onPointerDown, onPointerEnter, onKeyDown }: { path: string; line: DiffLine; side?: "old" | "new"; colorIndex: number | null; selected: boolean; rangeStart: boolean; rangeEnd: boolean; onPointerDown: React.PointerEventHandler<HTMLDivElement>; onPointerEnter: React.PointerEventHandler<HTMLDivElement>; onKeyDown: React.KeyboardEventHandler<HTMLDivElement> }) {
  const selectable = line.kind !== "no_newline_marker"
  const prefix = line.kind === "addition" ? "+" : line.kind === "deletion" ? "−" : line.kind === "no_newline_marker" ? "\\" : " "
  const displayLine = side === "old" ? line.old_line : line.new_line ?? line.old_line
  const highlighted = highlightCode(path, line.content)
  return <div className={`diff-row ${side ? "split-side" : ""} ${line.kind} ${colorIndex === null ? "" : `commit-${colorIndex + 1}`} ${selected ? "range-selected" : ""} ${rangeStart ? "range-start" : ""} ${rangeEnd ? "range-end" : ""}`} role="row" tabIndex={selectable ? 0 : undefined} aria-selected={selectable ? selected : undefined} aria-label={selectable ? `${side ? `${titleCase(side)} side, ` : ""}physical diff row ${displayLine}. ${selected ? "Selected." : "Press Enter or Space to select."}` : undefined} onPointerDown={onPointerDown} onPointerEnter={onPointerEnter} onKeyDown={onKeyDown}>
    {side ? <span className="line-no" role="cell">{displayLine}</span> : <><span className="line-no" role="cell">{line.old_line}</span><span className="line-no" role="cell">{line.new_line}</span></>}<span className="sign" aria-hidden="true">{prefix}</span><span className="code-cell" role="cell">{highlighted === null ? line.content || " " : <span className={`syntax language-${syntaxForPath(path)}`} dangerouslySetInnerHTML={{ __html: highlighted }} />}</span>
  </div>
}

function ExpandedContextRow({ path, line, side }: { path: string; line: DiffLine; side?: "old" | "new" }) {
  const displayLine = side === "old" ? line.old_line : line.new_line ?? line.old_line
  const highlighted = highlightCode(path, line.content)
  return <div className={`diff-row expanded-context-row ${side ? "split-side" : ""} context`} role="row" aria-label={`${side ? `${titleCase(side)} side, ` : ""}expanded context line ${displayLine}`}>
    {side ? <span className="line-no" role="cell">{displayLine}</span> : <><span className="line-no" role="cell">{line.old_line}</span><span className="line-no" role="cell">{line.new_line}</span></>}<span className="sign" aria-hidden="true"> </span><span className="code-cell" role="cell">{highlighted === null ? line.content || " " : <span className={`syntax language-${syntaxForPath(path)}`} dangerouslySetInnerHTML={{ __html: highlighted }} />}</span>
  </div>
}

function CodeThread({ thread, onMessage, onState, sending }: { thread: ReviewThread; onMessage: (threadId: string, message: string) => Promise<boolean>; onState: (threadId: string, state: ThreadState) => Promise<void>; sending: boolean }) {
  const [reply, setReply] = useState("")
  const [error, setError] = useState("")
  async function sendReply() {
    const message = reply.trim()
    if (!message) { setError("Add a reply before sending."); return }
    if (await onMessage(thread.id, message)) { setReply(""); setError("") }
  }
  const collapsed = thread.state !== "open"
  return <article id={`thread-${thread.id}`} className={`code-thread ${collapsed ? "collapsed" : ""} ${thread.state === "closed" ? "closed" : ""}`}>
    <header className="code-thread-header"><MessageSquare className="icon-sm" /><Button type="button" variant="ghost" className="thread-toggle" onClick={() => !thread.staged && void onState(thread.id, collapsed ? "open" : "minimized")} disabled={thread.staged}><strong>{thread.title}</strong><span className="mono">#{thread.id.slice(0, 8)}</span></Button><Badge variant="outline">{threadDeliveryLabel(thread)}</Badge>{!thread.staged && <><Button type="button" variant="ghost" size="icon" onClick={() => void onState(thread.id, collapsed ? "open" : "minimized")} aria-label={collapsed ? "Expand thread" : "Minimize thread"}>{collapsed ? <ChevronRight className="icon-sm" /> : <Minus className="icon-sm" />}</Button><Button type="button" variant="ghost" size="icon" onClick={() => void onState(thread.id, thread.state === "closed" ? "open" : "closed")} aria-label={thread.state === "closed" ? "Reopen thread" : "Close thread"}>{thread.state === "closed" ? <RotateCcw className="icon-sm" /> : <CircleCheck className="icon-sm" />}</Button></>}</header>
    {!collapsed && <div className="code-thread-body"><div className="thread-messages">{thread.messages.map((message) => <div className={`thread-message ${message.author}`} key={message.id}><span>{message.author === "agent" ? "Agent" : "You"}</span><p>{message.text}</p></div>)}</div>{!thread.staged && <div className="thread-reply"><Label htmlFor={`thread-reply-${thread.id}`}>Reply</Label><Textarea id={`thread-reply-${thread.id}`} value={reply} onChange={(event) => setReply(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) { event.preventDefault(); void sendReply() } }} placeholder="Reply to the agent…" />{error && <span className="form-error" role="alert">{error}</span>}<Button type="button" size="sm" disabled={sending} onClick={() => void sendReply()}>{sending && <LoaderCircle className="icon-sm spin" />}Send Reply</Button></div>}</div>}
  </article>
}

function threadDeliveryLabel(thread: ReviewThread) {
  if (thread.state === "closed") return "Closed"
  const labels: Record<ThreadDelivery, string> = { staged: "Staged", sent: "Sent", acknowledged: "Acknowledged", changes_ready: "Changes Ready", failed: "Failed" }
  return labels[thread.delivery]
}

function InlineComposer({ anchor, sideLabel, count, draft, error, onDraft, onClose, onSave, onSendNow, sending }: { anchor: Anchor; sideLabel: "old" | "new" | "mixed"; count: number; draft: FindingDraft; error: string; onDraft: (draft: FindingDraft) => void; onClose: () => void; onSave: () => void; onSendNow: (() => void) | null; sending: boolean }) {
  return <div className="inline-composer-row"><div className="inline-composer-wrap"><div className="composer">
    <div className="composer-anchor"><MapPin className="icon-sm" /><span>{sideLabel} · {anchorLabel(anchor)}</span><span className="toolbar-spacer" />{anchor.commit_oid && <span>commit {shortOid(anchor.commit_oid)}</span>}<Button type="button" variant="ghost" size="icon" className="composer-close" onClick={onClose} aria-label="Close inline finding"><X className="icon-sm" /></Button></div>
    <div className="inline-composer-body" onKeyDown={(event) => { if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) { event.preventDefault(); onSave() } }}>
      <div className="inline-meta-fields"><FieldSelect label="Intent" value={draft.intent} values={INTENTS} onValue={(value) => onDraft({ ...draft, intent: value as Intent })} /><FieldSelect label="Category" value={draft.category} values={CATEGORIES} onValue={(value) => onDraft({ ...draft, category: value as Category })} /></div>
      <div className="field inline-feedback-field"><Label htmlFor="inline-feedback">Feedback</Label><Textarea id="inline-feedback" value={draft.feedback} onChange={(event) => onDraft({ ...draft, feedback: event.target.value })} placeholder="Describe what you found and what should change…" /><span className="field-help">Include enough context and a clear outcome for the coding agent.</span></div>
      <div className="composer-actions">{error ? <span className="form-error" role="alert">{error}</span> : <span className="muted">Anchored to {count} selected {count === 1 ? "row" : "rows"}</span>}<span className="muted"><kbd>Esc</kbd> close</span><span className="muted"><kbd>⌘/Ctrl ↵</kbd> save</span>{onSendNow && <Button type="button" variant="outline" size="sm" disabled={sending} onClick={onSendNow}>{sending && <LoaderCircle className="icon-sm spin" />}Send Now</Button>}<Button type="button" size="sm" onClick={onSave}>{onSendNow ? "Add to Batch" : "Save Finding"}</Button></div>
    </div>
  </div></div></div>
}

function FieldSelect({ label, value, values, onValue }: { label: string; value: string; values: readonly string[]; onValue: (value: string) => void }) {
  return <div className="field"><Label>{label}</Label><Select value={value} onValueChange={onValue}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent>{values.map((item) => <SelectItem key={item} value={item}>{titleCase(item)}</SelectItem>)}</SelectContent></Select></div>
}

function ReviewPane({ snapshot, scopeOid, findings, summary, onSummaryChange, onAdd, onRemove, liveSessionId, liveEvents, threads, liveError, onSendNow, onThreadMessage, onThreadState, liveSending }: { snapshot: Snapshot | null; scopeOid: string | null; findings: Finding[]; summary: string; onSummaryChange: (value: string) => void; onAdd: (finding: Finding) => void; onRemove: (key: string) => void; liveSessionId: string | null; liveEvents: LiveEvent[]; threads: ReviewThread[]; liveError: string | null; onSendNow: (feedback: string, anchor: Anchor | null) => Promise<boolean>; onThreadMessage: (threadId: string, message: string) => Promise<boolean>; onThreadState: (threadId: string, state: ThreadState) => Promise<void>; liveSending: boolean }) {
  const [tab, setTab] = useState<PanelTab>("findings")
  const [generalOpen, setGeneralOpen] = useState(false)
  const [draft, setDraft] = useState<FindingDraft>(emptyDraft)
  const payload = useMemo(() => ({ summary: summary.trim() || null, snapshot: snapshot ? { worktree: snapshot.repository.worktree, range: snapshot.range, commit_oid: scopeOid } : null, findings: findings.map(({ key: _key, ...finding }) => finding) }), [summary, snapshot, scopeOid, findings])
  const ready = findings.every((item) => item.observation.trim() && item.requested_change.trim())
  const tabs: PanelTab[] = liveSessionId ? ["findings", "session", "general", "payload"] : ["findings", "general", "payload"]
  function saveGeneral() { const feedback = draft.feedback.trim(); if (!feedback) return; onAdd({ key: uniqueKey(), intent: draft.intent, category: draft.category, title: deriveTitle(feedback), observation: feedback, requested_change: feedback, anchor: null }); setDraft(emptyDraft()); setGeneralOpen(false) }
  async function sendGeneralNow() { const feedback = draft.feedback.trim(); if (!feedback) return; if (await onSendNow(feedback, null)) { setDraft(emptyDraft()); setGeneralOpen(false); setTab("session") } }
  return <aside className="review-panel" aria-label="Review findings">
    <div className="panel-tabs" role="tablist" aria-label="Review panel">{tabs.map((name) => <Button key={name} type="button" role="tab" variant="ghost" className="panel-tab" aria-selected={tab === name} onClick={() => setTab(name)}>{name === "findings" && liveSessionId ? "Threads" : titleCase(name)}{name === "findings" && <Badge>{liveSessionId ? threads.length : findings.length}</Badge>}{name === "session" && <Badge>{liveEvents.filter((event) => event.type !== "session.started").length}</Badge>}</Button>)}</div>
    <div className="review-scroll">
      {tab === "findings" && (liveSessionId ? <ThreadSidebar threads={threads} onRemove={onRemove} onMessage={onThreadMessage} onState={onThreadState} sending={liveSending} /> : <><div className="quality-hint"><Check className="icon-sm" /><span>Findings include evidence, requested action, stable code anchors & the attributed commit.</span></div><section className="review-section"><div className="section-label"><span>Saved Findings</span><span>{findings.length}</span></div>{findings.map((finding) => <article className="finding-card" key={finding.key}><div className="finding-head"><span className={`dot ${finding.intent === "must_fix" ? "dot-red" : "dot-yellow"}`} /><Badge variant="outline">{titleCase(finding.intent)}</Badge><span className="finding-location truncate">{finding.anchor ? anchorLabel(finding.anchor) : "General"}</span><Button type="button" variant="ghost" size="icon" className="finding-remove" onClick={() => onRemove(finding.key)} aria-label={`Remove ${finding.title}`}><Trash2 className="icon-sm" /></Button></div><div className="finding-title">{finding.title}</div><div className="finding-copy">{finding.requested_change}</div></article>)}{findings.length === 0 && <p className="empty-copy">No saved findings yet.</p>}</section><section className="review-section"><div className="section-label"><span>Add Feedback in the Diff</span></div><div className="comment-in-place-hint"><MessageSquare className="icon" /><div><strong>Click any code line</strong><span>Drag across physical rows or Shift-click to select a range. The editor opens directly below it.</span></div></div></section></>)}
      {tab === "session" && liveSessionId && <LiveTimeline sessionId={liveSessionId} events={liveEvents} error={liveError} />}
      {tab === "general" && <><section className="review-section"><div className="section-label"><span>Review Summary</span><span>Selected scope</span></div><div className="field"><Label htmlFor="summary">What should the agent understand overall?</Label><Textarea id="summary" className="summary-editor" value={summary} onChange={(event) => onSummaryChange(event.target.value)} placeholder="Summarize the review outcome…" /><span className="field-help">This becomes the top-level payload summary.</span></div></section><section className="review-section"><div className="section-label"><span>General Finding</span></div>{!generalOpen ? <Button type="button" variant="outline" onClick={() => setGeneralOpen(true)}>Add General Finding</Button> : <div className="composer general-composer"><div className="composer-body"><div className="field-row"><FieldSelect label="Intent" value={draft.intent} values={INTENTS} onValue={(value) => setDraft({ ...draft, intent: value as Intent })} /><FieldSelect label="Category" value={draft.category} values={CATEGORIES} onValue={(value) => setDraft({ ...draft, category: value as Category })} /></div><div className="field"><Label htmlFor="general-feedback">Feedback</Label><Textarea id="general-feedback" value={draft.feedback} onChange={(event) => setDraft({ ...draft, feedback: event.target.value })} placeholder="Describe what you found and what should change…" /><span className="field-help">Include enough context and a clear outcome for the coding agent.</span></div><div className="composer-actions"><Button type="button" variant="ghost" size="sm" onClick={() => { setGeneralOpen(false); setDraft(emptyDraft()) }}>Cancel</Button>{liveSessionId && <Button type="button" variant="outline" size="sm" disabled={liveSending} onClick={() => void sendGeneralNow()}>{liveSending && <LoaderCircle className="icon-sm spin" />}Send Now</Button>}<Button type="button" size="sm" onClick={saveGeneral}>{liveSessionId ? "Add to Batch" : "Save Finding"}</Button></div></div></div>}</section></>}
      {tab === "payload" && <><section className="review-section"><div className="section-label"><span>Payload Readiness</span><Badge className={ready ? "badge-green" : "badge-warning"}>{ready ? "Valid" : "Needs Attention"}</Badge></div><div className="check-list"><ReadinessItem ready={Boolean(snapshot)} title="Stable snapshot" detail="Review range and commit object IDs are captured." /><ReadinessItem ready={ready} title="Actionable requests" detail="Every finding has a requested change." /><ReadinessItem ready={true} title="No drafts" detail="Only saved findings appear in this preview." /></div></section><section className="review-section"><div className="section-label"><span>JSON Draft Preview</span></div><pre className="json-view">{JSON.stringify(payload, null, 2)}</pre></section></>}
    </div>
  </aside>
}

function ThreadSidebar({ threads, onRemove, onMessage, onState, sending }: { threads: ReviewThread[]; onRemove: (key: string) => void; onMessage: (threadId: string, message: string) => Promise<boolean>; onState: (threadId: string, state: ThreadState) => Promise<void>; sending: boolean }) {
  const open = threads.filter((thread) => thread.state !== "closed")
  const closed = threads.filter((thread) => thread.state === "closed")
  return <><div className="quality-hint"><MessageSquare className="icon-sm" /><span>Each anchored action has 1 tracking ID shared by the diff, sidebar & agent.</span></div><section className="review-section thread-sidebar"><div className="section-label"><span>Open Threads</span><span>{open.length}</span></div>{open.map((thread) => <SidebarThreadCard key={thread.id} thread={thread} onRemove={onRemove} onMessage={onMessage} onState={onState} sending={sending} />)}{open.length === 0 && <p className="empty-copy">Select code to start a review thread.</p>}</section>{closed.length > 0 && <section className="review-section thread-sidebar closed-threads"><div className="section-label"><span>Closed</span><span>{closed.length}</span></div>{closed.map((thread) => <SidebarThreadCard key={thread.id} thread={thread} onRemove={onRemove} onMessage={onMessage} onState={onState} sending={sending} />)}</section>}</>
}

function SidebarThreadCard({ thread, onRemove, onMessage, onState, sending }: { thread: ReviewThread; onRemove: (key: string) => void; onMessage: (threadId: string, message: string) => Promise<boolean>; onState: (threadId: string, state: ThreadState) => Promise<void>; sending: boolean }) {
  const [reply, setReply] = useState("")
  const collapsed = thread.state !== "open"
  async function sendReply() { const message = reply.trim(); if (message && await onMessage(thread.id, message)) setReply("") }
  function reveal() {
    if (thread.anchor) document.getElementById(`thread-${thread.id}`)?.scrollIntoView({ block: "center" })
  }
  return <article className={`sidebar-thread-card ${collapsed ? "collapsed" : ""}`}><div className="sidebar-thread-head"><Button type="button" variant="ghost" className="sidebar-thread-main" onClick={reveal}><span className="sidebar-thread-title">{thread.title}</span><span className="sidebar-thread-meta"><span className="mono">#{thread.id.slice(0, 8)}</span><span>{thread.anchor ? anchorLabel(thread.anchor) : "General"}</span></span></Button><Badge variant="outline">{threadDeliveryLabel(thread)}</Badge>{thread.staged ? <Button type="button" variant="ghost" size="icon" onClick={() => onRemove(thread.id)} aria-label="Remove staged thread"><Trash2 className="icon-sm" /></Button> : <Button type="button" variant="ghost" size="icon" onClick={() => void onState(thread.id, collapsed ? "open" : "minimized")} aria-label={thread.state === "closed" ? "Reopen thread" : collapsed ? "Expand thread" : "Minimize thread"}>{thread.state === "closed" ? <RotateCcw className="icon-sm" /> : collapsed ? <ChevronRight className="icon-sm" /> : <Minus className="icon-sm" />}</Button>}</div>{!collapsed && <div className="sidebar-thread-body"><p>{thread.messages.at(-1)?.text}</p>{!thread.staged && <div className="sidebar-thread-reply"><Label htmlFor={`sidebar-reply-${thread.id}`}>Reply</Label><Textarea id={`sidebar-reply-${thread.id}`} value={reply} onChange={(event) => setReply(event.target.value)} placeholder="Reply to the agent…" /><Button type="button" size="sm" disabled={sending || !reply.trim()} onClick={() => void sendReply()}>Send</Button></div>}<div className="sidebar-thread-actions">{!thread.staged && <Button type="button" variant="ghost" size="sm" onClick={() => void onState(thread.id, thread.state === "closed" ? "open" : "closed")}>{thread.state === "closed" ? <RotateCcw className="icon-sm" /> : <CircleCheck className="icon-sm" />}{thread.state === "closed" ? "Reopen" : "Close"}</Button>}</div></div>}</article>
}

function LiveTimeline({ sessionId, events, error }: { sessionId: string; events: LiveEvent[]; error: string | null }) {
  const [answers, setAnswers] = useState<Record<string, string>>({})
  const [sending, setSending] = useState<string | null>(null)
  const [answerError, setAnswerError] = useState<string | null>(null)
  async function sendAnswer(eventId: string) {
    const answer = answers[eventId]?.trim()
    if (!answer) { setAnswerError("Add an answer before sending."); return }
    setSending(eventId); setAnswerError(null)
    try {
      await invoke("send_live_answer", { request: { reply_to: eventId, answer } })
      setAnswers((current) => ({ ...current, [eventId]: "" }))
    } catch (sendError) { setAnswerError(errorMessage(sendError, "Unable to send the answer.")) }
    finally { setSending(null) }
  }
  const visible = events.filter((event) => event.type !== "session.started")
  return <><div className="quality-hint live-session-hint"><span className="live-dot" /><span>Live MCP session <span className="mono">{sessionId.slice(0, 8)}</span></span></div><section className="review-section live-timeline" aria-label="Live agent timeline">
    <div className="section-label"><span>Session Timeline</span><span>{visible.length}</span></div>
    {(error || answerError) && <span className="form-error live-timeline-error" role="alert">{answerError || error}</span>}
    {visible.map((event) => {
      const fromAgent = event.type.startsWith("agent.")
      const question = event.type === "agent.question.asked"
      const answered = question && events.some((candidate) => candidate.type === "human.answer.sent" && candidate.reply_to === event.event_id)
      const actions = Array.isArray(event.payload.actions) ? event.payload.actions.filter((item): item is string => typeof item === "string") : []
      const questions = Array.isArray(event.payload.questions) ? event.payload.questions : []
      const findings = Array.isArray(event.payload.findings) ? event.payload.findings.length : 0
      const text = typeof event.payload.feedback === "string" ? event.payload.feedback : typeof event.payload.message === "string" ? event.payload.message : typeof event.payload.question === "string" ? event.payload.question : typeof event.payload.answer === "string" ? event.payload.answer : null
      return <article className={`timeline-event ${fromAgent ? "from-agent" : "from-reviewer"}`} key={event.event_id}>
        <div className="timeline-event-head"><Badge variant="outline">{fromAgent ? "Agent" : "Reviewer"}</Badge><strong>{liveEventTitle(event.type)}</strong><span className="toolbar-spacer" /><span className="timeline-seq mono">#{event.seq}</span></div>
        {text && <p>{text}</p>}
        {findings > 0 && <p>{findings} structured {findings === 1 ? "finding" : "findings"} sent.</p>}
        {typeof event.payload.revision === "string" && <p>Revision <span className="mono">{event.payload.revision}</span> is ready for a follow-up review.</p>}
        {Array.isArray(event.payload.changed_paths) && event.payload.changed_paths.length > 0 && <p>{event.payload.changed_paths.length} changed {event.payload.changed_paths.length === 1 ? "path" : "paths"} reported.</p>}
        {Array.isArray(event.payload.verification) && event.payload.verification.length > 0 && <ul className="timeline-list">{event.payload.verification.map((item, index) => <li key={`${event.event_id}:verification:${index}`}>{String(item)}</li>)}</ul>}
        {typeof event.payload.warning === "string" && event.payload.warning && <p className="timeline-warning">Warning: {event.payload.warning}</p>}
        {actions.length > 0 && <ol className="timeline-list">{actions.map((action, index) => <li key={`${event.event_id}:action:${index}`}>{action}</li>)}</ol>}
        {questions.length > 0 && <div className="timeline-questions">{questions.map((item, index) => {
          const question = typeof item === "object" && item && "question" in item ? String(item.question) : String(item)
          const blocking = typeof item === "object" && item && "blocking" in item && Boolean(item.blocking)
          const questionId = typeof item === "object" && item && "question_id" in item && typeof item.question_id === "string" ? item.question_id : null
          const planQuestionAnswered = questionId !== null && events.some((candidate) => candidate.type === "human.answer.sent" && candidate.reply_to === questionId)
          return <div className="timeline-plan-question" key={questionId ?? `${event.event_id}:question:${index}`}><p>{blocking ? "Blocking: " : ""}{question}</p>{questionId && !planQuestionAnswered && <div className="timeline-answer"><Label htmlFor={`answer-${questionId}`}>Reply to Agent</Label><Textarea id={`answer-${questionId}`} value={answers[questionId] ?? ""} onChange={(change) => setAnswers((current) => ({ ...current, [questionId]: change.target.value }))} placeholder="Answer this question…" /><Button type="button" size="sm" disabled={sending !== null} onClick={() => void sendAnswer(questionId)}>{sending === questionId && <LoaderCircle className="icon-sm spin" />}Send Answer</Button></div>}{planQuestionAnswered && <Badge className="badge-green"><Check className="icon-sm" />Answered</Badge>}</div>
        })}</div>}
        {question && !answered && <div className="timeline-answer"><Label htmlFor={`answer-${event.event_id}`}>Reply to Agent</Label><Textarea id={`answer-${event.event_id}`} value={answers[event.event_id] ?? ""} onChange={(change) => setAnswers((current) => ({ ...current, [event.event_id]: change.target.value }))} placeholder="Answer this question…" /><Button type="button" size="sm" disabled={sending !== null} onClick={() => void sendAnswer(event.event_id)}>{sending === event.event_id && <LoaderCircle className="icon-sm spin" />}Send Answer</Button></div>}
        {answered && <Badge className="badge-green"><Check className="icon-sm" />Answered</Badge>}
      </article>
    })}
    {visible.length === 0 && <p className="empty-copy">Waiting for feedback or agent updates.</p>}
  </section></>
}

function mergeLiveEvents(current: LiveEvent[], incoming: LiveEvent[]) {
  const byId = new Map(current.map((event) => [event.event_id, event]))
  for (const event of incoming) byId.set(event.event_id, event)
  return [...byId.values()].sort((left, right) => left.seq - right.seq)
}

function liveEventTitle(kind: string) {
  const titles: Record<string, string> = {
    "human.message.sent": "Message Sent",
    "human.batch.sent": "Batch Sent",
    "human.answer.sent": "Answer Sent",
    "agent.acknowledged": "Acknowledged",
    "agent.plan.proposed": "Action Plan",
    "agent.question.asked": "Question",
    "agent.message.sent": "Message",
    "agent.progress.updated": "Progress Update",
    "agent.changes.ready": "Changes Ready",
    "agent.failed": "Agent Error",
    "session.finished": "Session Finished",
    "session.cancelled": "Session Cancelled",
  }
  return titles[kind] ?? titleCase(kind.replaceAll(".", "_"))
}

function ReadinessItem({ ready, title, detail }: { ready: boolean; title: string; detail: string }) { return <div className="check-item"><span className={`check-icon ${ready ? "" : "not-ready"}`}>{ready ? "✓" : "!"}</span><span className="check-copy"><strong>{title}</strong><span>{detail}</span></span></div> }
function InlineError({ message, onRetry }: { message: string; onRetry: () => void }) { return <div role="alert" className="inline-error"><XCircle className="icon" /><span>{message}</span><Button type="button" variant="outline" size="sm" onClick={onRetry}><RefreshCw className="icon-sm" />Retry</Button></div> }
function EmptyState({ title, detail }: { title: string; detail: string }) { return <div className="empty-state"><FileDiff className="empty-icon" /><strong>{title}</strong><span>{detail}</span></div> }
function ListSkeleton({ rows }: { rows: number }) { return <div className="list-skeleton" aria-label="Loading">{Array.from({ length: rows }, (_, index) => <div key={index} />)}</div> }
function DiffSkeleton() { return <div className="diff-skeleton" aria-label="Loading diff">{Array.from({ length: 16 }, (_, index) => <div key={index} />)}</div> }
function TerminalView({ state, theme, onTheme }: { state: Exclude<TerminalState, null>; theme: Theme; onTheme: () => void }) { const submitted = state === "submitted"; return <div className="terminal"><Header theme={theme} onTheme={onTheme} snapshot={null} /><main><div className="terminal-card">{submitted ? <CheckCircle2 className="terminal-icon success" /> : <XCircle className="terminal-icon" />}<h1>Review {submitted ? "Submitted" : "Cancelled"}</h1><p>{submitted ? "Structured feedback was sent to the coding agent. You can close this window." : "The review session was cancelled. No feedback was submitted."}</p></div></main></div> }

export default App
