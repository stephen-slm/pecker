//! Keyboard handling for the review window: pane focus, the diff line cursor,
//! visual line selection, thread and dialog navigation, and the help overlay.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Commits,
    Threads,
    Files,
    Diff,
    Dialog,
    Confirm,
}

#[derive(Clone, Copy)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

const PANES: [Pane; 4] = [Pane::Commits, Pane::Threads, Pane::Files, Pane::Diff];
const DIALOG_LINE: f32 = 40.;

pub(super) fn cursor_stop(row: &DiffRow) -> bool {
    matches!(
        row,
        DiffRow::File(_)
            | DiffRow::Gap { .. }
            | DiffRow::Code { .. }
            | DiffRow::Composer
            | DiffRow::Finding(_)
    )
}

fn row_file(row: &DiffRow) -> Option<usize> {
    match row {
        DiffRow::File(file)
        | DiffRow::Image(file)
        | DiffRow::Hunk { file, .. }
        | DiffRow::Gap { file, .. }
        | DiffRow::Code { file, .. } => Some(*file),
        _ => None,
    }
}

/// Root action listeners. Each dispatches by the focused pane.
pub fn actions(root: Div, cx: &mut Context<Review>) -> Div {
    root.on_action(cx.listener(|this, _: &Quit, window, cx| this.request_cancel(window, cx)))
        .on_action(cx.listener(|this, _: &Submit, window, cx| this.submit_action(window, cx)))
        .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
            this.toggle_command_palette(window, cx);
        }))
        .on_action(cx.listener(|this, _: &NextPaletteChoice, _, cx| {
            this.move_palette_selection(true, cx);
        }))
        .on_action(cx.listener(|this, _: &PreviousPaletteChoice, _, cx| {
            this.move_palette_selection(false, cx);
        }))
        .on_action(cx.listener(|this, _: &RunPaletteChoice, window, cx| {
            this.confirm_palette_selection(window, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleNavigation, window, cx| {
            this.set_layout(
                if this.preferences.pane_layout == PaneLayout::Code {
                    PaneLayout::Both
                } else {
                    PaneLayout::Code
                },
                cx,
            );
            this.focus.focus(window);
        }))
        .on_action(cx.listener(|this, _: &TogglePreview, window, cx| {
            this.set_layout(
                if this.preferences.pane_layout == PaneLayout::Navigation {
                    PaneLayout::Both
                } else {
                    PaneLayout::Navigation
                },
                cx,
            );
            if this.preferences.pane_layout == PaneLayout::Navigation {
                this.files_focus.focus(window);
            } else {
                this.focus.focus(window);
            }
        }))
        .on_action(cx.listener(|this, _: &CycleLayout, window, cx| {
            let all = PaneLayout::ALL;
            let current = all
                .iter()
                .position(|layout| *layout == this.preferences.pane_layout)
                .unwrap_or(0);
            let next = all[(current + 1) % all.len()];
            this.set_layout(next, cx);
            this.notice = Some(format!("Layout: {}", next.label()));
            if next == PaneLayout::Navigation {
                this.files_focus.focus(window);
            } else {
                this.focus.focus(window);
            }
        }))
        .on_action(cx.listener(|this, _: &Find, window, cx| {
            this.close_command_palette(window, cx);
            this.dialog_open = false;
            this.open_search(window, cx);
        }))
        .on_action(cx.listener(|this, _: &FocusFilter, window, cx| {
            this.close_command_palette(window, cx);
            this.dialog_open = false;
            this.editors
                .filter
                .update(cx, |filter, cx| filter.focus(window, cx));
        }))
        .on_action(cx.listener(|this, _: &NextMatch, _, cx| this.move_match(false, cx)))
        .on_action(cx.listener(|this, _: &PreviousMatch, _, cx| this.move_match(true, cx)))
        .on_action(cx.listener(|this, _: &NextRow, window, cx| this.key_move(1, true, window, cx)))
        .on_action(
            cx.listener(|this, _: &PreviousRow, window, cx| this.key_move(1, false, window, cx)),
        )
        .on_action(cx.listener(|this, _: &HalfPageDown, window, cx| {
            let steps = this.page_steps(window);
            this.key_move(steps, true, window, cx)
        }))
        .on_action(cx.listener(|this, _: &HalfPageUp, window, cx| {
            let steps = this.page_steps(window);
            this.key_move(steps, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &FirstRow, window, cx| this.key_edge(false, window, cx)))
        .on_action(cx.listener(|this, _: &LastRow, window, cx| this.key_edge(true, window, cx)))
        .on_action(cx.listener(|this, _: &ActivateRow, window, cx| this.key_activate(window, cx)))
        .on_action(cx.listener(
            |this, _: &ExpandRow, window, cx| match this.focused_pane(window) {
                Pane::Threads => this.activate_thread(window, cx),
                _ => this.navigate_horizontal(true, window, cx),
            },
        ))
        .on_action(cx.listener(|this, _: &CollapseRow, window, cx| {
            if this.focused_pane(window) != Pane::Threads {
                this.navigate_horizontal(false, window, cx)
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleFold, _, cx| {
            if let Some(file) = this.selected_file {
                this.toggle_fold(file, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleTheme, window, cx| this.change_theme(window, cx)))
        .on_action(cx.listener(|this, _: &ToggleSplit, _, cx| this.change_split(cx)))
        .on_action(cx.listener(|this, _: &ToggleWrap, _, cx| this.change_wrap(cx)))
        .on_action(
            cx.listener(|this, _: &ToggleWordHighlights, _, cx| this.change_word_highlights(cx)),
        )
        .on_action(cx.listener(|this, _: &NextUnreviewed, _, cx| this.next_unreviewed(false, cx)))
        .on_action(
            cx.listener(|this, _: &PreviousUnreviewed, _, cx| this.next_unreviewed(true, cx)),
        )
        .on_action(cx.listener(|this, _: &ToggleReviewed, _, cx| {
            if let Some(index) = this.selected_file {
                this.toggle_reviewed(index, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &NextHunk, _, cx| this.jump_hunk(true, cx)))
        .on_action(cx.listener(|this, _: &PreviousHunk, _, cx| this.jump_hunk(false, cx)))
        .on_action(cx.listener(|this, _: &NextFile, _, cx| {
            this.jump_to(true, |row| matches!(row, DiffRow::File(_)), cx)
        }))
        .on_action(cx.listener(|this, _: &PreviousFile, _, cx| {
            this.jump_to(false, |row| matches!(row, DiffRow::File(_)), cx)
        }))
        .on_action(cx.listener(|this, _: &NextThread, _, cx| {
            this.jump_to(true, |row| matches!(row, DiffRow::Finding(_)), cx)
        }))
        .on_action(cx.listener(|this, _: &PreviousThread, _, cx| {
            this.jump_to(false, |row| matches!(row, DiffRow::Finding(_)), cx)
        }))
        .on_action(
            cx.listener(|this, _: &CursorOldSide, _, cx| this.set_cursor_side(DiffSide::Old, cx)),
        )
        .on_action(
            cx.listener(|this, _: &CursorNewSide, _, cx| this.set_cursor_side(DiffSide::New, cx)),
        )
        .on_action(cx.listener(|this, _: &ToggleVisual, _, cx| this.toggle_visual(cx)))
        .on_action(cx.listener(|this, _: &Comment, window, cx| this.comment(window, cx)))
        .on_action(cx.listener(|this, _: &Reply, window, cx| {
            if let Some(index) = this.finding_under_cursor(window) {
                this.reply_to_finding(index, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleResolved, window, cx| {
            if let Some(index) = this.finding_under_cursor(window) {
                this.resolve_thread(index, cx);
            } else if this.on_draft(window) {
                this.cancel_prompt(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleHistory, window, cx| {
            if let Some(index) = this.finding_under_cursor(window) {
                this.toggle_history(index, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleShowResolved, _, cx| {
            this.show_resolved_threads = !this.show_resolved_threads;
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &ToggleDetails, _, cx| {
            if this.composer_open && this.draft.replying_id.is_none() {
                this.composer_details = !this.composer_details;
                this.invalidate_composer();
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &CycleConfidence, _, cx| {
            if this.composer_open && this.draft.replying_id.is_none() {
                this.confidence = (this.confidence + 1) % CONFIDENCES.len();
                this.composer_details = true;
                this.notice = Some(format!(
                    "Confidence: {}",
                    CONFIDENCE_LABELS[this.confidence]
                ));
                this.invalidate_composer();
                this.save_draft(cx);
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &NextField, window, cx| this.move_field(true, window, cx)))
        .on_action(
            cx.listener(|this, _: &PreviousField, window, cx| this.move_field(false, window, cx)),
        )
        .on_action(
            cx.listener(|this, _: &GeneralFeedback, window, cx| this.general_prompt(window, cx)),
        )
        .on_action(cx.listener(|this, _: &OpenInZed, _, cx| {
            if let Some(file) = this.selected_file
                && this.files[file].diff.file.file.status != ChangeStatus::Deleted
            {
                this.open_in_zed(file, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &PinFile, _, cx| {
            if let Some(file) = this.selected_file {
                this.pin_file(file, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ClosePinned, _, cx| {
            this.comparison = None;
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &CopyPath, window, cx| this.copy(window, cx)))
        .on_action(cx.listener(|this, _: &OpenReview, window, cx| this.set_tab(0, window, cx)))
        .on_action(cx.listener(|this, _: &OpenRound, window, cx| this.set_tab(1, window, cx)))
        .on_action(cx.listener(|this, _: &OpenPayload, window, cx| this.set_tab(2, window, cx)))
        .on_action(
            cx.listener(|this, _: &NextTab, window, cx| {
                this.set_tab((this.tab + 1) % 3, window, cx)
            }),
        )
        .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
            this.set_tab((this.tab + 2) % 3, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ToggleDraftRecovery, _, cx| {
            if !this.session.persist_drafts {
                this.preferences.persist_drafts = !this.preferences.persist_drafts;
                this.notice = Some(if this.preferences.persist_drafts {
                    "Draft recovery enabled".into()
                } else {
                    "Draft recovery disabled".into()
                });
                this.save_preferences();
                this.save_draft(cx);
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &RetrySaves, _, cx| this.retry_saves(cx)))
        .on_action(cx.listener(|this, _: &CancelReview, window, cx| {
            if !this.busy {
                this.save_draft(cx);
                this.confirm_cancel = true;
                this.confirm_focus.focus(window);
                cx.notify();
            }
        }))
        .on_action(cx.listener(|this, _: &ConfirmCancel, _, cx| {
            if this.confirm_cancel {
                this.finish(false, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &FocusLeft, window, cx| {
            this.move_pane(Direction::Left, window, cx)
        }))
        .on_action(cx.listener(|this, _: &FocusRight, window, cx| {
            this.move_pane(Direction::Right, window, cx)
        }))
        .on_action(
            cx.listener(|this, _: &FocusUp, window, cx| this.move_pane(Direction::Up, window, cx)),
        )
        .on_action(cx.listener(|this, _: &FocusDown, window, cx| {
            this.move_pane(Direction::Down, window, cx)
        }))
        .on_action(cx.listener(|this, _: &FocusNextPane, window, cx| {
            let current = this.focused_pane(window);
            let index = PANES.iter().position(|pane| *pane == current).unwrap_or(3);
            this.focus_pane(PANES[(index + 1) % PANES.len()], window, cx);
        }))
        .on_action(cx.listener(|this, _: &WidenSidebar, _, cx| this.resize_sidebar(24., cx)))
        .on_action(cx.listener(|this, _: &NarrowSidebar, _, cx| this.resize_sidebar(-24., cx)))
        .on_action(cx.listener(|this, _: &TallerNavigation, _, cx| this.resize_navigation(24., cx)))
        .on_action(
            cx.listener(|this, _: &ShorterNavigation, _, cx| this.resize_navigation(-24., cx)),
        )
        .on_action(cx.listener(|this, _: &ToggleHelp, _, cx| {
            this.show_help = !this.show_help;
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
}

impl Review {
    pub(super) fn focused_pane(&self, window: &Window) -> Pane {
        if self.confirm_cancel {
            Pane::Confirm
        } else if self.dialog_open {
            Pane::Dialog
        } else if self.commits_focus.is_focused(window) {
            Pane::Commits
        } else if self.files_focus.is_focused(window) {
            Pane::Files
        } else if self.threads_focus.is_focused(window) {
            Pane::Threads
        } else {
            Pane::Diff
        }
    }

    pub(super) fn focus_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let layout = self.preferences.pane_layout;
        match pane {
            Pane::Diff => self.ensure_code_visible(cx),
            Pane::Commits | Pane::Threads | Pane::Files if layout == PaneLayout::Code => {
                self.set_layout(PaneLayout::Both, cx)
            }
            _ => {}
        }
        match pane {
            Pane::Commits => self.commits_focus.focus(window),
            Pane::Files => {
                if self.tree_cursor.is_none() && !self.file_tree.is_empty() {
                    self.tree_cursor = Some(0);
                }
                self.files_focus.focus(window)
            }
            Pane::Threads => {
                self.thread_cursor = self
                    .thread_cursor
                    .min(self.thread_entries().len().saturating_sub(1));
                self.threads_focus.focus(window)
            }
            Pane::Diff => self.focus.focus(window),
            Pane::Dialog => self.dialog_focus.focus(window),
            Pane::Confirm => self.confirm_focus.focus(window),
        }
        cx.notify();
    }

    fn move_pane(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        use Direction::*;
        use Pane::*;
        let top = self.preferences.pane_layout == PaneLayout::Top;
        let target = match (self.focused_pane(window), direction) {
            (Dialog | Confirm, _) => return,
            // Top layout: commits | threads above files | diff.
            (Commits, Right) if top => Threads,
            (Commits, Down) if top => Files,
            (Threads, Left) if top => Commits,
            (Threads, Down) if top => Diff,
            (Files, Up) if top => Commits,
            (Files, Right) if top => Diff,
            (Diff, Up) if top => Threads,
            (Diff, Left) if top => Files,
            // Side layouts: commits over threads, then files, then code.
            (Commits, Right) | (Threads, Right) if !top => Files,
            (Commits, Down) if !top => Threads,
            (Threads, Up) if !top => Commits,
            (Files, Left) if !top => Commits,
            (Files, Right) if !top => Diff,
            (Diff, Left) if !top => Files,
            _ => return,
        };
        self.focus_pane(target, window, cx);
    }

    fn resize_sidebar(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.preferences.sidebar_width = (self.preferences.sidebar_width + delta).clamp(220., 500.);
        self.save_preferences();
        cx.notify();
    }

    fn resize_navigation(&mut self, delta: f32, cx: &mut Context<Self>) {
        if self.preferences.pane_layout == PaneLayout::Top {
            self.preferences.top_navigation_height =
                (self.preferences.top_navigation_height + delta).max(144.);
        } else {
            self.preferences.navigation_height =
                (self.preferences.navigation_height + delta).max(160.);
        }
        self.save_preferences();
        cx.notify();
    }

    fn page_steps(&self, window: &Window) -> usize {
        let height = match self.focused_pane(window) {
            Pane::Diff => f32::from(self.list.viewport_bounds().size.height),
            Pane::Dialog => f32::from(self.dialog_scroll.bounds().size.height),
            _ => 0.,
        };
        ((height / CODE_LINE_HEIGHT / 2.) as usize).max(10)
    }

    fn key_move(
        &mut self,
        steps: usize,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.focused_pane(window) {
            Pane::Diff => self.move_diff_cursor(steps, forward, cx),
            Pane::Threads => {
                let count = self.thread_entries().len();
                if count == 0 {
                    return;
                }
                let cursor = self.thread_cursor.min(count - 1);
                self.thread_cursor = if forward {
                    (cursor + steps).min(count - 1)
                } else {
                    cursor.saturating_sub(steps)
                };
                self.threads_scroll
                    .scroll_to_item(self.thread_cursor, ScrollStrategy::Center);
                cx.notify();
            }
            Pane::Dialog => {
                let step = if steps == 1 {
                    DIALOG_LINE
                } else {
                    f32::from(self.dialog_scroll.bounds().size.height) / 2.
                };
                self.scroll_dialog(if forward { step } else { -step }, cx);
            }
            Pane::Commits | Pane::Files => {
                for _ in 0..steps {
                    self.move_navigation(forward, window, cx);
                }
            }
            Pane::Confirm => {}
        }
    }

    fn key_edge(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_pane(window) {
            Pane::Diff => {
                let row = if last {
                    (0..self.rows.len())
                        .rev()
                        .find(|&row| cursor_stop(&self.rows[row]))
                } else {
                    (0..self.rows.len()).find(|&row| cursor_stop(&self.rows[row]))
                };
                if let Some(row) = row {
                    self.set_diff_cursor(row, cx);
                }
            }
            Pane::Threads => {
                let count = self.thread_entries().len();
                self.thread_cursor = if last { count.saturating_sub(1) } else { 0 };
                self.threads_scroll
                    .scroll_to_item(self.thread_cursor, ScrollStrategy::Center);
                cx.notify();
            }
            Pane::Dialog => self.scroll_dialog(if last { f32::MAX } else { f32::MIN }, cx),
            Pane::Commits => {
                self.commit_cursor = if last {
                    self.visible_commits().len()
                } else {
                    0
                };
                self.reveal_commit_cursor();
                cx.notify();
            }
            Pane::Files => {
                if self.file_tree.is_empty() {
                    return;
                }
                let row = if last { self.file_tree.len() - 1 } else { 0 };
                self.tree_cursor = Some(row);
                if let model::TreeRow::File { index, .. } = self.file_tree[row] {
                    self.select_file(index, true, cx);
                }
                self.files_scroll
                    .scroll_to_item(row, ScrollStrategy::Center);
                cx.notify();
            }
            Pane::Confirm => {}
        }
    }

    fn scroll_dialog(&mut self, delta: f32, cx: &mut Context<Self>) {
        let max = f32::from(self.dialog_scroll.max_offset().height);
        let current = -f32::from(self.dialog_scroll.offset().y);
        let target = (current + delta).clamp(0., max.max(0.));
        self.dialog_scroll.set_offset(point(px(0.), px(-target)));
        cx.notify();
    }

    fn key_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_pane(window) {
            Pane::Threads => self.activate_thread(window, cx),
            Pane::Commits | Pane::Files => self.activate_navigation(window, cx),
            Pane::Dialog => {
                let input = match self.tab {
                    0 => Some(self.editors.summary.clone()),
                    2 => Some(self.editors.payload.clone()),
                    _ => None,
                };
                if let Some(input) = input {
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
            }
            Pane::Confirm => {}
            Pane::Diff => {
                let Some(row) = self.diff_cursor.and_then(|row| self.rows.get(row).cloned()) else {
                    if let Some(file) = self.selected_file {
                        self.toggle_fold(file, cx);
                    }
                    return;
                };
                match row {
                    DiffRow::File(file) => self.toggle_fold(file, cx),
                    DiffRow::Gap { file, hunk, above } => {
                        let loading = self.files[file]
                            .context
                            .get(&(hunk, above))
                            .is_some_and(|chunk| chunk.loading);
                        if !loading {
                            self.expand_context(file, hunk, above, cx);
                        }
                    }
                    DiffRow::Code { .. } => self.comment(window, cx),
                    DiffRow::Composer => self.focus_feedback(window, cx),
                    DiffRow::Finding(index) => {
                        if self.thread_resolved(index) {
                            self.toggle_history(index, cx);
                        } else {
                            self.reply_to_finding(index, window, cx);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn activate_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.thread_entries();
        let Some(entry) = entries.get(self.thread_cursor.min(entries.len().saturating_sub(1)))
        else {
            return;
        };
        match *entry {
            ThreadEntry::Finding(index) => {
                if self.draft.replying_id.is_some()
                    && self.draft.replying_id == self.draft.findings[index].id
                {
                    self.resume_prompt(window, cx);
                } else {
                    self.go_to_thread(index, window, cx);
                }
            }
            ThreadEntry::Draft => self.resume_prompt(window, cx),
        }
    }

    /// The finding under the diff cursor or the threads cursor.
    fn finding_under_cursor(&self, window: &Window) -> Option<usize> {
        match self.focused_pane(window) {
            Pane::Diff => match self.diff_cursor.and_then(|row| self.rows.get(row)) {
                Some(DiffRow::Finding(index)) => Some(*index),
                _ => None,
            },
            Pane::Threads => {
                let entries = self.thread_entries();
                match entries.get(self.thread_cursor.min(entries.len().saturating_sub(1))) {
                    Some(ThreadEntry::Finding(index)) => Some(*index),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn on_draft(&self, window: &Window) -> bool {
        match self.focused_pane(window) {
            Pane::Diff => matches!(
                self.diff_cursor.and_then(|row| self.rows.get(row)),
                Some(DiffRow::Composer)
            ),
            Pane::Threads => {
                let entries = self.thread_entries();
                matches!(
                    entries.get(self.thread_cursor.min(entries.len().saturating_sub(1))),
                    Some(ThreadEntry::Draft)
                )
            }
            _ => false,
        }
    }

    fn toggle_history(&mut self, index: usize, cx: &mut Context<Self>) {
        let finding = &self.draft.findings[index];
        let Some(id) = finding.thread_id.or(finding.id) else {
            return;
        };
        if !self.thread_resolved(index) {
            return;
        }
        if !self.expanded_resolved_threads.remove(&id) {
            self.expanded_resolved_threads.insert(id);
        }
        self.invalidate_thread(index);
        cx.notify();
    }

    fn copy(&mut self, window: &Window, cx: &mut Context<Self>) {
        let text = match self.focused_pane(window) {
            Pane::Dialog if self.tab == 2 => Some((
                self.editors.payload.read(cx).value().to_string(),
                "Copied payload JSON",
            )),
            Pane::Dialog if self.tab == 1 => session::get_session(&self.session)
                .round
                .map(|round| (round.journal_path.clone(), "Copied journal path")),
            Pane::Dialog => None,
            _ => self
                .selected_file
                .and_then(|file| self.files.get(file))
                .map(|file| (file.diff.file.file.path.clone(), "Copied file path")),
        };
        if let Some((text, notice)) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.notice = Some(notice.into());
            cx.notify();
        }
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        if self.show_help {
            self.show_help = false;
            cx.notify();
            return;
        }
        if self.confirm_cancel {
            self.confirm_cancel = false;
            self.pending_finish = None;
            let pane = if self.dialog_open {
                Pane::Dialog
            } else {
                Pane::Diff
            };
            self.focus_pane(pane, window, cx);
            return;
        }
        if self.dialog_open && !self.dialog_focus.is_focused(window) {
            self.dialog_focus.focus(window);
            cx.notify();
            return;
        }
        if self.peek_open {
            self.peek_open = false;
            self.peek_trigger_hovered = false;
            self.peek_overlay_hovered = false;
            self.peek_task = None;
            self.focus.focus(window);
            cx.notify();
            return;
        }
        if self
            .editors
            .filter
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            && !self.editors.filter.read(cx).value().is_empty()
        {
            self.clear_navigation_filter(window, cx);
            return;
        }
        if self.visual {
            self.cancel_visual(cx);
            return;
        }
        let composer_focused = [
            &self.editors.feedback,
            &self.editors.criteria,
            &self.editors.scenario,
            &self.editors.sources,
        ]
        .iter()
        .any(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if composer_focused
            && let Some(row) = self
                .rows
                .iter()
                .position(|row| matches!(row, DiffRow::Composer))
        {
            self.diff_cursor = Some(row);
        }
        if !composer_focused && self.focus.is_focused(window) && self.error.is_some() {
            self.error = None;
            cx.notify();
            return;
        }
        self.pending_finish = None;
        self.dialog_open = false;
        self.show_search = false;
        self.focus.focus(window);
        cx.notify();
    }

    // Diff cursor.

    /// Keeps the cursor on the same row after the diff rows are rebuilt.
    pub(super) fn restore_diff_cursor(&mut self, previous: Option<DiffRow>) {
        let Some(previous) = previous else {
            self.diff_cursor = self.diff_cursor.filter(|&row| row < self.rows.len());
            return;
        };
        self.diff_cursor = self
            .rows
            .iter()
            .position(|row| *row == previous)
            .or_else(|| {
                let file = row_file(&previous)?;
                self.rows
                    .iter()
                    .position(|row| matches!(row, DiffRow::File(index) if *index == file))
            })
            .or_else(|| {
                let last = self.diff_cursor?.min(self.rows.len().checked_sub(1)?);
                (0..=last).rev().find(|&row| cursor_stop(&self.rows[row]))
            });
    }

    fn step_cursor(&self, from: usize, forward: bool) -> Option<usize> {
        if forward {
            (from + 1..self.rows.len()).find(|&row| cursor_stop(&self.rows[row]))
        } else {
            (0..from.min(self.rows.len()))
                .rev()
                .find(|&row| cursor_stop(&self.rows[row]))
        }
    }

    /// The cursor, or the first row in view when there is none yet.
    fn cursor_or_view(&self) -> Option<usize> {
        self.diff_cursor
            .filter(|&row| row < self.rows.len())
            .or_else(|| {
                let top = self.list.logical_scroll_top().item_ix.min(self.rows.len());
                (top..self.rows.len())
                    .find(|&row| cursor_stop(&self.rows[row]))
                    .or_else(|| self.step_cursor(top, false))
            })
    }

    fn move_diff_cursor(&mut self, steps: usize, forward: bool, cx: &mut Context<Self>) {
        let started = self.diff_cursor.is_some_and(|row| row < self.rows.len());
        let Some(mut row) = self.cursor_or_view() else {
            return;
        };
        // The first motion lands on the first row in view.
        let steps = if started { steps } else { steps - 1 };
        for _ in 0..steps {
            match self.step_cursor(row, forward) {
                Some(next) => row = next,
                None => break,
            }
        }
        self.set_diff_cursor(row, cx);
    }

    pub(super) fn set_diff_cursor(&mut self, row: usize, cx: &mut Context<Self>) {
        self.diff_cursor = Some(row);
        if let Some(file) = self.rows.get(row).and_then(row_file)
            && self.selected_file != Some(file)
        {
            if self.files[file].expanded {
                self.select_file(file, false, cx);
            } else {
                self.select_header(file);
            }
        }
        if self.visual
            && let Some(location) = self.cursor_location()
        {
            self.extend_line_selection(location, cx);
        }
        self.reveal_row(row);
        cx.notify();
    }

    fn jump_to(&mut self, forward: bool, target: fn(&DiffRow) -> bool, cx: &mut Context<Self>) {
        let Some(cursor) = self.cursor_or_view() else {
            return;
        };
        let row = if forward {
            (cursor + 1..self.rows.len()).find(|&row| target(&self.rows[row]))
        } else {
            (0..cursor).rev().find(|&row| target(&self.rows[row]))
        };
        if let Some(row) = row {
            self.set_diff_cursor(row, cx);
        }
    }

    fn jump_hunk(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(cursor) = self.cursor_or_view() else {
            return;
        };
        // Each section's first line is its cursor stop.
        let starts: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, DiffRow::Hunk { .. }))
            .filter_map(|(row, _)| self.step_cursor(row, true))
            .collect();
        let row = if forward {
            starts.into_iter().find(|&row| row > cursor)
        } else {
            starts.into_iter().rev().find(|&row| row < cursor)
        };
        if let Some(row) = row {
            self.set_diff_cursor(row, cx);
        }
    }

    fn set_cursor_side(&mut self, side: DiffSide, cx: &mut Context<Self>) {
        if !self.preferences.split {
            return;
        }
        self.cursor_side = side;
        if self.visual {
            self.cancel_visual(cx);
        }
        cx.notify();
    }

    /// The anchorable line under the cursor.
    fn cursor_location(&self) -> Option<(usize, usize, DiffSide, u32)> {
        let DiffRow::Code {
            file,
            hunk,
            old,
            new,
            anchorable: true,
        } = self.rows.get(self.diff_cursor?)?
        else {
            return None;
        };
        let old = old.as_ref().and_then(|line| line.old_line);
        let new = new.as_ref().and_then(|line| line.new_line);
        let (side, number) = match (self.preferences.split, self.cursor_side) {
            (true, DiffSide::Old) => old
                .map(|line| (DiffSide::Old, line))
                .or(new.map(|line| (DiffSide::New, line)))?,
            _ => new
                .map(|line| (DiffSide::New, line))
                .or(old.map(|line| (DiffSide::Old, line)))?,
        };
        Some((*file, *hunk, side, number))
    }

    fn toggle_visual(&mut self, cx: &mut Context<Self>) {
        if self.visual {
            self.cancel_visual(cx);
            return;
        }
        if self.diff_cursor.is_none() {
            self.move_diff_cursor(1, true, cx);
        }
        let Some(location) = self.cursor_location() else {
            self.notice = Some("Move to a changed line to select it.".into());
            cx.notify();
            return;
        };
        self.begin_line_selection(location, false, cx);
        self.visual = self.drag_selection.is_some();
        if self.visual {
            self.notice = Some("Visual: j/k extend · c comment · Esc cancel".into());
        }
        cx.notify();
    }

    fn cancel_visual(&mut self, cx: &mut Context<Self>) {
        self.visual = false;
        self.drag_selection = None;
        self.selection_pivot = None;
        if !self.composer_open {
            self.draft.anchor = None;
        }
        self.notice = None;
        cx.notify();
    }

    fn comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual {
            self.finish_line_selection(window, cx);
            self.notice = None;
            return;
        }
        match self.diff_cursor.and_then(|row| self.rows.get(row).cloned()) {
            Some(DiffRow::Code { .. }) => {
                if let Some(location) = self.cursor_location() {
                    self.begin_line_selection(location, false, cx);
                    self.finish_line_selection(window, cx);
                } else {
                    self.notice = Some(
                        "Only changed sections take line feedback; Shift-C writes general feedback."
                            .into(),
                    );
                    cx.notify();
                }
            }
            Some(DiffRow::Composer) => self.focus_feedback(window, cx),
            Some(DiffRow::Finding(index)) => self.reply_to_finding(index, window, cx),
            _ => {
                self.notice = Some("Move to a line with j/k, then press c to comment.".into());
                cx.notify();
            }
        }
    }

    fn move_field(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut fields = vec![self.editors.feedback.clone()];
        if self.draft.replying_id.is_none() {
            fields.extend([
                self.editors.criteria.clone(),
                self.editors.scenario.clone(),
                self.editors.sources.clone(),
            ]);
        }
        let Some(current) = fields
            .iter()
            .position(|input| input.read(cx).focus_handle(cx).is_focused(window))
        else {
            return;
        };
        let next = if forward {
            (current + 1) % fields.len()
        } else {
            (current + fields.len() - 1) % fields.len()
        };
        if next != 0 && !self.composer_details {
            self.composer_details = true;
            self.invalidate_composer();
            cx.notify();
        }
        let target = fields[next].clone();
        cx.defer_in(window, move |_, window, cx| {
            target.update(cx, |input, cx| input.focus(window, cx));
        });
    }

    /// Draws the cursor beside its diff row when the diff has focus.
    pub(super) fn with_diff_cursor(
        &self,
        index: usize,
        row: AnyElement,
        window: &Window,
    ) -> AnyElement {
        if self.diff_cursor != Some(index) || !self.focus.is_focused(window) {
            return row;
        }
        let p = Palette::new(self.preferences.color_theme());
        let split_new = self.preferences.split
            && self.cursor_side == DiffSide::New
            && matches!(self.rows.get(index), Some(DiffRow::Code { .. }));
        div()
            .debug_selector(|| "diff-cursor".into())
            .relative()
            .w_full()
            .child(row)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .when(split_new, |bar| bar.left(relative(0.5)))
                    .when(!split_new, |bar| bar.left(px(4.)))
                    .w(px(4.))
                    .rounded_sm()
                    .bg(p.accent),
            )
            .into_any_element()
    }

    pub(super) fn render_help(&self) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let mut columns = div().flex().flex_wrap().gap_6();
        for (title, keys) in crate::keys::HELP {
            let mut section = div().flex().flex_col().gap_1().w(px(330.)).child(
                div()
                    .pb_1()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.accent)
                    .child(*title),
            );
            for (key, description) in *keys {
                section = section.child(
                    div()
                        .flex()
                        .gap_3()
                        .text_size(px(12.))
                        .child(
                            div()
                                .w(px(130.))
                                .flex_shrink_0()
                                .font(CODE_FONT.clone())
                                .text_color(p.text)
                                .child(*key),
                        )
                        .child(div().text_color(p.muted).child(*description)),
                );
            }
            columns = columns.child(section);
        }
        div()
            .id("help-backdrop")
            .debug_selector(|| "keyboard-help".into())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000088))
            .occlude()
            .child(
                div()
                    .id("help-panel")
                    .max_w(relative(0.92))
                    .max_h(relative(0.9))
                    .overflow_y_scroll()
                    .p_5()
                    .rounded_lg()
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Keyboard shortcuts"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.muted)
                                    .child("? or Esc to close"),
                            ),
                    )
                    .child(columns),
            )
            .into_any_element()
    }
}
