import { CATEGORIES, INTENTS, CONFIDENCES, CHECK_OUTCOMES, type ReviewDraft } from "./review.ts"

type ReviewIdentity = { repository: { worktree: string }; range: { head_ref: string; merge_base_oid: string; tip_oid: string }; vcs: { backend: string; branch_name?: string } }
const scopeKey = (snapshot: ReviewIdentity) => JSON.stringify([snapshot.repository.worktree, snapshot.vcs.backend, snapshot.vcs.branch_name ?? snapshot.range.head_ref, snapshot.range.merge_base_oid])
export const reviewDraftKey = (snapshot: ReviewIdentity) => `pecker-review-draft:${scopeKey(snapshot)}:${snapshot.range.tip_oid}`
const latestKey = (snapshot: ReviewIdentity) => `pecker-review-latest:${scopeKey(snapshot)}`
const record = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value)
const strings = (value: unknown): value is string[] => Array.isArray(value) && value.every((item) => typeof item === "string")
const member = (value: unknown, values: readonly string[]) => typeof value === "string" && values.includes(value)
const oid = (value: unknown) => typeof value === "string" && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(value)
const validFile = (value: unknown) => record(value) && typeof value.path === "string" && oid(value.revision_oid) && (value.commit_oid === null || oid(value.commit_oid))
function validDraft(value: unknown): value is ReviewDraft {
  if (!record(value) || value.version !== 1 || typeof value.summary !== "string" || !record(value.context) || typeof value.context.request !== "string" || !strings(value.context.acceptance_criteria) || !record(value.coverage)) return false
  const coverage = value.coverage
  if (!Array.isArray(coverage.viewed_files) || !coverage.viewed_files.every(validFile) || !Array.isArray(coverage.reviewed_files) || !coverage.reviewed_files.every(validFile) || !strings(coverage.uncertainties) || !Array.isArray(coverage.checks) || !coverage.checks.every((check) => record(check) && typeof check.description === "string" && typeof check.evidence === "string" && member(check.outcome, CHECK_OUTCOMES))) return false
  if (value.composers !== undefined && (!record(value.composers) || ![value.composers.inline, value.composers.general].every((draft) => record(draft) && member(draft.intent, INTENTS) && member(draft.category, CATEGORIES) && member(draft.confidence, CONFIDENCES) && [draft.feedback, draft.requested_change, draft.failure_scenario, draft.sources, draft.acceptance_criteria].every((text) => typeof text === "string")))) return false
  return Array.isArray(value.findings) && value.findings.every((finding) => {
    if (!record(finding) || typeof finding.key !== "string" || !member(finding.intent, INTENTS) || !member(finding.category, CATEGORIES) || ![finding.title, finding.observation, finding.requested_change].every((text) => typeof text === "string") || !strings(finding.acceptance_criteria)) return false
    const anchor = finding.anchor
    if (anchor !== null && (!record(anchor) || typeof anchor.path !== "string" || !member(anchor.side, ["old", "new"]) || !Number.isInteger(anchor.start_line) || !Number.isInteger(anchor.end_line) || Number(anchor.start_line) < 1 || Number(anchor.end_line) < Number(anchor.start_line) || typeof anchor.hunk_header !== "string" || !(anchor.commit_oid === null || oid(anchor.commit_oid)))) return false
    const evidence = finding.evidence
    return evidence === null || (record(evidence) && member(evidence.confidence, CONFIDENCES) && typeof evidence.failure_scenario === "string" && strings(evidence.sources))
  })
}
export function loadReviewDraft(snapshot: ReviewIdentity): { draft: ReviewDraft | null; previousTip: string | null; error: string | null } {
  try {
    const stored = localStorage.getItem(reviewDraftKey(snapshot))
    const parsed: unknown = stored ? JSON.parse(stored) : null
    const previousTip = localStorage.getItem(latestKey(snapshot))
    return { draft: validDraft(parsed) ? parsed : null, previousTip: previousTip && previousTip !== snapshot.range.tip_oid ? previousTip : null, error: stored && !validDraft(parsed) ? "The saved draft could not be read and has been kept on this device. Enable recovery to replace it with the current review." : null }
  } catch {
    return { draft: null, previousTip: null, error: "Draft recovery is unavailable. Your current review can still be submitted." }
  }
}
export function saveReviewDraft(snapshot: ReviewIdentity, draft: ReviewDraft) {
  try {
    localStorage.setItem(reviewDraftKey(snapshot), JSON.stringify(draft))
    localStorage.setItem(latestKey(snapshot), snapshot.range.tip_oid)
    return null
  } catch {
    return "The review draft could not be saved on this device."
  }
}
export function removeReviewDraft(snapshot: ReviewIdentity) {
  try {
    localStorage.removeItem(reviewDraftKey(snapshot))
    if (localStorage.getItem(latestKey(snapshot)) === snapshot.range.tip_oid) localStorage.removeItem(latestKey(snapshot))
    return null
  } catch { return "The saved draft could not be removed from this device." }
}
