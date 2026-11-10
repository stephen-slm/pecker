---
name: peeker
description: Review Git or GitButler changes in Peeker, address structured feedback, commit completed changes, and prepare evidence for continued review rounds.
metadata:
  version: 0.0.0
  author: Peeker
---

# Peeker review skill

Use Peeker when a user asks to inspect changes visually, review a Git range or GitButler branch, or collect structured feedback before continuing implementation.

## Default: one-shot review

Use Peeker's blocking one-shot workflow.

Choose a unique temporary output path before launching Peeker. Do not write the result into the repository.

GitButler branch:

```bash
peeker <repository> --but <branch> --output <result.json>
```

Ordinary Git range:

```bash
peeker <repository> --base <revision> --head <revision> --output <result.json>
```

Peeker blocks while the review window is open. Keep the process attached and wait for the user to submit or cancel; do not impose a short timeout and do not launch it as a detached process. After Peeker exits, consume the result as described below. Before removing the temporary output file, retain its `review_id`, finding IDs, and optional `round.session_id` and `round.journal_path`. Peeker saves its durable journal before writing the result; never remove that journal as transport cleanup.

## Task context, evidence, and coverage

When useful task or ticket text is available, save it to a temporary UTF-8 file and pass `--context <task.md>`. Include the requested outcome and acceptance criteria. Use `--persist-drafts` when the user wants local draft recovery; submitted journals are durable regardless of that flag.

Use finding `evidence`, `acceptance_criteria`, result `context`, and `coverage` to guide implementation and verification. Viewed files are not necessarily reviewed. Recorded check results are reviewer-supplied evidence; Peeker does not run commands. Investigate failure scenarios and uncertainties rather than treating review submission or a confidence label as approval.

## Consume the result

- Exit code `0` means the user submitted the review. Read the JSON file and action every finding.
- Exit code `2` means the user cancelled. Do not infer approval or feedback.
- Any other non-zero exit means Peeker failed. Report the diagnostic rather than claiming a review occurred.
- Confirm the JSON `decision` agrees with the exit code before acting on it. Preserve a journal reported on stderr after cancellation or failure; an interrupted round can contain a snapshot and receipts without a submitted result.
- Treat each finding's `observation` and `requested_change` as one feedback message when their text is identical.
- Native findings may include a stable `thread_id` and a `conversation` of reviewer and agent messages. Read the whole conversation and act on the latest unanswered reviewer feedback. Finding IDs belong to a particular review round; use that current `finding_id` in resolution receipts, while `thread_id` connects the conversation across rounds. Return your direct reply through the resolution receipt’s `explanation`; Peeker shows only that text in the conversation. Keep it concise and addressed to the reviewer. Put command output in `checks`, implementation bookkeeping in the structured fields, and follow-up steps in `next_action`; those remain in Round details. A proposed fix or answer does not resolve the conversation: only the reviewer closes or reopens it.
- Preserve anchors, file paths, line ranges, and finding IDs while implementing feedback. New native reviews use the single intent `feedback`; infer whether each message requests a change, asks a question, or does both from its text and context. Do not require the reviewer to classify it. Legacy intent and category values remain readable as context.
- For every feedback message that asks a question, including legacy findings with intent `question`, investigate it and include a direct, clearly labeled answer in the final response. State any remaining uncertainty and the evidence needed to resolve it. Do not silently treat a question as a code-change request; only change code when the finding explicitly requests a change or the answer confirms a defect that should be fixed.
- For feedback requesting changes, implement or otherwise action the requested change and summarize the outcome; a separate question-and-answer response is not required.
- After a submitted review, address the findings, run the relevant checks, and commit the completed task changes without asking for separate confirmation, unless the user explicitly requested otherwise. Follow the completion rules below.
- Ask before pushing or opening a pull request unless the user already requested that action.

## Turn feedback into an action plan

After a successful result is read, and before editing code, present the work in this format:

```text
Action plan
1. <first required action, including relevant file or anchor>
2. <next required action>
3. <verification or follow-up action>
4. <commit the completed task changes after verification>

Questions to answer
1. [Blocking|Non-blocking] <question that must be answered>
2. [Blocking|Non-blocking] <next question>
```

- List every requested change exactly once, combining only genuinely duplicate findings.
- Order actions by dependency: investigation and decisions first, shared implementation before callers, then focused verification and broader follow-up.
- Keep each item concrete and outcome-oriented. Include the relevant file, anchor, or finding context when available.
- Include every question identified in the feedback text, legacy findings with intent `question`, and any uncertainty that must be resolved to action the feedback correctly.
- Mark a question `Blocking` only when implementation requires a user decision that cannot be answered from the repository or available evidence. Ask those questions before editing; investigate non-blocking questions while continuing the work.
- Write `Questions to answer: None` when there are no questions.
- Use the same question numbers in the final response under a clearly labeled `Answers` section. Give each question a direct answer, or state the remaining uncertainty and what evidence is needed.
- Keep the plan updated if investigation materially changes the required work, and call out the change before continuing.

