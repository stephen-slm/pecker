import assert from "node:assert/strict"
import test from "node:test"
import { findTextMatches } from "../src/code-search.ts"

test("finds every literal occurrence without interpreting regex syntax", () => {
  assert.deepEqual(findTextMatches("a+b a+b ab", "a+b"), [{ start: 0, end: 3 }, { start: 4, end: 7 }])
  assert.deepEqual(findTextMatches("[x].* (x)? $x \\x", "[x].*"), [{ start: 0, end: 5 }])
})

test("search is case insensitive unless match case is enabled", () => {
  assert.deepEqual(findTextMatches("Return return RETURN", "return").map((match) => match.start), [0, 7, 14])
  assert.deepEqual(findTextMatches("Return return RETURN", "return", true), [{ start: 7, end: 13 }])
})

test("offsets address original UTF-16 text, including non-ASCII case folding", () => {
  const text = "😀 İ return Å å"
  for (const match of findTextMatches(text, "return")) assert.equal(text.slice(match.start, match.end), "return")
  assert.deepEqual(findTextMatches(text, "å").map((match) => text.slice(match.start, match.end)), ["Å", "å"])
})

test("empty searches, no matches, and zero limits return no ranges", () => {
  assert.deepEqual(findTextMatches("code", ""), [])
  assert.deepEqual(findTextMatches("code", "missing"), [])
  assert.deepEqual(findTextMatches("code", "code", false, 0), [])
})

test("bounds large result sets and finds non-overlapping matches", () => {
  assert.deepEqual(findTextMatches("aaaaaa", "aa", false, 2), [{ start: 0, end: 2 }, { start: 2, end: 4 }])
})
