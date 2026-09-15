import assert from "node:assert/strict"
import test from "node:test"

import { buildReviewThreads } from "../src/reviewThreads.ts"

const finding = (id: string, observation: string) => ({
  id,
  anchor: null,
  title: observation,
  observation,
  intent: "should_fix",
  category: "correctness",
})

const event = (seq: number, event_id: string, type: string, reply_to: string | null, payload: Record<string, unknown>) => ({
  seq,
  event_id,
  created_at_ms: seq * 1_000,
  type,
  reply_to,
  payload,
})

test("batch replies remain correlated to their individual finding IDs", () => {
  const threads = buildReviewThreads([], [
    event(1, "batch", "human.batch.sent", null, { findings: [finding("first", "First finding"), finding("second", "Second finding")] }),
    event(2, "ack", "agent.acknowledged", "batch", { event_id: "batch" }),
    event(3, "ambiguous", "agent.message.sent", "batch", { message: "Must not appear on every thread" }),
    event(4, "first-reply", "agent.message.sent", "first", { message: "Reply for first" }),
    event(5, "second-reply", "agent.message.sent", "second", { message: "Reply for second" }),
    event(6, "first-follow-up", "agent.progress.updated", "first-reply", { message: "Follow-up for first" }),
    event(7, "ambiguous-follow-up", "agent.message.sent", "ambiguous", { message: "Still ambiguous" }),
  ])

  assert.equal(threads.length, 2)
  assert.deepEqual(threads.map((thread) => thread.id), ["first", "second"])
  assert.deepEqual(threads[0].messages.map((message) => message.text), ["First finding", "Reply for first", "Follow-up for first"])
  assert.deepEqual(threads[1].messages.map((message) => message.text), ["Second finding", "Reply for second"])
  assert.deepEqual(threads[0].messages.map((message) => message.createdAtMs), [1_000, 4_000, 6_000])
  assert.deepEqual(threads[1].messages.map((message) => message.createdAtMs), [1_000, 5_000])
  assert.equal(threads[0].delivery, "acknowledged")
  assert.equal(threads[1].delivery, "acknowledged")
})

test("batched thread replies stay attached to their existing threads", () => {
  const threads = buildReviewThreads([], [
    event(1, "first", "human.message.sent", null, { feedback: "First finding" }),
    event(2, "second", "human.message.sent", null, { feedback: "Second finding" }),
    event(3, "first-plan", "agent.message.sent", "first", { message: "Working on first" }),
    event(4, "reply-batch", "human.batch.sent", null, { findings: [], thread_messages: [
      { thread_id: "first", message: "First follow-up" },
      { thread_id: "second", message: "Second follow-up" },
    ] }),
    event(5, "ack", "agent.acknowledged", "reply-batch", { event_id: "reply-batch" }),
  ])

  assert.deepEqual(threads[0].messages.map((message) => message.text), ["First finding", "Working on first", "First follow-up"])
  assert.deepEqual(threads[1].messages.map((message) => message.text), ["Second finding", "Second follow-up"])
  assert.equal(threads[0].delivery, "acknowledged")
  assert.equal(threads[1].delivery, "acknowledged")
})

test("a one-finding batch can still use its batch event ID", () => {
  const threads = buildReviewThreads([], [
    event(1, "batch", "human.batch.sent", null, { findings: [finding("only", "Only finding")] }),
    event(2, "reply", "agent.message.sent", "batch", { message: "Only reply" }),
  ])

  assert.deepEqual(threads[0].messages.map((message) => message.text), ["Only finding", "Only reply"])
  assert.deepEqual(threads[0].messages.map((message) => message.createdAtMs), [1_000, 2_000])
})

test("staged thread messages have no event timestamp", () => {
  const threads = buildReviewThreads([{
    key: "draft",
    anchor: null,
    title: "Draft finding",
    observation: "Not sent yet",
    intent: "should_fix",
    category: "correctness",
  }], [])

  assert.equal(threads[0].messages[0].createdAtMs, null)
})

test("only reviewer state events can close a thread", () => {
  const agentOnly = buildReviewThreads([], [
    event(1, "message", "human.message.sent", null, { feedback: "Keep this open" }),
    event(2, "agent-close", "agent.thread.resolved", "message", { summary: "Done" }),
  ])
  assert.equal(agentOnly[0].state, "open")
  assert.deepEqual(agentOnly[0].messages.map((message) => message.text), ["Keep this open"])

  const reviewerClosed = buildReviewThreads([], [
    event(1, "message", "human.message.sent", null, { feedback: "Close this" }),
    event(2, "reviewer-close", "human.thread.state.changed", "message", { state: "closed" }),
  ])
  assert.equal(reviewerClosed[0].state, "closed")
})
