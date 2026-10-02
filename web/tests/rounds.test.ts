import assert from "node:assert/strict"
import test from "node:test"
import { resolutionCheckLabel, type ResolutionCheck } from "../src/rounds.ts"

test("failed checks and working-tree evidence remain explicit", () => {
  const check: ResolutionCheck = { command: ["cargo", "test"], working_directory: "/repo", exit_code: 1, output: "Failed", log_artifact: null, revision_oid: "a".repeat(40), source: "committed_snapshot", environment: "local" }
  assert.equal(resolutionCheckLabel(check), "Failed (exit 1) · Committed Snapshot")
  assert.equal(resolutionCheckLabel({ ...check, exit_code: 0, source: "working_tree" }), "Passed · Working Tree")
})
