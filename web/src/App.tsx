import { useEffect, useMemo, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import {
  AlertTriangle, Check, CheckCircle2, ChevronRight, FileCode2, FileDiff,
  GitBranch, GitCommitHorizontal, LoaderCircle, MapPin, MessageSquare,
  Moon, RefreshCw, Send, Sun, Trash2, X, XCircle,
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

const INTENTS = ["must_fix", "should_fix", "question", "suggestion", "nit"] as const
const CATEGORIES = ["correctness", "security", "reliability", "performance", "maintainability", "tests", "documentation", "style", "other"] as const
const THEME_COLORS = { nord: "#2e3440", light: "#f7f8fa" } as const
const STATUS_CODES: Record<FileStatus, string> = { added: "A", modified: "M", deleted: "D", renamed: "R", copied: "C", type_changed: "T", unmerged: "U", unknown: "?" }

type Theme = keyof typeof THEME_COLORS
type Intent = (typeof INTENTS)[number]
type Category = (typeof CATEGORIES)[number]
type FileStatus = "added" | "modified" | "deleted" | "renamed" | "copied" | "type_changed" | "unmerged" | "unknown"
type DiffLineKind = "context" | "addition" | "deletion" | "no_newline_marker"
type Anchor = { path: string; side: "old" | "new"; start_line: number; end_line: number; hunk_header: string; commit_oid: string | null }
type Finding = { key: string; intent: Intent; category: Category; title: string; observation: string; requested_change: string; anchor: Anchor | null }
type FindingDraft = Pick<Finding, "intent" | "category"> & { feedback: string }
type LineSelection = { hunkIndex: number; startIndex: number; endIndex: number }
type Commit = { oid: string; gitbutler_change_id: string | null; parent_oids: string[]; author_name: string; author_email: string; authored_at: string; subject: string }
type Snapshot = {
  repository: { worktree: string; object_format: "sha1" | "sha256" }
  vcs: { backend: "git" } | { backend: "gitbutler"; workspace_ref: string; stack_id: string; stack_name: string; branch_name: string; applied: boolean }
  range: { base_ref: string; base_oid: string; head_ref: string; tip_oid: string; merge_base_oid: string }
  commits: Commit[]
  warnings: Array<{ code: string; message: string }>
}
type ChangedFile = { path: string; previous_path: string | null; status: FileStatus }
type DiffLine = { kind: DiffLineKind; old_line: number | null; new_line: number | null; content: string }
type DiffPatch = { binary: boolean; hunks: Array<{ header: string; old_start: number; old_lines: number; new_start: number; new_lines: number; lines: DiffLine[] }> }
type LoadState<T> = { status: "idle" | "loading" } | { status: "ready"; data: T } | { status: "error"; message: string }
type SessionState = { status: "loading" } | { status: "ready"; snapshot: Snapshot } | { status: "error"; message: string }
type TerminalState = "submitted" | "cancelled" | null
type PanelTab = "findings" | "general" | "payload"

let findingSequence = 0
const emptyDraft = (): FindingDraft => ({ intent: "should_fix", category: "correctness", feedback: "" })
const uniqueKey = () => globalThis.crypto?.randomUUID?.() ?? `finding-${Date.now()}-${findingSequence++}`
const titleCase = (value: string) => value.split("_").map((word) => word.charAt(0).toUpperCase() + word.slice(1)).join(" ")
const shortOid = (oid: string) => oid.slice(0, 8)
const errorMessage = (error: unknown, fallback: string) => error instanceof Error ? error.message : typeof error === "string" && error.trim() ? error : fallback
const anchorLabel = (anchor: Anchor) => `${anchor.path}:${anchor.start_line === anchor.end_line ? anchor.start_line : `${anchor.start_line}–${anchor.end_line}`}`
const deriveTitle = (observation: string) => {
  const first = observation.split(/\r?\n/).map((line) => line.trim()).find(Boolean) ?? "Review finding"
  return first.length <= 96 ? first : `${first.slice(0, 95).trimEnd()}…`
}

function App() {
  const [theme, setTheme] = useState<Theme>(() => document.documentElement.dataset.theme === "light" ? "light" : "nord")
  const [session, setSession] = useState<SessionState>({ status: "loading" })
  const [sessionAttempt, setSessionAttempt] = useState(0)
  const [scopeOid, setScopeOid] = useState<string | null>(null)
  const [files, setFiles] = useState<LoadState<ChangedFile[]>>({ status: "idle" })
  const [filesAttempt, setFilesAttempt] = useState(0)
  const [selectedPath, setSelectedPath] = useState<string | null>(null)
  const [diff, setDiff] = useState<LoadState<{ file: ChangedFile; patch: DiffPatch }>>({ status: "idle" })
  const [diffAttempt, setDiffAttempt] = useState(0)
  const [lineSelection, setLineSelection] = useState<LineSelection | null>(null)
  const [findings, setFindings] = useState<Finding[]>([])
  const [summary, setSummary] = useState("")
  const [submitting, setSubmitting] = useState<"submit" | "cancel" | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const [terminal, setTerminal] = useState<TerminalState>(null)

  useEffect(() => {
    let active = true
    setSession({ status: "loading" })
    invoke<{ snapshot: Snapshot }>("get_session").then(({ snapshot }) => { if (active) setSession({ status: "ready", snapshot }) }).catch((error) => {
      if (active) setSession({ status: "error", message: errorMessage(error, "Unable to load the review session.") })
    })
    return () => { active = false }
  }, [sessionAttempt])

  useEffect(() => {
    if (session.status !== "ready") return
    let active = true
    setFiles({ status: "loading" }); setSelectedPath(null); setDiff({ status: "idle" }); setLineSelection(null)
    invoke<{ files: ChangedFile[] }>("list_changed_files", { request: { commit_oid: scopeOid } }).then(({ files: next }) => {
      if (!active) return
      setFiles({ status: "ready", data: next }); setSelectedPath(next[0]?.path ?? null)
    }).catch((error) => { if (active) setFiles({ status: "error", message: errorMessage(error, "Unable to load changed files.") }) })
    return () => { active = false }
  }, [session, scopeOid, filesAttempt])

  useEffect(() => {
    setLineSelection(null)
    if (session.status !== "ready" || !selectedPath) return
    let active = true
    setDiff({ status: "loading" })
    invoke<{ file: ChangedFile; patch: DiffPatch }>("get_file_diff", { request: { path: selectedPath, commit_oid: scopeOid } }).then((result) => {
      if (active) setDiff({ status: "ready", data: result })
    }).catch((error) => { if (active) setDiff({ status: "error", message: errorMessage(error, "Unable to load this diff.") }) })
    return () => { active = false }
  }, [session, selectedPath, scopeOid, diffAttempt])

  function switchTheme() {
    const next: Theme = theme === "nord" ? "light" : "nord"
    setTheme(next); document.documentElement.dataset.theme = next; localStorage.setItem("peeker-theme", next)
    const meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]'); if (meta) meta.content = THEME_COLORS[next]
  }

  async function finalize() {
    setActionError(null)
    if (findings.some((item) => !item.title.trim() || !item.observation.trim() || !item.requested_change.trim())) {
      setActionError("Complete every observation and requested change before submitting."); return
    }
    setSubmitting("submit")
    try {
      await invoke("finalize_review", { request: { summary: summary.trim() || null, findings: findings.map(({ key: _key, ...item }) => item) } })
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
  const selectedCommit = scopeOid ? snapshot?.commits.find((commit) => commit.oid === scopeOid) : null

  return <div className="app-shell">
    <a href="#diff-view" className="skip-link">Skip to Diff</a>
    <Header theme={theme} onTheme={switchTheme} snapshot={snapshot} />
    {session.status === "error" ? <main className="session-error"><InlineError message={session.message} onRetry={() => setSessionAttempt((n) => n + 1)} /></main> :
      <main className="workspace" aria-label="Code review workspace">
        <ScopePane snapshot={snapshot} scopeOid={scopeOid} onScopeChange={setScopeOid} files={files} selectedPath={selectedPath} onFileChange={setSelectedPath} onRetryFiles={() => setFilesAttempt((n) => n + 1)} findings={findings} />
        <DiffPane scopeLabel={selectedCommit?.subject ?? "All-commit diff"} scopeOid={scopeOid} selectedPath={selectedPath} diff={diff} selection={lineSelection} onSelectionChange={setLineSelection} onSave={(finding) => setFindings((items) => [...items, finding])} onRetry={() => setDiffAttempt((n) => n + 1)} />
        <ReviewPane snapshot={snapshot} scopeOid={scopeOid} findings={findings} summary={summary} onSummaryChange={setSummary} onAdd={(finding) => setFindings((items) => [...items, finding])} onRemove={(key) => setFindings((items) => items.filter((item) => item.key !== key))} />
      </main>}
    <footer className="statusbar">
      {actionError && <span className="status-error" role="alert">{actionError}</span>}
      <span className="status-item"><strong>{files.status === "ready" ? files.data.length : 0}</strong> changed files</span>
      <span className="status-item"><span className="dot dot-red" /><strong>{findings.filter((f) => f.intent === "must_fix").length}</strong> must fix</span>
      <span className="status-item"><strong>{findings.length}</strong> findings</span>
      <span className="status-spacer" />
      <Badge variant="outline">{findings.every((f) => f.observation.trim() && f.requested_change.trim()) ? "Payload Valid" : "Drafts Open"}</Badge>
      <AlertDialog>
        <AlertDialogTrigger asChild><Button type="button" variant="ghost" size="sm" disabled={submitting !== null}>Cancel Review</Button></AlertDialogTrigger>
        <AlertDialogContent><AlertDialogHeader><AlertDialogTitle>Cancel This Review?</AlertDialogTitle><AlertDialogDescription>Your findings will not be submitted. This ends the review session.</AlertDialogDescription></AlertDialogHeader><AlertDialogFooter><AlertDialogCancel>Keep Reviewing</AlertDialogCancel><AlertDialogAction onClick={() => void cancelReview()}>Cancel Review</AlertDialogAction></AlertDialogFooter></AlertDialogContent>
      </AlertDialog>
      <Button type="button" size="sm" onClick={() => void finalize()} disabled={submitting !== null || session.status !== "ready"}>{submitting === "submit" ? <LoaderCircle className="icon-sm spin" /> : <Send className="icon-sm" />}Submit Feedback <ChevronRight className="icon-sm" /></Button>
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

function ScopePane({ snapshot, scopeOid, onScopeChange, files, selectedPath, onFileChange, onRetryFiles, findings }: {
  snapshot: Snapshot | null; scopeOid: string | null; onScopeChange: (oid: string | null) => void; files: LoadState<ChangedFile[]>; selectedPath: string | null; onFileChange: (path: string) => void; onRetryFiles: () => void; findings: Finding[]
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
          {scope.oid ? <GitCommitHorizontal className="icon" /> : <GitBranch className="icon" />}<span className="commit-content"><span className="commit-title">{scope.subject}</span><span className="commit-meta"><span className={`commit-swatch commit-${(index % 3) + 1}`} />{scope.oid ? <><span className="mono">{shortOid(scope.oid)}</span><span>{snapshot.commits.find((c) => c.oid === scope.oid)?.author_name}</span></> : <span className="mono">{snapshot.range.head_ref}</span>}</span></span>
          <span className="comment-count">{findings.filter((f) => f.anchor?.commit_oid === scope.oid).length}</span>
        </Button>
      </div>) : <ListSkeleton rows={4} />}
      <div className="panel-heading files-heading"><span>Changed Files</span>{files.status === "ready" && <Badge variant="outline">{files.data.length}</Badge>}</div>
      <div className="file-tree" role="tree" aria-label="Changed files">
        {(files.status === "idle" || files.status === "loading") && <ListSkeleton rows={6} />}
        {files.status === "error" && <InlineError message={files.message} onRetry={onRetryFiles} />}
        {files.status === "ready" && files.data.map((file) => <Button key={file.path} type="button" variant="ghost" className={`file-row ${selectedPath === file.path ? "active" : ""}`} onClick={() => onFileChange(file.path)} aria-pressed={selectedPath === file.path} title={file.previous_path ? `${file.previous_path} → ${file.path}` : file.path}><span className={`file-status ${file.status}`}>{STATUS_CODES[file.status]}</span><span className="mono truncate">{file.path}</span></Button>)}
      </div>
    </div>
  </aside>
}

function selectedRows(selection: LineSelection | null, diff: LoadState<{ file: ChangedFile; patch: DiffPatch }>) {
  if (!selection || diff.status !== "ready") return []
  const hunk = diff.data.patch.hunks[selection.hunkIndex]
  if (!hunk) return []
  const low = Math.min(selection.startIndex, selection.endIndex)
  const high = Math.max(selection.startIndex, selection.endIndex)
  return hunk.lines.slice(low, high + 1).filter((line) => line.kind !== "no_newline_marker")
}

function buildAnchor(selection: LineSelection | null, diff: LoadState<{ file: ChangedFile; patch: DiffPatch }>, scopeOid: string | null): Anchor | null {
  if (!selection || diff.status !== "ready") return null
  const hunk = diff.data.patch.hunks[selection.hunkIndex]; if (!hunk) return null
  const rows = selectedRows(selection, diff)
  const origin = hunk.lines[selection.startIndex]
  const hasAddition = rows.some((line) => line.kind === "addition")
  const hasDeletion = rows.some((line) => line.kind === "deletion")
  const side: Anchor["side"] = origin?.kind === "deletion" || (hasDeletion && !hasAddition) ? "old" : "new"
  const numbers = rows.map((line) => side === "old" ? line.old_line : line.new_line).filter((n): n is number => n !== null)
  if (!numbers.length) return null
  return { path: diff.data.file.path, side, start_line: Math.min(...numbers), end_line: Math.max(...numbers), hunk_header: hunk.header, commit_oid: scopeOid }
}

function selectionSideLabel(selection: LineSelection | null, diff: LoadState<{ file: ChangedFile; patch: DiffPatch }>, anchor: Anchor | null) {
  const rows = selectedRows(selection, diff)
  const hasAddition = rows.some((line) => line.kind === "addition")
  const hasDeletion = rows.some((line) => line.kind === "deletion")
  return hasAddition && hasDeletion ? "mixed" : anchor?.side ?? "new"
}

function DiffPane({ scopeLabel, scopeOid, selectedPath, diff, selection, onSelectionChange, onSave, onRetry }: {
  scopeLabel: string; scopeOid: string | null; selectedPath: string | null; diff: LoadState<{ file: ChangedFile; patch: DiffPatch }>; selection: LineSelection | null; onSelectionChange: (selection: LineSelection | null) => void; onSave: (finding: Finding) => void; onRetry: () => void
}) {
  const [composerOpen, setComposerOpen] = useState(false)
  const [draft, setDraft] = useState<FindingDraft>(emptyDraft)
  const [draftError, setDraftError] = useState("")
  const anchorRef = useRef<LineSelection | null>(null)
  const draggingRef = useRef(false)
  const selectionRef = useRef(selection); selectionRef.current = selection
  const selectedAnchor = useMemo(() => buildAnchor(selection, diff, scopeOid), [selection, diff, scopeOid])
  const selectedSideLabel = useMemo(() => selectionSideLabel(selection, diff, selectedAnchor), [selection, diff, selectedAnchor])

  function closeComposer() { draggingRef.current = false; document.body.classList.remove("selecting-lines"); setComposerOpen(false); setDraft(emptyDraft()); setDraftError(""); onSelectionChange(null); anchorRef.current = null }
  function saveDraft() {
    const feedback = draft.feedback.trim()
    if (!selectedAnchor || !feedback) { setDraftError("Add feedback before saving."); return }
    onSave({ key: uniqueKey(), intent: draft.intent, category: draft.category, title: deriveTitle(feedback), observation: feedback, requested_change: feedback, anchor: selectedAnchor }); closeComposer()
  }
  function beginSelection(hunkIndex: number, lineIndex: number, shiftKey: boolean) {
    const current = selectionRef.current
    const next = shiftKey && current?.hunkIndex === hunkIndex
      ? { ...current, endIndex: lineIndex }
      : { hunkIndex, startIndex: lineIndex, endIndex: lineIndex }
    anchorRef.current = { hunkIndex, startIndex: next.startIndex, endIndex: lineIndex }
    selectionRef.current = next
    draggingRef.current = true
    onSelectionChange(next); setComposerOpen(false); document.body.classList.add("selecting-lines")
  }
  function extendSelection(hunkIndex: number, lineIndex: number) {
    if (!draggingRef.current || !anchorRef.current || anchorRef.current.hunkIndex !== hunkIndex) return
    const next = { hunkIndex, startIndex: anchorRef.current.startIndex, endIndex: lineIndex }
    selectionRef.current = next
    onSelectionChange(next)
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
  useEffect(() => {
    if (composerOpen) document.getElementById("inline-feedback")?.focus()
  }, [composerOpen])
  useEffect(() => { draggingRef.current = false; document.body.classList.remove("selecting-lines"); setComposerOpen(false); setDraft(emptyDraft()) }, [selectedPath, scopeOid])
  useEffect(() => {
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape" && composerOpen) { event.preventDefault(); closeComposer() } }
    window.addEventListener("keydown", escape); return () => window.removeEventListener("keydown", escape)
  })

  return <section id="diff-view" className="diff-pane" aria-labelledby="diff-heading" tabIndex={-1}>
    <div className="diff-toolbar"><FileCode2 className="icon" /><div className="breadcrumb"><span className="path-dim">{selectedPath?.includes("/") ? `${selectedPath.slice(0, selectedPath.lastIndexOf("/"))}/` : ""}</span><strong id="diff-heading">{selectedPath?.split("/").at(-1) ?? "Select a file"}</strong></div><span className="toolbar-spacer" />{diff.status === "ready" && <Badge variant="outline">{titleCase(diff.data.file.status)}</Badge>}</div>
    <div className="diff-context"><GitBranch className="icon-sm" /><strong>{scopeLabel}</strong><span>· Click a line, drag, or Shift-click a physical range</span></div>
    <div className="diff-scroll">
      {(diff.status === "idle" || diff.status === "loading") && selectedPath && <DiffSkeleton />}
      {!selectedPath && <EmptyState title="Choose a Changed File" detail="Select a file on the left to inspect its unified diff." />}
      {diff.status === "error" && <div className="center-state"><InlineError message={diff.message} onRetry={onRetry} /></div>}
      {diff.status === "ready" && diff.data.patch.binary && <EmptyState title="Binary File" detail="A text diff is not available for this file." />}
      {diff.status === "ready" && !diff.data.patch.binary && diff.data.patch.hunks.length === 0 && <EmptyState title="No Text Changes" detail="This scope has no displayable line changes." />}
      {diff.status === "ready" && !diff.data.patch.binary && <div className="file-diff" role="table" aria-label={`Unified diff for ${diff.data.file.path}`}>
        {diff.data.patch.hunks.map((hunk, hunkIndex) => <div key={`${hunk.header}-${hunkIndex}`} role="rowgroup">
          <div className="hunk-header" role="row"><span role="cell">{hunk.header}</span></div>
          <div className="diff-table">
            {hunk.lines.map((line, lineIndex) => {
              const low = selection?.hunkIndex === hunkIndex ? Math.min(selection.startIndex, selection.endIndex) : -1
              const high = selection?.hunkIndex === hunkIndex ? Math.max(selection.startIndex, selection.endIndex) : -1
              const selected = lineIndex >= low && lineIndex <= high && line.kind !== "no_newline_marker"
              const isStart = selected && lineIndex === low; const isEnd = selected && lineIndex === high
              return <div key={`${hunkIndex}-${lineIndex}`}>
                <DiffRow line={line} selected={selected} rangeStart={isStart} rangeEnd={isEnd} onPointerDown={(event) => { if (event.button !== 0 || line.kind === "no_newline_marker") return; event.preventDefault(); event.currentTarget.focus(); beginSelection(hunkIndex, lineIndex, event.shiftKey) }} onPointerEnter={() => { if (line.kind !== "no_newline_marker") extendSelection(hunkIndex, lineIndex) }} onKeyDown={(event) => { if (event.key !== "Enter" && event.key !== " ") return; event.preventDefault(); const current = selectionRef.current; const next = event.shiftKey && current?.hunkIndex === hunkIndex ? { ...current, endIndex: lineIndex } : { hunkIndex, startIndex: lineIndex, endIndex: lineIndex }; selectionRef.current = next; onSelectionChange(next); anchorRef.current = next; setComposerOpen(true) }} />
                {composerOpen && selection?.hunkIndex === hunkIndex && lineIndex === high && selectedAnchor && <InlineComposer anchor={selectedAnchor} sideLabel={selectedSideLabel} count={selectedRows(selection, diff).length} draft={draft} error={draftError} onDraft={setDraft} onClose={closeComposer} onSave={saveDraft} />}
              </div>
            })}
          </div>
        </div>)}
      </div>}
    </div>
  </section>
}

function DiffRow({ line, selected, rangeStart, rangeEnd, onPointerDown, onPointerEnter, onKeyDown }: { line: DiffLine; selected: boolean; rangeStart: boolean; rangeEnd: boolean; onPointerDown: React.PointerEventHandler<HTMLDivElement>; onPointerEnter: React.PointerEventHandler<HTMLDivElement>; onKeyDown: React.KeyboardEventHandler<HTMLDivElement> }) {
  const selectable = line.kind !== "no_newline_marker"
  const prefix = line.kind === "addition" ? "+" : line.kind === "deletion" ? "−" : line.kind === "no_newline_marker" ? "\\" : " "
  const displayLine = line.new_line ?? line.old_line
  return <div className={`diff-row ${line.kind} ${selected ? "range-selected" : ""} ${rangeStart ? "range-start" : ""} ${rangeEnd ? "range-end" : ""}`} role="row" tabIndex={selectable ? 0 : undefined} aria-selected={selectable ? selected : undefined} aria-label={selectable ? `Physical diff row ${displayLine}. ${selected ? "Selected." : "Press Enter or Space to select."}` : undefined} onPointerDown={onPointerDown} onPointerEnter={onPointerEnter} onKeyDown={onKeyDown}>
    <span className="line-no" role="cell">{line.old_line}</span><span className="line-no" role="cell">{line.new_line}</span><span className="sign" aria-hidden="true">{prefix}</span><span className="code-cell" role="cell">{line.content || " "}</span>
  </div>
}

function InlineComposer({ anchor, sideLabel, count, draft, error, onDraft, onClose, onSave }: { anchor: Anchor; sideLabel: "old" | "new" | "mixed"; count: number; draft: FindingDraft; error: string; onDraft: (draft: FindingDraft) => void; onClose: () => void; onSave: () => void }) {
  return <div className="inline-composer-row"><div className="inline-composer-wrap"><div className="composer">
    <div className="composer-anchor"><MapPin className="icon-sm" /><span>{sideLabel} · {anchorLabel(anchor)}</span><span className="toolbar-spacer" />{anchor.commit_oid && <span>commit {shortOid(anchor.commit_oid)}</span>}<Button type="button" variant="ghost" size="icon" className="composer-close" onClick={onClose} aria-label="Close inline finding"><X className="icon-sm" /></Button></div>
    <div className="inline-composer-body" onKeyDown={(event) => { if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) { event.preventDefault(); onSave() } }}>
      <div className="inline-meta-fields"><FieldSelect label="Intent" value={draft.intent} values={INTENTS} onValue={(value) => onDraft({ ...draft, intent: value as Intent })} /><FieldSelect label="Category" value={draft.category} values={CATEGORIES} onValue={(value) => onDraft({ ...draft, category: value as Category })} /></div>
      <div className="field inline-feedback-field"><Label htmlFor="inline-feedback">Feedback</Label><Textarea id="inline-feedback" value={draft.feedback} onChange={(event) => onDraft({ ...draft, feedback: event.target.value })} placeholder="Describe what you found and what should change…" /><span className="field-help">Include enough context and a clear outcome for the coding agent.</span></div>
      <div className="composer-actions">{error ? <span className="form-error" role="alert">{error}</span> : <span className="muted">Anchored to {count} selected {count === 1 ? "row" : "rows"}</span>}<span className="muted"><kbd>Esc</kbd> close</span><span className="muted"><kbd>⌘/Ctrl ↵</kbd> save</span><Button type="button" size="sm" onClick={onSave}>Save Finding</Button></div>
    </div>
  </div></div></div>
}

function FieldSelect({ label, value, values, onValue }: { label: string; value: string; values: readonly string[]; onValue: (value: string) => void }) {
  return <div className="field"><Label>{label}</Label><Select value={value} onValueChange={onValue}><SelectTrigger><SelectValue /></SelectTrigger><SelectContent>{values.map((item) => <SelectItem key={item} value={item}>{titleCase(item)}</SelectItem>)}</SelectContent></Select></div>
}

function ReviewPane({ snapshot, scopeOid, findings, summary, onSummaryChange, onAdd, onRemove }: { snapshot: Snapshot | null; scopeOid: string | null; findings: Finding[]; summary: string; onSummaryChange: (value: string) => void; onAdd: (finding: Finding) => void; onRemove: (key: string) => void }) {
  const [tab, setTab] = useState<PanelTab>("findings")
  const [generalOpen, setGeneralOpen] = useState(false)
  const [draft, setDraft] = useState<FindingDraft>(emptyDraft)
  const payload = useMemo(() => ({ summary: summary.trim() || null, snapshot: snapshot ? { worktree: snapshot.repository.worktree, range: snapshot.range, commit_oid: scopeOid } : null, findings: findings.map(({ key: _key, ...finding }) => finding) }), [summary, snapshot, scopeOid, findings])
  const ready = findings.every((item) => item.observation.trim() && item.requested_change.trim())
  function saveGeneral() { const feedback = draft.feedback.trim(); if (!feedback) return; onAdd({ key: uniqueKey(), intent: draft.intent, category: draft.category, title: deriveTitle(feedback), observation: feedback, requested_change: feedback, anchor: null }); setDraft(emptyDraft()); setGeneralOpen(false) }
  return <aside className="review-panel" aria-label="Review findings">
    <div className="panel-tabs" role="tablist" aria-label="Review panel">{(["findings", "general", "payload"] as const).map((name) => <Button key={name} type="button" role="tab" variant="ghost" className="panel-tab" aria-selected={tab === name} onClick={() => setTab(name)}>{titleCase(name)}{name === "findings" && <Badge>{findings.length}</Badge>}</Button>)}</div>
    <div className="review-scroll">
      {tab === "findings" && <><div className="quality-hint"><Check className="icon-sm" /><span>Findings include evidence, requested action, stable code anchors & the attributed commit.</span></div><section className="review-section"><div className="section-label"><span>Saved Findings</span><span>{findings.length}</span></div>{findings.map((finding) => <article className="finding-card" key={finding.key}><div className="finding-head"><span className={`dot ${finding.intent === "must_fix" ? "dot-red" : "dot-yellow"}`} /><Badge variant="outline">{titleCase(finding.intent)}</Badge><span className="finding-location truncate">{finding.anchor ? anchorLabel(finding.anchor) : "General"}</span><Button type="button" variant="ghost" size="icon" className="finding-remove" onClick={() => onRemove(finding.key)} aria-label={`Remove ${finding.title}`}><Trash2 className="icon-sm" /></Button></div><div className="finding-title">{finding.title}</div><div className="finding-copy">{finding.requested_change}</div></article>)}{findings.length === 0 && <p className="empty-copy">No saved findings yet.</p>}</section><section className="review-section"><div className="section-label"><span>Add Feedback in the Diff</span></div><div className="comment-in-place-hint"><MessageSquare className="icon" /><div><strong>Click any code line</strong><span>Drag across physical rows or Shift-click to select a range. The editor opens directly below it.</span></div></div></section></>}
      {tab === "general" && <><section className="review-section"><div className="section-label"><span>Review Summary</span><span>Selected scope</span></div><div className="field"><Label htmlFor="summary">What should the agent understand overall?</Label><Textarea id="summary" className="summary-editor" value={summary} onChange={(event) => onSummaryChange(event.target.value)} placeholder="Summarize the review outcome…" /><span className="field-help">This becomes the top-level payload summary.</span></div></section><section className="review-section"><div className="section-label"><span>General Finding</span></div>{!generalOpen ? <Button type="button" variant="outline" onClick={() => setGeneralOpen(true)}>Add General Finding</Button> : <div className="composer general-composer"><div className="composer-body"><div className="field-row"><FieldSelect label="Intent" value={draft.intent} values={INTENTS} onValue={(value) => setDraft({ ...draft, intent: value as Intent })} /><FieldSelect label="Category" value={draft.category} values={CATEGORIES} onValue={(value) => setDraft({ ...draft, category: value as Category })} /></div><div className="field"><Label htmlFor="general-feedback">Feedback</Label><Textarea id="general-feedback" value={draft.feedback} onChange={(event) => setDraft({ ...draft, feedback: event.target.value })} placeholder="Describe what you found and what should change…" /><span className="field-help">Include enough context and a clear outcome for the coding agent.</span></div><div className="composer-actions"><Button type="button" variant="ghost" size="sm" onClick={() => { setGeneralOpen(false); setDraft(emptyDraft()) }}>Cancel</Button><Button type="button" size="sm" onClick={saveGeneral}>Save Finding</Button></div></div></div>}</section></>}
      {tab === "payload" && <><section className="review-section"><div className="section-label"><span>Payload Readiness</span><Badge className={ready ? "badge-green" : "badge-warning"}>{ready ? "Valid" : "Needs Attention"}</Badge></div><div className="check-list"><ReadinessItem ready={Boolean(snapshot)} title="Stable snapshot" detail="Review range and commit object IDs are captured." /><ReadinessItem ready={ready} title="Actionable requests" detail="Every finding has a requested change." /><ReadinessItem ready={true} title="No drafts" detail="Only saved findings appear in this preview." /></div></section><section className="review-section"><div className="section-label"><span>JSON Draft Preview</span></div><pre className="json-view">{JSON.stringify(payload, null, 2)}</pre></section></>}
    </div>
  </aside>
}

function ReadinessItem({ ready, title, detail }: { ready: boolean; title: string; detail: string }) { return <div className="check-item"><span className={`check-icon ${ready ? "" : "not-ready"}`}>{ready ? "✓" : "!"}</span><span className="check-copy"><strong>{title}</strong><span>{detail}</span></span></div> }
function InlineError({ message, onRetry }: { message: string; onRetry: () => void }) { return <div role="alert" className="inline-error"><XCircle className="icon" /><span>{message}</span><Button type="button" variant="outline" size="sm" onClick={onRetry}><RefreshCw className="icon-sm" />Retry</Button></div> }
function EmptyState({ title, detail }: { title: string; detail: string }) { return <div className="empty-state"><FileDiff className="empty-icon" /><strong>{title}</strong><span>{detail}</span></div> }
function ListSkeleton({ rows }: { rows: number }) { return <div className="list-skeleton" aria-label="Loading">{Array.from({ length: rows }, (_, index) => <div key={index} />)}</div> }
function DiffSkeleton() { return <div className="diff-skeleton" aria-label="Loading diff">{Array.from({ length: 16 }, (_, index) => <div key={index} />)}</div> }
function TerminalView({ state, theme, onTheme }: { state: Exclude<TerminalState, null>; theme: Theme; onTheme: () => void }) { const submitted = state === "submitted"; return <div className="terminal"><Header theme={theme} onTheme={onTheme} snapshot={null} /><main><div className="terminal-card">{submitted ? <CheckCircle2 className="terminal-icon success" /> : <XCircle className="terminal-icon" />}<h1>Review {submitted ? "Submitted" : "Cancelled"}</h1><p>{submitted ? "Structured feedback was sent to the coding agent. You can close this window." : "The review session was cancelled. No feedback was submitted."}</p></div></main></div> }

export default App
