import assert from "node:assert/strict"
import test from "node:test"
import { emptyFindingDraft, hasDraftText, draftFindingError, findingDetails, emptyContext, emptyCoverage, type ReviewDraft } from "../src/review.ts"
import { loadReviewDraft, saveReviewDraft, reviewDraftKey, removeReviewDraft } from "../src/review-storage.ts"

class MemoryStorage {
  readonly values = new Map<string, string>()
  getItem(key: string) { return this.values.get(key) ?? null }
  setItem(key: string, value: string) { this.values.set(key, value) }
  removeItem(key: string) { this.values.delete(key) }
  clear() { this.values.clear() }
}
const storage = new MemoryStorage()
Object.defineProperty(globalThis, "localStorage", { value: storage })
const snapshot = { repository: { worktree: "/repo" }, vcs: { backend: "gitbutler", branch_name: "feature" }, range: { head_ref: "feature", merge_base_oid: "a".repeat(40), tip_oid: "b".repeat(40) } }
const draft = (): ReviewDraft => ({ version: 1, summary: "Check cancellation", findings: [], context: { ...emptyContext(), request: "Implement retries" }, coverage: emptyCoverage() })
test.beforeEach(() => storage.clear())

test("a saved review resumes with its task and coverage only at the exact snapshot", () => {
  const original = draft()
  original.coverage.checks.push({ description: "Cancellation regression", outcome: "failed", evidence: "The operation retries after cancellation." })
  original.coverage.reviewed_files.push({ path: "client.rs", revision_oid: "c".repeat(40), commit_oid: null })
  assert.equal(saveReviewDraft(snapshot, original), null)
  assert.deepEqual(loadReviewDraft(snapshot).draft, original)
  const changed = { ...snapshot, range: { ...snapshot.range, tip_oid: "d".repeat(40) } }
  assert.deepEqual(loadReviewDraft(changed), { draft: null, previousTip: snapshot.range.tip_oid, error: null })
  assert.equal(saveReviewDraft(changed, draft()), null)
  assert.deepEqual(loadReviewDraft(snapshot).draft, original)
})

test("drafts cannot leak between repositories or GitButler branches", () => {
  saveReviewDraft(snapshot, draft())
  assert.equal(loadReviewDraft({ ...snapshot, repository: { worktree: "/other" } }).draft, null)
  assert.equal(loadReviewDraft({ ...snapshot, vcs: { ...snapshot.vcs, branch_name: "other" } }).draft, null)
})

test("malformed saved findings do not crash recovery or masquerade as valid drafts", () => {
  const invalid = { ...draft(), findings: [{ key: "id", evidence: null }] }
  storage.setItem(reviewDraftKey(snapshot), JSON.stringify(invalid))
  const result = loadReviewDraft(snapshot)
  assert.equal(result.draft, null)
  assert.match(result.error!, /could not be read/)
  assert.equal(storage.getItem(reviewDraftKey(snapshot)), JSON.stringify(invalid))
})

test("removing one draft keeps another revision's recovery data", () => {
  const changed = { ...snapshot, range: { ...snapshot.range, tip_oid: "d".repeat(40) } }
  saveReviewDraft(snapshot, draft()); saveReviewDraft(changed, draft())
  assert.equal(removeReviewDraft(snapshot), null)
  assert.equal(loadReviewDraft(snapshot).draft, null)
  assert.deepEqual(loadReviewDraft(changed).draft, draft())
})

test("confirmed findings need a failure scenario and supporting evidence", () => {
  const finding = { ...emptyFindingDraft(), feedback: "Cancellation is retried", confidence: "confirmed" as const }
  assert.match(draftFindingError(finding), /Confirmed findings/)
  finding.failure_scenario = "Cancel while awaiting the operation."
  assert.match(draftFindingError(finding), /Confirmed findings/)
  finding.sources = "client_test.rs:48"
  assert.equal(draftFindingError(finding), "")
  assert.equal(findingDetails(finding).evidence?.confidence, "confirmed")
})

test("quick feedback stays quick while explicit outcomes and criteria are preserved", () => {
  const finding = { ...emptyFindingDraft(), feedback: "Do not retry cancellation" }
  assert.deepEqual(findingDetails(finding), { requested_change: finding.feedback, acceptance_criteria: [], evidence: null })
  finding.requested_change = "Return immediately"; finding.acceptance_criteria = "No extra attempt\n\nNo sleep"
  assert.deepEqual(findingDetails(finding).acceptance_criteria, ["No extra attempt", "No sleep"])
  assert.equal(findingDetails(finding).requested_change, "Return immediately")
})


test("unsaved editor text survives recovery and remains distinct from submitted findings", () => {
  const review = draft()
  const inline = { ...emptyFindingDraft(), feedback: "Check the cancellation path", sources: "client_test.rs:48" }
  review.composers = { inline, general: emptyFindingDraft() }
  saveReviewDraft(snapshot, review)
  const restored = loadReviewDraft(snapshot).draft!
  assert.deepEqual(restored.composers?.inline, inline)
  assert.equal(restored.findings.length, 0)
  assert.equal(hasDraftText(restored.composers!.inline), true)
  assert.equal(hasDraftText(restored.composers!.general), false)
})
