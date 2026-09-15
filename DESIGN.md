# Peeker — Product & Technical Design

## 1. Product intent

Peeker is a local, keyboard-first code review surface for engineers working with coding agents.

The core loop is:

1. An agent launches Peeker for a repository and revision range.
2. Peeker snapshots the requested Git objects and opens a local Tauri review window.
3. The engineer reviews the branch as an ordered series of commits or a selected subset.
4. The engineer leaves general, file, line, or range findings.
5. Peeker validates and emits one versioned payload with precise anchors and explicit requested outcomes.
6. The invoking agent uses that payload to change the code.

Peeker is not a Git host, branch editor, or general IDE. The first version is read-only with respect to Git and only produces review feedback.

### Product principles

- **Local by default:** repository content never leaves the machine.
- **Commit-aware:** preserve the intent and boundaries of each commit.
- **Agent-readable:** every finding states where, what, why, and the requested outcome.
- **Fast:** first useful UI should appear from metadata; patches load lazily.
- **Stable:** review immutable object IDs, not moving refs or working-tree files.
- **Keyboard-first:** a full review is possible without a mouse.
- **Progressive integration:** preserve deterministic one-shot output by default, with an opt-in live session for repeated human↔agent exchanges.

### Explicit non-goals for v1

- Editing or applying patches.
- GitHub/GitLab review synchronization.
- Collaborative or remote review sessions.
- Syntax-aware semantic diffs.
- Reviewing uncommitted working-tree changes.
- Executing agent actions from the browser.

## 2. Recommended shape

Ship one Tauri desktop executable with prebuilt React assets embedded in it.

```text
agent / terminal
      │ spawn + wait
      ▼
┌──────────────────────────────────────────────────────────┐
│ peeker process                                           │
│                                                          │
│ CLI ── Session ── VCS backend (read-only)                │
│              │       ├── Git                             │
│              │       └── GitButler workspace / stacks    │
│              │                                           │
│              ├── Diff cache                              │
│              ├── Comment store                           │
│              └── Tauri command boundary                  │
│                         │                                │
│                         ▼                                │
│                 embedded React UI                        │
└──────────────────────────────────────────────────────────┘
      │ final JSON on stdout or --output path
      ▼
invoking coding agent
```

Use a `VcsBackend` abstraction with Git and GitButler implementations. Both resolve review content to immutable Git object IDs; Git still provides object reads and patch generation. The GitButler backend additionally reads workspace, stack, branch, stable change-ID, dependency, and applied-state metadata from `but status --json`. Invoke `git` and `but` directly with argument arrays—never through a shell—and keep both adapters read-only.

The UI uses React + Vite + shadcn/ui inside a Tauri 2 native window. Runtime remains a single Rust process with frontend assets embedded by Tauri. The mockups in `mockups/` are dependency-free design artifacts; production components map to shadcn primitives.

## 3. Repository layout

Start with one crate. Split crates only when the protocol needs independent publication or another client appears.

```text
peeker/
├── Cargo.toml
├── build.rs                    # builds/embeds web assets in releases
├── src/
│   ├── main.rs                 # process lifecycle and exit codes
│   ├── cli.rs                  # clap arguments
│   ├── domain.rs               # commits, files, anchors, findings
│   ├── vcs/
│   │   ├── mod.rs              # VcsBackend trait and auto-detection
│   │   ├── git.rs              # immutable object and patch reads
│   │   └── gitbutler.rs        # `but status --json` stack metadata
│   ├── diff.rs                 # patch parsing and limits
│   ├── session.rs              # authoritative review state
│   ├── payload.rs              # v1 payload construction/validation
│   ├── server.rs               # Axum routes and security middleware
│   └── error.rs                # typed user-facing errors
├── web/
│   ├── src/
│   │   ├── components/
│   │   ├── features/review/
│   │   ├── features/feedback/
│   │   └── protocol.generated.ts
│   └── package.json
├── schema/
│   └── review-result-v1.schema.json
├── tests/
│   ├── fixtures/               # deterministic patch fixtures
│   └── repository.rs           # temporary real Git repositories
└── mockups/
```

### Rust dependencies

Keep the initial set conventional and small:

- `clap`: CLI parsing.
- `serde`, `serde_json`: API and result contract.
- `schemars`: checked-in JSON Schema generation.
- `tauri`, `tauri-build`: native window, command boundary, lifecycle, and embedded frontend assets.
- `thiserror`: typed errors.
- `tracing`, `tracing-subscriber`: diagnostics to stderr.
- `uuid`: session and finding IDs.
- `sha2`: context fingerprints.
- `tempfile`: integration tests only.

Generate TypeScript protocol types from the Rust source during a checked build step. Rust structs remain canonical; CI fails if generated schema/types drift.

## 4. CLI and caller contract

### Primary command

The default command is review; no `review` subcommand is required.

```bash
# GitButler branch in the current repository
peeker . --but els-source-timestamp-drift

# Ordinary Git branch
peeker /path/to/repo --base main --head feature/my-branch --output -
```

Recommended options:

```text
<repository>           repository or worktree; defaults to current directory
--but <full-name>      review exactly this GitButler branch and infer its boundary
--base <rev>           required for Git; optional explicit override for GitButler
--head <rev>           Git head; defaults to HEAD outside GitButler
--output <path|->      final JSON; `-` means stdout
--dry-run              print the immutable resolved snapshot without opening the UI
--timeout <duration>   optional caller deadline
--persist-drafts       opt-in crash recovery under user cache directory
--format json          reserved for future protocol formats
```

