export type ResolutionCheck = {
  command: string[]
  working_directory: string
  exit_code: number
  output: string
  log_artifact: string | null
  revision_oid: string
  source: "committed_snapshot" | "working_tree"
  environment: string
}

export type CarriedFinding = {
  finding: { id: string; title: string; observation: string; requested_change: string; intent: string; acceptance_criteria: string[] }
  source_review_id: string
  state: "open" | "fix_proposed" | "needs_review"
  proposed_tip_oid: string | null
  resolution: {
    disposition: "fix_proposed" | "answered" | "cannot_fix" | "disputed"
    explanation: string
    changed_paths: string[]
    commit_oids: string[]
    checks: ResolutionCheck[]
    addressed_criteria: string[]
    unresolved_criteria: string[]
    next_action: string
  } | null
}

export type RoundInfo = {
  session_id: string
  review_id: string
  number: number
  journal_path: string
  proposed_snapshot: {
    repository: { worktree: string; object_format: string }
    branch_identity: string
    base_oid: string
    merge_base_oid: string
    tip_oid: string
  }
  findings: CarriedFinding[]
}

export function resolutionCheckLabel(check: ResolutionCheck) {
  const result = check.exit_code === 0 ? "Passed" : `Failed (exit ${check.exit_code})`
  return `${result} · ${check.source === "working_tree" ? "Working Tree" : "Committed Snapshot"}`
}
