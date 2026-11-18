# Peeker native desktop

Peeker's `peeker` executable renders its interface directly with GPUI. The application links to the Rust review engine and uses GPUI Component for native text editing, controls, resizing, and scrollbars. No webview, JavaScript runtime, frontend build, or local HTTP server is involved.

## Build and run

Use the Rust toolchain in the repository's `.tool-versions`, or a newer stable toolchain, and your platform's GPUI build dependencies. On macOS the default `runtime_shaders` feature compiles Metal shaders at runtime, so Apple's Command Line Tools are sufficient; a separate offline Metal compiler is unnecessary.

```sh
cargo build -p peeker-native --release --locked
./target/release/peeker . --but my-feature --output /tmp/review.json

# Ordinary Git
./target/release/peeker . --base main --head HEAD --output /tmp/review.json

# Optional draft recovery and review continuation
./target/release/peeker . --but my-feature --persist-drafts --context /tmp/task.md
./target/release/peeker . --but my-feature --continue /tmp/review.json \
  --resolutions /tmp/agent-resolutions.json --output /tmp/next-review.json

cargo test -p peeker -p peeker-native --locked
```

Install the native CLI with `cargo install --path native --locked`. The default workspace build includes the engine and native app. The former Tauri app remains available explicitly as `cargo build -p peeker-app`; its binary is named `peeker-web` so it cannot overwrite the native executable.

## Review controls

The workspace follows the GitButler layout: commit navigation and a Threads box on the far left; inside the main area, files on the left and code on the right. Feedback is composed and displayed inline beneath the selected code. The workspace panels have 10px corners and a 12px gap between the left navigation and main area. Nested folder totals, addition/deletion counts, change-size blocks, syntax and word-change highlights, context separators, and hatched split-diff gaps follow the GitButler reference. Code uses its native medium size (12px with 20px lines), adaptive number gutters, colored addition/deletion numbers, 4px change rails, and hatched removal rails. Unified diffs show the original line number for removals and the new number otherwise, without a separate sign column.

