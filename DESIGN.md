# Pecker — Product & Technical Design

## 1. Product intent

Pecker is a local, keyboard-first code review surface for engineers working with coding agents.

The core loop is:

1. An agent launches Pecker for a repository and revision range.
2. Pecker snapshots the requested Git objects and opens a local Tauri review window.
3. The engineer reviews the branch as an ordered series of commits or a selected subset.
4. The engineer leaves general, file, line, or range findings.
5. Pecker validates and emits one versioned payload with precise anchors and explicit requested outcomes.
6. The invoking agent uses that payload to change the code.

Pecker is not a Git host, branch editor, or general IDE. The first version is read-only with respect to Git and only produces review feedback.

### Product principles

- **Local by default:** repository content never leaves the machine.
- **Commit-aware:** preserve the intent and boundaries of each commit.
- **Agent-readable:** every finding states where, what, why, and the requested outcome.
- **Fast:** first useful UI should appear from metadata; patches load lazily.
- **Stable:** review immutable object IDs, not moving refs or working-tree files.
- **Keyboard-first:** a full review is possible without a mouse.
- **Deterministic handoff:** write one validated JSON result after the reviewer submits or cancels.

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
│ pecker process                                           │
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
pecker/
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
pecker . --but els-source-timestamp-drift

# Ordinary Git branch
pecker /path/to/repo --base main --head feature/my-branch --output -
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

Long-form `--backend`, `--stack`, and `--branch` options may be added later for full-stack or unusual launches. The optimized agent path stays `pecker . --but <full-branch-name>`.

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

Pecker never runs GitButler mutations such as `commit`, `amend`, `move`, `apply`, `unapply`, `push`, or `pull`. Review remains read-only. If `but` is missing or the directory is not a managed workspace, `--backend auto` falls back to ordinary Git; explicit `--backend gitbutler` fails with a guided error.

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

- **All Commits:** the full merge-base-to-tip file diff, with Nord green additions and red deletions.
- **Commit Detail:** one commit diffed against its first parent, using the same addition/deletion colours.
- **Selected Commits:** selected commits remain independent parent-relative groups. Do not synthesize a diff from a non-contiguous selection.

Findings created in a commit view retain the commit OID and GitButler change ID. Findings on the aggregate diff retain its exact base and head without guessing a last-touch commit. Colour represents addition or deletion; it does not establish attribution.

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
    Combined,
    CommitDetail(ObjectId),
    CommitSeries,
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
    "worktree": "/repo/pecker",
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
- Commit-detail findings carry the exact `origin_commit_oid`; attributed GitButler findings also carry `origin_change_id`. Aggregate findings retain their exact reviewed range.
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

The range may include unchanged context around changed lines. A single-commit range inherits that commit automatically. Aggregate ranges keep their exact base/head without inferring a commit; a range crossing old/new sides is split into separate anchors. Selection remains visible while writing, and saved threads stay directly below their anchored range.

The right panel lists and navigates existing findings but does not own the composer. A compact preview shows the eventual agent wording. Avoid a single unlabeled textarea: it produces low-quality, ambiguous payloads.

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
- Use consistent Nord green addition and red deletion indicators across themes while tuning their background tints for contrast.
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

- `pecker review --base --head` lifecycle.
- Git and GitButler backend auto-detection with explicit override.
- GitButler stack/branch selection, stable change-ID mapping, and parallel-stack isolation.
- Immutable OID snapshot.
- Commit list and lazy unified text diffs.
- All/selected commit scopes.
- Combined all-commit diff with Nord red/green highlighting and exact revision anchors.
- General, file, line, and range findings.
- Payload preview, validation, and atomic output.
- Tauri capability allowlist and CSP.

Exit: an agent can launch Pecker for an ordinary Git branch or one GitButler stack, and the agent receives valid v1 JSON with exact commit provenance.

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
4. **Future provenance:** If last-touch attribution is added, does it match reviewer expectations when a line changes more than once? Keep the exact aggregate range authoritative and expose any inferred provenance explicitly.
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


## 16. Core review workflow

The current implementation adds task context, explicit evidence, coverage, and opt-in local draft recovery to the existing blocking review flow. Independent AI reviewer execution and semantic views remain later work.

### Task context

`--context <UTF-8 file>` seeds the Original Request or Ticket field. The reviewer can edit that text and add acceptance criteria in the Context panel. Submission includes the task and criteria in optional `context` metadata. An explicit context file takes precedence over recovered task text.

### Evidence and outcomes