## Prepare resolution receipts

For a submitted result with `round` metadata, retain the original finding UUIDs and prepare a versioned receipt outside the repository after addressing feedback. Store it beside the journal under a unique filename, such as `<source-review-id>-resolutions.json`, so it survives temporary transport cleanup. Legacy results without that metadata remain usable for the one-shot workflow but cannot be continued; a new review creates a durable session.

Resolve the current committed snapshot using the same repository and branch after completing the work and following the commit rules below:

```bash
peeker <repository> --but <branch> --continue <journal-path> --dry-run
peeker round-schemas --kind agent-resolutions
```

For ordinary Git, replace `--but <branch>` with the original `--base <revision> --head <revision>` arguments. The dry run validates the continuation without saving a new round. Copy its `round.proposed_snapshot` exactly. Keep the prior submitted `review_id` as the receipt's `source_review_id`; the dry run's review ID belongs to a prospective round and must not replace it.

The receipt JSON contains:

- `schema_version: 1`, the durable `session_id`, latest submitted `source_review_id`, an `agent` identity, and the exact `proposed_snapshot`.
- A `findings` array with one entry per finding being answered. Each entry has its original `finding_id`, `disposition`, `explanation`, `changed_paths`, `commit_oids`, `checks`, `addressed_criteria`, `unresolved_criteria`, and `next_action`.
- Each check records `command` as an argument array, `working_directory`, `exit_code`, `output`, optional `log_artifact`, `revision_oid`, `source`, and `environment`. Include output or a retained log artifact; keep referenced logs outside temporary files scheduled for cleanup.

Use `fix_proposed` for an implemented change, `answered` for an explicit question answer, `cannot_fix` for a blocker, and `disputed` for a reasoned disagreement. Question-only feedback must use `answered` with a direct answer. If a message both asks a question and requests a fix, include the direct answer in the explanation even when using `fix_proposed`. Do not let the generic `feedback` intent hide unanswered questions. Addressed criteria are claims supported by evidence; keep unaddressed criteria explicit. Partial receipts are allowed and missing findings remain Open. Preserve failed check results.

Use `source: "committed_snapshot"` only when the checked code matches the exact proposed tip and record that tip as `revision_oid`. Checks against dirty code use `source: "working_tree"` and the checked working tree's committed tip. If checks ran before committing or amending, rerun them on the clean proposed revision before claiming committed evidence. Record the environment; do not relabel an earlier result or fabricate a passing check. `commit_oids` must belong to the proposed branch range.

If work remains blocked, record the reason and next action against the current committed snapshot, preserve any working-tree evidence, and report the blocker. Follow the existing completion rules; a receipt does not authorize committing incomplete work.

## Continue a review when requested

When the user requests a recheck or a review loop, reopen Peeker with the durable journal and prepared receipt:

```bash
peeker <repository> --but <branch> --continue <journal-path> \
  --resolutions <agent-resolutions.json> --output <next-result.json>
```

Keep the process attached and apply the same submit/cancel/failure contract. Otherwise, include the journal and receipt paths in the handoff without opening another window automatically.

When continuing an existing session, read the journal's submitted rounds and original finding IDs as well as the new result's `findings`. New result findings are new concerns, not a replacement list for earlier findings; an empty list does not mean earlier concerns were verified. The latest submitted round is the source for the next receipt. After cancellation or interruption, continue from the journal path rather than treating the cancelled result as a submitted source.

The Round panel currently displays original findings and agent responses. Reviewer verify/reopen/dismiss controls and automatic anchor relocation are not implemented. Agent receipts propose fixes or answers; they never mark a finding Verified or Dismissed. A response referring to an earlier tip needs review against current code. Do not silently move original anchors or reuse stale check evidence.

Imports reject wrong repositories or branches, unrelated histories, duplicate or unknown finding IDs, superseded source reviews, and stale committed checks. Resolve the reported mismatch and use the latest submitted source instead of editing journal history. Concurrent updates require reopening the current journal. Ordinary Git `HEAD` resolves to its branch; detached reviews bind to an exact tip, so prefer a named branch for continuing changed code.

## Complete the reviewed work

After addressing all findings and passing the relevant checks, commit the task's remaining uncommitted changes, including review fixes, before reporting completion. A submitted review with no findings still requires committing any completed task changes. Do not create an empty commit when the work is already committed.

Follow the repository's version-control instructions. Use GitButler (`but`) in GitButler repositories, and include only changes belonging to this task. Keep unrelated work out of the commit. Amend review fixes into the appropriate unpublished local commit when repository instructions call for it; do not rewrite shared or pushed history without authorization.

Do not commit on the strength of a cancelled or failed review, or while findings or required checks remain unresolved. Report the blocker instead. In the final response, include the commit identifier and validation outcome, along with any required answers to review questions. Do not push or open a pull request unless requested.

Use `peeker schema` for the result contract, `peeker round-schemas --kind agent-resolutions` or `--kind session-journal` for round contracts, and `peeker --help` for current command options.