- Use the left navigation for all commits or an individual commit. The main review area has a file tree on the left and code on the right. Selecting a file expands it, jumps directly to its header, resets horizontal scrolling, and records it as viewed. Its row has a solid highlight and inverted text while the file list has focus, and a softer highlight while working in the code. Hover preserves the selection.
- The top Filter narrows commit titles, hashes, authors and change IDs, file paths, and thread text. Matching is case insensitive and all words must match. Folder ancestors remain visible, and matching files appear even inside collapsed folders; clearing the filter restores the prior folder state. Filtering preserves the current diff, selection, review marks, and unsent feedback. Cmd+Shift+F focuses the filter; Escape or the field's clear button clears it.
- The top breadcrumbs show the repository, worktree, branch, current commit when applicable, and selected file. Hover a file crumb for its full path. Click the repository/worktree/branch to return to the combined diff, or the file crumb to reveal that file. Breadcrumb navigation clears the list filter while preserving feedback.
- The Threads box lists open conversations for this repository and branch, plus an active unsent draft. Conversations are saved immediately, independently of draft recovery, and survive cancellation, submission, later sessions, and new commits. Click an entry to go to its inline thread; click Draft to resume an editor. Reply appends a reviewer message. Agent resolution receipts imported with `--continue` and `--resolutions` append only the AI’s direct response text to the conversation; check output, status, and next steps remain in Round details. Only the reviewer resolves a thread. Resolve collapses the inline conversation and removes it from active feedback. View history expands a closed conversation without reopening it; the eye button includes closed threads in the navigation list. Reopen resumes the conversation. The plus button starts a general thread. The invisible drag handle in the gap above Threads resizes the two navigation boxes and remembers its height.
- The selected file's diff header is highlighted across its width; other headers use the code surface. Selection stays visible when the file is collapsed, and clicking a header selects that exact file, including files with the same name in different folders. Use the arrow in a file header to collapse its diff. Switch between unified and split views, wrap long lines or scroll horizontally, and expand context above or below a hunk.
- File headers stay at the top of the code viewport while their file scrolls underneath, then move out as the card ends. Pinned headers retain a 12px gap below the toolbar. Regular and pinned headers use GitButler's 38px height, 12px card gutters, 6px corners, regular 13px labels, 11px monospace counts, five square change blocks, a divider, and compact icon controls. The check button marks reviewed; the overflow menu offers review, copy-path, and collapse actions. File-type marks are bundled with their [upstream license](assets/file-icons/LICENSE-GitButler.md). Scrolling over a pinned header still scrolls the code; thread and search navigation leave room for it. The workspace resize handle sits in the gap without drawing across either panel's rounded frame.
- Click an original diff line, or drag across multiple lines, to open an inline feedback prompt below the selection after release. Shift-click extends or shrinks the range around the original starting line. Selections stay on one file, side, and hunk. Saved feedback stays inline as a conversation with Reply and Resolve controls. “Go to thread” opens the correct commit and file and scrolls directly to the conversation. Restored conversations stay at their saved file, side, and line number even after new commits or hunk changes. If that line is absent from the visible diff, the conversation appears beneath its file header; if the file is absent, it appears above the diff with its original location recorded. A rewritten commit falls back to the combined diff. These display locations do not turn stale anchors into valid submission anchors. Expanded context is readable and searchable; new anchors use original diff lines.
- Use the inline prompt for anchored feedback or “General feedback” to start a thread above the diff. All messages are saved as “Feedback”; the coding agent determines which parts are questions or requests for changes. Expand “Evidence & criteria” when needed. Confirmed findings require a source. The single feedback field supplies both observation and requested change in the v1 agent contract.
- Mark files Reviewed explicitly, or use F8 for the selected file. Marking a file reviewed collapses its diff; marking it unreviewed expands it again. Files with restored review marks start collapsed, including the initially selected file; clicking one reopens it while preserving the mark. Saving an anchored finding clears its review mark.
- The Context, Coverage, Round, and Payload toolbar controls open on-demand dialogs for task details, review evidence, earlier agent responses, and result JSON. “Review & submit” opens the summary and submission dialog.
- Cmd+F opens literal code search; Enter / Shift+Enter or Cmd+G / Cmd+Shift+G navigate occurrences. Search includes expanded code and context and excludes collapsed files and findings.
- Cmd+Enter saves the active inline prompt, or opens the submission dialog when no prompt is active. In that dialog, Cmd+Enter submits. Cmd+W or Cmd+Q cancels, with confirmation when feedback is present. On other platforms, use Ctrl in place of Cmd.

Submit validates and journals the result before writing it to the requested output, then exits 0. Cancellation writes a cancellation result and exits 2. Save failures keep the window open for retry. Unsent composer feedback must be saved as a finding or cleared before submission.

## Local state

Native preferences, conversations, reviewed-file marks, and opt-in unsent drafts live in the `native` directory beside the durable `sessions` directory, under `~/.local/state/peeker` or `$XDG_STATE_HOME/peeker`. This store is separate from the former webview's local storage. Conversations are scoped to repository and branch, with a locked, atomic file per thread so concurrent windows preserve replies. Existing native marks survive unrelated commits and reset when content, change status, or rename identity changes. Unsent draft recovery is bound to the exact repository, branch, merge base, and tip. Cancellation retains drafts; successful submission removes the current snapshot's unsent draft while keeping conversation history.

Submitted findings carry an optional stable `thread_id` and structured `conversation` messages. Finding IDs remain unique to each review round. The latest reviewer message supplies the requested change, and the full history remains available to the agent. Older v1 results remain readable. Continue an older submitted review's journal to import its findings and agent responses into conversations.

The Rust session API in `src/session.rs` is shared with the compatibility Tauri app. Snapshots, line anchors, validation, coverage, durable rounds, result schemas, CLI arguments, stdout behaviour, and exit codes retain the existing contract.

