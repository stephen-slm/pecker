import assert from "node:assert/strict"
import test from "node:test"
import { emptyCoverage } from "../src/review.ts"
import { restoreReviewedCoverage, saveReviewedFile } from "../src/reviewed-files.ts"

class MemoryStorage {
  readonly values = new Map<string, string>()
  getItem(key: string) { return this.values.get(key) ?? null }
  setItem(key: string, value: string) { this.values.set(key, value) }
  removeItem(key: string) { this.values.delete(key) }
  clear() { this.values.clear() }
}
const storage = new MemoryStorage()
Object.defineProperty(globalThis, "localStorage", { value: storage, configurable: true })
const snapshot = { repository: { worktree: "/repo" }, vcs: { backend: "gitbutler", branch_name: "feature" }, range: { head_ref: "feature", tip_oid: "a".repeat(40) } }
const file = { path: "client.rs", previous_path: null, status: "modified", revision_oid: "b".repeat(40) }
const restored = (identity = snapshot, current = file, scope: string | null = null) => restoreReviewedCoverage(identity, [current], scope, emptyCoverage())
test.beforeEach(() => storage.clear())

test("review marks survive a new session and unrelated commits without draft recovery", () => {
  assert.equal(saveReviewedFile(snapshot, file, null, true), null)
  const next = { ...snapshot, range: { ...snapshot.range, tip_oid: "c".repeat(40) } }
  const coverage = restored(next)
  assert.deepEqual(coverage.reviewed_files, [{ path: file.path, revision_oid: file.revision_oid, commit_oid: null }])
  assert.deepEqual(coverage.viewed_files, coverage.reviewed_files)
})

test("changed content invalidates just that file while unchanged files stay reviewed", () => {
  const other = { ...file, path: "other.rs" }
  saveReviewedFile(snapshot, file, null, true)
  saveReviewedFile(snapshot, other, null, true)
  const changed = { ...file, revision_oid: "c".repeat(40) }
  const original = restoreReviewedCoverage(snapshot, [file, other], null, emptyCoverage())
  const next = restoreReviewedCoverage(snapshot, [changed, other], null, original)
  assert.deepEqual(next.reviewed_files.map((entry) => entry.path), [other.path])
  assert.deepEqual(next.viewed_files.map((entry) => entry.path), [other.path])
})

test("review marks stay within their repository, branch, file path and commit scope", () => {
  saveReviewedFile(snapshot, file, null, true)
  assert.equal(restored({ ...snapshot, repository: { worktree: "/other" } }).reviewed_files.length, 0)
  assert.equal(restored({ ...snapshot, vcs: { ...snapshot.vcs, branch_name: "other" } }).reviewed_files.length, 0)
  assert.equal(restored(snapshot, { ...file, path: "other.rs" }).reviewed_files.length, 0)
  assert.equal(restored(snapshot, file, "c".repeat(40)).reviewed_files.length, 0)
  saveReviewedFile(snapshot, file, "c".repeat(40), true)
  assert.equal(restored(snapshot, file, "c".repeat(40)).reviewed_files.length, 1)
  assert.equal(restored(snapshot, file, "d".repeat(40)).reviewed_files.length, 0)
})

test("rename and deletion invalidate marks even when their blob content is identical", () => {
  saveReviewedFile(snapshot, file, null, true)
  assert.equal(restored(snapshot, { ...file, status: "deleted" }).reviewed_files.length, 0)
  assert.equal(restored(snapshot, { ...file, previous_path: "old.rs", status: "renamed" }).reviewed_files.length, 0)
})

test("explicitly unmarking a file persists across sessions", () => {
  saveReviewedFile(snapshot, file, null, true)
  saveReviewedFile(snapshot, file, null, false)
  assert.equal(restored().reviewed_files.length, 0)
})

test("malformed or unavailable storage never marks a file as reviewed", () => {
  saveReviewedFile(snapshot, file, null, true)
  for (const key of storage.values.keys()) storage.values.set(key, "invalid")
  assert.equal(restored().reviewed_files.length, 0)
  Object.defineProperty(globalThis, "localStorage", { get() { throw new Error("unavailable") }, configurable: true })
  try {
    assert.equal(restored().reviewed_files.length, 0)
    assert.match(saveReviewedFile(snapshot, file, null, true)!, /could not be saved/)
  } finally {
    Object.defineProperty(globalThis, "localStorage", { value: storage, configurable: true })
  }
})
