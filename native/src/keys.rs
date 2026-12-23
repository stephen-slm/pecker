//! Keyboard actions and their vim-style bindings.
//!
//! Every pointer interaction in the review window has a keyboard path. Plain
//! letter keys are scoped with `!Input` so typing in any text field is never
//! intercepted; Escape leaves a field and returns to the pane it belongs to.

use gpui::{App, KeyBinding, actions};

actions!(
    pecker,
    [
        Quit,
        Submit,
        Find,
        NextMatch,
        PreviousMatch,
        Escape,
        ToggleCommandPalette,
        NextPaletteChoice,
        PreviousPaletteChoice,
        RunPaletteChoice,
        ToggleTheme,
        ToggleSplit,
        ToggleWrap,
        ToggleWordHighlights,
        ToggleNavigation,
        TogglePreview,
        CycleLayout,
        ToggleReviewed,
        FocusFilter,
        NextRow,
        PreviousRow,
        CollapseRow,
        ExpandRow,
        ActivateRow,
        FirstRow,
        LastRow,
        HalfPageDown,
        HalfPageUp,
        ToggleFold,
        NextUnreviewed,
        PreviousUnreviewed,
        NextHunk,
        PreviousHunk,
        NextFile,
        PreviousFile,
        NextThread,
        PreviousThread,
        CursorOldSide,
        CursorNewSide,
        ToggleVisual,
        Comment,
        Reply,
        ToggleResolved,
        ToggleHistory,
        ToggleShowResolved,
        ToggleDetails,
        CycleConfidence,
        NextField,
        PreviousField,
        GeneralFeedback,
        OpenInZed,
        PinFile,
        ClosePinned,
        CopyPath,
        OpenReview,
        OpenRound,
        OpenPayload,
        NextTab,
        PreviousTab,
        ToggleDraftRecovery,
        RetrySaves,
        ConfirmCancel,
        CancelReview,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        FocusNextPane,
        WidenSidebar,
        NarrowSidebar,
        TallerNavigation,
        ShorterNavigation,
        ToggleHelp
    ]
);

const NORMAL: &str = "Pecker && !Input";
const DIFF: &str = "PeckerDiff && !Input";
const DIALOG: &str = "PeckerDialog && !Input";
const PALETTE_INPUT: &str = "PeckerPalette > Input";
pub const PALETTE_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-k"
} else {
    "ctrl-shift-k"
};
const LISTS: [&str; 3] = ["PeckerFiles", "PeckerCommits", "PeckerThreads"];

