# Peeker

Greenfield plan and UI examples for a lightweight, local, commit-aware code review tool with ordinary Git and GitButler stack support that returns structured feedback to coding agents.

## Native GPUI application

The default desktop executable now uses GPUI and Rust for direct native rendering. Build it with `cargo build -p peeker-native --release --locked`; no frontend build is required. See [native/README.md](native/README.md) for setup, controls, storage, and the GitButler implementation references.

The earlier React/Tauri UI remains available as the explicitly selected `peeker-app` package, producing `peeker-web`. Its existing source and in-progress changes are retained.

## Current milestone

The Rust review engine and desktop interfaces provide:

- A canonical, generated review-result v1 JSON Schema.
- Payload quality-gate validation with exact field paths.
- Immutable Git range snapshots and first-parent commit enumeration.
- Read-only GitButler status parsing with exact branch isolation and stable change IDs.
- Automatic GitButler branch-boundary inference without flattening parallel stacks.
- Branch- and commit-scoped changed-file enumeration with GitHub-compatible aggregate range diffs and old/new line coordinates.
- Temporary real-repository and fixture-backed GitButler integration tests.
- A native GPUI workspace with commit navigation, a file tree beside the code, virtualized diffs, and inline feedback threads, plus the earlier Tauri/React interface for compatibility.
- Visible GitButler commit history and stable change IDs, an expandable changed-file tree with a draggable persisted sidebar width, revision-aware seen files, independently expandable diff context above and below each hunk, selectable diff lines/ranges, anchored inline findings, persisted theme/diff preferences, submit/cancel, and atomic result output.
- A deterministic blocking one-shot review workflow that writes the final structured result to JSON.

## Project artifacts

- [`DESIGN.md`](DESIGN.md) — product boundaries, Rust architecture, Git/GitButler semantics, API, payload v1, security, testing, and delivery phases.
- [`mockups/workspace.html`](mockups/workspace.html) — dense commit/file/diff/finding workspace with Light/Nord themes and GitButler provenance.
- [`mockups/payload.html`](mockups/payload.html) — final payload summary, quality gates, exact JSON view, and agent handoff.

## View the mockups

Open directly:

```bash
open mockups/workspace.html
```

Or serve the directory if browser file restrictions interfere:

```bash
python3 -m http.server 8080 --directory mockups
open http://127.0.0.1:8080/workspace.html
```

The mockups are self-contained design references. The native desktop UI lives under `native/`. The earlier `web/` interface uses React, Vite, Tailwind CSS v4, and shadcn/ui patterns and is embedded by the optional Tauri compatibility app.

## Build and test

The project pins its local toolchain in `.tool-versions`.

```bash
cargo test -p peeker -p peeker-native --locked
cargo build -p peeker-native --release --locked

# Launch a native review window for a GitButler branch
peeker . --but els-source-timestamp-drift

# Resolve the snapshot without launching the window
peeker . --but els-source-timestamp-drift --dry-run

# Ordinary Git requires an explicit base
peeker . --base main --head HEAD --dry-run
```

`--but` resolves a full GitButler branch name, infers its exact committed boundary, and excludes uncommitted changes and parallel stacks. `--base` remains available as an explicit override. The legacy `snapshot` subcommand remains available as a Phase 0 diagnostic.

Direct launches block while the native window is open. Submit writes a valid `decision: "submit"` result and exits 0; cancel writes `decision: "cancel"` and exits 2. Diagnostics remain on stderr, leaving stdout safe for agent consumption.

## Review context, evidence, and recovery

Seed a review with its task and enable local draft recovery:

```bash
peeker . --but my-feature --context /tmp/task.md --persist-drafts --output /tmp/review.json
```

The Context panel also accepts task text and acceptance criteria directly. Findings support a requested outcome, failure scenario, sources, confidence, and acceptance criteria. The Coverage panel separates viewed files from files explicitly marked Reviewed, and records check results and unverified behaviour. Check results are entered by the reviewer; Peeker does not execute commands.

Draft recovery is opt-in and saves findings, unsaved editor text, summary, task context, and coverage on this device. Reopening the same repository, branch, and exact revisions restores the draft. Older-revision drafts are retained and flagged instead of applying their findings or test results to new code. Cancelling retains a saved draft; successful submission removes that snapshot's draft. Recovered unsaved inline text needs its intended lines selected again before saving.

“Mark Reviewed” is saved automatically on this device, independently of draft recovery and submission. Marks are scoped to the repository, branch, and commit view. They survive new sessions and unrelated commits, and reset when the file's content, change status, or rename path changes. Expand or collapse a file, or select it in the sidebar, to inspect it without changing its review mark. Use “Mark Unreviewed” to clear a mark explicitly; saving a new inline comment also clears the mark for that file and commit view.

Press `Cmd+F` (`Ctrl+F` on other platforms) or click Find to search expanded code files in the current review, including revealed context. Search is literal and ignores case by default; use Aa to match case. `Enter` / `Shift+Enter` or `Cmd+G` / `Cmd+Shift+G` navigate matches, and `Esc` closes search. Collapsed files and review comments are excluded. Searching preserves review marks.

