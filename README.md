# Peeker

Greenfield plan and UI examples for a lightweight, local, commit-aware code review tool with ordinary Git and GitButler stack support that returns structured feedback to coding agents.

## Current milestone

The first runnable Tauri vertical slice provides:

- A canonical, generated review-result v1 JSON Schema.
- Payload quality-gate validation with exact field paths.
- Immutable Git range snapshots and first-parent commit enumeration.
- Read-only GitButler status parsing with exact branch isolation and stable change IDs.
- Automatic GitButler branch-boundary inference without flattening parallel stacks.
- Branch- and commit-scoped changed-file enumeration with GitHub-compatible aggregate range diffs and old/new line coordinates.
- Temporary real-repository and fixture-backed GitButler integration tests.
- A native three-pane Tauri 2 review window with React, Vite, Tailwind CSS v4, and shadcn/ui patterns.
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

The mockups are self-contained design references. The production UI under `web/` uses React, Vite, Tailwind CSS v4, and shadcn/ui patterns; Tauri embeds it in the Rust desktop executable.

## Build and test

The project pins its local toolchain in `.tool-versions`.

```bash
npm --prefix web install
npm --prefix web run build
cargo test --workspace --all-targets
cargo build -p peeker-app --release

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

Optional result metadata preserves compatibility with legacy v1 payloads. The proposed fix-and-recheck round protocol is documented in [DESIGN.md](DESIGN.md#17-fix-and-recheck-workflow-design).

## Coding-agent skill

Install Peeker's embedded, versioned skill using the shared Agent Skills format:

```bash
peeker --skills --install
```

When Peeker detects the invoking agent, it installs directly into that agent's global skills directory. Otherwise, it uses `~/.agents/skills/peeker`. Select one or more agents explicitly with repeatable flags:

```bash
peeker --skills --install --agent codex --agent claude-code
```

Run `peeker --help` for the complete list of supported agent names. The command safely refreshes an existing Peeker skill and prints the `SKILL.md` path that the current session can read immediately. The skill requires agents to investigate and directly answer every finding marked as a question.