pub fn bind(cx: &mut App) {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let m = |key: &str| format!("{modifier}-{key}");
    cx.bind_keys([
        KeyBinding::new(&m("q"), Quit, None),
        KeyBinding::new(&m("w"), Quit, None),
        KeyBinding::new(&m("enter"), Submit, None),
        KeyBinding::new(&m("enter"), Submit, Some("Input")),
        KeyBinding::new("escape", Escape, Some("Input")),
        KeyBinding::new(&m("f"), Find, None),
        KeyBinding::new(&m("shift-f"), FocusFilter, None),
        KeyBinding::new(&m("g"), NextMatch, None),
        KeyBinding::new(&m("shift-g"), PreviousMatch, None),
        KeyBinding::new(&m("b"), ToggleNavigation, None),
        KeyBinding::new(&m("alt-b"), TogglePreview, None),
        KeyBinding::new(PALETTE_KEY, ToggleCommandPalette, None),
        KeyBinding::new("down", NextPaletteChoice, Some(PALETTE_INPUT)),
        KeyBinding::new("up", PreviousPaletteChoice, Some(PALETTE_INPUT)),
        KeyBinding::new("enter", RunPaletteChoice, Some(PALETTE_INPUT)),
        KeyBinding::new("escape", Escape, Some(PALETTE_INPUT)),
        KeyBinding::new("escape", Escape, Some("Pecker")),
        // Moving between composer fields without leaving the keyboard.
        KeyBinding::new("ctrl-n", NextField, Some("PeckerComposer > Input")),
        KeyBinding::new("ctrl-p", PreviousField, Some("PeckerComposer > Input")),
    ]);

    // Anywhere outside a text field.
    cx.bind_keys([
        KeyBinding::new("space", NextUnreviewed, Some(NORMAL)),
        KeyBinding::new("shift-space", PreviousUnreviewed, Some(NORMAL)),
        KeyBinding::new("f8", ToggleReviewed, Some(NORMAL)),
        KeyBinding::new("m", ToggleReviewed, Some(NORMAL)),
        KeyBinding::new("?", ToggleHelp, Some(NORMAL)),
        KeyBinding::new("shift-/", ToggleHelp, Some(NORMAL)),
        KeyBinding::new("q", CancelReview, Some(NORMAL)),
        KeyBinding::new("shift-c", GeneralFeedback, Some(NORMAL)),
        KeyBinding::new("shift-s", OpenReview, Some(NORMAL)),
        KeyBinding::new("g r", OpenRound, Some(NORMAL)),
        KeyBinding::new("g p", OpenPayload, Some(NORMAL)),
        KeyBinding::new("g f", OpenInZed, Some(NORMAL)),
        KeyBinding::new(", s", ToggleSplit, Some(NORMAL)),
        KeyBinding::new(", w", ToggleWrap, Some(NORMAL)),
        KeyBinding::new(", h", ToggleWordHighlights, Some(NORMAL)),
        KeyBinding::new(", t", ToggleTheme, Some(NORMAL)),
        KeyBinding::new(", l", CycleLayout, Some(NORMAL)),
        KeyBinding::new(", r", RetrySaves, Some(NORMAL)),
        KeyBinding::new(", d", ToggleDraftRecovery, Some(NORMAL)),
        // Window movement, as in vim splits.
        KeyBinding::new("ctrl-h", FocusLeft, Some(NORMAL)),
        KeyBinding::new("ctrl-j", FocusDown, Some(NORMAL)),
        KeyBinding::new("ctrl-k", FocusUp, Some(NORMAL)),
        KeyBinding::new("ctrl-l", FocusRight, Some(NORMAL)),
        KeyBinding::new("ctrl-w h", FocusLeft, Some(NORMAL)),
        KeyBinding::new("ctrl-w j", FocusDown, Some(NORMAL)),
        KeyBinding::new("ctrl-w k", FocusUp, Some(NORMAL)),
        KeyBinding::new("ctrl-w l", FocusRight, Some(NORMAL)),
        KeyBinding::new("ctrl-w w", FocusNextPane, Some(NORMAL)),
        KeyBinding::new("ctrl-w ctrl-w", FocusNextPane, Some(NORMAL)),
        KeyBinding::new("ctrl-w >", WidenSidebar, Some(NORMAL)),
        KeyBinding::new("ctrl-w shift-.", WidenSidebar, Some(NORMAL)),
        KeyBinding::new("ctrl-w <", NarrowSidebar, Some(NORMAL)),
        KeyBinding::new("ctrl-w shift-,", NarrowSidebar, Some(NORMAL)),
        KeyBinding::new("ctrl-w +", TallerNavigation, Some(NORMAL)),
        KeyBinding::new("ctrl-w shift-=", TallerNavigation, Some(NORMAL)),
        KeyBinding::new("ctrl-w -", ShorterNavigation, Some(NORMAL)),
    ]);

    // Commit, file, and thread lists share their motions.
    for context in LISTS {
        cx.bind_keys([
            KeyBinding::new("down", NextRow, Some(context)),
            KeyBinding::new("j", NextRow, Some(context)),
            KeyBinding::new("up", PreviousRow, Some(context)),
            KeyBinding::new("k", PreviousRow, Some(context)),
            KeyBinding::new("left", CollapseRow, Some(context)),
            KeyBinding::new("h", CollapseRow, Some(context)),
            KeyBinding::new("right", ExpandRow, Some(context)),
            KeyBinding::new("l", ExpandRow, Some(context)),
            KeyBinding::new("enter", ActivateRow, Some(context)),
            KeyBinding::new("o", ActivateRow, Some(context)),
            KeyBinding::new("g g", FirstRow, Some(context)),
            KeyBinding::new("shift-g", LastRow, Some(context)),
            KeyBinding::new("home", FirstRow, Some(context)),
            KeyBinding::new("end", LastRow, Some(context)),
            KeyBinding::new("ctrl-d", HalfPageDown, Some(context)),
            KeyBinding::new("ctrl-u", HalfPageUp, Some(context)),
            KeyBinding::new("/", FocusFilter, Some(context)),
            KeyBinding::new(&m("f"), FocusFilter, Some(context)),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("p", PinFile, Some("PeckerFiles")),
        KeyBinding::new("y", CopyPath, Some("PeckerFiles")),
        KeyBinding::new("r", Reply, Some("PeckerThreads")),
        KeyBinding::new("x", ToggleResolved, Some("PeckerThreads")),
        KeyBinding::new("c", GeneralFeedback, Some("PeckerThreads")),
        KeyBinding::new("shift-r", ToggleShowResolved, Some("PeckerThreads")),
    ]);

    // The diff: a line cursor with vim motions.
    cx.bind_keys([
        KeyBinding::new("j", NextRow, Some(DIFF)),
        KeyBinding::new("down", NextRow, Some(DIFF)),
        KeyBinding::new("k", PreviousRow, Some(DIFF)),
        KeyBinding::new("up", PreviousRow, Some(DIFF)),
        KeyBinding::new("h", CursorOldSide, Some(DIFF)),
        KeyBinding::new("left", CursorOldSide, Some(DIFF)),
        KeyBinding::new("l", CursorNewSide, Some(DIFF)),
        KeyBinding::new("right", CursorNewSide, Some(DIFF)),
        KeyBinding::new("g g", FirstRow, Some(DIFF)),
        KeyBinding::new("shift-g", LastRow, Some(DIFF)),
        KeyBinding::new("home", FirstRow, Some(DIFF)),
        KeyBinding::new("end", LastRow, Some(DIFF)),
        KeyBinding::new("ctrl-d", HalfPageDown, Some(DIFF)),
        KeyBinding::new("ctrl-u", HalfPageUp, Some(DIFF)),
        KeyBinding::new("pagedown", HalfPageDown, Some(DIFF)),
        KeyBinding::new("pageup", HalfPageUp, Some(DIFF)),
        KeyBinding::new("] c", NextHunk, Some(DIFF)),
        KeyBinding::new("[ c", PreviousHunk, Some(DIFF)),
        KeyBinding::new("] f", NextFile, Some(DIFF)),
        KeyBinding::new("[ f", PreviousFile, Some(DIFF)),
        KeyBinding::new("shift-j", NextFile, Some(DIFF)),
        KeyBinding::new("shift-k", PreviousFile, Some(DIFF)),
        KeyBinding::new("] t", NextThread, Some(DIFF)),
        KeyBinding::new("[ t", PreviousThread, Some(DIFF)),
        KeyBinding::new("enter", ActivateRow, Some(DIFF)),
        KeyBinding::new("o", ActivateRow, Some(DIFF)),
        KeyBinding::new("z", ToggleFold, Some(DIFF)),
        KeyBinding::new("v", ToggleVisual, Some(DIFF)),
        KeyBinding::new("shift-v", ToggleVisual, Some(DIFF)),
        KeyBinding::new("c", Comment, Some(DIFF)),
        KeyBinding::new("i", Comment, Some(DIFF)),
        KeyBinding::new("r", Reply, Some(DIFF)),
        KeyBinding::new("x", ToggleResolved, Some(DIFF)),
        KeyBinding::new("shift-h", ToggleHistory, Some(DIFF)),
        KeyBinding::new("d", ToggleDetails, Some(DIFF)),
        KeyBinding::new("shift-1", CycleConfidence, Some(DIFF)),
        KeyBinding::new("!", CycleConfidence, Some(DIFF)),
        KeyBinding::new("/", Find, Some(DIFF)),
        KeyBinding::new("n", NextMatch, Some(DIFF)),
        KeyBinding::new("shift-n", PreviousMatch, Some(DIFF)),
        KeyBinding::new("p", PinFile, Some(DIFF)),
        KeyBinding::new("shift-p", ClosePinned, Some(DIFF)),
        KeyBinding::new("y", CopyPath, Some(DIFF)),
    ]);

    // Review details dialog.
    cx.bind_keys([
        KeyBinding::new("1", OpenReview, Some(DIALOG)),
        KeyBinding::new("2", OpenRound, Some(DIALOG)),
        KeyBinding::new("3", OpenPayload, Some(DIALOG)),
        KeyBinding::new("l", NextTab, Some(DIALOG)),
        KeyBinding::new("h", PreviousTab, Some(DIALOG)),
        KeyBinding::new("j", NextRow, Some(DIALOG)),
        KeyBinding::new("k", PreviousRow, Some(DIALOG)),
        KeyBinding::new("down", NextRow, Some(DIALOG)),
        KeyBinding::new("up", PreviousRow, Some(DIALOG)),
        KeyBinding::new("ctrl-d", HalfPageDown, Some(DIALOG)),
        KeyBinding::new("ctrl-u", HalfPageUp, Some(DIALOG)),
        KeyBinding::new("g g", FirstRow, Some(DIALOG)),
        KeyBinding::new("shift-g", LastRow, Some(DIALOG)),
        KeyBinding::new("i", ActivateRow, Some(DIALOG)),
        KeyBinding::new("y", CopyPath, Some(DIALOG)),
        KeyBinding::new("d", ToggleDraftRecovery, Some(DIALOG)),
    ]);

    // Confirmation prompt for cancelling a review.
    cx.bind_keys([
        KeyBinding::new("y", ConfirmCancel, Some("PeckerConfirm")),
        KeyBinding::new("enter", ConfirmCancel, Some("PeckerConfirm")),
        KeyBinding::new("n", Escape, Some("PeckerConfirm")),
    ]);
}

/// Shortcut reference shown by `?`. Keep in step with [`bind`].
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Anywhere",
        &[
            ("?", "Show or hide this help"),
            (
                if cfg!(target_os = "macos") {
                    "Cmd+K"
                } else {
                    "Ctrl+Shift+K"
                },
                "Open the command palette",
            ),
            ("Ctrl-h/j/k/l", "Move to the pane left, below, above, right"),
            ("Ctrl-w w", "Cycle panes"),
            ("Ctrl-w < / >", "Narrow or widen the sidebar"),
            ("Ctrl-w - / +", "Shorter or taller commit list"),
            ("Space / Shift-Space", "Next or previous unreviewed file"),
            ("m / F8", "Toggle the selected file reviewed"),
            ("Shift-C", "New general feedback"),
            ("Shift-S", "Review & submit"),
            ("g r / g p", "Open review round or payload"),
            ("g f", "Open the selected file in Zed"),
            (", s / , w / , h", "Toggle split, wrapping, word highlights"),
            (", t / , l", "Cycle theme or pane layout"),
            (", r / , d", "Retry saves or toggle draft recovery"),
            ("⌘B / ⌥⌘B", "Hide navigation or code"),
            ("⌘↵", "Save feedback or submit"),
            ("q", "Cancel review and quit (asks first)"),
            ("Esc", "Leave a field, close a dialog, clear an error"),
        ],
    ),
    (
        "Commits, files, threads",
        &[
            ("j / k", "Next or previous row"),
            ("h / l", "Collapse or expand; parent folder; combined diff"),
            ("Enter / o", "Open the row"),
            ("gg / G", "First or last row"),
            ("Ctrl-d / Ctrl-u", "Half a page down or up"),
            ("/", "Filter"),
            ("p / y", "Files: pin for comparison, copy path"),
            ("r / x", "Threads: reply, resolve or reopen"),
            ("c / Shift-R", "Threads: new feedback, show resolved"),
        ],
    ),
    (
        "Diff",
        &[
            ("j / k", "Next or previous line"),
            ("h / l", "Old or new side in split view"),
            (
                "gg / G, Ctrl-d / Ctrl-u",
                "Jump to top or bottom, half a page",
            ),
            ("]c / [c", "Next or previous change"),
            ("]f / [f, J / K", "Next or previous file"),
            ("]t / [t", "Next or previous thread"),
            ("c / i", "Comment on the line or selection"),
            ("v / V", "Select lines, then c to comment"),
            ("Enter / o", "Fold, expand context, comment, or reply"),
            ("z", "Fold or unfold the file"),
            ("r / x / H", "Reply, resolve or reopen, show history"),
            ("d / !", "Draft: evidence fields, cycle confidence"),
            ("Ctrl-n / Ctrl-p", "Draft: next or previous field"),
            ("/ , n / N", "Find, next or previous match"),
            ("p / P / y", "Pin, close pinned, copy file path"),
        ],
    ),
    (
        "Dialogs",
        &[
            ("1 2 3, h / l", "Switch tabs"),
            ("j / k, gg / G", "Scroll"),
            ("i", "Edit the review summary"),
            ("y", "Copy payload JSON or journal path"),
            ("d", "Toggle draft recovery"),
            ("y / n", "Confirm or keep reviewing when cancelling"),
        ],
    ),
];