Optional result metadata preserves compatibility with legacy v1 payloads. The fix-and-recheck round protocol is documented in [DESIGN.md](DESIGN.md#17-fix-and-recheck-workflow-design).

## Persistent review rounds

Every interactive launch now records its immutable snapshot in a session journal outside the repository. Submitted and cancelled results are saved there before the transport output is written. Deleting a temporary result file leaves the history intact. The Round panel and stderr show the journal path; result JSON includes an optional `round` reference with the session ID, round number, and journal path.

By default journals live in `~/.local/state/peeker/sessions`, or `$XDG_STATE_HOME/peeker/sessions` when that variable is an absolute path. Journals retain task context, original findings, anchors, snapshots, and imported agent responses. Draft recovery remains separately opt-in.

After fixing and committing code, continue from the journal or the latest submitted result:

```bash
peeker . --but my-feature --continue /tmp/review.json \
  --resolutions /tmp/agent-resolutions.json --output /tmp/next-review.json
```

`--resolutions` is optional. Receipts may cover only some findings; the rest remain Open. The Round panel displays original findings, proposed fixes or answers, unresolved criteria, and check evidence. Receipt dispositions are `fix_proposed`, `answered`, `cannot_fix`, and `disputed`. Questions require an explicit answer or explanation of why they cannot be answered. Agent claims never produce a Verified state. Reviewer verification controls and automatic agent relaunching are planned for the next increments.

Use a dry run to obtain the new `round.proposed_snapshot` without saving a round or opening a window:

```bash
peeker . --but my-feature --continue /tmp/review.json --dry-run
peeker round-schemas --kind agent-resolutions --output /tmp/agent-resolutions-schema.json
peeker round-schemas --kind session-journal --output /tmp/session-journal-schema.json
```

Build an agent receipt using the previous result's `round.session_id` and `review_id`, its finding UUIDs, and the new dry run's `round.proposed_snapshot`. The contracts are generated in [`agent-resolutions-v1.schema.json`](schema/agent-resolutions-v1.schema.json) and [`session-journal-v1.schema.json`](schema/session-journal-v1.schema.json). A receipt has this shape (replace the IDs, paths, and revisions with the exact values from your reviews):

```json
{
  "schema_version": 1,
  "session_id": "0198d4f1-3c2a-7a42-98a1-a7b3909ee8a2",
  "source_review_id": "0198d4f2-0cb1-7fb3-a020-c198da30ca22",
  "agent": "coding-agent",
  "proposed_snapshot": {
    "repository": { "worktree": "/repo/project", "object_format": "sha1" },
    "branch_identity": "gitbutler:my-feature",
    "base_oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "merge_base_oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "tip_oid": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
  },
  "findings": [{
    "finding_id": "0198d4f3-0cb1-7fb3-a020-c198da30ca22",
    "disposition": "fix_proposed",
    "explanation": "Cancellation now returns before retrying.",
    "changed_paths": ["src/client.rs"],
    "commit_oids": ["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"],
    "checks": [{
      "command": ["cargo", "test", "cancellation"],
      "working_directory": "/repo/project",
      "exit_code": 0,
      "output": "1 test passed",
      "log_artifact": null,
      "revision_oid": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "source": "committed_snapshot",
      "environment": "local macOS"
    }],
    "addressed_criteria": ["Cancellation returns without another attempt"],
    "unresolved_criteria": [],
    "next_action": "Inspect cancellation and verify the regression test."
  }]
}
```

Checks require an argument array, working directory, exit code, environment, and output or a local log artifact. Failed checks are retained. `committed_snapshot` checks must match the exact proposed tip; checks against dirty files use `working_tree` and remain explicitly labelled. Peeker records these claims without executing commands or reading log artifacts.

Imports reject other repositories or branches, unrelated histories, unknown or duplicate finding IDs, stale committed checks, and superseded source reviews. Ordinary Git branch identity resolves `HEAD` to its branch; detached reviews bind to their exact tip. Amends and rebases with shared history are supported without requiring the old tip to be an ancestor. Proposals from an earlier tip become Needs Review when continuing at a different tip. Original IDs and anchors stay unchanged.

Interrupted rounds retain their snapshots and receipts. Continue using the journal path after interruption or cancellation; the latest submitted review remains the handoff source. Concurrent journal updates are guarded by an operating-system lock and a revision counter. If another window advances the journal, reopen the latest session rather than overwriting its history. Results created before durable rounds cannot be continued; start a fresh review to create a journal.

## Coding-agent skill

Install Peeker's embedded, versioned skill using the shared Agent Skills format:

```bash
peeker --skills --install
```

The default install sets up both the detected agent and global Claude Code (`~/.claude/skills/peeker/SKILL.md`). If no agent is detected, it installs the shared Agent Skills format in `~/.agents/skills/peeker` alongside Claude. Running from Claude installs its skill once. Select only the agents you want explicitly with repeatable flags:

```bash
peeker --skills --install --agent codex --agent claude-code

# Only install the global Claude skill
peeker --skills --install --agent claude
```

Run `peeker --help` for the complete list of supported agent names. The command safely refreshes an existing Peeker skill and prints the `SKILL.md` path that the current session can read immediately. Native reviews use a single Feedback type. The skill requires agents to infer questions and change requests from the feedback text, investigate questions, and answer them directly. Legacy typed findings remain readable.
