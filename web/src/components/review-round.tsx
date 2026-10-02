import { Badge } from "@/components/ui/badge"
import { resolutionCheckLabel, type RoundInfo } from "@/rounds"

const label = (value: string) => value.split("_").map((word) => word[0].toUpperCase() + word.slice(1)).join(" ")

export function ReviewRound({ round }: { round: RoundInfo | null }) {
  if (!round) return <p className="empty-copy">Session history is unavailable.</p>
  return <>
    <section className="review-section">
      <div className="section-label"><span>Review Round {round.number}</span><Badge variant="outline">{round.findings.length} Previous Findings</Badge></div>
      <p className="empty-copy">Submitted reviews and imported responses are saved in this session. Proposed fixes await verification.</p>
      <p className="finding-copy break-all">Journal: {round.journal_path}</p>
      <details><summary>Session Details</summary><p className="finding-copy break-all">Session: {round.session_id}</p><p className="finding-copy break-all">Review: {round.review_id}</p><pre className="json-view">{JSON.stringify(round.proposed_snapshot, null, 2)}</pre></details>
    </section>
    <section className="review-section">
      {round.findings.map(({ finding, state, resolution, proposed_tip_oid }) => <article className="finding-card" key={finding.id}>
        <div className="finding-head"><Badge variant="outline">{label(state)}</Badge><Badge variant="outline">{label(finding.intent)}</Badge></div>
        <div className="finding-title">{finding.title}</div>
        <p className="finding-copy">{finding.observation}</p>
        <p className="finding-copy"><strong>Requested:</strong> {finding.requested_change}</p>
        {finding.acceptance_criteria.length > 0 && <ul className="finding-copy">{finding.acceptance_criteria.map((criterion, index) => <li key={index}>{criterion}</li>)}</ul>}
        <details><summary>Original Finding</summary><pre className="json-view">{JSON.stringify(finding, null, 2)}</pre></details>
        {resolution ? <>
          <p className="finding-copy"><strong>{label(resolution.disposition)}:</strong> {resolution.explanation}</p>
          {state === "needs_review" && proposed_tip_oid !== round.proposed_snapshot.tip_oid && <p className="finding-copy">This response refers to an earlier revision. Review it against the current code.</p>}
          {resolution.changed_paths.length > 0 && <p className="finding-copy">Changed: {resolution.changed_paths.join(", ")}</p>}
          {resolution.addressed_criteria.length > 0 && <p className="finding-copy">Addressed: {resolution.addressed_criteria.join("; ")}</p>}
          {resolution.unresolved_criteria.length > 0 && <p className="finding-copy">Unresolved: {resolution.unresolved_criteria.join("; ")}</p>}
          {resolution.checks.map((check, index) => <details key={index}><summary>{resolutionCheckLabel(check)}</summary><p className="finding-copy">{check.command.join(" ")}</p><p className="finding-copy">{check.working_directory} · {check.environment} · {check.revision_oid.slice(0, 8)}</p><pre className="json-view">{check.output || check.log_artifact}</pre>{check.output && check.log_artifact && <p className="finding-copy">Log: {check.log_artifact}</p>}</details>)}
          <p className="finding-copy"><strong>Next:</strong> {resolution.next_action}</p>
        </> : <p className="empty-copy">Awaiting an agent response.</p>}
      </article>)}
      {round.findings.length === 0 && <p className="empty-copy">Submit findings to start the fix-and-recheck handoff.</p>}
    </section>
  </>
}