Long-form `--backend`, `--stack`, and `--branch` options may be added later for full-stack or unusual launches. The optimized agent path stays `peeker . --but <full-branch-name>`.

Lifecycle:

1. Canonicalize the repository path and verify it with `git rev-parse`.
2. Select GitButler when `--but <branch>` is present; otherwise use ordinary Git.
3. For GitButler, resolve the requested full branch from `but status --json`—never treat the synthetic `gitbutler/workspace` merge as the review branch.
4. Resolve the branch's exact parent boundary and tip once to immutable commit OIDs; also snapshot GitButler change IDs and stack placement.
5. Validate that the selected history contains no commits from parallel applied stacks.
6. Read commit metadata and start the Tauri desktop runtime.
7. Open the embedded review UI in a native window.
8. Wait for submit, cancel, signal, or timeout.
9. Write exactly one result payload to `--output`.
10. Shut down and remove in-memory session data.

Diagnostics always go to stderr. Suggested exits:

- `0`: feedback submitted.
- `2`: review cancelled; a valid `decision: "cancel"` payload was emitted.
- `3`: incomplete due to timeout/signal; recoverable comments are included.
- `1`: startup or unrecoverable runtime error.

Writing to an explicit file is safer for agent integrations because browser-launch diagnostics cannot corrupt stdout. Writes should be atomic: temporary file, `fsync`, rename.

### Live session mode

