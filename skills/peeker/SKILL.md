---
name: peeker
version: 0.0.0
description: Review Git or GitButler changes in Peeker and return structured feedback to the coding agent.
author: Peeker
---

# Peeker review skill

Use Peeker when a user asks to inspect changes visually, review a Git range or GitButler branch, or collect structured feedback before continuing implementation.

## Preferred: live MCP review

When Peeker is available as an MCP server, use its tools instead of launching a one-shot process:

1. Call `start_review` with the repository and either an exact `gitbutler_branch` or an ordinary Git `base` plus optional `head`.
2. Call `wait_for_events` with `after_seq: 0`. After each response, pass its `next_seq` as the next `after_seq`. Keep exactly one long poll active per session and honor cancellation.
3. For every `human.message.sent`, `human.batch.sent`, `human.answer.sent`, or `human.thread.message.sent` event:
   - call `acknowledge` with its stable `event_id`;
   - preserve the tracking ID: use the event's `event_id` for an immediate message and each batch finding's `id` for a batched thread; for thread replies, set `reply_to` to that ID so the conversation remains attached to the same code anchor;
   - investigate the repository before asking discoverable questions;
   - call `post_plan` with ordered actions and all genuinely blocking or non-blocking questions;
   - use `ask_question` only for a focused follow-up that needs the reviewer;
   - report meaningful progress with `post_update`, direct answers or results with `post_message`, and actionable failures with `report_failure`;
   - after changing code, always call `changes_ready` with every exact repository-relative file in `changed_paths` (include both old and new paths for moves or renames). Set `pending: true` for uncommitted work, or include the immutable commit OID in `revision` after committing, so Peeker refreshes those paths automatically;
   - call `resolve_thread` with the tracking ID only when that thread's requested work is complete.
4. Honor `human.thread.state.changed`: stop posting routine replies to closed threads, and resume if the reviewer reopens one.
5. Treat `session.finished` and `session.cancelled` as terminal. Read the final output path returned by `start_review` when the session finishes. A cancellation does not revoke feedback already delivered and acknowledged.
6. Reuse an `idempotency_key` when retrying any agent event. Do not stream model tokens or send duplicate semantic updates.

Peeker's MCP tools never authorize or perform repository mutation. Make edits and run verification through the coding agent's normal local tools, preserving the user's dirty worktree and existing permission rules.

## Fallback: one-shot review

Use this flow when the MCP server is unavailable.

GitButler branch:

```bash
peeker <repository> --but <branch> --output <result.json>
```

Ordinary Git range:

```bash
peeker <repository> --base <revision> --head <revision> --output <result.json>
```

Peeker blocks while the review window is open. Wait for the user to submit or cancel; do not launch it as a detached process.

## Consume the result

- Exit code `0` means the user submitted the review. Read the JSON file and action every finding.
- Exit code `2` means the user cancelled. Do not infer approval or feedback.
- Any other non-zero exit means Peeker failed. Report the diagnostic rather than claiming a review occurred.
- Treat each finding's `observation` and `requested_change` as one feedback message when their text is identical.
- Preserve anchors, file paths, line ranges, intent, and category while implementing feedback.
- For every finding with intent `question`, investigate it and include a direct, clearly labeled answer in the final response. State any remaining uncertainty and the evidence needed to resolve it. Do not silently treat a question as a code-change request; only change code when the finding explicitly requests a change or the answer confirms a defect that should be fixed.
- For other intents, implement or otherwise action the requested change and summarize the outcome; a separate question-and-answer response is not required.
- Ask before committing, pushing, or opening a pull request unless the user already requested that action.

## Turn feedback into an action plan

After live feedback is received (or a successful one-shot result is read), and before editing code, present the work in this format. In a live session, send the same content through `post_plan`:

```text
Action plan
1. <first required action, including relevant file or anchor>
2. <next required action>
3. <verification or follow-up action>

Questions to answer
1. [Blocking|Non-blocking] <question that must be answered>
2. [Blocking|Non-blocking] <next question>
```

- List every requested change exactly once, combining only genuinely duplicate findings.
- Order actions by dependency: investigation and decisions first, shared implementation before callers, then focused verification and broader follow-up.
- Keep each item concrete and outcome-oriented. Include the relevant file, anchor, or finding context when available.
- Include every finding with intent `question`, plus any uncertainty that must be resolved to action the feedback correctly.
- Mark a question `Blocking` only when implementation requires a user decision that cannot be answered from the repository or available evidence. Ask those questions before editing; investigate non-blocking questions while continuing the work.
- Write `Questions to answer: None` when there are no questions.
- Use the same question numbers in the final response under a clearly labeled `Answers` section. Give each question a direct answer, or state the remaining uncertainty and what evidence is needed.
- Keep the plan updated if investigation materially changes the required work, and call out the change before continuing.

Use `peeker schema` to inspect the canonical result schema and `peeker --help` for the current command contract.