Quick feedback still works. Requested Outcome defaults to the feedback text unless the reviewer supplies a separate request. Expanded fields capture a concrete failure scenario, supporting sources, confidence (`confirmed`, `likely`, `uncertain`), and finding-specific acceptance criteria. Confirmed evidence needs a scenario and at least one supporting source. These checks verify that evidence was recorded; they do not prove the finding correct. Rust validates the structured payload at submission.

### Coverage and checks

The UI records files actually visible in the diff separately from files explicitly marked Reviewed. Coverage entries include the file's exact blob OID and optional commit scope. Marking an aggregate file reviewed does not claim that each individual commit was reviewed. A commit counts as reviewed only when all its changed files have been explicitly marked in that commit's view.

The Coverage panel records checks, their passed/failed/not-run outcomes, supporting output, and remaining uncertainties. Pecker records reviewer-provided check results; it does not execute test commands. Results are attached to the immutable range in the emitted review. Rust rejects coverage paths, blob OIDs, and commit scopes that do not match the snapshot. Legacy invocations without coverage report no claimed reviewed commits.

### Draft recovery

Persistence is disabled by default. Enable Draft Recovery in the Context panel, or launch with `--persist-drafts`. Local application storage keeps saved findings (including their IDs and anchors), editor text, summary, task context, viewed/reviewed file records, checks, and uncertainties. Cancelling preserves the local draft; submitting removes the current draft after a successful handoff. Disabling recovery removes the current snapshot's saved draft without changing the review in memory.

Draft identities include the repository, backend, full branch name or head ref, merge-base OID, and tip OID. An earlier revision's draft is retained and flagged, but its findings and test results are never silently imported onto changed code. Reopening the original range recovers that draft. Saved finding anchors resume unchanged. Unsaved inline editor text resumes without a selected range; the reviewer selects its intended lines again before saving. Submission is blocked while unsaved finding editor text remains. Malformed or inaccessible storage produces an inline recovery message and leaves the active review usable.

`context`, `coverage`, and finding `evidence` are optional additions to result v1. Old payloads still deserialize and round-trip unchanged. The generated JSON Schema describes the added metadata.

## 17. Fix-and-recheck workflow design

Increment 1 is implemented: durable session journals, immutable round snapshots/results, versioned resolution receipts, `--continue`/`--resolutions`, and a read-only Round panel. Journals are saved before transport output and protected by an OS lock plus a revision counter. The verification controls, anchor relocation, comparisons, and automated adapters described below remain proposed.

### Round-based handoff

Use Pecker's existing blocking process contract. The invoking coding agent owns implementation and test execution; Pecker owns review snapshots, finding history, and verification decisions.

1. The reviewer selects findings for action and submits round 1. Save an immutable result and its task context into a durable session journal before an agent skill deletes temporary transport files.
2. The invoking agent reads those finding IDs, changes code in its existing branch/worktree, runs relevant checks, and records a resolution receipt for each selected finding.
3. The agent launches Pecker for the new committed revision, supplying the previous review and its resolution receipts.
4. Pecker validates the repository and branch lineage, snapshots the new objects, and opens a verification round. The reviewer sees the original finding, the agent's explanation, relevant code changes, and check evidence together.
5. The reviewer verifies, reopens, or dismisses each finding. A new round result records the decisions and can dispatch another selected set of findings.

Continue an existing review with:

```text
pecker . --but my-feature --continue previous-review.json \
  --resolutions agent-resolutions.json --output verification-review.json
```

A separate live process or model-specific agent launcher is not necessary for the first version. This avoids reintroducing the removed live-review transport. Later adapters can automate relaunching while preserving the same files and round protocol.

### Finding states

| State | Meaning | Who records it |
| --- | --- | --- |
| Open | The finding requires action or an answer. | Reviewer |
| Fix proposed | The agent reports a change or answer with supporting evidence. | Coding agent |
| Verified | The acceptance criteria were checked at a specified new revision. | Reviewer or a configured independent verifier |
| Dismissed | The reviewer accepts a documented reason not to make the change. | Reviewer |
| Needs review | Code changed after the last verification, or the anchor cannot be safely relocated. | Pecker |

A passing test or removed target line does not automatically mark a finding Verified. Verification records the revision, verifier identity, acceptance criteria, and supporting evidence. Dismissal always records a reason. Questions receive an explicit answer; a question is never marked fixed merely because code changed. Failed checks remain visible even when the agent proposes a fix.

Every finding keeps its original UUID. The session has a durable UUID; each round has its own review UUID and immutable range. Events record the finding ID, source round, actor, disposition, explanation, and code/test evidence. Original findings and anchors are immutable. New anchors are additional round-specific records, so history survives deletion, renaming, and GitButler amends.

