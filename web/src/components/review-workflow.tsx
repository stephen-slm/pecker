import { useState } from "react"
import { Button } from "@/components/ui/button"
import { Badge } from "@/components/ui/badge"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import { Input } from "@/components/ui/input"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { CONFIDENCES, CHECK_OUTCOMES, textLines, type Finding, type FindingDraft, type ReviewContext, type ReviewCoverage, type ReviewCheck } from "@/review"

const label = (value: string) => value.replaceAll("_", " ")
export function FindingEvidenceFields({ draft, onDraft, prefix }: { draft: FindingDraft; onDraft: (draft: FindingDraft) => void; prefix: string }) {
  const [expanded, setExpanded] = useState(false)
  return <>
    <div className="field"><Label htmlFor={`${prefix}-request`}>Requested Outcome</Label><Textarea id={`${prefix}-request`} value={draft.requested_change} onChange={(event) => onDraft({ ...draft, requested_change: event.target.value })} placeholder="What should the agent change or answer? Defaults to your feedback…" /></div>
    <Button type="button" size="sm" variant="ghost" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>Evidence & Acceptance Criteria</Button>
    {expanded && <div className="evidence-fields">
      <div className="field"><Label htmlFor={`${prefix}-scenario`}>Failure Scenario</Label><Textarea id={`${prefix}-scenario`} value={draft.failure_scenario} onChange={(event) => onDraft({ ...draft, failure_scenario: event.target.value })} placeholder="Describe the input or sequence that causes the problem…" /></div>
      <div className="field"><Label htmlFor={`${prefix}-sources`}>Supporting Evidence</Label><Textarea id={`${prefix}-sources`} value={draft.sources} onChange={(event) => onDraft({ ...draft, sources: event.target.value })} placeholder="Test output, related call sites, or contract references; one per line…" /></div>
      <div className="field"><Label htmlFor={`${prefix}-confidence`}>Confidence</Label><Select value={draft.confidence} onValueChange={(confidence) => onDraft({ ...draft, confidence: confidence as FindingDraft["confidence"] })}><SelectTrigger id={`${prefix}-confidence`}><SelectValue /></SelectTrigger><SelectContent>{CONFIDENCES.map((value) => <SelectItem key={value} value={value}>{label(value)}</SelectItem>)}</SelectContent></Select></div>
      <div className="field"><Label htmlFor={`${prefix}-criteria`}>Acceptance Criteria</Label><Textarea id={`${prefix}-criteria`} value={draft.acceptance_criteria} onChange={(event) => onDraft({ ...draft, acceptance_criteria: event.target.value })} placeholder="How to tell the fix is complete; one criterion per line…" /></div>
    </div>}
  </>
}
export function FindingDetails({ finding }: { finding: Finding }) {
  return <>
    {finding.evidence && <div className="finding-copy"><Badge variant="outline">{label(finding.evidence.confidence)}</Badge><p>{finding.evidence.failure_scenario}</p>{finding.evidence.sources.length > 0 && <ul>{finding.evidence.sources.map((source, index) => <li key={index}>{source}</li>)}</ul>}</div>}
    {finding.acceptance_criteria.length > 0 && <div className="finding-copy"><strong>Acceptance Criteria</strong><ul>{finding.acceptance_criteria.map((criterion, index) => <li key={index}>{criterion}</li>)}</ul></div>}
  </>
}
export function ContextFields({ context, onChange, persist, onPersist, draftStatus }: { context: ReviewContext; onChange: (context: ReviewContext) => void; persist: boolean; onPersist: () => void; draftStatus: string }) {
  return <section className="review-section">
    <div className="section-label">Review Against the Task</div>
    <div className="field"><Label htmlFor="task-request">Original Request or Ticket</Label><Textarea id="task-request" value={context.request} onChange={(event) => onChange({ ...context, request: event.target.value })} placeholder="Paste the task, ticket, or intended behaviour…" /></div>
    <div className="field"><Label htmlFor="task-criteria">Acceptance Criteria</Label><Textarea id="task-criteria" value={context.acceptance_criteria.join("\n")} onChange={(event) => onChange({ ...context, acceptance_criteria: event.target.value.split(/\r?\n/) })} placeholder="One requirement per line…" /></div>
    <Button type="button" variant={persist ? "secondary" : "outline"} size="sm" aria-pressed={persist} onClick={onPersist}>{persist ? "Draft Recovery Enabled" : "Enable Draft Recovery"}</Button>
    <p className="muted">Save findings, editor text, task context, summary, and coverage on this device. Drafts are restored only for the same repository and revisions.</p>
    <p className="muted" role="status">{draftStatus}</p>
  </section>
}
export function CoverageFields({ coverage, onChange, filesInScope }: { coverage: ReviewCoverage; onChange: (coverage: ReviewCoverage) => void; filesInScope: number }) {
  const [check, setCheck] = useState<ReviewCheck>({ description: "", outcome: "not_run", evidence: "" })
  const [error, setError] = useState("")
  const viewed = new Set(coverage.viewed_files.filter((file) => file.commit_oid === null).map((file) => file.path)).size
  const reviewed = new Set(coverage.reviewed_files.filter((file) => file.commit_oid === null).map((file) => file.path)).size
  function addCheck() {
    if (!check.description.trim() || (check.outcome !== "not_run" && !check.evidence.trim())) { setError("Give the check a name and record evidence for a passed or failed outcome."); return }
    onChange({ ...coverage, checks: [...coverage.checks, { ...check, description: check.description.trim(), evidence: check.evidence.trim() }] })
    setCheck({ description: "", outcome: "not_run", evidence: "" }); setError("")
  }
  return <section className="review-section">
    <div className="section-label">Review Coverage</div>
    <p>{viewed} viewed · {reviewed} reviewed · {filesInScope} files in the full diff</p>
    <p className="muted">Mark a file reviewed after examining its changes. Viewing a file does not mark it reviewed. Commit views are tracked separately.</p>
    <div className="section-label">Checks for This Snapshot</div>
    {coverage.checks.map((item, index) => <article className="finding-card" key={index}><div className="finding-head"><strong>{item.description}</strong><Badge variant="outline">{label(item.outcome)}</Badge><Button type="button" variant="ghost" size="sm" onClick={() => onChange({ ...coverage, checks: coverage.checks.filter((_, i) => i !== index) })} aria-label={`Remove check ${item.description}`}>Remove</Button></div><div className="finding-copy">{item.evidence || "No execution recorded."}</div></article>)}
    <div className="field"><Label htmlFor="check-description">Check or Test Command</Label><Input id="check-description" value={check.description} onChange={(event) => setCheck({ ...check, description: event.target.value })} placeholder="Describe the check you performed…" /></div>
    <div className="field"><Label htmlFor="check-outcome">Outcome</Label><Select value={check.outcome} onValueChange={(outcome) => setCheck({ ...check, outcome: outcome as ReviewCheck["outcome"] })}><SelectTrigger id="check-outcome"><SelectValue /></SelectTrigger><SelectContent>{CHECK_OUTCOMES.map((value) => <SelectItem key={value} value={value}>{label(value)}</SelectItem>)}</SelectContent></Select></div>
    <div className="field"><Label htmlFor="check-evidence">Result Evidence</Label><Textarea id="check-evidence" value={check.evidence} onChange={(event) => setCheck({ ...check, evidence: event.target.value })} placeholder="Paste the relevant output or describe the observed result…" /></div>
    {error && <p className="form-error" role="alert">{error}</p>}
    <Button type="button" size="sm" variant="outline" onClick={addCheck}>Record Check</Button>
    <div className="field uncertainty-field"><Label htmlFor="review-uncertainties">Unverified Behaviour & Open Questions</Label><Textarea id="review-uncertainties" value={coverage.uncertainties.join("\n")} onChange={(event) => onChange({ ...coverage, uncertainties: event.target.value.split(/\r?\n/) })} placeholder="What still needs investigation? One item per line…" /></div>
  </section>
}
export const normalizedContext = (context: ReviewContext): ReviewContext => ({ request: context.request.trim(), acceptance_criteria: textLines(context.acceptance_criteria.join("\n")) })
export const normalizedCoverage = (coverage: ReviewCoverage): ReviewCoverage => ({ ...coverage, uncertainties: textLines(coverage.uncertainties.join("\n")) })
