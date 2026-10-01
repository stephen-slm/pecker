export const INTENTS = ["must_fix", "should_fix", "question", "suggestion", "nit"] as const
export const CATEGORIES = ["correctness", "security", "reliability", "performance", "maintainability", "tests", "documentation", "style", "other"] as const
export const CONFIDENCES = ["confirmed", "likely", "uncertain"] as const
export const CHECK_OUTCOMES = ["not_run", "passed", "failed"] as const
export type Intent = (typeof INTENTS)[number]
export type Category = (typeof CATEGORIES)[number]
export type Anchor = { path: string; side: "old" | "new"; start_line: number; end_line: number; hunk_header: string; commit_oid: string | null }
export type FindingEvidence = { confidence: (typeof CONFIDENCES)[number]; failure_scenario: string; sources: string[] }
export type Finding = { key: string; intent: Intent; category: Category; title: string; observation: string; requested_change: string; anchor: Anchor | null; acceptance_criteria: string[]; evidence: FindingEvidence | null }
export type FindingDraft = Pick<Finding, "intent" | "category"> & { feedback: string; requested_change: string; acceptance_criteria: string; failure_scenario: string; sources: string; confidence: FindingEvidence["confidence"] }
export type ReviewContext = { request: string; acceptance_criteria: string[] }
export type CoverageFile = { path: string; revision_oid: string; commit_oid: string | null }
export type ReviewCheck = { description: string; outcome: (typeof CHECK_OUTCOMES)[number]; evidence: string }
export type ReviewCoverage = { viewed_files: CoverageFile[]; reviewed_files: CoverageFile[]; checks: ReviewCheck[]; uncertainties: string[] }
export type ReviewDraft = { version: 1; summary: string; findings: Finding[]; context: ReviewContext; coverage: ReviewCoverage; composers?: { inline: FindingDraft; general: FindingDraft } }
export const emptyContext = (): ReviewContext => ({ request: "", acceptance_criteria: [] })
export const emptyCoverage = (): ReviewCoverage => ({ viewed_files: [], reviewed_files: [], checks: [], uncertainties: [] })
export const emptyFindingDraft = (): FindingDraft => ({ intent: "should_fix", category: "correctness", feedback: "", requested_change: "", acceptance_criteria: "", failure_scenario: "", sources: "", confidence: "likely" })
export const textLines = (text: string) => text.split(/\r?\n/).map((line) => line.trim()).filter(Boolean)
export const coverageKey = (file: CoverageFile) => JSON.stringify([file.path, file.revision_oid, file.commit_oid])
export function draftFindingError(draft: FindingDraft) {
  if (!draft.feedback.trim()) return "Describe the finding before saving."
  if ((draft.sources.trim() || draft.failure_scenario.trim()) && !draft.failure_scenario.trim()) return "Describe the failure scenario for this evidence."
  if (draft.confidence === "confirmed" && (!draft.failure_scenario.trim() || !draft.sources.trim())) return "Confirmed findings need a failure scenario and supporting evidence."
  return ""
}
export function findingDetails(draft: FindingDraft) {
  return {
    requested_change: draft.requested_change.trim() || draft.feedback.trim(),
    acceptance_criteria: textLines(draft.acceptance_criteria),
    evidence: draft.failure_scenario.trim() ? { confidence: draft.confidence, failure_scenario: draft.failure_scenario.trim(), sources: textLines(draft.sources) } : null,
  }
}

export const hasDraftText = (draft: FindingDraft) => [draft.feedback, draft.requested_change, draft.failure_scenario, draft.sources, draft.acceptance_criteria].some((text) => text.trim())
