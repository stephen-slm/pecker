---
name: peeker
version: 0.0.0
description: Review Git or GitButler changes in Peeker and return structured feedback to the coding agent.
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

Peeker blocks while the review window is open. Keep the process attached and wait for the user to submit or cancel; do not impose a short timeout and do not launch it as a detached process. After Peeker exits, consume the result as described below and remove the temporary output file after reading it.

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

After a successful result is read, and before editing code, present the work in this format:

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