### Resolution receipt

Define a separate versioned `agent-resolutions` schema. A receipt includes:

- Session ID and the exact review/round ID being answered.
- New committed base/tip OIDs and GitButler branch identity.
- One unique disposition per selected finding: `fix_proposed`, `answered`, `cannot_fix`, or `disputed`.
- Explanation and changed paths/commit identities.
- Check evidence: command as an argument array, working directory, exit code, relevant output or local log artifact, and the revision/environment on which it ran.
- Acceptance criteria addressed, unresolved criteria, and the suggested next action.

Require evidence to refer to the proposed revision. Checks run against dirty files cannot establish verification of a committed snapshot; record them as working-tree evidence and rerun after committing when verification needs an exact revision. Reject duplicate IDs, unknown finding IDs, receipts for a different review or repository, and malformed revisions. A partial receipt is allowed; findings without a receipt remain Open. Store every receipt without letting it replace reviewer decisions.

The implemented schemas are generated in `schema/agent-resolutions-v1.schema.json` and `schema/session-journal-v1.schema.json`, and by `pecker round-schemas --kind agent-resolutions|session-journal`. Result v1 adds only optional `round` metadata. `--dry-run` validates continuation imports without mutation and exposes `round.proposed_snapshot` for receipts. Journals default to `$XDG_STATE_HOME/pecker/sessions` or `~/.local/state/pecker/sessions`. Each launch appends a pending snapshot and optional receipt; submit/cancel fills that round's immutable result. An interrupted round remains pending, and the latest submitted review remains the source for subsequent receipts. Questions with an `answered` receipt remain Fix Proposed pending verification; `cannot_fix` and `disputed` receipts require review. Receipts at an older tip are retained as Needs Review. Missing receipts leave findings Open.

Repository/backend/branch identity and shared history gate continuation. Git resolves symbolic `HEAD` to its full branch ref; detached launches bind to their exact tip. GitButler uses the exact branch name and preserves both old and new snapshots across amends or rebases. Unrelated histories and imports answering superseded submitted reviews are rejected. Legacy results without a journal reference require a new initial session.

### Relocation and verification view

Resolve a new immutable snapshot rather than refreshing the old snapshot in place. Match GitButler stable change IDs where available, then paths/renames and blob identities, then the saved target and bounded context. A unique exact context match can propose an anchor. Ambiguous matches, removed code, squashed change IDs, and unrelated history require an explicit reviewer choice. Preserve the original anchor in all cases.

Show three useful comparisons:

- Original branch diff for the finding's context.
- Original tip to proposed tip when ancestry allows it, highlighting the fix and collateral changes.
- New branch diff for the resulting behaviour.

After an amend or rebase, compare the two immutable tip trees and preserve both base ranges. Do not infer a linear fix commit series when there is no such ancestry. A relocated anchor is a navigation aid, not proof that the concern was resolved. Dependency or contract changes elsewhere remain reviewable.

### Verification and termination

For each proposed fix, check its recorded acceptance criteria, inspect the new code, and review or rerun relevant checks. Verification is bound to that snapshot. A later tip invalidates its current applicability conservatively and moves it to Needs review while retaining the earlier verification record. Reviewed file markers may be suggested for unchanged blobs, but behavioural verification never carries forward solely because one file is unchanged.

Support partial rounds: verify some findings and return others for more work. New regressions get new finding IDs linked to the round that introduced them. Explicitly relate duplicate concerns instead of silently merging their history. Stop when selected findings are verified or explicitly dismissed, when the reviewer chooses to stop, or when an adapter's configured round limit is reached. Report unresolved work at the limit rather than inferring approval.

### Storage and delivery

Keep the session journal outside the source repository, with atomic writes and an explicit path shown in the UI. Append immutable round records and use a revision counter to detect concurrent updates. Preserve cancelled and interrupted verification drafts without emitting an approval decision. Process exit codes and submitted/cancelled result semantics remain unchanged.

Deliver #3 in three increments:

1. **Implemented:** durable session/round/receipt schemas and a `--continue` import path, with stable finding IDs and explicit state transitions.
2. A verification UI showing original findings, proposed fixes, old/new snapshots, and anchored check evidence; reviewer-driven verify/reopen/dismiss actions.
3. Agent-skill adapters that retain the journal, produce receipts, and relaunch verification; an optional independent review pass can use the same protocol later.

Test wrong-repository imports, partial receipts, duplicate IDs, stale check evidence, failed checks, moved/ambiguous anchors, deleted files, amends/rebases, crashes between handoff and relaunch, and cancellation during verification.