The one-shot contract remains the default. An opt-in `--session` mode adds a duplex NDJSON stream over stdin/stdout for immediate messages, repeatable feedback batches, acknowledgements, questions, and agent status. Session mode requires an explicit file for `--output`, so protocol frames can own stdout without conflicting with the final review-result payload. See [§16](#16-live-interactive-agent-sessions).

## 5. VCS and revision model

### Backend contract

```rust
trait VcsBackend {
    fn snapshot(&self, request: ReviewRequest) -> Result<RepositorySnapshot>;
    fn commits(&self, snapshot: &RepositorySnapshot) -> Result<Vec<CommitSummary>>;
    fn diff(&self, request: DiffRequest) -> Result<FileDiff>;
    fn freshness(&self, snapshot: &RepositorySnapshot) -> Result<Vec<Warning>>;
}
```

The backend returns immutable OIDs and normalized commit/stack metadata. Diff parsing, finding anchors, payload generation, and the UI do not depend on which backend supplied them.

### GitButler backend

GitButler is a first-class optional backend:

1. Detect the installed `but` binary and read `but status --json` without refreshing PRs or mutating workspace state.
2. Model every applied stack independently. Parallel stacks must never be flattened into the synthetic `gitbutler/workspace` merge.
3. Resolve user input by full branch or stack name. Snapshot-local stack/branch CLI IDs are display metadata, not durable launch arguments.
4. Preserve both the Git commit OID and GitButler's full stable change ID for every commit. Use the OID for object content and the change ID to survive amend, move, squash, and reword operations where possible.
5. For a stacked branch, retain branch boundaries and dependency order. The review scope can cover one branch or the full stack up to its top branch.
6. Show other applied stacks as out-of-scope workspace context. Do not attribute their merged working-tree content to the selected stack.
7. Show uncommitted GitButler changes as a warning and exclude them from v1 committed-branch review.
8. Re-read status at finalization only for freshness. If a stable change ID now points to a new SHA, keep the original snapshot payload and emit a `history_rewritten` warning with the replacement SHA.

Peeker never runs GitButler mutations such as `commit`, `amend`, `move`, `apply`, `unapply`, `push`, or `pull`. Review remains read-only. If `but` is missing or the directory is not a managed workspace, `--backend auto` falls back to ordinary Git; explicit `--backend gitbutler` fails with a guided error.

### Git object snapshot

Resolve names to OIDs before opening the browser:

```text
base_oid       = rev-parse <base>^{commit}
tip_oid        = rev-parse <head>^{commit}
merge_base_oid = merge-base <base_oid> <tip_oid>
commits        = rev-list --reverse --first-parent <merge_base_oid>..<tip_oid>
```

If merge-base yields multiple best bases, stop and ask the caller for an explicit base commit. Never choose silently.

The session records both requested ref names and resolved OIDs. If a ref moves during review, the UI warns the user but continues against the original objects.

### View semantics

- **All Commits:** the full merge-base-to-tip file diff. A display toggle switches between standard add/delete highlighting and **By Commit** highlighting.
- **By Commit highlighting:** every changed line receives a stable session color for the commit that last changed it. The legend maps color to short SHA and subject; color is never the only signal.
- **Selected Commits:** selected commits remain independent parent-relative groups. Do not synthesize a diff from a non-contiguous selection.
- **Commit Detail:** one commit diffed against its first parent.

Build all-commit attribution by replaying the ordered parent-relative patches onto the merge-base-to-tip diff. New or modified final lines belong to the last in-scope commit that touched them; deleted lines belong to the commit that removed them. If a line was touched by multiple commits, expose that history on hover but default its finding to the last-touch commit. Context lines have no commit color.

A finding created on an attributed line stores `origin_commit_oid` automatically. A range crossing multiple commit colors cannot silently choose one commit: split it into per-commit findings or require the reviewer to select a target commit. A finding on unchanged context requires an explicit target commit or becomes range-level feedback without commit attribution.

Commit colors are assigned by commit order for the session, use sufficiently distinct accessible hues, and remain stable across files and refreshes. The payload carries OIDs, never colors; colors are only a visual lookup.

For a merge commit, show the first-parent diff and label it as a merge. Combined merge diffs can be a later feature.

### Git commands

Every command should include controlled behavior:

```text
--no-pager
--no-ext-diff
--no-textconv
--no-color
```

Set `GIT_OPTIONAL_LOCKS=0`, a controlled locale, and a bounded execution time. Do not run hooks, checkout files, update refs, invoke a shell, or follow worktree symlinks. Read content from Git objects only.

### Required edge cases

- Root commit: compare against Git's empty tree.
- Renames/copies: preserve old/new paths and similarity score; begin with `-M50%` and no copy detection.
- Binary files: show status, paths, modes, object IDs, and sizes when available; do not inline bytes.
- Submodules: show old/new gitlink OIDs.
- Mode-only changes: render metadata even when there is no patch body.
- Non-UTF-8 paths: carry raw bytes as base64 plus a lossy display value.
- Large files/patches: return explicit truncation metadata and retain file-level commenting.
- Missing objects: fail the affected diff with a recoverable error; preserve other review work.

## 6. Domain model

### Core entities

```rust
struct ReviewSession {
    schema_version: u32,
    id: Uuid,
    repository: RepositorySnapshot,
    vcs: VcsSnapshot,
    range: RevisionRange,
    commits: Vec<CommitSummary>,
    scope: ReviewScope,
    display: DiffPresentation,
    findings: Vec<Finding>,
    summary: Option<String>,
    warnings: Vec<Warning>,
}

struct RevisionRange {
    base_ref: String,
    base_oid: ObjectId,
    head_ref: String,
    tip_oid: ObjectId,
    merge_base_oid: ObjectId,
}

enum VcsSnapshot {
    Git,
    GitButler {
        workspace_ref: String,
        stack_name: String,
        stack_id: String,          // snapshot-local, display only
        branch_name: String,
        applied: bool,
    },
}

struct CommitIdentity {
    oid: ObjectId,                 // immutable reviewed content
    gitbutler_change_id: Option<String>,
}

enum ReviewScope {
    AllCommits,
    SelectedCommits(Vec<ObjectId>),
}

enum DiffPresentation {
    Combined { attribution: AttributionHighlight },
    CommitDetail(ObjectId),
    CommitSeries,
}

enum AttributionHighlight {
    Off,
    ByCommit,
}
```

File identity must not be only `path`: renames and repeated edits across commits make that ambiguous.

```rust
struct FileIdentity {
    old_path: Option<GitPath>,
    new_path: Option<GitPath>,
    old_blob_oid: Option<ObjectId>,
    new_blob_oid: Option<ObjectId>,
}
```

### Finding types

A finding is a request to the agent, not just prose.

```rust
enum FindingKind {
    General,
    File,
    Line,
    Range,
}

enum FindingIntent {
    MustFix,
    ShouldFix,
    Question,
    Suggestion,
    Nit,
}

enum FindingCategory {
    Correctness,
    Security,
    Reliability,
    Performance,
    Maintainability,
    Tests,
    Documentation,
    Style,
    Other,
}

struct Finding {
    id: Uuid,
    kind: FindingKind,
    intent: FindingIntent,
    category: FindingCategory,
    title: String,
    observation: String,
    requested_change: String,
    rationale: Option<String>,
    acceptance_criteria: Vec<String>,
    anchor: Option<Anchor>,
    suggested_replacement: Option<String>,
    created_at: DateTime<Utc>,
}
```

`observation` describes the evidence. `requested_change` gives an imperative outcome. Keeping them separate sharply improves agent execution and avoids comments like “this seems wrong”.

### Anchors

```rust
struct Anchor {
    source: AnchorSource,          // commit_detail or all_commits_diff
    origin_commit_oid: Option<ObjectId>,
    origin_change_id: Option<String>, // stable GitButler identity when available
    diff_base_oid: ObjectId,
    diff_head_oid: ObjectId,
    file: FileIdentity,
    side: DiffSide,                // old or new
    start_line: u32,
    end_line: u32,
    hunk_header: String,
    context: AnchorContext,
}

struct AnchorContext {
    before: Vec<String>,
    target: Vec<String>,
    after: Vec<String>,
    fingerprint: String,           // SHA-256 of normalized context
}
```

The object IDs make anchors exact within the reviewed snapshot. Context allows an agent to relocate the finding after it begins editing. Include a small bounded context window, normally 3 lines before and after.

## 7. Agent result payload

The payload is the product's most important API. Version it from day one and validate it before submission.

```json
{
  "schema_version": 1,
  "review_id": "0198d4f1-3c2a-7a42-98a1-a7b3909ee8a2",
  "decision": "submit",
  "repository": {
    "worktree": "/repo/peeker",
    "object_format": "sha1"
  },
  "vcs": {
    "backend": "gitbutler",
    "workspace_ref": "gitbutler/workspace",
    "stack_id": "m0",
    "stack_name": "retry-stack",
    "branch_name": "feature/retry-policy",
    "applied": true
  },
  "range": {
    "base_ref": "main",
    "base_oid": "c187d5c…",
    "head_ref": "feature/retry-policy",
    "tip_oid": "a91bc2e…",
    "merge_base_oid": "c187d5c…"
  },
  "scope": {
    "mode": "selected_commits",
    "commit_oids": ["62f9d13…", "a91bc2e…"]
  },
  "summary": "Retry behavior is close, but cancellation and tests need correction.",
  "findings": [
    {
      "id": "0198d4f2-0cb1-7fb3-a020-c198da30ca22",
      "kind": "line",
      "intent": "must_fix",
      "category": "correctness",
      "title": "Preserve task cancellation",
      "observation": "All request errors are retried, including cancellation.",
      "requested_change": "Return immediately when the context is cancelled; retry only transient transport failures.",
      "rationale": "Retrying cancellation delays shutdown and can issue work after the caller has stopped waiting.",
      "acceptance_criteria": [
        "Cancellation returns without another attempt",
        "A focused test covers cancellation during backoff"
      ],
      "anchor": {
        "source": "all_commits_diff",
        "origin_commit_oid": "a91bc2e…",
        "origin_change_id": "rty",
        "diff_base_oid": "c187d5c…",
        "diff_head_oid": "a91bc2e…",
        "file": {
          "old_path": "src/client.rs",
          "new_path": "src/client.rs",
          "old_blob_oid": "4c14f2a…",
          "new_blob_oid": "af81d0b…"
        },
        "side": "new",
        "start_line": 48,
        "end_line": 52,
        "hunk_header": "@@ -39,8 +42,16 @@ impl Client",
        "context": {
          "before": ["loop {", "    attempts += 1;"],
          "target": ["    if let Err(error) = self.send().await {"],
          "after": ["        sleep(delay).await;", "    }"],
          "fingerprint": "sha256:39b8…"
        }
      },
      "suggested_replacement": null
    }
  ],
  "stats": {
    "commits_reviewed": 2,
    "files_viewed": 8,
    "files_in_scope": 8,
    "findings": 1
  },
  "warnings": []
}
```

### Payload quality gates

Before enabling **Send to Agent**, validate:

- Every finding has a title, observation, and requested change.
- Every line/range anchor resolves to the snapshotted patch and blob.
- Every colored line finding carries the exact `origin_commit_oid`; GitButler findings also carry `origin_change_id`. Multi-color ranges are split or explicitly assigned.
- Range start is not after range end.
- No draft composer contains unsaved text.
- Suggested replacement is valid for the selected side/range.
- The summary is required when findings span more than one commit.
- Findings excluded by a scope change are surfaced, never silently dropped.
- Payload size and truncation warnings are visible.

Questions are still actionable: `requested_change` should state what decision or explanation the agent must return.

## 8. Tauri command boundary

Use typed Tauri commands. A localhost REST server, SSE, and WebSockets add lifecycle and security complexity without helping the v1 single-window flow.

```text
get_session
get_commit_diff
get_net_diff
update_scope
create_finding
update_finding
delete_finding
update_file_progress
preview_result
finalize_review
cancel_review
```

Rust is authoritative. It validates all OIDs, file IDs, line numbers, and anchors rather than trusting webview data.

Mutations include `session_revision` for optimistic concurrency and an idempotency key. A stale command receives a typed conflict error with the current revision.

Example finalize request:

```json
{
  "session_revision": 19,
  "idempotency_key": "0198d506-4489-72b0-b290-bf8902b7a809"
}
```

Finalize is idempotent. Once accepted, no more mutations are allowed and repeated requests return the same result.

## 9. Desktop security

Tauri removes the localhost listener but the embedded webview still needs a narrow trust boundary.

- Bundle all scripts, styles, and fonts; make no remote content requests.
- Use a strict CSP and disable remote navigation.
- Expose only allowlisted typed Tauri commands to the `main` window.
- Do not enable shell, filesystem, HTTP, opener, or arbitrary command plugins.
- Escape all branch names, paths, author fields, commit text, and source lines.
- Validate every command argument in Rust and never accept arbitrary filesystem reads from the frontend.
- Cap command payload size, response patch size, line length, file count, and concurrent Git processes.
- Keep Git and GitButler subprocesses read-only, bounded, and shell-free.
- Keep persisted drafts opt-in, mode `0600`, and clearly show their location.

## 10. UI design

### Primary desktop layout

Use a dense 3-pane shell:

```text
┌─────────────────────────────────────────────────────────────────────────────┐
│ repo / branch       base…head       search / shortcuts        Review Ready │
├───────────────┬─────────────────────────────────────┬───────────────────────┤
│ Scope         │ File header / diff controls         │ Comments / General    │
│ Commit list   ├─────────────────────────────────────┤ / Payload             │
│ File tree     │                                     │                       │
│               │  virtualized unified/split diff     │ structured finding    │
│               │  inline composer + anchored threads │ finding navigation    │
│               │                                     │                       │
├───────────────┴─────────────────────────────────────┴───────────────────────┤
│ 8/8 files viewed · 2 findings · 0 drafts              Prepare Feedback →  │
└─────────────────────────────────────────────────────────────────────────────┘
```

- Top bar: repository, backend, GitButler stack/branch when applicable, revision range, and theme switch.
- Left pane: stack/branch boundary, scope mode, commit selection, stable GitButler change IDs alongside SHAs, and changed-file tree.
- Center: sticky file toolbar, virtualized patch, inline composer, and inline findings.
- Right: tabs for finding navigation, general feedback, and exact payload preview.
- Bottom: review progress, payload validation, and one primary action.

At 1024–1439 px, move the right pane into a Sheet. Below 1024 px, use one diff pane with navigation and feedback in separate Sheets; default to unified diff.

### Scope behavior

- In GitButler mode, choose one stack first and optionally stop at a named branch boundary; parallel applied stacks remain visible but out of scope.
- **All** selects all commit groups in that branch/stack boundary.
- **Selected** restores the last explicit checkbox selection.
- The header always says “Reviewing 2 of 3 commits” or “All-commit diff”.
- Excluded commits remain visible and muted.
- Findings outside the new scope remain stored and are marked “Outside current scope”.
- URL query state stores scope, commit, file, side-by-side mode, and focused line.

### Comment composer

Comment creation happens in place inside the diff, never in a detached side-panel form:

1. Click a code line for a single-line selection.
2. Drag vertically across code lines, or Shift-click from the focused line, to select a contiguous range.
3. Insert the composer immediately below the final selected line without hiding the surrounding code.
4. Show side, path, line range, and attributed commit in the composer header.
5. Focus **What did you observe?**; keep **What should change?** beside it on wide screens.
6. Intent and category use sensible defaults and keyboard-friendly selects.
7. Save with `Cmd/Ctrl+Enter`; cancel with Escape and return focus to the selected code.

The range may include unchanged context around changed lines. A single-commit range inherits that commit automatically. A range spanning commit colors shows every involved commit and requires an explicit target before saving; a range crossing old/new sides is split into separate anchors. Selection remains visible while writing, and saved threads stay directly below their anchored range.

The right panel lists and navigates existing findings but does not own the composer. A live compact preview shows the eventual agent wording. Avoid a single unlabeled textarea: it produces low-quality, ambiguous payloads.

### Keyboard map

```text
j / k             next / previous changed line
] / [             next / previous file
Shift+] / Shift+[ next / previous commit
c                 comment on focused line or selected range
f                 file finding
g                 general finding
x                 toggle current commit in selected scope
v                 mark file viewed
u                 unified / split diff
Cmd/Ctrl+K        command palette
Cmd/Ctrl+Enter    save finding / prepare feedback
?                 shortcut reference
```

Do not capture unmodified shortcuts while a form control is active. Use roving focus, visible focus rings, semantic tables/trees, and a skip link.

### Visual system

Production implementation should use shadcn/ui primitives: Sidebar, ScrollArea, Tabs, Checkbox, Switch, Button, Badge, Textarea, Select, Alert, Dialog, Sheet, DropdownMenu, Tooltip, Separator, Skeleton, and Sonner.

- Compact 32–36 px desktop controls; 44 px minimum on touch.
- Geist Sans for interface and Geist Mono for source, SHAs, and line numbers.
- Ship exactly 2 themes initially: **Nord** (default dark) and **Light**. Persist the choice locally and set native `color-scheme` plus matching browser theme color.
- Define both themes through the same semantic OKLCH tokens; never branch component styles by theme.
- Preserve commit-color identity across themes while tuning background mixes and text contrast independently.
- Use one cool-blue interaction accent; GitButler identity remains a compact metadata treatment rather than a competing accent.
- Borders rather than excess cards or shadows.
- Additions and deletions use color plus `+` / `−` symbols.
- No decorative motion; only immediate state feedback.
- Preserve useful scrollbars and sticky headers.

### Core states

Design and test:

- Initial metadata skeleton.
- Empty range.
- No selected commits.
- Text, binary, generated, submodule, rename, and truncated files.
- Diff load failure with retry.
- Ref moved since snapshot.
- Unsaved draft during navigation/close.
- Finding anchor no longer valid.
- Payload validation error linked back to its editor.
- Submitted, cancelled, timeout, and crash recovery.

## 11. Performance plan

Target local perceived latency:

- Shell and commit metadata visible: under 300 ms for ordinary repositories.
- First requested file patch: under 200 ms when Git responds promptly.
- UI interaction response: under 100 ms.

Techniques:

- Fetch commit metadata in one Git operation.
- Load file patches only when opened; prefetch only the next file.
- Cache by `(parent_oid, commit_oid, diff_options, file_identity)`.
- Bound Git subprocess concurrency with a small semaphore.
- Cancel obsolete diff requests when navigation changes.
- Virtualize long patches and use `content-visibility` for collapsed groups.
- Return metadata before patch bodies.
- Enforce explicit limits rather than letting the browser stall.
- Profile before adding `git cat-file --batch`; simplicity wins until measured otherwise.

## 12. Test strategy

### Unit

- Revision-range and first-parent ordering.
- Patch parsing, hunk positions, and old/new line counters.
- Rename, binary, mode, submodule, and truncation models.
- Anchor creation, context fingerprinting, and validation.
- Finding quality rules.
- Stable v1 serialization and JSON Schema.

### Repository integration

Create temporary repositories covering:

- Linear and stacked histories.
- Root and merge commits.
- Rename plus edit.
- File add/delete and mode-only changes.
- Binary file and submodule.
- Non-UTF-8 and awkward paths.
- Large line and large patch limits.
- Moved refs after startup.
- GitButler `status --json` fixtures for parallel stacks, stacked branches, applied/unapplied state, linked worktrees, and conflicted commits.
- GitButler history rewrites where a stable change ID maps to a new SHA after startup.
- Backend auto-detection, explicit-backend errors, and ordinary Git fallback when `but` is absent.
- SHA-1 and SHA-256 object formats where installed Git supports both.

### Command/security

- Unregistered Tauri command and malformed command-argument rejection.
- Invalid OID/path/anchor rejection.
- Body/patch limit behavior.
- Optimistic concurrency conflict.
- Finalization idempotency.
- Cancel and timeout payload preservation.

### UI end-to-end

- Select commits and navigate files entirely by keyboard.
- Create/edit/delete each finding type.
- Select old/new line ranges in unified and split modes.
- Change scope without losing findings.
- Resolve payload errors from linked validation messages.
- Switch between Light and Nord across workspace and payload pages; verify persistence and contrast.
- Review one GitButler branch within a stack without leaking parallel-stack commits into scope.
- Submit and verify the exact process output.

## 13. Delivery plan

### Phase 0 — contract spike

- Build temporary Git fixtures.
- Prove commit enumeration and per-file patch parsing.
- Finalize payload v1 and JSON Schema with sample agent consumers.
- Validate that 5–10 representative findings cause an agent to make the intended edits.

Exit: stable golden payloads and explicit Git edge-case decisions.

### Phase 1 — useful vertical slice

- `peeker review --base --head` lifecycle.
- Git and GitButler backend auto-detection with explicit override.
- GitButler stack/branch selection, stable change-ID mapping, and parallel-stack isolation.
- Immutable OID snapshot.
- Commit list and lazy unified text diffs.
- All/selected commit scopes.
- Combined all-commit diff with stable per-commit colors and `origin_commit_oid` attribution.
- General, file, line, and range findings.
- Payload preview, validation, and atomic output.
- Tauri capability allowlist and CSP.

Exit: an agent can launch Peeker for an ordinary Git branch or one GitButler stack, and the agent receives valid v1 JSON with exact commit provenance.

### Phase 2 — review depth

- Split diff and keyboard navigation.
- Renames, binary files, modes, submodules, merge labels.
- Viewed progress, filters, finding search, and truncation UI.
- Draft autosave in memory; optional secure persistence.
- Ref-movement warning.

Exit: dependable daily use on ordinary production repositories.

### Phase 3 — resilience and integration

- Anchor relocation after agent edits.
- Rich cross-commit line history and attribution overrides.
- Callback mode and resumable sessions if demanded.
- Accessibility audit and performance profiling on very large branches.

Exit: robust repeated human↔agent correction loops.

## 14. Decisions to validate early

These are product tests, not reasons to block Phase 0:

1. **Scope:** Should v1 require an explicit base, or accept `--base` from agent launch metadata? Recommendation: require it at the CLI boundary.
2. **Result transport:** Is blocking stdout/file output sufficient? Recommendation: yes for v1.
3. **Finding structure:** Do engineers accept structured “observation + requested change”, or is a fast single field with optional expansion better? Prototype both, but emit the same structured payload.
4. **All-commit attribution:** Does last-touch attribution match reviewer expectations when a line changes more than once? Recommendation: ship it in v1 with visible history and an explicit override.
5. **GitButler boundary:** When several applied stacks exist, should launch fail or open a picker? Recommendation: require `--stack` for agent-driven launches and allow an interactive picker only for direct human launches.
6. **Draft persistence:** Does crash recovery justify writing source-context comments to disk? Recommendation: opt-in only.

## 15. Success measures

- Median launch-to-first-diff time.
- Median time to create a finding.
- Percentage of findings with valid precise anchors.
- Percentage of agent actions completed without clarification.
- Finding re-anchor success after one agent edit cycle.
- Payload validation failure rate.
- Review completion time by branch size.
- Zero repository mutations and zero content transfer outside the local Tauri process.

## 16. Live interactive agent sessions

### Goal

Evolve Peeker from a terminal review artifact into a durable conversation between the reviewer and the invoking agent without turning the webview into an agent runtime. The agent still owns repository edits and command execution; Peeker owns review state, precise anchors, delivery state, and the human-facing timeline.

A single session supports both feedback speeds:

- **Send Now:** dispatch one anchored or general message immediately, without ending the review.
- **Add to Batch:** stage structured findings, edit and reorder them, then dispatch the batch together.
- **Finish Session:** produce the existing terminal review result after any number of immediate messages and batches.

The review window remains open while the agent acknowledges feedback, asks questions, applies changes, and reports that an updated revision is ready.

The current MCP-first slice implements live launch, immediate and batched feedback, acknowledgement, plans, questions and correlated answers, messages, progress, failures, changes-ready handoff, and finish/cancel events. Loading a changes-ready revision into a new immutable snapshot generation is the next phase; v1 displays the revision for a follow-up review rather than silently replacing the open diff.

### UX flow

Use one composer with 2 explicit actions rather than separate ad hoc and batch forms:

1. The reviewer selects optional diff lines and writes feedback.
2. **Send Now** creates a durable message and places it in the timeline with a delivery state.
3. **Add to Batch** creates a staged finding in the batch tray without notifying the agent.
4. **Send Batch** validates all staged findings, dispatches one ordered unit, and clears only the successfully dispatched items.
5. The agent replies with an acknowledgement, an ordered action plan, and any numbered questions.
6. The reviewer answers a question in place; the reply retains the question's correlation ID.
7. The agent reports progress and emits **Changes Ready** with the new Git or GitButler revision identity.
8. Peeker offers **Load Updated Snapshot**. Refresh is explicit so the diff never changes underneath an active review.
9. The loop repeats until the reviewer selects **Finish Session**.

The right pane becomes a timeline plus a collapsible batch tray. Timeline entries show `Pending`, `Delivered`, `Acknowledged`, `Answered`, `Changes Ready`, or `Failed`; status never depends on color alone. Closing with staged findings offers **Keep Drafts**, **Discard Drafts**, or **Continue Reviewing**. Already dispatched feedback cannot be withdrawn by closing the window.

### Process shape

```text
coding agent / MCP client
  │ MCP JSON-RPC over stdio
  ▼
┌────────────────────────── peeker mcp ──────────────────────────┐
│ official rmcp server                                           │
│ typed tools ──► broker session registry ──► agent inbox journal│
│                         │                              │         │
│                         │ launches child              │ private │
│                         ▼                              ▼ files   │
│                  ┌──────────── Peeker window ────────────────┐  │
│                  │ Rust LiveSession ── append-only timeline  │  │
│                  │ typed Tauri commands ◄────► React UI      │  │
│                  └────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────────┘
```

The broker is a thin MCP adapter built on the official Rust `rmcp` SDK. It validates typed tool inputs, launches one child window per review, long-polls durable human events, and writes idempotent agent events. The child process owns the authoritative timeline sequence and final-result retention. React owns unsent composer drafts and renders the Rust timeline projection; dispatched messages, batches, answers, agent replies, and terminal state are durable Rust events.

Use MCP over stdio because the invoking agent already owns the broker process and Peeker remains local. The broker and child exchange events only through a permission-restricted per-session directory; they do not expose a second protocol endpoint. Do not add HTTP, WebSockets, callbacks, shell execution, or a browser-accessible listener. A protected Unix socket is reserved for a later attach/resume feature.

### CLI contract and compatibility

Existing one-shot behavior does not change:

```bash
peeker . --but my-branch --output /tmp/review.json
```

It blocks, writes one `ReviewResult` v1, and exits `0` for submit or `2` for cancel.

Live mode is exposed through an MCP server:

```bash
peeker mcp
```

Rules:

- The coding agent configures `peeker mcp` as a local stdio MCP server and calls `start_review`; users do not pass internal session-directory arguments.
- MCP stdout is protocol-only and diagnostics remain on stderr.
- `start_review` rejects `-` as an output because the final artifact must not share MCP stdout.
- The final output remains a valid `ReviewResult` v1 containing all dispatched structured findings, preserving existing downstream consumers.
- Immediate free-form messages and agent replies live in the session journal, not in `ReviewResult` v1.
- Tool discovery and JSON Schema are provided by standard MCP `tools/list` rather than Peeker-specific schema subcommands.
- If an agent cannot use MCP stdio and long polling, the skill falls back to the existing one-shot command.

### Protocol envelope

MCP framing and capability negotiation are owned by `rmcp`. Across the broker/child boundary, use the following versioned, newline-delimited durable event envelope. Frames are bounded to 1 MiB and contain no literal newlines outside JSON string escaping.

```json
{"protocol_version":1,"session_id":"019…","seq":7,"event_id":"019…","type":"human.batch.sent","reply_to":null,"payload":{}}
```

Fields:

- `protocol_version`: protocol compatibility gate, independent from review-result schema versions.
- `session_id`: UUIDv7 assigned once by Rust.
- `seq`: monotonic journal sequence assigned by Rust; establishes display and replay order.
- `event_id`: stable UUIDv7 idempotency key.
- `type`: closed, versioned event discriminator.
- `reply_to`: optional event or question ID being answered.
- `payload`: event-specific typed data.

The MCP broker constructs agent input from typed tool arguments, including `protocol_version`, `session_id`, an idempotent `event_id`, `type`, `reply_to`, and `payload`. The child validates it, assigns the canonical `seq`, journals it, and exposes it to React. The MCP tool result reports whether the event was durably accepted into the inbox; `agent.acknowledged` separately acknowledges reviewer work. Unknown event types or versions produce an error without ending the review.

### Event set for v1

Human-to-agent:

- `session.started`: immutable snapshot identity and negotiated capabilities.
- `human.message.sent`: one-off text with an optional Rust-built anchor and requested outcome.
- `human.batch.sent`: batch ID, optional summary, and one or more fully validated findings.
- `human.answer.sent`: answer correlated to one agent question.
- `human.thread.message.sent`: reviewer reply correlated to a stable anchored thread ID.
- `human.thread.state.changed`: minimizes, closes, or reopens one tracked thread.
- `snapshot.refresh.accepted`: reviewer accepted a specific proposed revision.
- `session.finished`: terminal decision and final delivery summary.
- `session.cancelled`: session ended without implying that earlier deliveries were revoked.

Agent-to-human:

- `agent.acknowledged`: acknowledges one event ID and makes retries idempotent.
- `agent.plan.proposed`: ordered action items plus numbered blocking/non-blocking questions.
- `agent.question.asked`: one directly answerable question, correlated to a message or batch.
- `agent.message.sent`: concise answer, investigation result, or implementation note.
- `agent.progress.updated`: bounded status update for an active message or batch.
- `agent.changes.ready`: optional repository revision, pending-work flag, explicit changed paths, verification summary, and optional warning.
- `agent.failed`: actionable failure tied to the triggering event.

Thread state is exclusively reviewer-owned: only `human.thread.state.changed` may minimize, close, or reopen a thread. Agent progress and completion reports never transition thread state.

Do not stream model tokens. Send complete semantic events so replay, accessibility, and failure recovery remain deterministic.

### State and delivery model

```text
Session: active → finishing → finished
                  ├──────────→ cancelled
                  └──────────→ incomplete

Draft finding: draft → staged → dispatched → acknowledged
Thread:        open ↔ minimized → closed ↔ open
Message:       pending-durable → dispatched → acknowledged → answered
Batch:         staged → dispatched → acknowledged → acting → changes-ready
```

Before the UI reports an item as sent, Rust appends and `fsync`s it to the journal. Delivery is at-least-once: `wait_for_events` replays events after the caller's sequence cursor, while agent event retries reuse an MCP `idempotency_key` and are deduplicated by the child. The explicit `acknowledge` tool correlates agent acceptance to a reviewer event ID.

Tauri commands rebuild anchors and structured findings in Rust rather than trusting webview objects. Agent inbox writes are serialized, incomplete NDJSON tails are recovered before the next append, frames are capped at 1 MiB, and each poll returns at most 50 events. Completed broker entries are retained for five minutes for terminal replay unless the terminal event is delivered earlier. Session revision conflict handling, transcript retention limits, and attach-after-disconnect remain resilience work.

### Updated code after agent changes

Live interaction preserves the immutable review base while making agent work immediately reviewable:

- The original snapshot identity, merge base, commit list, and committed per-commit scopes remain immutable.
- `agent.changes.ready` must name every changed repository-relative path. It may identify an immutable revision or set `pending: true` for uncommitted work.
- In the aggregate scope only, Rust overlays the reported paths from the current worktree when `pending` is true, or reads them directly from the validated immutable revision after a commit. Unrelated worktree paths are ignored and per-commit views remain immutable.
- Each accepted event advances the UI refresh generation, reloads the changed-file list and patches, and marks the aggregate diff as **Live Workspace** or with the short agent revision.
- Updated anchors record either the current worktree blob OID or the reported revision OID and retain their stable thread ID. Exact hunk headers place threads first; overlapping line ranges keep them beside a shifted hunk when code moves.

### Persistence and security

Store active journals beneath the platform user-state directory with directory mode `0700` and file mode `0600`. Persist only event metadata and feedback by default; source snippets remain bounded inside anchors. The default final output currently lives in that private session directory, so completed sessions remain available to the MCP client for result retrieval. A future retention policy must preserve or relocate final outputs before pruning journals; incomplete-session recovery and attach are also future work.

Maintain the current narrow Tauri capability set and content security policy. Validate repository paths, revisions, anchors, and all protocol frames in Rust. The webview cannot write stdin/stdout directly, execute commands, mutate Git, access arbitrary files, or connect to the network. Agent-provided text is rendered as sanitized GitHub Flavored Markdown; raw HTML is omitted and remote images are replaced with text labels.

### Delivery phases

1. **Authoritative local session:** move findings and summary from React-only state into a Rust session actor; add revisioned create/update/delete commands, draft recovery, and concurrency tests.
2. **Immediate and batch outbox:** add the unified composer, batch tray, timeline, journal, `Send Now`, repeated `Send Batch`, and delivery states while using a loopback test agent.
3. **Duplex agent protocol:** add `--session`, stdin validation, stdout NDJSON, acknowledgements, replies, capability negotiation, protocol schema/golden tests, and skill fallback behavior.
4. **Iteration loop:** add `agent.changes.ready`, explicit snapshot refresh, anchor relocation, revision-aware timeline links, and end-to-end tests with real Git and GitButler fixtures.
5. **Resilience:** add replay, crash recovery, optional attach/resume over a protected Unix socket, bounded retention, accessibility audit, and large-session performance tests.

Phase 3 is the first agent-usable live release. Phase 4 completes the intended review/change/re-review loop.

### Acceptance criteria

- A reviewer can send 1 immediate anchored message and receive an acknowledgement without closing Peeker.
- The same session can stage, edit, reorder, and send multiple findings as 1 batch.
- Immediate messages and batches appear in one ordered timeline with explicit delivery state.
- Agent questions can be answered in place and retain correlation through replay.
- Duplicate delivery never causes duplicate agent work.
- A disconnected agent does not lose review work and can replay from the last acknowledged sequence.
- Agent edits refresh only explicitly reported paths in the aggregate live-workspace view; unrelated worktree changes and immutable per-commit diffs are untouched.
- Finishing still emits a valid `ReviewResult` v1 and preserves existing exit-code behavior.
- The process performs no repository mutation and exposes no network listener.