## GitButler references

The GPUI design takes reference points from GitButler's implementation:

- Native [theme derivation](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/but-gpui/src/theme.rs) and [Ghostty palette loader](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/but-tty/src/ghostty.rs): the dark appearance uses Ghostty's Nord palette with GitButler's derived surfaces, contrast adjustments, diff colors, and semantic syntax colors. The values are bundled in `src/nord.rs`; Ghostty is not needed to run Peeker.
- Native [fonts](https://github.com/gitbutlerapp/gitbutler/tree/master/crates/but-gpui/assets/fonts): the same Inter regular, medium, and semibold UI faces are bundled in `assets/fonts`. Code uses bundled [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) with contextual and standard ligatures enabled (`calt`, `liga`). The NL variant omits ligature substitutions, so the standard family supplies ligatures. All fonts are under the SIL Open Font License and registered with GPUI. Commit and file labels use Inter at 13px. Pane interiors use Nord's `bg_1` (`#2e3440`); the outer canvas uses `bg_2` (`#232730`). Pane edges use the subtle border, with tree guides tinted from secondary text.
- Native [DiffPane and diff list](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/but-gpui/src/detail/diff_view.rs): a separate rendering entity for scrolling, virtualized rows, and mouse-up handling after line selection. Scroll frames redraw the diff without rendering the commit navigator and file tree.
- Native [diff elements](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/but-gpui/src/ui/diff.rs) and [scrollbar](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/but-gpui/src/ui/scrollbar.rs): semantic highlights, shared horizontal scrolling, and direct list scroll state.
- Native [file list](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/but-gpui/src/detail/file_list.rs) and [side-row styling](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/but-gpui/src/ui/mod.rs): focus-aware solid selection, inverted foreground and readable counts, a 10% tint when unfocused, and hover only on unselected rows.
- [Development build settings](https://github.com/gitbutlerapp/gitbutler/blob/master/Cargo.toml): optimize GPUI, layout, and highlighting dependencies during local development as well as release builds.
- [SimpleCommitRow.svelte](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/lib/components/SimpleCommitRow.svelte): compact commit title, SHA/author metadata, spacing, and separators.
- [Button.svelte](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/lib/components/Button.svelte): compact controls, selected/disabled states, keyboard hints, and emphasis for the primary action.
- [Theme variables](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/styles/core/variables.css): distinct surface, border, muted-text, selection, and semantic diff roles.
- [FileViewHeader.svelte](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/lib/components/file/FileViewHeader.svelte), [FileListItem.svelte](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/lib/components/file/FileListItem.svelte), and [FolderListItem.svelte](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/lib/components/file/FolderListItem.svelte): file groups, nested rows, separators, and compact status/count treatments.
- [HunkDiffRow.svelte](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/lib/components/hunkDiff/HunkDiffRow.svelte) and [LineStats.svelte](https://github.com/gitbutlerapp/gitbutler/blob/master/packages/ui-svelte/src/lib/components/LineStats.svelte): paired line gutters, change highlights, semantic colours, and addition/deletion totals.
- [Window implementation](https://github.com/gitbutlerapp/gitbutler/blob/master/crates/gitbutler-tauri/src/window.rs): the desktop window boundary and separation between application state and view rendering.

These patterns are implemented with GPUI elements and Rust state. The dependency versions are pinned to compatible GPUI 0.2.2 and GPUI Component 0.5.1 releases; GPUI Component's optional webview feature is disabled.

Scrolling uses the platform’s pixel deltas directly. Text, syntax and word highlights, line widths, and file statistics are prepared before rendering. The code viewport and file tree render visible rows; inserting a thread preserves measured row heights. The diff has its own GPUI entity so scrolling does not redraw the surrounding navigation.

File navigation addresses virtual rows directly, including rows that have never been drawn. Space below the final file lets even a short diff's header align at the top of the viewport.
