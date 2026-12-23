use gpui::{prelude::*, *};
use gpui_component::{
    Sizable,
    input::{Input, InputEvent, InputState},
};

use super::{Palette, Review, navigation};

const MAX_RESULTS: usize = 12;
type Command = (&'static str, fn() -> Box<dyn Action>);

const COMMANDS: &[Command] = &[
    ("Find in diff", || Box::new(super::Find)),
    ("Next unreviewed file", || Box::new(super::NextUnreviewed)),
    ("Write general feedback", || {
        Box::new(super::GeneralFeedback)
    }),
    ("Review & submit", || Box::new(super::OpenReview)),
    ("Open review round", || Box::new(super::OpenRound)),
    ("Inspect JSON payload", || Box::new(super::OpenPayload)),
    ("Toggle split diff", || Box::new(super::ToggleSplit)),
    ("Toggle line wrapping", || Box::new(super::ToggleWrap)),
    ("Cycle appearance", || Box::new(super::ToggleTheme)),
    ("Keyboard shortcuts", || Box::new(super::ToggleHelp)),
];

const FILE_COMMANDS: &[Command] = &[
    ("Toggle file reviewed", || Box::new(super::ToggleReviewed)),
    ("Pin selected file", || Box::new(super::PinFile)),
];

pub(super) struct CommandPalette {
    input: Entity<InputState>,
    previous_focus: Option<FocusHandle>,
    choices: Vec<Choice>,
    selected: usize,
    _watch_input: Subscription,
}

#[derive(Clone, Copy)]
enum Choice {
    Command(Command),
    File(usize),
    Commit(usize),
}

impl Review {
    pub(super) fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        if self.busy || self.dialog_open || self.confirm_cancel || self.show_help {
            return;
        }
        let previous_focus = window.focused(cx);
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Find a command, file, or commit…"));
        let watch = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh_command_palette(cx);
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.command_palette = Some(CommandPalette {
            input,
            previous_focus,
            choices: self.palette_choices(""),
            selected: 0,
            _watch_input: watch,
        });
        cx.notify();
    }

    pub(super) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.command_palette.take() {
            palette
                .previous_focus
                .unwrap_or_else(|| self.focus.clone())
                .focus(window);
            cx.notify();
        }
    }

    fn palette_choices(&self, query: &str) -> Vec<Choice> {
        let filter = navigation::Filter::new(query);
        let commands = COMMANDS
            .iter()
            .chain(
                FILE_COMMANDS
                    .iter()
                    .filter(|_| self.selected_file.is_some()),
            )
            .filter(|(label, _)| filter.matches(&[label]))
            .map(|command| Choice::Command(*command));
        let files = self.files.iter().enumerate().filter_map(|(index, file)| {
            (!filter.is_empty() && filter.matches(&[&file.diff.file.file.path]))
                .then_some(Choice::File(index))
        });
        let commits =
            self.session
                .snapshot
                .commits
                .iter()
                .enumerate()
                .filter_map(|(index, commit)| {
                    (!filter.is_empty() && filter.matches_commit(commit))
                        .then_some(Choice::Commit(index))
                });
        commands
            .chain(files)
            .chain(commits)
            .take(MAX_RESULTS)
            .collect()
    }

    pub(super) fn refresh_command_palette(&mut self, cx: &mut Context<Self>) {
        let Some(palette) = &self.command_palette else {
            return;
        };
        let choices = self.palette_choices(&palette.input.read(cx).value());
        let palette = self.command_palette.as_mut().unwrap();
        palette.choices = choices;
        palette.selected = 0;
        cx.notify();
    }

    pub(super) fn move_palette_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(palette) = self
            .command_palette
            .as_mut()
            .filter(|p| !p.choices.is_empty())
        else {
            return;
        };
        let count = palette.choices.len();
        palette.selected = if forward {
            (palette.selected + 1) % count
        } else {
            (palette.selected + count - 1) % count
        };
        cx.notify();
    }

    pub(super) fn confirm_palette_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(&choice) = self
            .command_palette
            .as_ref()
            .and_then(|p| p.choices.get(p.selected))
        {
            self.run_palette_choice(choice, window, cx);
        }
    }

    fn run_palette_choice(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        self.close_command_palette(window, cx);
        match choice {
            Choice::Command((_, action)) => window.dispatch_action(action(), cx),
            Choice::File(file) => {
                self.navigate_crumb(navigation::CrumbTarget::File(file), window, cx)
            }
            Choice::Commit(index) => {
                let oid = self.session.snapshot.commits[index].oid.to_string();
                self.navigate_crumb(navigation::CrumbTarget::Commit(oid), window, cx);
            }
        }
    }

    pub(super) fn render_command_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.command_palette.as_ref()?;
        let p = Palette::new(self.preferences.color_theme());
        let results = div().children(palette.choices.iter().enumerate().map(|(index, &choice)| {
            let (label, kind): (&str, SharedString) = match choice {
                Choice::Command((label, _)) => (label, "Command".into()),
                Choice::File(file) => {
                    (self.files[file].diff.file.file.path.as_str(), "File".into())
                }
                Choice::Commit(index) => {
                    let commit = &self.session.snapshot.commits[index];
                    (
                        &commit.subject,
                        format!("Commit · {}", super::short(commit.oid.as_str())).into(),
                    )
                }
            };
            div()
                .id(("palette-choice", index))
                .h(px(27.))
                .px_2()
                .rounded_sm()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .cursor_pointer()
                .when(index == palette.selected, |row| row.bg(p.raised))
                .hover(|row| row.bg(p.raised))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_palette_choice(choice, window, cx)
                }))
                .child(div().min_w_0().truncate().child(label.to_owned()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(p.muted)
                        .child(kind),
                )
        }));
        Some(
            div()
                .id("palette-backdrop")
                .debug_selector(|| "command-palette".into())
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(72.))
                .bg(rgba(0x00000088))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_command_palette(window, cx)),
                )
                .child(
                    div()
                        .key_context("PeckerPalette")
                        .w(px(540.))
                        .max_w(relative(0.9))
                        .p_3()
                        .rounded_lg()
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.border)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(Input::new(&palette.input).small())
                        .when(palette.choices.is_empty(), |panel| {
                            panel.child(
                                div()
                                    .debug_selector(|| "palette-empty".into())
                                    .p_2()
                                    .text_color(p.muted)
                                    .child("No matching commands, files, or commits"),
                            )
                        })
                        .child(results)
                        .child(
                            div()
                                .px_2()
                                .text_size(px(10.))
                                .text_color(p.muted)
                                .child("↑ ↓ Move · Enter Open · Esc Close"),
                        ),
                )
                .into_any_element(),
        )
    }
}
