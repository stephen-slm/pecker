---
name: peeker
version: 0.0.0
description: Review Git or GitButler changes in Peeker and return structured feedback to the coding agent.
author: Peeker
---

# Peeker review skill

Use Peeker when a user asks to inspect changes visually, review a Git range or GitButler branch, or collect structured feedback before continuing implementation.

## Start a review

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

Use `peeker schema` to inspect the canonical result schema and `peeker --help` for the current command contract.
