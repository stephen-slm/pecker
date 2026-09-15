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
- An MCP-first live review broker built on the official Rust `rmcp` SDK, using stdio only, private durable event journals, idempotent agent events, immediate feedback, repeatable batches, in-place answers, action plans, progress, failures, and terminal session events.

## Project artifacts

- [`DESIGN.md`](DESIGN.md) — product boundaries, Rust architecture, Git/GitButler semantics, API, payload v1, live interactive agent sessions, security, testing, and delivery phases.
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

## Live MCP reviews

Configure an MCP client to launch the desktop executable with the `mcp` subcommand:

```json
{
  "command": "/absolute/path/to/peeker",
  "args": ["mcp"]
}
```

The stdio server exposes `start_review`, `wait_for_events`, `acknowledge`, `post_plan`, `ask_question`, `post_message`, `post_update`, `report_failure`, and `changes_ready`. `start_review` opens a child Peeker window and returns the startup cursor used for the first poll, preventing startup metadata from ending the wait for actionable feedback. The client long-polls reviewer events by sequence, treats empty timeouts as heartbeats, immediately resumes polling after every non-terminal response or agent event, acknowledges stable event IDs, and posts semantic replies rather than token streams. Anchored findings become tracked code threads that the reviewer can reply to, minimize, close, or reopen; agents can report work but cannot change thread state. Reviewer thread-reply drafts can be sent with new findings in one batch. A multi-thread batch is acknowledged once, while every thread-facing agent event targets one thread's unique ID so replies cannot leak across threads. Agents post progress to each originating thread at meaningful phase boundaries during long-running work. Thread messages render safe GitHub Flavored Markdown, including inline code, fenced snippets, lists, links, and tables; raw HTML and remote images are not loaded. Calling `changes_ready` with explicit repository-relative paths refreshes committed or pending agent changes in the open review without exposing unrelated workspace edits. No HTTP server, WebSocket, callback, or repository-write tool is exposed.

Each child window and broker exchange bounded, versioned events through a session directory under the platform user-state directory. Directories use mode `0700` and files use mode `0600` on Unix. Dispatched structured findings are retained in the final `ReviewResult` v1; cancelling does not revoke feedback already delivered to the agent. If MCP stdio disconnects, the broker reports the transport failure to the timeline and leaves the review window open so the reviewer can preserve or finish their work.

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

## Next build step

Move thread projection into the Rust session actor and add browser-level tests for inline/sidebar correlation, state transitions, and revision refreshes. See [`DESIGN.md` §16](DESIGN.md#16-live-interactive-agent-sessions).
