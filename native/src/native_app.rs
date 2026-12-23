use std::collections::{BTreeMap, HashSet, VecDeque};
use std::error::Error;
use std::path::Path;
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicBool, AtomicI32, Ordering},
};

use gpui::{prelude::*, *};
use gpui_component::{
    Disableable, Icon, IconName, Root, Selectable, Sizable, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    scroll::Scrollbar,
    tooltip::Tooltip,
};
use pecker::diff::{ChangeStatus, PatchLine, PatchLineKind};
use pecker::domain::{
    Decision, DiffSide, FindingCategory, FindingConfidence, FindingEvidence, FindingIntent,
    ReviewContext, VcsSnapshot,
};
use pecker::session::{
    self, AppState, ContextDirection, DiffScopeRequest, DraftAnchor, DraftFinding,
    FileContextRequest, FinalizeRequest,
};
use uuid::Uuid;

use crate::image_preview;
use crate::keys::*;
use crate::model::{
    self, Appearance, ColorTheme, DiffRow, Draft, FileView, PaneLayout, Preferences, Store,
};
use crate::persistence::SaveJob;
use crate::search::LiteralSearch;
use crate::threads::Thread;
use crate::{ayu, light, navigation, nord, presentation, syntax, ui};

mod command_palette;
mod keyboard;

// GitButler's native medium code size and number-cell metrics.
const CODE_TEXT_SIZE: f32 = 12.;
const CODE_LINE_HEIGHT: f32 = 20.;
const CODE_DIGIT_WIDTH: f32 = CODE_TEXT_SIZE * 0.6;
const CODE_FONT_FAMILY: &str = "JetBrains Mono";
const UI_FONT_FAMILY: &str = "Inter";
const WORKSPACE_RADIUS: f32 = 10.;
const WORKSPACE_GAP: f32 = 12.;
const FILE_HEADER_HEIGHT: f32 = 38.;
const PINNED_HEADER_INSET: f32 = 12.;
static CODE_FONT: LazyLock<Font> = LazyLock::new(|| {
    let mut font = font(CODE_FONT_FAMILY);
    font.features = FontFeatures(Arc::new(vec![("calt".into(), 1), ("liga".into(), 1)]));
    font
});

#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let main = MainThreadMarker::new().expect("GPUI launches on the main thread");
    let data = NSData::with_bytes(include_bytes!("../assets/pecker.png"));
    let icon = NSImage::initWithData(NSImage::alloc(), &data).expect("bundled app icon is valid");
    // AppKit requires a non-null image.
    unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&icon)) };
}

fn initialize_ui(cx: &mut App) {
    gpui_component::init(cx);
    crate::keys::bind(cx);
    cx.text_system()
        .add_fonts(vec![
            std::borrow::Cow::Borrowed(
                include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice(),
            ),
            std::borrow::Cow::Borrowed(
                include_bytes!("../assets/fonts/Inter-Medium.ttf").as_slice(),
            ),
            std::borrow::Cow::Borrowed(
                include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice(),
            ),
            std::borrow::Cow::Borrowed(
                include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf").as_slice(),
            ),
            std::borrow::Cow::Borrowed(
                include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf").as_slice(),
            ),
        ])
        .expect("bundled interface and code fonts are valid");
}

pub fn launch(state: AppState) -> Result<i32, Box<dyn Error>> {
    let state = Arc::new(state);
    let exit_code = Arc::new(AtomicI32::new(2));
    let final_state = state.clone();
    let final_exit = exit_code.clone();
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx| {
            #[cfg(target_os = "macos")]
            set_dock_icon();
            initialize_ui(cx);
            cx.set_menus(vec![
                Menu {
                    name: "Pecker".into(),
                    items: vec![MenuItem::action("Cancel Review and Quit", Quit)],
                },
                Menu {
                    name: "Edit".into(),
                    items: vec![
                        MenuItem::action("Undo", gpui_component::input::Undo),
                        MenuItem::action("Redo", gpui_component::input::Redo),
                        MenuItem::separator(),
                        MenuItem::action("Cut", gpui_component::input::Cut),
                        MenuItem::action("Copy", gpui_component::input::Copy),
                        MenuItem::action("Paste", gpui_component::input::Paste),
                        MenuItem::action("Select All", gpui_component::input::SelectAll),
                    ],
                },
                Menu {
                    name: "Review".into(),
                    items: vec![
                        MenuItem::action("Submit Review", Submit),
                        MenuItem::action("Mark File Reviewed", ToggleReviewed),
                        MenuItem::action("Find in Diff", Find),
                        MenuItem::action("Filter Navigation", FocusFilter),
                        MenuItem::action("General Feedback", GeneralFeedback),
                        MenuItem::action("Next Unreviewed File", NextUnreviewed),
                    ],
                },
                Menu {
                    name: "View".into(),
                    items: vec![
                        MenuItem::action("Cycle Nord / Ayu / Light / System", ToggleTheme),
                        MenuItem::action("Toggle Split Diff", ToggleSplit),
                        MenuItem::action("Toggle Line Wrapping", ToggleWrap),
                        MenuItem::action("Toggle Word Highlights", ToggleWordHighlights),
                        MenuItem::action("Show or Hide Navigation", ToggleNavigation),
                        MenuItem::action("Show or Hide Code", TogglePreview),
                        MenuItem::action("Cycle Pane Layout", CycleLayout),
                        MenuItem::separator(),
                        MenuItem::action("Command Palette…", ToggleCommandPalette),
                        MenuItem::action("Keyboard Shortcuts", ToggleHelp),
                    ],
                },
            ]);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let window_state = state.clone();
            let window_exit = exit_code.clone();
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(1000.), px(640.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Pecker".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(14.), px(16.))),
                    }),
                    app_id: Some("dev.pecker.app".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    let review = cx.new(|cx| Review::new(window_state, window_exit, window, cx));
                    let weak = review.downgrade();
                    window.on_window_should_close(cx, move |window, cx| {
                        weak.update(cx, |review, cx| {
                            if review.session.completed.load(Ordering::SeqCst) {
                                return true;
                            }
                            review.request_cancel(window, cx);
                            false
                        })
                        .unwrap_or(true)
                    });
                    cx.new(|cx| Root::new(review, window, cx))
                },
            );
            if let Err(error) = opened {
                eprintln!("pecker: could not open native window: {error}");
                exit_code.store(1, Ordering::SeqCst);
                cx.quit();
            }
            cx.activate(true);
        });
    // Also handles OS termination and a window failing before its view was created.
    if !final_state.completed.load(Ordering::SeqCst) {
        let result = session::build_result(&final_state, Decision::Cancel, None, vec![]);
        session::persist_result(&final_state, &result)?;
    }
    Ok(final_exit.load(Ordering::SeqCst))
}

#[derive(Clone, Copy)]
struct Palette {
    background: Hsla,
    canvas: Hsla,
    panel: Hsla,
    raised: Hsla,
    text: Hsla,
    muted: Hsla,
    code_muted: Hsla,
    border: Hsla,
    border_subtle: Hsla,
    accent: Hsla,
    selected: Hsla,
    selected_added: Hsla,
    selected_deleted: Hsla,
    added_mark: Hsla,
    deleted_mark: Hsla,
    warning_mark: Hsla,
    added_on_soft: Hsla,
    deleted_on_soft: Hsla,
    added: Hsla,
    added_bg: Hsla,
    deleted: Hsla,
    diff_removed: Hsla,
    deleted_bg: Hsla,
}

impl Palette {
    fn new(theme: ColorTheme) -> Self {
        let c = |value| rgb(value).into();
        if theme == ColorTheme::Light {
            Self {
                background: c(light::BACKGROUND),
                canvas: c(light::CANVAS),
                panel: c(light::BACKGROUND),
                raised: c(light::MUTED),
                text: c(light::FOREGROUND),
                muted: c(light::MUTED_FOREGROUND),
                code_muted: c(light::DIFF_MUTED),
                border: c(light::BORDER),
                border_subtle: c(light::BORDER_SUBTLE),
                accent: c(light::PRIMARY_TEXT),
                selected: rgba(light::SELECTED_INACTIVE).into(),
                selected_added: c(light::SUCCESS_ON_SOLID),
                selected_deleted: c(light::DANGER_ON_SOLID),
                added_mark: c(light::SUCCESS_MARK),
                deleted_mark: c(light::DANGER_MARK),
                warning_mark: c(light::WARNING_MARK),
                added_on_soft: c(light::SUCCESS_ON_SOFT),
                deleted_on_soft: c(light::DANGER_ON_SOFT),
                added: c(light::SUCCESS_TEXT),
                added_bg: c(light::DIFF_ADDED_BG),
                deleted: c(light::DANGER_TEXT),
                diff_removed: c(presentation::LIGHT_REMOVED),
                deleted_bg: c(light::DIFF_REMOVED_BG),
            }
        } else if theme == ColorTheme::Ayu {
            Self {
                background: c(ayu::BACKGROUND),
                canvas: c(ayu::RECESSED),
                panel: c(ayu::BACKGROUND),
                raised: Hsla::from(rgb(ayu::BACKGROUND))
                    .blend(Hsla::from(rgb(ayu::FOREGROUND)).opacity(0.05)),
                text: c(ayu::FOREGROUND),
                muted: c(ayu::MUTED),
                code_muted: c(ayu::COMMENT),
                border: c(ayu::BORDER),
                border_subtle: c(ayu::BORDER_SUBTLE),
                accent: c(ayu::ACCENT),
                selected: Hsla::from(rgb(ayu::BACKGROUND))
                    .blend(Hsla::from(rgb(ayu::FOREGROUND)).opacity(0.1)),
                selected_added: c(ayu::SAFE_ON_SOLID),
                selected_deleted: c(ayu::DANGER_ON_SOLID),
                added_mark: c(ayu::ADDED),
                deleted_mark: c(ayu::REMOVED),
                warning_mark: c(ayu::TYPE),
                added_on_soft: c(ayu::ADDED),
                deleted_on_soft: c(ayu::REMOVED),
                added: c(ayu::ADDED),
                added_bg: c(ayu::ADDED_BG),
                deleted: c(ayu::REMOVED),
                diff_removed: c(ayu::REMOVED),
                deleted_bg: c(ayu::REMOVED_BG),
            }
        } else {
            Self {
                background: c(nord::BACKGROUND),
                canvas: c(nord::RECESSED),
                panel: c(nord::BACKGROUND),
                raised: Hsla::from(rgb(nord::BACKGROUND))
                    .blend(Hsla::from(rgb(nord::FOREGROUND)).opacity(0.05)),
                text: c(nord::FOREGROUND),
                muted: c(nord::MUTED),
                code_muted: c(nord::COMMENT),
                border: c(nord::BORDER),
                border_subtle: c(nord::BORDER_SUBTLE),
                accent: c(nord::ACCENT),
                selected: Hsla::from(rgb(nord::BACKGROUND))
                    .blend(Hsla::from(rgb(nord::FOREGROUND)).opacity(0.1)),
                selected_added: c(nord::SAFE_ON_SOLID),
                selected_deleted: c(nord::DANGER_ON_SOLID),
                added_mark: c(nord::ADDED),
                deleted_mark: c(nord::TAG),
                warning_mark: c(nord::TYPE),
                added_on_soft: c(nord::ADDED_ON_SOFT),
                deleted_on_soft: c(nord::REMOVED_ON_SOFT),
                added: c(presentation::DARK_ADDED),
                added_bg: c(nord::ADDED_BG),
                deleted: c(nord::TAG),
                diff_removed: c(presentation::DARK_REMOVED),
                deleted_bg: c(nord::REMOVED_BG),
            }
        }
    }
}

fn apply_theme(preferences: &Preferences, window: &mut Window, cx: &mut App) {
    let color_theme = preferences.color_theme();
    Theme::change(
        if color_theme == ColorTheme::Light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        Some(window),
        cx,
    );
    let p = Palette::new(color_theme);
    let theme = Theme::global_mut(cx);
    theme.font_size = px(13.);
    theme.font_family = UI_FONT_FAMILY.into();
    theme.radius = px(5.);
    theme.mono_font_family = CODE_FONT_FAMILY.into();
    theme.colors.background = p.background;
    theme.colors.foreground = p.text;
    theme.colors.border = p.border;
    theme.colors.input = p.border;
    theme.colors.muted = p.raised;
    theme.colors.muted_foreground = p.muted;
    theme.colors.primary = p.accent;
    theme.colors.primary_foreground = p.background;
    theme.colors.secondary = p.raised;
    theme.colors.secondary_foreground = p.text;
    theme.colors.secondary_hover = p.selected;
    theme.colors.secondary_active = p.selected;
    theme.colors.accent = p.selected;
    theme.colors.accent_foreground = p.text;
    theme.colors.ring = p.accent;
    theme.colors.caret = p.accent;
    theme.colors.selection = p.accent.opacity(0.25);
    theme.colors.primary_hover = p.accent.blend(p.text.opacity(0.12));
    theme.colors.primary_active = theme.colors.primary_hover;
    theme.colors.popover = p.panel;
    theme.colors.popover_foreground = p.text;
    theme.colors.list = p.panel;
    theme.colors.list_hover = p.raised;
    theme.colors.list_active = p.selected;
    theme.colors.list_active_border = p.accent;
    theme.colors.scrollbar = p.panel;
    theme.colors.scrollbar_thumb = p.text.opacity(0.15);
    theme.colors.scrollbar_thumb_hover = p.text.opacity(0.25);
    theme.colors.danger = p.deleted_mark;
    theme.colors.danger_hover = p.deleted_mark.blend(p.text.opacity(0.12));
    theme.colors.danger_active = theme.colors.danger_hover;
    theme.colors.danger_foreground = p.background;
    theme.colors.success = p.added_mark;
    theme.colors.success_foreground = p.background;
    theme.colors.success_hover = p.added_mark.blend(p.text.opacity(0.12));
    theme.colors.success_active = theme.colors.success_hover;
    theme.colors.info = p.accent;
    theme.colors.info_foreground = p.background;
    theme.colors.info_hover = theme.colors.primary_hover;
    theme.colors.info_active = theme.colors.primary_active;
    theme.colors.link = p.accent;
    theme.colors.link_hover = theme.colors.primary_hover;
    theme.colors.link_active = theme.colors.primary_active;
    theme.colors.title_bar = p.canvas;
    theme.colors.title_bar_border = p.border_subtle;
    if color_theme == ColorTheme::Light {
        let c = |value| Hsla::from(rgb(value));
        theme.colors.primary = c(light::PRIMARY);
        theme.colors.primary_hover = c(light::PRIMARY_HOVER);
        theme.colors.primary_active = c(light::PRIMARY_HOVER);
        theme.colors.primary_foreground = c(light::PRIMARY_FOREGROUND);
        theme.colors.secondary = rgba(light::SECONDARY).into();
        theme.colors.secondary_hover = rgba(light::HOVER).into();
        theme.colors.input = rgba(light::INPUT).into();
        theme.colors.ring = rgba(light::RING).into();
        theme.colors.popover = p.background;
        theme.colors.popover_foreground = p.text;
        theme.colors.list = p.background;
        theme.colors.list_hover = rgba(light::HOVER).into();
        theme.colors.list_active = p.selected;
        theme.colors.scrollbar_thumb = rgba(light::SCROLLBAR_THUMB).into();
        theme.colors.scrollbar_thumb_hover = rgba(light::SCROLLBAR_THUMB_HOVER).into();
        theme.colors.danger = c(light::DANGER);
        theme.colors.danger_hover = c(light::DANGER_HOVER);
        theme.colors.danger_active = c(light::DANGER_HOVER);
        theme.colors.danger_foreground = c(light::PRIMARY_FOREGROUND);
        theme.colors.success = c(light::SUCCESS);
        theme.colors.info = c(light::INFO);
        theme.colors.link = c(light::INFO_TEXT);
    }
}

fn system_is_light(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Light | WindowAppearance::VibrantLight
    )
}

struct Editors {
    filter: Entity<InputState>,
    feedback: Entity<InputState>,
    summary: Entity<InputState>,
    task: Entity<InputState>,
    task_criteria: Entity<InputState>,
    criteria: Entity<InputState>,
    scenario: Entity<InputState>,
    sources: Entity<InputState>,
    search: Entity<InputState>,
    uncertainties: Entity<InputState>,
    payload: Entity<InputState>,
}

fn editor(
    value: &str,
    placeholder: &str,
    rows: usize,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder.to_owned());
        if rows > 1 {
            state = state.multi_line(true).auto_grow(rows, rows.max(8));
        }
        state.set_value(value.to_owned(), window, cx);
        state
    })
}

#[derive(Clone)]
struct SearchMatch {
    row: usize,
}

type SearchHighlights = Vec<(usize, std::ops::Range<usize>)>;

struct Review {
    session: Arc<AppState>,
    exit_code: Arc<AtomicI32>,
    store: Option<Store>,
    preferences: Preferences,
    draft: Draft,
    threads: BTreeMap<Uuid, Thread>,
    pending_saves: VecDeque<SaveJob>,
    active_save: Option<SaveJob>,
    failed_saves: Vec<(SaveJob, String)>,
    pending_finish: Option<bool>,
    show_resolved_threads: bool,
    expanded_resolved_threads: HashSet<Uuid>,
    sidebar_resize: Option<(Pixels, f32)>,
    navigation_resize: Option<(Pixels, f32)>,
    top_resize: Option<(Pixels, f32)>,
    peek_open: bool,
    peek_trigger_hovered: bool,
    peek_overlay_hovered: bool,
    peek_task: Option<Task<()>>,
    activity: Entity<crate::activity::ActivityIndicator>,
    editors: Editors,
    focus: FocusHandle,
    files_focus: FocusHandle,
    commits_focus: FocusHandle,
    threads_focus: FocusHandle,
    dialog_focus: FocusHandle,
    confirm_focus: FocusHandle,
    files_scroll: UniformListScrollHandle,
    threads_scroll: UniformListScrollHandle,
    dialog_scroll: ScrollHandle,
    thread_cursor: usize,
    diff_cursor: Option<usize>,
    cursor_side: DiffSide,
    visual: bool,
    show_help: bool,
    command_palette: Option<command_palette::CommandPalette>,
    commits_scroll: ScrollHandle,
    tree_cursor: Option<usize>,
    commit_cursor: usize,
    tree_guides: Vec<Vec<navigation::Guide>>,
    subscriptions: Vec<Subscription>,
    diff_pane: Entity<DiffPane>,
    image_previews: Entity<image_preview::Cache>,
    comparison: Option<Entity<ComparisonPane>>,
    commits_pane: Entity<NavigationPane>,
    files_pane: Entity<NavigationPane>,
    files: Vec<FileView>,
    scope_cache: crate::scope_cache::ScopeCache,
    context_cache: crate::context::ContextCache,
    pending_scope_load: Option<Arc<AtomicBool>>,
    file_tree: Vec<model::TreeRow>,
    file_totals: model::ChangeStats,
    search_ranges: BTreeMap<(usize, bool), SearchHighlights>,
    selection_pivot: Option<(usize, usize, DiffSide, u32)>,
    drag_selection: Option<(usize, usize, DiffSide, u32)>,
    pending_thread: Option<Uuid>,
    focused_thread: Option<Uuid>,
    rows: Vec<DiffRow>,
    file_headers: Vec<(usize, usize)>,
    list: ListState,
    horizontal_scroll: ScrollHandle,
    content_width: f32,
    scroll_end_height: Pixels,
    scope: Option<String>,
    selected_file: Option<usize>,
    loading: bool,
    loading_file_count: usize,
    busy: bool,
    generation: u64,
    tab: usize,
    error: Option<String>,
    notice: Option<String>,
    show_search: bool,
    match_case: bool,
    matches: Vec<SearchMatch>,
    match_index: usize,
    confirm_cancel: bool,
    composer_open: bool,
    composer_details: bool,
    dialog_open: bool,
    collapsed_directories: HashSet<String>,
    reviewed_directories: HashSet<String>,
    confidence: usize,
    navigation_filter: navigation::Filter,
}

#[derive(Clone, Copy)]
enum ThreadEntry {
    Finding(usize),
    Draft,
}

// A list notifies the entity that renders it. Keep scroll frames inside this
// pane, as GitButler's native DiffPane does, without laying out the navigation.
struct DiffPane {
    review: WeakEntity<Review>,
    _observe: Subscription,
    _observe_images: Subscription,
    #[cfg(test)]
    render_count: usize,
}

impl Render for DiffPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.render_count += 1;
        }
        self.review
            .update(cx, |review, cx| review.render_diff(cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

enum ComparisonRow {
    Image,
    Hunk(String),
    Code {
        old: bool,
        number: u32,
        kind: PatchLineKind,
    },
}

// Immutable, read-only content: navigation in the review cannot retarget this pane.
struct ComparisonPane {
    review: WeakEntity<Review>,
    _observe: Subscription,
    _observe_images: Subscription,
    image_previews: Entity<image_preview::Cache>,
    image: Option<image_preview::Sources>,
    path: String,
    scope: Option<String>,
    revision: String,
    presentation: presentation::FilePresentation,
    rows: Vec<ComparisonRow>,
    list: ListState,
    horizontal: ScrollHandle,
    wrap: bool,
}

impl ComparisonPane {
    fn new(
        review: &Entity<Review>,
        image_previews: &Entity<image_preview::Cache>,
        file: &FileView,
        scope: Option<String>,
        wrap: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut rows = Vec::new();
        if file.image.is_some() {
            rows.push(ComparisonRow::Image);
        }
        for hunk in &file.diff.patch.hunks {
            rows.push(ComparisonRow::Hunk(hunk.header.clone()));
            for line in &hunk.lines {
                let old = line.kind == PatchLineKind::Deletion;
                if let Some(number) = if old { line.old_line } else { line.new_line } {
                    rows.push(ComparisonRow::Code {
                        old,
                        number,
                        kind: line.kind,
                    });
                }
            }
        }
        if rows.is_empty() {
            rows.push(ComparisonRow::Hunk(if file.diff.patch.binary {
                "Binary file · contents not shown".into()
            } else {
                "No text changes in this file".into()
            }));
        }
        Self {
            review: review.downgrade(),
            _observe: cx.observe(review, |_, _, cx| cx.notify()),
            _observe_images: cx.observe(image_previews, |_, _, cx| cx.notify()),
            image_previews: image_previews.clone(),
            image: file.image.clone(),
            path: file.diff.file.file.path.clone(),
            scope,
            revision: file.diff.file.revision_oid.to_string(),
            presentation: file.presentation.clone(),
            list: ListState::new(rows.len(), ListAlignment::Top, px(120.)),
            rows,
            horizontal: ScrollHandle::new(),
            wrap,
        }
    }

    fn render_row(
        &self,
        index: usize,
        theme: ColorTheme,
        word_highlights: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::new(theme);
        match &self.rows[index] {
            ComparisonRow::Image => render_image_preview(
                self.image.as_ref().expect("image comparison has sources"),
                &self.image_previews,
                false,
                p,
                window,
                cx,
            ),
            ComparisonRow::Hunk(header) => div()
                .h(px(CODE_LINE_HEIGHT))
                .px_2()
                .text_size(px(11.))
                .text_color(p.muted)
                .bg(p.raised)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(header.clone())
                .into_any_element(),
            ComparisonRow::Code { old, number, kind } => {
                let line = &self.presentation.lines[&(*old, *number)];
                div()
                    .flex()
                    .w_full()
                    .min_h(px(CODE_LINE_HEIGHT))
                    .line_height(px(CODE_LINE_HEIGHT))
                    .text_size(px(CODE_TEXT_SIZE))
                    .font(CODE_FONT.clone())
                    .bg(match kind {
                        PatchLineKind::Addition => p.added_bg,
                        PatchLineKind::Deletion => p.deleted_bg,
                        _ => p.background,
                    })
                    .child(
                        div()
                            .w(px(52.))
                            .flex_shrink_0()
                            .pr_2()
                            .text_right()
                            .text_color(p.code_muted)
                            .child(number.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .when(!self.wrap, |text| text.whitespace_nowrap())
                            .child(
                                StyledText::new(line.text.clone())
                                    .with_highlights(line.highlights(theme, word_highlights)),
                            ),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Render for ComparisonPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(review) = self.review.upgrade() else {
            return div().into_any_element();
        };
        let preferences = &review.read(cx).preferences;
        let theme = preferences.color_theme();
        let word_highlights = preferences.word_highlights;
        if self.wrap != preferences.wrap {
            self.wrap = preferences.wrap;
            self.list.reset(self.rows.len());
        }
        let p = Palette::new(theme);
        let scope = self
            .scope
            .as_deref()
            .map(|oid| format!("Commit {}", short(oid)))
            .unwrap_or_else(|| "Combined diff".into());
        let preview = format!(
            "{}\n{scope} · revision {}\n+{} −{} · {} diff rows",
            self.path,
            self.revision,
            self.presentation.stats.added,
            self.presentation.stats.removed,
            self.rows.len()
        );
        div()
            .debug_selector(|| "comparison-pane".into())
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(p.background)
            .text_color(p.text)
            .border_l_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(px(ui::PANE_HEADER_HEIGHT))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .id("comparison-preview")
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.))
                            .tooltip(move |window, cx| {
                                Tooltip::new(preview.clone()).build(window, cx)
                            })
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.path.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(p.muted)
                                    .child(format!("Pinned · {scope} · Unified")),
                            ),
                    )
                    .child(
                        Button::new("unpin-file")
                            .debug_selector(|| "unpin-file".into())
                            .small()
                            .ghost()
                            .label("×")
                            .tooltip("Close pinned comparison")
                            .on_click(move |_, _, cx| {
                                review.update(cx, |review, cx| {
                                    review.comparison = None;
                                    cx.notify();
                                });
                            }),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("comparison-horizontal")
                            .size_full()
                            .when(!self.wrap, |pane| {
                                pane.overflow_x_scroll().track_scroll(&self.horizontal)
                            })
                            .when(self.wrap, |pane| pane.overflow_hidden())
                            .child(
                                list(
                                    self.list.clone(),
                                    cx.processor(move |this, index, window, cx| {
                                        this.render_row(index, theme, word_highlights, window, cx)
                                    }),
                                )
                                .size_full()
                                .when(!self.wrap, |list| {
                                    list.min_w(px(self.presentation.max_columns as f32
                                        * CODE_DIGIT_WIDTH
                                        + 76.))
                                }),
                            ),
                    )
                    .child(Scrollbar::vertical(&self.list))
                    .when(!self.wrap, |pane| {
                        pane.child(Scrollbar::horizontal(&self.horizontal))
                    }),
            )
            .into_any_element()
    }
}

fn render_image_preview(
    sources: &image_preview::Sources,
    cache: &Entity<image_preview::Cache>,
    split: bool,
    p: Palette,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .when(!split, |row| row.flex_col())
        .gap_3()
        .p_3()
        .children(sources.sides().map(|(label, source)| {
            let preview = cache.update(cx, |cache, cx| cache.get(source, window, cx));
            let mut title = div().text_size(px(11.)).text_color(p.muted).child(label);
            let content = match preview {
                Some(Ok(thumbnail)) => {
                    title = title.child(format!(" · {} × {}", thumbnail.width, thumbnail.height));
                    img(thumbnail.image)
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown)
                        .into_any_element()
                }
                status => div()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(match status {
                        Some(Err(error)) => error,
                        _ => "Loading image…".into(),
                    })
                    .into_any_element(),
            };
            div()
                .min_w_0()
                .when(split, |card| card.flex_1())
                .child(title.mb_1())
                .child(
                    div()
                        .w_full()
                        .h(px(192.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .overflow_hidden()
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.border)
                        .child(content),
                )
        }))
        .into_any_element()
}

struct NavigationPane {
    review: WeakEntity<Review>,
    files: bool,
    _observe: Subscription,
    #[cfg(test)]
    render_count: usize,
}

impl NavigationPane {
    fn new(review: &Entity<Review>, files: bool, cx: &mut Context<Self>) -> Self {
        Self {
            review: review.downgrade(),
            files,
            _observe: cx.observe(review, |_, _, cx| cx.notify()),
            #[cfg(test)]
            render_count: 0,
        }
    }
}

impl Render for NavigationPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.render_count += 1;
        }
        self.review
            .update(cx, |review, cx| {
                if self.files {
                    review.render_files(cx)
                } else {
                    review.render_navigation(window, cx)
                }
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

const CONFIDENCES: [FindingConfidence; 3] = [
    FindingConfidence::Likely,
    FindingConfidence::Confirmed,
    FindingConfidence::Uncertain,
];
const CONFIDENCE_LABELS: [&str; 3] = ["Likely", "Confirmed", "Uncertain"];

impl Review {
    fn new(
        session: Arc<AppState>,
        exit_code: Arc<AtomicI32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut error = None;
        let store = match Store::new(&session.snapshot) {
            Ok(store) => Some(store),
            Err(e) => {
                error = Some(format!("Local storage unavailable: {e}"));
                None
            }
        };
        Self::with_storage(session, exit_code, store, error, window, cx)
    }

    fn with_storage(
        session: Arc<AppState>,
        exit_code: Arc<AtomicI32>,
        store: Option<Store>,
        mut error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut preferences = store
            .as_ref()
            .and_then(|store| match store.preferences() {
                Ok(preferences) => Some(preferences),
                Err(e) => {
                    error = Some(format!("Could not load preferences: {e}"));
                    None
                }
            })
            .unwrap_or_default();
        preferences.light = preferences.appearance().is_light(system_is_light(window));
        apply_theme(&preferences, window, cx);
        let recover = preferences.persist_drafts || session.persist_drafts;
        let recovered = if recover {
            store.as_ref().and_then(|store| match store.draft() {
                Ok(draft) => draft,
                Err(e) => {
                    error = Some(format!(
                        "Could not recover draft; the saved file has been retained: {e}"
                    ));
                    None
                }
            })
        } else {
            None
        };
        let notice = recovered
            .as_ref()
            .map(|_| "Recovered draft for this exact snapshot".to_owned());
        let mut draft = recovered.unwrap_or_else(|| Draft {
            context: session.context.clone().unwrap_or_default(),
            ..Default::default()
        });
        let mut threads: BTreeMap<Uuid, Thread> =
            match store.as_ref().map(Store::threads).transpose() {
                Ok(records) => records
                    .unwrap_or_default()
                    .into_iter()
                    .map(|thread| (thread.id, thread))
                    .collect(),
                Err(e) => {
                    error = Some(format!("Could not load conversations: {e}"));
                    BTreeMap::new()
                }
            };
        if let Some(round) = &session.round {
            match round.lock() {
                Ok(round) => crate::threads::import_journal(&mut threads, &round.journal),
                Err(e) => error = Some(format!("Could not load review responses: {e}")),
            }
        }
        let tip = session.snapshot.range.tip_oid.as_str();
        for finding in &mut draft.findings {
            let record = Thread::new(finding.clone(), tip.into());
            finding.thread_id = Some(record.id);
            threads.entry(record.id).or_insert(record);
        }
        for thread in threads.values_mut() {
            if let Some(store) = &store {
                match store.save_thread(thread) {
                    Ok(saved) => *thread = saved,
                    Err(e) => error = Some(format!("Could not save conversation: {e}")),
                }
            }
            if !draft
                .findings
                .iter()
                .any(|finding| finding.thread_id == Some(thread.id))
            {
                draft.findings.push(thread.projection(tip));
            }
        }
        let editors = Editors {
            filter: editor("", "Filter", 1, window, cx),
            feedback: editor(&draft.feedback, "Write your feedback…", 4, window, cx),
            summary: editor(&draft.summary, "Overall review summary…", 3, window, cx),
            task: editor(
                &draft.context.request,
                "Original task or ticket…",
                5,
                window,
                cx,
            ),
            task_criteria: editor(
                &draft.context.acceptance_criteria.join("\n"),
                "One acceptance criterion per line…",
                3,
                window,
                cx,
            ),
            criteria: editor(
                &draft.criteria,
                "One acceptance criterion per line…",
                2,
                window,
                cx,
            ),
            scenario: editor(&draft.scenario, "When does this fail?", 2, window, cx),
            sources: editor(
                &draft.sources,
                "Evidence or source links, one per line…",
                2,
                window,
                cx,
            ),
            search: editor("", "Find in expanded code…", 1, window, cx),
            uncertainties: editor(
                &draft.coverage.uncertainties.join("\n"),
                "Unverified behaviour, one item per line…",
                3,
                window,
                cx,
            ),
            payload: editor("", "", 3, window, cx),
        };
        let composer_open = draft.anchor.is_some() || !draft.feedback.is_empty();
        let composer_details =
            !draft.criteria.is_empty() || !draft.scenario.is_empty() || !draft.sources.is_empty();
        let owner = cx.entity();
        let image_previews =
            cx.new(|_| image_preview::Cache::new(&session.snapshot.repository.worktree));
        let diff_pane = cx.new(|cx| DiffPane {
            review: owner.downgrade(),
            _observe: cx.observe(&owner, |_, _, cx| cx.notify()),
            _observe_images: cx.observe(&image_previews, |_, _, cx| cx.notify()),
            #[cfg(test)]
            render_count: 0,
        });
        let commits_pane = cx.new(|cx| NavigationPane::new(&owner, false, cx));
        let files_pane = cx.new(|cx| NavigationPane::new(&owner, true, cx));
        let mut review = Self {
            composer_open,
            composer_details,
            dialog_open: false,
            collapsed_directories: HashSet::new(),
            reviewed_directories: HashSet::new(),
            confidence: draft.confidence.min(2),
            session,
            exit_code,
            store,
            preferences,
            draft,
            threads,
            pending_saves: VecDeque::new(),
            active_save: None,
            failed_saves: vec![],
            pending_finish: None,
            show_resolved_threads: false,
            expanded_resolved_threads: HashSet::new(),
            sidebar_resize: None,
            navigation_resize: None,
            top_resize: None,
            peek_open: false,
            peek_trigger_hovered: false,
            peek_overlay_hovered: false,
            peek_task: None,
            activity: cx.new(|_| crate::activity::ActivityIndicator::new()),
            editors,
            focus: cx.focus_handle(),
            files_focus: cx.focus_handle(),
            commits_focus: cx.focus_handle(),
            threads_focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            confirm_focus: cx.focus_handle(),
            files_scroll: UniformListScrollHandle::new(),
            threads_scroll: UniformListScrollHandle::new(),
            dialog_scroll: ScrollHandle::new(),
            thread_cursor: 0,
            diff_cursor: None,
            cursor_side: DiffSide::New,
            visual: false,
            show_help: false,
            command_palette: None,
            commits_scroll: ScrollHandle::new(),
            tree_cursor: None,
            commit_cursor: 0,
            tree_guides: vec![],
            subscriptions: vec![],
            diff_pane,
            image_previews,
            comparison: None,
            commits_pane,
            files_pane,
            files: vec![],
            scope_cache: Default::default(),
            context_cache: Default::default(),
            pending_scope_load: None,
            file_tree: vec![],
            file_totals: Default::default(),
            search_ranges: BTreeMap::new(),
            selection_pivot: None,
            drag_selection: None,
            pending_thread: None,
            focused_thread: None,
            rows: vec![],
            file_headers: vec![],
            list: ListState::new(0, ListAlignment::Top, px(120.)),
            horizontal_scroll: ScrollHandle::new(),
            content_width: 0.,
            scroll_end_height: px(0.),
            scope: None,
            selected_file: None,
            loading: false,
            loading_file_count: 6,
            busy: false,
            generation: 0,
            tab: 0,
            error,
            notice,
            show_search: false,
            match_case: false,
            matches: vec![],
            match_index: 0,
            confirm_cancel: false,
            navigation_filter: Default::default(),
        };
        review.focus.focus(window);
        review
            .subscriptions
            .push(cx.observe_window_appearance(window, |this, window, cx| {
                this.sync_appearance(window, cx);
            }));
        review
            .subscriptions
            .push(cx.on_focus(&review.commits_focus, window, |_, _, cx| cx.notify()));
        review
            .subscriptions
            .push(cx.on_blur(&review.commits_focus, window, |_, _, cx| cx.notify()));
        review
            .subscriptions
            .push(cx.on_focus(&review.files_focus, window, |_, _, cx| cx.notify()));
        review
            .subscriptions
            .push(cx.on_focus(&review.threads_focus, window, |_, _, cx| cx.notify()));
        review
            .subscriptions
            .push(cx.on_blur(&review.threads_focus, window, |_, _, cx| cx.notify()));
        review
            .subscriptions
            .push(cx.on_blur(&review.files_focus, window, |_, _, cx| cx.notify()));
        let inputs = [
            &review.editors.feedback,
            &review.editors.summary,
            &review.editors.task,
            &review.editors.task_criteria,
            &review.editors.criteria,
            &review.editors.scenario,
            &review.editors.sources,
            &review.editors.uncertainties,
        ];
        for input in inputs {
            review
                .subscriptions
                .push(cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.pending_finish = None;
                        this.save_draft(cx);
                        this.invalidate_composer();
                        cx.notify();
                    }
                }));
        }
        review.subscriptions.push(cx.subscribe(
            &review.editors.filter,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.navigation_filter =
                        navigation::Filter::new(&this.editors.filter.read(cx).value());
                    this.refresh_tree();
                    this.commit_cursor = this
                        .visible_commits()
                        .iter()
                        .position(|&index| {
                            this.scope.as_deref()
                                == Some(this.session.snapshot.commits[index].oid.as_str())
                        })
                        .map_or(0, |index| index + 1);
                    cx.notify();
                }
            },
        ));
        review.subscriptions.push(cx.subscribe(
            &review.editors.search,
            |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.search(cx);
                    if let Some(found) = this.matches.first() {
                        this.reveal_row(found.row);
                    }
                }
                InputEvent::PressEnter { secondary } => this.move_match(*secondary, cx),
                _ => {}
            },
        ));
        review.load_scope(None, cx);
        review
    }

    fn capture(&mut self, cx: &App) {
        self.draft.feedback = self.editors.feedback.read(cx).value().to_string();
        self.draft.summary = self.editors.summary.read(cx).value().to_string();
        self.draft.criteria = self.editors.criteria.read(cx).value().to_string();
        self.draft.scenario = self.editors.scenario.read(cx).value().to_string();
        self.draft.sources = self.editors.sources.read(cx).value().to_string();
        self.draft.context = ReviewContext {
            request: self.editors.task.read(cx).value().to_string(),
            acceptance_criteria: lines(&self.editors.task_criteria.read(cx).value()),
        };
        self.draft.coverage.uncertainties = lines(&self.editors.uncertainties.read(cx).value());
        self.draft.confidence = self.confidence;
    }

    fn save_draft(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.capture(cx);
        if (self.preferences.persist_drafts || self.session.persist_drafts) && self.store.is_some()
        {
            self.enqueue_save(SaveJob::Draft(self.draft.clone()), cx);
        }
    }

    fn enqueue_save(&mut self, job: SaveJob, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        // Keep only the newest queued snapshot, without overtaking an in-flight write.
        self.pending_saves
            .retain(|queued| !queued.same_target(&job));
        self.failed_saves
            .retain(|(failed, _)| !failed.same_target(&job));
        self.pending_saves.push_back(job);
        self.start_save(cx);
    }

    fn start_save(&mut self, cx: &mut Context<Self>) {
        if self.active_save.is_some() {
            return;
        }
        let Some(job) = self.pending_saves.pop_front() else {
            if let Some(submit) = self.pending_finish.take() {
                self.finish_when_saved(submit, cx);
            }
            return;
        };
        self.active_save = Some(job.clone());
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { job.run(store.as_ref()) })
                .await;
            let _ = this.update(cx, |this, cx| this.complete_save(result, cx));
        })
        .detach();
    }

    fn complete_save(&mut self, result: Result<Option<Thread>, String>, cx: &mut Context<Self>) {
        let job = self.active_save.take().expect("one active save");
        let thread_id = match &job {
            SaveJob::Conversation(thread) => Some(thread.id),
            _ => None,
        };
        let mut resolved_changed = false;
        match result {
            Ok(saved) => {
                self.failed_saves
                    .retain(|(failed, _)| !failed.same_target(&job));
                if let Some(saved) = saved
                    && let Some(current) = self.threads.get_mut(&saved.id)
                {
                    // An acknowledgement can arrive after another optimistic reply.
                    let resolved = current.resolved();
                    current.merge(&saved);
                    resolved_changed = resolved != current.resolved();
                }
            }
            Err(error) => {
                if !self
                    .pending_saves
                    .iter()
                    .any(|pending| pending.same_target(&job))
                {
                    self.failed_saves.push((job, error));
                }
                self.pending_finish = None;
            }
        }
        self.start_save(cx);
        if resolved_changed {
            self.rebuild(cx);
        } else {
            if let Some(id) = thread_id
                && let Some(index) = self
                    .draft
                    .findings
                    .iter()
                    .position(|finding| finding.thread_id.or(finding.id) == Some(id))
            {
                self.invalidate_thread(index);
            }
            cx.notify();
        }
    }

    fn retry_saves(&mut self, cx: &mut Context<Self>) {
        let failed = std::mem::take(&mut self.failed_saves);
        for (mut job, _) in failed {
            match &mut job {
                SaveJob::Conversation(thread) => {
                    if let Some(current) = self.threads.get(&thread.id) {
                        *thread = current.clone();
                    }
                }
                SaveJob::Draft(draft) => *draft = self.draft.clone(),
                SaveJob::ReviewMark { .. } => {}
            }
            self.enqueue_save(job, cx);
        }
        self.error = None;
        cx.notify();
    }

    fn render_save_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = Palette::new(self.preferences.color_theme());
        if let Some((_, error)) = self.failed_saves.first() {
            Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_2()
                    .bg(p.deleted_bg)
                    .text_color(p.deleted_on_soft)
                    .text_size(px(12.))
                    .child(format!("Not saved. Your messages are kept here: {error}"))
                    .child(
                        Button::new("retry-saving")
                            .debug_selector(|| "retry-saving".into())
                            .small()
                            .ghost()
                            .label("Retry saving")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_saves(cx))),
                    )
                    .into_any_element(),
            )
        } else {
            None
        }
    }

    fn save_preferences(&mut self) {
        if let Some(store) = &self.store
            && let Err(error) = store.save_preferences(&self.preferences)
        {
            self.error = Some(format!("Could not save preferences: {error}"));
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        if self.file_tree.is_empty() && !self.files.is_empty() {
            self.refresh_tree();
        }
        let locations: Vec<_> = (0..self.draft.findings.len())
            .map(|index| self.finding_location(index))
            .collect();
        let cursor_row = self.diff_cursor.and_then(|row| self.rows.get(row).cloned());
        let rows = model::review_rows(
            &self.files,
            self.preferences.split,
            &self.draft,
            self.composer_open,
            self.scope.as_deref(),
            &locations,
        );
        let prefix = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(old, new)| old == new)
            .count();
        let suffix = self.rows[prefix..]
            .iter()
            .rev()
            .zip(rows[prefix..].iter().rev())
            .take_while(|(old, new)| old == new)
            .count();
        if prefix + suffix < self.rows.len().max(rows.len()) {
            self.list.splice(
                prefix..self.rows.len() - suffix,
                rows.len() - prefix - suffix,
            );
        }
        self.rows = rows;
        self.restore_diff_cursor(cursor_row);
        self.file_headers = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(row, entry)| match entry {
                DiffRow::File(file) => Some((row, *file)),
                _ => None,
            })
            .collect();
        let longest_line = self
            .files
            .iter()
            .filter(|file| file.expanded)
            .map(|file| file.presentation.max_columns)
            .max()
            .unwrap_or(0);
        self.content_width =
            (longest_line as f32 * 7.5 + 120.) * if self.preferences.split { 2. } else { 1. };
        self.search(cx);
        cx.notify();
    }

    fn load_scope(&mut self, scope: Option<String>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(cancelled) = self.pending_scope_load.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
        let previous_file_count = self.files.len();
        if !self.loading {
            self.scope_cache
                .insert(self.scope.clone(), std::mem::take(&mut self.files));
        }
        if self.pending_thread.is_some_and(|id| {
            self.draft
                .findings
                .iter()
                .find(|finding| finding.id == Some(id))
                .and_then(|finding| finding.anchor.as_ref())
                .is_some_and(|anchor| anchor.commit_oid != scope)
        }) {
            self.pending_thread = None;
        }
        self.scope = scope.clone();
        self.commit_cursor = self
            .visible_commits()
            .iter()
            .position(|&index| {
                self.scope.as_deref() == Some(self.session.snapshot.commits[index].oid.as_str())
            })
            .map_or(0, |index| index + 1);
        self.loading = true;
        self.generation += 1;
        self.selected_file = None;
        self.loading_file_count = previous_file_count.clamp(4, 10);
        self.files.clear();
        self.file_tree.clear();
        self.tree_cursor = None;
        self.tree_guides.clear();
        self.file_totals = Default::default();
        self.selection_pivot = None;
        self.drag_selection = None;
        self.rows.clear();
        self.list.reset(0);
        self.refresh_command_palette(cx);
        if let Some(files) = self.scope_cache.take(scope.as_deref()) {
            self.install_scope_files(files, cx);
            cx.notify();
            return;
        }
        let generation = self.generation;
        let session = self.session.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.pending_scope_load = Some(cancelled.clone());
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    if cancelled.load(Ordering::Relaxed) {
                        return None;
                    }
                    let files = session::get_scope_diff(
                        &session,
                        DiffScopeRequest {
                            commit_oid: scope.clone(),
                        },
                    );
                    if cancelled.load(Ordering::Relaxed) {
                        return None;
                    }
                    Some(files.and_then(|files| {
                        let (base, head) =
                            session::revisions_for_scope(&session, scope.as_deref())?;
                        let mut files = model::prepare_files(files);
                        for file in &mut files {
                            file.image =
                                image_preview::Sources::new(&file.diff.file.file, &base, &head);
                        }
                        Ok(files)
                    }))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.pending_scope_load = None;
                this.loading = false;
                match loaded {
                    Some(Ok(files)) => {
                        this.install_scope_files(files, cx);
                    }
                    Some(Err(error)) => this.error = Some(error),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_scope_files(&mut self, files: Vec<FileView>, cx: &mut Context<Self>) {
        self.loading = false;
        self.files = files;
        self.refresh_tree();
        self.restore_marks();
        self.collapse_reviewed_files();
        self.rebuild(cx);
        if self.pending_thread.is_some() {
            self.reveal_pending_thread(cx);
        } else if !self.files.is_empty() {
            let target = self
                .draft
                .anchor
                .as_ref()
                .and_then(|anchor| {
                    self.files
                        .iter()
                        .position(|file| file.diff.file.file.path == anchor.path)
                })
                .unwrap_or(0);
            if self.is_reviewed(target) {
                self.selected_file = Some(target);
            } else {
                self.select_file(target, false, cx);
            }
            if self.composer_open {
                self.reveal_composer();
            }
        }
        self.refresh_command_palette(cx);
    }

    fn restore_marks(&mut self) {
        let current: HashSet<_> = self
            .files
            .iter()
            .map(|file| {
                (
                    file.diff.file.file.path.clone(),
                    file.diff.file.revision_oid.clone(),
                )
            })
            .collect();
        let scope = self.scope.as_deref();
        self.draft.coverage.viewed_files.retain(|entry| {
            entry.commit_oid.as_ref().map(|oid| oid.as_str()) != scope
                || current.contains(&(entry.path.clone(), entry.revision_oid.clone()))
        });
        self.draft.coverage.reviewed_files.retain(|entry| {
            entry.commit_oid.as_ref().map(|oid| oid.as_str()) != scope
                || current.contains(&(entry.path.clone(), entry.revision_oid.clone()))
        });
        if let Some(store) = &self.store {
            for file in &self.files {
                let pending = self
                    .failed_saves
                    .iter()
                    .map(|(job, _)| job)
                    .chain(self.active_save.iter())
                    .chain(self.pending_saves.iter())
                    .filter_map(|job| match job {
                        SaveJob::ReviewMark {
                            file: changed,
                            scope: changed_scope,
                            reviewed,
                        } if changed.file == file.diff.file.file
                            && changed.revision_oid == file.diff.file.revision_oid
                            && changed_scope.as_deref() == scope =>
                        {
                            Some(*reviewed)
                        }
                        _ => None,
                    })
                    .next_back();
                match pending
                    .map(Ok)
                    .unwrap_or_else(|| store.reviewed(&file.diff.file, scope))
                {
                    Ok(reviewed) => {
                        let entry = model::coverage_file(&file.diff.file, scope);
                        model::set_coverage(
                            &mut self.draft.coverage.reviewed_files,
                            entry.clone(),
                            reviewed,
                        );
                        if reviewed {
                            model::set_coverage(&mut self.draft.coverage.viewed_files, entry, true);
                        }
                    }
                    Err(error) => {
                        self.error = Some(format!("Could not load review marks: {error}"))
                    }
                }
            }
        }
    }

    fn collapse_reviewed_files(&mut self) {
        for index in 0..self.files.len() {
            if self.is_reviewed(index) {
                self.files[index].expanded = false;
            }
        }
        self.refresh_reviewed_directories();
    }

    fn is_reviewed(&self, file: usize) -> bool {
        let entry = model::coverage_file(&self.files[file].diff.file, self.scope.as_deref());
        self.draft.coverage.reviewed_files.contains(&entry)
    }

    fn select_file(&mut self, index: usize, scroll: bool, cx: &mut Context<Self>) {
        if scroll && self.preferences.pane_layout == PaneLayout::Navigation {
            self.set_layout(PaneLayout::Both, cx);
        }
        if self.files.get(index).is_none() {
            return;
        }
        self.select_header(index);
        if !self.files[index].expanded {
            self.files[index].expanded = true;
            self.rebuild(cx);
        }
        let entry = model::coverage_file(&self.files[index].diff.file, self.scope.as_deref());
        model::set_coverage(&mut self.draft.coverage.viewed_files, entry, true);
        if scroll
            && let Some(row) = self
                .rows
                .iter()
                .position(|row| matches!(row, DiffRow::File(file) if *file == index))
        {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            self.horizontal_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.save_draft(cx);
        cx.notify();
    }

    fn remaining_files(&self) -> Vec<usize> {
        let scope_matches = self.filter_matches_scope();
        self.files
            .iter()
            .enumerate()
            .filter_map(|(index, file)| {
                (!self.is_reviewed(index)
                    && (scope_matches
                        || self.navigation_filter.matches(&[&file.diff.file.file.path])))
                .then_some(index)
            })
            .collect()
    }

    fn next_unreviewed(&mut self, previous: bool, cx: &mut Context<Self>) {
        if self.loading || self.busy {
            return;
        }
        let remaining = self.remaining_files();
        let next = if previous {
            remaining
                .iter()
                .rev()
                .find(|&&index| self.selected_file.is_none_or(|selected| index < selected))
                .or_else(|| remaining.last())
        } else {
            remaining
                .iter()
                .find(|&&index| self.selected_file.is_none_or(|selected| index > selected))
                .or_else(|| remaining.first())
        };
        if let Some(&index) = next {
            let path = &self.files[index].diff.file.file.path;
            self.collapsed_directories
                .retain(|directory| !path.starts_with(&format!("{directory}/")));
            self.refresh_tree();
            self.select_file(index, true, cx);
        } else {
            self.notice = Some(if self.navigation_filter.is_empty() {
                "All files in this scope are reviewed.".into()
            } else {
                "No unreviewed files match the current filter.".into()
            });
            cx.notify();
        }
    }

    fn pin_file(&mut self, file: usize, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let Some(file) = self.files.get(file) else {
            return;
        };
        let review = cx.entity();
        self.comparison = Some(cx.new(|cx| {
            ComparisonPane::new(
                &review,
                &self.image_previews,
                file,
                self.scope.clone(),
                self.preferences.wrap,
                cx,
            )
        }));
        cx.notify();
    }

    fn select_header(&mut self, index: usize) {
        self.selected_file = Some(index);
        self.tree_cursor = self.file_tree.iter().position(
            |row| matches!(row, model::TreeRow::File { index: file, .. } if *file == index),
        );
        if let Some(row) = self.tree_cursor {
            self.files_scroll
                .scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    fn toggle_reviewed(&mut self, index: usize, cx: &mut Context<Self>) {
        let reviewed = !self.is_reviewed(index);
        self.set_reviewed(index, reviewed, cx);
        let expanded = !reviewed;
        if self.files[index].expanded != expanded {
            self.files[index].expanded = expanded;
            self.rebuild(cx);
        }
        self.save_draft(cx);
        cx.notify();
    }

    fn toggle_fold(&mut self, file: usize, cx: &mut Context<Self>) {
        self.select_header(file);
        self.files[file].expanded = !self.files[file].expanded;
        self.rebuild(cx);
    }

    fn set_reviewed(&mut self, index: usize, reviewed: bool, cx: &mut Context<Self>) {
        let file = &self.files[index].diff.file;
        let entry = model::coverage_file(file, self.scope.as_deref());
        model::set_coverage(
            &mut self.draft.coverage.reviewed_files,
            entry.clone(),
            reviewed,
        );
        if reviewed {
            model::set_coverage(&mut self.draft.coverage.viewed_files, entry, true);
        }
        if self.store.is_some() {
            self.enqueue_save(
                SaveJob::ReviewMark {
                    file: file.clone(),
                    scope: self.scope.clone(),
                    reviewed,
                },
                cx,
            );
        }
        self.refresh_reviewed_directories();
    }

    fn refresh_reviewed_directories(&mut self) {
        let reviewed_files: HashSet<_> = self
            .draft
            .coverage
            .reviewed_files
            .iter()
            .filter(|entry| {
                entry.commit_oid.as_ref().map(|oid| oid.as_str()) == self.scope.as_deref()
            })
            .map(|entry| (entry.path.as_str(), entry.revision_oid.as_str()))
            .collect();
        let mut directories = BTreeMap::new();
        for file in &self.files {
            let path = &file.diff.file.file.path;
            let reviewed =
                reviewed_files.contains(&(path.as_str(), file.diff.file.revision_oid.as_str()));
            for (separator, _) in path.match_indices('/') {
                let complete = directories
                    .entry(path[..separator].to_owned())
                    .or_insert(true);
                *complete &= reviewed;
            }
        }
        let reviewed: HashSet<_> = directories
            .into_iter()
            .filter_map(|(path, complete)| complete.then_some(path))
            .collect();
        for path in reviewed.difference(&self.reviewed_directories) {
            self.collapsed_directories.insert(path.clone());
        }
        for path in self.reviewed_directories.difference(&reviewed) {
            self.collapsed_directories.remove(path);
        }
        self.reviewed_directories = reviewed;
        self.refresh_tree();
    }

    fn go_to_thread(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_code_visible(cx);
        let finding = &self.draft.findings[index];
        let Some(id) = finding.id else {
            self.error = Some("This feedback has no thread ID.".into());
            cx.notify();
            return;
        };
        let location = self.finding_location(index);
        let scope = location
            .as_ref()
            .and_then(|anchor| anchor.commit_oid.clone());
        let anchored = location.is_some();
        self.dialog_open = false;
        self.pending_thread = Some(id);
        self.focus.focus(window);
        if anchored && scope != self.scope {
            self.load_scope(scope, cx);
        } else {
            self.reveal_pending_thread(cx);
        }
        cx.notify();
    }

    fn reveal_pending_thread(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.pending_thread else {
            return;
        };
        let Some(index) = self
            .draft
            .findings
            .iter()
            .position(|finding| finding.id == Some(id))
        else {
            self.pending_thread = None;
            return;
        };
        if let Some(anchor) = self.finding_location(index) {
            let path = anchor.path.clone();
            if let Some(file) = model::thread_file(&self.files, &path) {
                self.files[file].expanded = true;
                self.collapsed_directories
                    .retain(|directory| !path.starts_with(&format!("{directory}/")));
                self.refresh_tree();
                self.select_file(file, false, cx);
            }
        }
        self.rebuild(cx);
        let target = self.rows.iter().position(|row| match row {
            DiffRow::Finding(index) => self.draft.findings[*index].id == Some(id),
            DiffRow::Composer => self.composer_open && self.draft.editing_id == Some(id),
            _ => false,
        });
        if let Some(item_ix) = target {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: if self.draft.findings[index].anchor.is_some() {
                    px(-(FILE_HEADER_HEIGHT + PINNED_HEADER_INSET))
                } else {
                    px(0.)
                },
            });
            self.focused_thread = Some(id);
        } else {
            self.error =
                Some("This feedback's original anchor is not present in the selected diff.".into());
        }
        self.pending_thread = None;
        cx.notify();
    }

    fn begin_line_selection(
        &mut self,
        location: (usize, usize, DiffSide, u32),
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        if self.draft.replying_id.is_some() {
            if !self.editors.feedback.read(cx).value().trim().is_empty() {
                self.error =
                    Some("Save or cancel your reply before selecting another section.".into());
                cx.notify();
                return;
            }
            self.draft.replying_id = None;
        }
        let compatible = self.selection_pivot.is_some_and(|(file, hunk, side, _)| {
            (file, hunk, side) == (location.0, location.1, location.2)
        });
        if !extend || !compatible {
            self.selection_pivot = Some(location);
        }
        self.drag_selection = self.selection_pivot;
        self.extend_line_selection(location, cx);
    }

    fn extend_line_selection(
        &mut self,
        location: (usize, usize, DiffSide, u32),
        cx: &mut Context<Self>,
    ) {
        let Some((file, hunk, side, pivot)) = self.drag_selection else {
            return;
        };
        if (file, hunk, side) != (location.0, location.1, location.2) {
            return;
        }
        let start_line = pivot.min(location.3);
        let end_line = pivot.max(location.3);
        if self.draft.anchor.as_ref().is_some_and(|anchor| {
            anchor.start_line == start_line
                && anchor.end_line == end_line
                && anchor.path == self.files[file].diff.file.file.path
                && anchor.hunk_header == self.files[file].diff.patch.hunks[hunk].header
                && anchor.side == side
                && anchor.commit_oid == self.scope
        }) {
            return;
        }
        self.draft.anchor = Some(DraftAnchor {
            path: self.files[file].diff.file.file.path.clone(),
            side,
            start_line,
            end_line,
            hunk_header: self.files[file].diff.patch.hunks[hunk].header.clone(),
            commit_oid: self.scope.clone(),
        });
        self.selected_file = Some(file);
        cx.notify();
    }

    fn finish_line_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag_selection.take().is_none() {
            return;
        }
        self.visual = false;
        self.composer_open = true;
        self.dialog_open = false;
        self.rebuild(cx);
        self.reveal_composer();
        self.focus_feedback(window, cx);
        self.save_draft(cx);
        cx.notify();
    }

    fn expand_context(&mut self, file: usize, hunk: usize, above: bool, cx: &mut Context<Self>) {
        let chunk = self.files[file].context.entry((hunk, above)).or_default();
        if chunk.loading {
            return;
        }
        chunk.loading = true;
        let request = FileContextRequest {
            path: self.files[file].diff.file.file.path.clone(),
            commit_oid: self.scope.clone(),
            hunk_index: hunk,
            direction: if above {
                ContextDirection::Above
            } else {
                ContextDirection::Below
            },
            offset: self.files[file].context[&(hunk, above)].lines.len() as u32,
            count: 20,
        };
        let generation = self.generation;
        let session = self.session.clone();
        let diff = self.files[file].diff.clone();
        let context_cache = self.context_cache.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let path = request.path.clone();
                    context_cache
                        .expand(&session, &diff, &request)
                        .map(|response| {
                            let mut highlights = BTreeMap::new();
                            syntax::highlight_lines(&path, &response.lines, &mut highlights);
                            (response, highlights)
                        })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                if let Ok((response, highlights)) = &loaded {
                    this.files[file]
                        .presentation
                        .extend_context(&response.lines, highlights);
                }
                let chunk = this.files[file].context.get_mut(&(hunk, above)).unwrap();
                chunk.loading = false;
                match loaded {
                    Ok((response, highlights)) => {
                        chunk.total = Some(response.total_available);
                        if above {
                            let mut lines = response.lines;
                            lines.append(&mut chunk.lines);
                            chunk.lines = lines;
                        } else {
                            chunk.lines.extend(response.lines);
                        }
                        this.files[file].highlights.extend(highlights);
                    }
                    Err(error) => this.error = Some(error),
                }
                this.rebuild(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.matches.clear();
        self.search_ranges.clear();
        self.match_index = 0;
        let needle = self.editors.search.read(cx).value().to_string();
        if needle.is_empty() {
            cx.notify();
            return;
        }
        let query = LiteralSearch::new(&needle, self.match_case);
        for (row_index, row) in self.rows.iter().enumerate() {
            if let DiffRow::Code { old, new, .. } = row {
                let cells = [
                    (
                        DiffSide::Old,
                        old.as_ref()
                            .filter(|_| self.preferences.split || new.is_none()),
                    ),
                    (DiffSide::New, new.as_ref()),
                ];
                for (side, line) in cells {
                    if let Some(line) = line {
                        for range in query.display_ranges(&line.content) {
                            self.search_ranges
                                .entry((row_index, side == DiffSide::Old))
                                .or_default()
                                .push((self.matches.len(), range.clone()));
                            self.matches.push(SearchMatch { row: row_index });
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    fn move_match(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        self.match_index = if backwards {
            (self.match_index + self.matches.len() - 1) % self.matches.len()
        } else {
            (self.match_index + 1) % self.matches.len()
        };
        self.reveal_row(self.matches[self.match_index].row);
        cx.notify();
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_code_visible(cx);
        self.show_search = true;
        self.editors.search.read(cx).focus_handle(cx).focus(window);
        cx.notify();
    }

    fn add_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.capture(cx);
        if self.draft.feedback.trim().is_empty() {
            self.error = Some("Enter feedback before adding a finding.".into());
            cx.notify();
            return;
        }
        if let Some(id) = self.draft.replying_id {
            let Some(index) = self
                .draft
                .findings
                .iter()
                .position(|finding| finding.id == Some(id))
            else {
                return;
            };
            let Some(mut thread) = self.conversation(index).cloned() else {
                return;
            };
            if thread.resolved() {
                self.error = Some("This thread is resolved. Reopen it before replying.".into());
                cx.notify();
                return;
            }
            thread.reply(self.draft.feedback.trim().into());
            self.save_conversation(thread, cx);
            self.cancel_prompt(window, cx);
            return;
        }
        let observation = self.draft.feedback.trim().to_owned();
        let title = observation
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("Review finding")
            .chars()
            .take(96)
            .collect();
        let evidence = if self.draft.scenario.trim().is_empty()
            && self.draft.sources.trim().is_empty()
            && self.confidence == 0
        {
            None
        } else {
            Some(FindingEvidence {
                confidence: CONFIDENCES[self.confidence],
                failure_scenario: self.draft.scenario.trim().into(),
                sources: lines(&self.draft.sources),
            })
        };
        let mut finding = DraftFinding {
            id: self.draft.editing_id.or_else(|| Some(Uuid::now_v7())),
            thread_id: None,
            conversation: vec![],
            intent: FindingIntent::Feedback,
            category: FindingCategory::Other,
            title,
            requested_change: observation.clone(),
            observation,
            anchor: self.draft.anchor.clone(),
            acceptance_criteria: lines(&self.draft.criteria),
            evidence,
        };
        // Validate fields here; final submission verifies anchors against Git in the background.
        let mut fields = finding.clone();
        fields.anchor = None;
        let findings = session::build_findings(&self.session, vec![fields])
            .expect("unanchored finding construction performs no I/O");
        let issues =
            session::build_result(&self.session, Decision::Submit, None, findings).validate();
        if !issues.is_empty() {
            self.error = Some(session::validation_message(issues));
            cx.notify();
            return;
        }
        if let Some(anchor) = &finding.anchor
            && anchor.commit_oid == self.scope
            && let Some(index) = self
                .files
                .iter()
                .position(|file| file.diff.file.file.path == anchor.path)
        {
            self.set_reviewed(index, false, cx);
        }
        let thread = Thread::new(
            finding.clone(),
            self.session.snapshot.range.tip_oid.as_str().into(),
        );
        finding.thread_id = Some(thread.id);
        self.save_conversation(thread, cx);
        if let Some(index) = self
            .draft
            .findings
            .iter()
            .position(|saved| saved.id == finding.id)
        {
            self.draft.findings[index] = finding;
        } else {
            self.draft.findings.push(finding);
        }
        self.draft.editing_id = None;
        self.draft.replying_id = None;
        self.draft.anchor = None;
        self.composer_open = false;
        self.selection_pivot = None;
        self.drag_selection = None;
        for input in [
            &self.editors.feedback,
            &self.editors.criteria,
            &self.editors.scenario,
            &self.editors.sources,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.error = None;
        self.save_draft(cx);
        self.rebuild(cx);
    }

    fn finding_location(&self, index: usize) -> Option<DraftAnchor> {
        // A stale anchor is unsuitable for submission, but still locates its conversation.
        if let Some(anchor) = &self.draft.findings[index].anchor {
            return Some(anchor.clone());
        }
        let mut anchor = self.conversation(index)?.finding.anchor.clone()?;
        if anchor.commit_oid.as_ref().is_some_and(|oid| {
            !self
                .session
                .snapshot
                .commits
                .iter()
                .any(|commit| commit.oid.as_str() == oid)
        }) {
            anchor.commit_oid = None;
        }
        Some(anchor)
    }

    fn conversation(&self, index: usize) -> Option<&Thread> {
        let finding = &self.draft.findings[index];
        finding
            .thread_id
            .or(finding.id)
            .and_then(|id| self.threads.get(&id))
    }

    fn save_conversation(&mut self, thread: Thread, cx: &mut Context<Self>) {
        self.threads.insert(thread.id, thread.clone());
        self.enqueue_save(SaveJob::Conversation(thread), cx);
    }

    fn thread_resolved(&self, index: usize) -> bool {
        self.conversation(index).is_some_and(Thread::resolved)
    }

    fn open_thread_count(&self) -> usize {
        (0..self.draft.findings.len())
            .filter(|index| !self.thread_resolved(*index))
            .count()
    }

    fn resolve_thread(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.draft.replying_id == self.draft.findings[index].id {
            if !self.editors.feedback.read(cx).value().trim().is_empty() {
                self.error = Some("Save or cancel your reply before resolving this thread.".into());
                cx.notify();
                return;
            }
            self.composer_open = false;
            self.draft.replying_id = None;
            self.draft.anchor = None;
        }
        let mut thread = self.conversation(index).cloned().unwrap_or_else(|| {
            Thread::new(
                self.draft.findings[index].clone(),
                self.session.snapshot.range.tip_oid.as_str().into(),
            )
        });
        thread.set_resolved(!thread.resolved());
        let id = thread.id;
        self.save_conversation(thread, cx);
        self.expanded_resolved_threads.remove(&id);
        self.invalidate_thread(index);
        self.rebuild(cx);
    }

    fn invalidate_thread(&self, index: usize) {
        if let Some(row) = self
            .rows
            .iter()
            .position(|row| matches!(row, DiffRow::Finding(found) if *found == index))
        {
            self.list.splice(row..row + 1, 1);
        }
    }

    fn request(&mut self, cx: &App) -> FinalizeRequest {
        self.capture(cx);
        FinalizeRequest {
            summary: Some(self.draft.summary.clone()),
            findings: self
                .draft
                .findings
                .iter()
                .enumerate()
                .filter_map(|(index, finding)| match self.conversation(index) {
                    Some(thread) if thread.resolved() => None,
                    Some(thread) => Some(thread.payload(finding.clone())),
                    None => Some(finding.clone()),
                })
                .collect(),
            context: Some(self.draft.context.clone()),
            coverage: Some(self.draft.coverage.clone()),
        }
    }

    fn finish(&mut self, submit: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.capture(cx);
        if submit && !self.draft.feedback.trim().is_empty() {
            self.error =
                Some("Add your draft feedback as a finding, or clear it before submitting.".into());
            cx.notify();
            return;
        }
        self.save_draft(cx);
        self.finish_when_saved(submit, cx);
    }

    fn finish_when_saved(&mut self, submit: bool, cx: &mut Context<Self>) {
        if !self.failed_saves.is_empty() {
            self.error = Some("Your messages remain visible but could not be saved. Retry saving before closing this review.".into());
            cx.notify();
            return;
        }
        if self.active_save.is_some() || !self.pending_saves.is_empty() {
            self.pending_finish = Some(submit);
            cx.notify();
            return;
        }
        self.capture(cx);
        if submit && !self.draft.feedback.trim().is_empty() {
            self.error = Some("Add or clear your draft feedback before submitting.".into());
            cx.notify();
            return;
        }
        let request = self.request(cx);
        let session = self.session.clone();
        let store = self.store.clone();
        self.busy = true;
        self.confirm_cancel = false;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let result = if submit {
                        session::submission_result(&session, request)?
                    } else {
                        session::build_result(&session, Decision::Cancel, None, vec![])
                    };
                    let issues = result.validate();
                    if !issues.is_empty() {
                        return Err(session::validation_message(issues));
                    }
                    session::persist_result(&session, &result)
                        .map_err(|error| error.to_string())?;
                    if submit
                        && let Some(store) = store
                        && let Err(error) = store.clear_draft()
                    {
                        eprintln!("pecker: could not clear submitted draft: {error}");
                    }
                    Ok(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        this.session.completed.store(true, Ordering::SeqCst);
                        this.exit_code
                            .store(if submit { 0 } else { 2 }, Ordering::SeqCst);
                        cx.quit();
                    }
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn request_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.close_command_palette(window, cx);
        self.save_draft(cx);
        if !self.draft.findings.is_empty()
            || !self.draft.feedback.trim().is_empty()
            || !self.draft.summary.trim().is_empty()
        {
            self.confirm_cancel = true;
            self.confirm_focus.focus(window);
            cx.notify();
        } else {
            self.finish(false, cx);
        }
    }

    fn change_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.preferences.appearance() {
            Appearance::System => Appearance::Nord,
            Appearance::Nord => Appearance::Ayu,
            Appearance::Ayu => Appearance::Light,
            Appearance::Light => Appearance::System,
        };
        self.set_appearance(next, window, cx);
    }

    fn set_layout(&mut self, layout: PaneLayout, cx: &mut Context<Self>) {
        self.peek_task = None;
        self.peek_open = false;
        self.peek_trigger_hovered = false;
        self.peek_overlay_hovered = false;
        self.sidebar_resize = None;
        self.navigation_resize = None;
        self.top_resize = None;
        if self.preferences.pane_layout != layout {
            self.preferences.pane_layout = layout;
            self.save_preferences();
        }
        cx.notify();
    }

    fn ensure_code_visible(&mut self, cx: &mut Context<Self>) {
        if self.preferences.pane_layout == PaneLayout::Navigation {
            self.set_layout(PaneLayout::Both, cx);
        }
        if self.peek_open {
            self.peek_open = false;
            self.peek_trigger_hovered = false;
            self.peek_overlay_hovered = false;
            self.peek_task = None;
            cx.notify();
        }
    }

    fn peek_navigation(
        &mut self,
        overlay: bool,
        hovered: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if overlay {
            self.peek_overlay_hovered = hovered;
        } else {
            self.peek_trigger_hovered = hovered;
        }
        let hovered = self.peek_trigger_hovered || self.peek_overlay_hovered;
        self.peek_task = None;
        if self.preferences.pane_layout != PaneLayout::Code {
            return;
        }
        if hovered && self.peek_open {
            return;
        }
        self.peek_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.peek_task = None;
                if this.preferences.pane_layout == PaneLayout::Code
                    && !this.dialog_open
                    && !this.confirm_cancel
                {
                    this.peek_open = hovered;
                    if !hovered
                        && (this.files_focus.is_focused(window)
                            || this.commits_focus.is_focused(window))
                    {
                        this.focus.focus(window);
                    }
                    cx.notify();
                }
            });
        }));
    }

    fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preferences.appearance = Some(appearance);
        self.preferences.light = appearance.is_light(system_is_light(window));
        apply_theme(&self.preferences, window, cx);
        self.save_preferences();
        cx.notify();
    }

    fn sync_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let light = self
            .preferences
            .appearance()
            .is_light(system_is_light(window));
        if light != self.preferences.light {
            self.preferences.light = light;
            apply_theme(&self.preferences, window, cx);
            cx.notify();
        }
    }
    fn change_split(&mut self, cx: &mut Context<Self>) {
        self.preferences.split = !self.preferences.split;
        self.save_preferences();
        self.rebuild(cx);
        self.list.reset(self.rows.len());
    }
    fn change_wrap(&mut self, cx: &mut Context<Self>) {
        self.preferences.wrap = !self.preferences.wrap;
        self.save_preferences();
        self.rebuild(cx);
        self.list.reset(self.rows.len());
    }

    fn change_word_highlights(&mut self, cx: &mut Context<Self>) {
        self.preferences.word_highlights = !self.preferences.word_highlights;
        self.save_preferences();
        cx.notify();
    }

    fn set_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = index;
        self.dialog_open = true;
        self.dialog_focus.focus(window);
        if index == 2 {
            let request = self.request(cx);
            let payload = match session::submission_result(&self.session, request) {
                Ok(result) => serde_json::to_string_pretty(&result).unwrap(),
                Err(error) => format!("Review cannot be submitted yet:\n{error}"),
            };
            self.editors
                .payload
                .update(cx, |input, cx| input.set_value(payload, window, cx));
        }
        cx.notify();
    }
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
fn literal_matches(haystack: &str, needle: &str, match_case: bool) -> Vec<std::ops::Range<usize>> {
    LiteralSearch::new(needle, match_case).find(haystack)
}

fn status(status: ChangeStatus) -> &'static str {
    match status {
        ChangeStatus::Added => "A",
        ChangeStatus::Modified => "M",
        ChangeStatus::Deleted => "D",
        ChangeStatus::Renamed => "R",
        ChangeStatus::Copied => "C",
        ChangeStatus::TypeChanged => "T",
        ChangeStatus::Unmerged => "U",
        ChangeStatus::Unknown => "?",
    }
}
fn short(oid: &str) -> &str {
    &oid[..oid.len().min(8)]
}
fn field(label: &'static str, input: &Entity<InputState>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_size(px(11.)).child(label))
        .child(Input::new(input).small())
}

impl Review {
    fn open_in_zed(&mut self, file: usize, cx: &mut Context<Self>) {
        let path = Path::new(&self.session.snapshot.repository.worktree)
            .join(&self.files[file].diff.file.file.path);
        match url::Url::from_file_path(&path) {
            Ok(url) => cx.open_url(&format!("zed://file{}", url.path())),
            Err(()) => {
                self.error = Some(format!("Could not open {} in Zed", path.display()));
                cx.notify();
            }
        }
    }

    fn render_file_header(
        &self,
        file: usize,
        sticky: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = Palette::new(self.preferences.color_theme());
        let view = &self.files[file];
        let path = Path::new(&view.diff.file.file.path);
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&view.diff.file.file.path)
            .to_owned();
        let parent = path
            .parent()
            .and_then(|path| path.to_str())
            .unwrap_or("")
            .to_owned();
        let actions = cx.entity().downgrade();
        let reviewed = self.is_reviewed(file);
        let expanded = view.expanded;
        let copy_path = view.diff.file.file.path.clone();
        div()
            .id((
                if sticky {
                    "sticky-header"
                } else {
                    "diff-header"
                },
                file,
            ))
            .debug_selector(move || {
                format!(
                    "{}-{file}",
                    if sticky {
                        "sticky-file-header"
                    } else {
                        "diff-file-header"
                    }
                )
            })
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .h(px(FILE_HEADER_HEIGHT))
            .pl(px(10.))
            .pr(px(8.))
            .bg(if self.selected_file == Some(file) {
                p.background.blend(p.text.opacity(0.1))
            } else {
                p.background
            })
            .border_1()
            .border_color(p.border)
            .rounded_t(px(6.))
            .when(!view.expanded, |header| header.rounded_b(px(6.)))
            .child(
                div()
                    .id(("select-file", file))
                    .h_full()
                    .debug_selector(move || {
                        format!(
                            "{}-file-select-{file}",
                            if sticky { "sticky" } else { "diff" }
                        )
                    })
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_header(file);
                        this.focus.focus(window);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id(("fold-file", file))
                            .debug_selector(move || {
                                format!(
                                    "{}-file-toggle-{file}",
                                    if sticky { "sticky" } else { "diff" }
                                )
                            })
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .ml(px(-10.))
                            .pl(px(10.))
                            .pr(px(4.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.focus.focus(window);
                                this.toggle_fold(file, cx);
                            }))
                            .child(
                                Icon::new(if view.expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size_3()
                                .text_color(p.muted),
                            ),
                    )
                    .child(crate::file_icons::file_icon(&view.diff.file.file.path))
                    .child(
                        div()
                            .text_size(px(13.))
                            .flex_shrink_0()
                            .child(ui::matched(&name, &self.navigation_filter)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(p.muted)
                            .child(ui::folder_label(&parent, &self.navigation_filter)),
                    ),
            )
            .child(render_header_stats(view.presentation.stats, p))
            .child(
                div()
                    .w(px(1.))
                    .h(px(20.))
                    .mx(px(2.))
                    .flex_shrink_0()
                    .bg(p.border_subtle),
            )
            .child(
                Button::new(("open-in-zed", file))
                    .debug_selector(move || {
                        format!("{}open-in-zed-{file}", if sticky { "sticky-" } else { "" })
                    })
                    .ghost()
                    .small()
                    .icon(IconName::ExternalLink)
                    .label("Zed")
                    .text_color(p.muted)
                    .disabled(view.diff.file.file.status == ChangeStatus::Deleted)
                    .tooltip(if view.diff.file.file.status == ChangeStatus::Deleted {
                        "Deleted files have no working-tree file to open"
                    } else {
                        "Open working-tree file in Zed"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.open_in_zed(file, cx))),
            )
            .child(
                Button::new(("header-reviewed", file))
                    .debug_selector(move || {
                        format!(
                            "{}mark-reviewed-{file}",
                            if sticky { "sticky-" } else { "" }
                        )
                    })
                    .ghost()
                    .small()
                    .size(px(24.))
                    .icon(if reviewed {
                        IconName::CircleCheck
                    } else {
                        IconName::Check
                    })
                    .text_color(if reviewed { p.added_mark } else { p.muted })
                    .tooltip(if reviewed {
                        "Mark unreviewed (F8)"
                    } else {
                        "Mark reviewed (F8)"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_reviewed(file, cx))),
            )
            .child(
                Button::new(("file-more", file))
                    .small()
                    .ghost()
                    .size(px(24.))
                    .debug_selector(move || {
                        format!("{}file-menu-{file}", if sticky { "sticky-" } else { "" })
                    })
                    .icon(IconName::Ellipsis)
                    .tooltip("File actions")
                    .dropdown_menu(move |menu, _, _| {
                        let review = actions.clone();
                        let fold = actions.clone();
                        let pin = actions.clone();
                        let copy_path = copy_path.clone();
                        menu.item(
                            PopupMenuItem::new(if reviewed {
                                "Mark unreviewed"
                            } else {
                                "Mark reviewed"
                            })
                            .icon(IconName::Check)
                            .on_click(move |_, _, cx| {
                                review
                                    .update(cx, |this, cx| this.toggle_reviewed(file, cx))
                                    .ok();
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Copy file path")
                                .icon(IconName::Copy)
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_path.clone(),
                                    ))
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Pin for comparison").on_click(move |_, _, cx| {
                                pin.update(cx, |this, cx| this.pin_file(file, cx)).ok();
                            }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new(if expanded {
                                "Collapse file"
                            } else {
                                "Expand file"
                            })
                            .icon(if expanded {
                                IconName::ChevronUp
                            } else {
                                IconName::ChevronDown
                            })
                            .on_click(move |_, _, cx| {
                                fold.update(cx, |this, cx| {
                                    this.toggle_fold(file, cx);
                                })
                                .ok();
                            }),
                        )
                    }),
            )
    }

    fn render_diff_row(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(index).cloned() else {
            return div().into_any_element();
        };
        let p = Palette::new(self.preferences.color_theme());
        let body = match row {
            DiffRow::File(file) => {
                let view = &self.files[file];
                let header = self.render_file_header(file, false, cx);
                return div()
                    .px(px(12.))
                    .pt(px(12.))
                    .when(!view.expanded, |card| card.pb_3())
                    .child(header)
                    .into_any_element();
            }
            DiffRow::FileEnd => {
                return div()
                    .px(px(12.))
                    .pb_3()
                    .child(
                        div()
                            .h(px(7.))
                            .w_full()
                            .rounded_b_md()
                            .border_x_1()
                            .border_b_1()
                            .border_color(p.border),
                    )
                    .into_any_element();
            }
            DiffRow::ScrollEnd => {
                return div().h(self.scroll_end_height).w_full().into_any_element();
            }
            DiffRow::Hunk { file, hunk } => {
                let section = &self.files[file].diff.patch.hunks[hunk];
                div()
                    .px(px(12.))
                    .py_1()
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .child(format!(
                        "Section {} · lines {}–{}",
                        hunk + 1,
                        section.new_start.max(section.old_start),
                        section
                            .new_start
                            .saturating_add(section.new_lines.saturating_sub(1))
                            .max(
                                section
                                    .old_start
                                    .saturating_add(section.old_lines.saturating_sub(1))
                            )
                    ))
                    .into_any_element()
            }
            DiffRow::Gap { file, hunk, above } => {
                let loading = self.files[file]
                    .context
                    .get(&(hunk, above))
                    .is_some_and(|chunk| chunk.loading);
                let remaining = model::gap_lines(&self.files[file], hunk, above);
                let label = if loading {
                    "Loading context…".into()
                } else {
                    remaining
                        .map(|count| format!("{count} unmodified lines"))
                        .unwrap_or_else(|| "More unmodified lines".into())
                };
                div()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .id((
                                if above {
                                    "context-above"
                                } else {
                                    "context-below"
                                },
                                index,
                            ))
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(26.))
                            .px_2()
                            .rounded_md()
                            .bg(p.raised)
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !loading {
                                    this.expand_context(file, hunk, above, cx);
                                }
                            }))
                            .child(label)
                            .child(if above { "↑ Expand" } else { "↓ Expand" }),
                    )
                    .into_any_element()
            }
            DiffRow::Code {
                file,
                hunk,
                old,
                new,
                anchorable,
            } => {
                if self.preferences.split {
                    div()
                        .flex()
                        .w_full()
                        .child(self.render_code_cell(
                            index,
                            file,
                            hunk,
                            DiffSide::Old,
                            old,
                            anchorable,
                            true,
                            p,
                            cx,
                        ))
                        .child(self.render_code_cell(
                            index,
                            file,
                            hunk,
                            DiffSide::New,
                            new,
                            anchorable,
                            true,
                            p,
                            cx,
                        ))
                        .into_any_element()
                } else {
                    let side = if new.is_some() {
                        DiffSide::New
                    } else {
                        DiffSide::Old
                    };
                    self.render_code_cell(
                        index,
                        file,
                        hunk,
                        side,
                        new.or(old),
                        anchorable,
                        false,
                        p,
                        cx,
                    )
                }
            }
            DiffRow::Composer => {
                let form = self.render_composer(cx);
                if self.draft.anchor.is_none() {
                    return form;
                }
                form
            }
            DiffRow::Finding(finding) => {
                let thread = self.render_inline_finding(finding, cx);
                if self.finding_location(finding).is_none() {
                    return thread;
                }
                thread
            }
            DiffRow::Image(file) => render_image_preview(
                self.files[file]
                    .image
                    .as_ref()
                    .expect("image row has sources"),
                &self.image_previews,
                self.preferences.split,
                p,
                window,
                cx,
            ),
            DiffRow::Message(message) => div()
                .p_4()
                .text_color(p.muted)
                .child(message)
                .into_any_element(),
        };
        div()
            .px(px(12.))
            .child(
                div()
                    .w_full()
                    .border_x_1()
                    .border_color(p.border)
                    .child(body),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_code_cell(
        &self,
        row: usize,
        file: usize,
        hunk: usize,
        side: DiffSide,
        line: Option<Arc<PatchLine>>,
        anchorable: bool,
        split: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut cell = div()
            .id((
                if side == DiffSide::Old {
                    "old-line"
                } else {
                    "new-line"
                },
                row,
            ))
            .relative()
            .flex()
            .min_h(px(CODE_LINE_HEIGHT))
            .min_w_0()
            .line_height(px(CODE_LINE_HEIGHT))
            .text_size(px(CODE_TEXT_SIZE))
            .font(CODE_FONT.clone())
            .when(split, |cell| {
                cell.w(relative(0.5)).when(side == DiffSide::Old, |cell| {
                    cell.border_r_1().border_color(p.border_subtle)
                })
            })
            .when(!split, |cell| cell.w_full());
        if let Some(line) = line {
            let number = match side {
                DiffSide::Old => line.old_line,
                DiffSide::New => line.new_line,
            };
            let selected = self.draft.anchor.as_ref().is_some_and(|anchor| {
                anchor.path == self.files[file].diff.file.file.path
                    && anchor.commit_oid == self.scope
                    && anchor.side == side
                    && anchor.hunk_header == self.files[file].diff.patch.hunks[hunk].header
                    && number.is_some_and(|number| {
                        (anchor.start_line..=anchor.end_line).contains(&number)
                    })
            });
            let background = if selected {
                p.selected
            } else {
                match line.kind {
                    PatchLineKind::Addition => p.added_bg,
                    PatchLineKind::Deletion => p.deleted_bg,
                    _ => p.background,
                }
            };
            let number_color = match line.kind {
                PatchLineKind::Addition => p.added_on_soft,
                PatchLineKind::Deletion => p.deleted_on_soft,
                _ => p.code_muted,
            };
            let digits = (self.files[file].presentation.max_line.max(1).ilog10() + 1).max(3);
            let gutter_width = (CODE_DIGIT_WIDTH * (digits + 3) as f32).round();
            let prepared = number.and_then(|number| {
                self.files[file]
                    .presentation
                    .lines
                    .get(&(side == DiffSide::Old, number))
            });
            let content: SharedString = prepared
                .map(|line| line.text.clone())
                .unwrap_or_else(|| line.content.clone().into());
            let base = prepared
                .map(|line| {
                    line.highlights(
                        self.preferences.color_theme(),
                        self.preferences.word_highlights,
                    )
                })
                .unwrap_or_default();
            let highlights =
                if let Some(matches) = self.search_ranges.get(&(row, side == DiffSide::Old)) {
                    combine_highlights(
                        base,
                        matches.iter().map(|(index, range)| {
                            (
                                range.clone(),
                                HighlightStyle {
                                    background_color: Some(
                                        rgb(if *index == self.match_index {
                                            0x9b712f
                                        } else {
                                            0x665434
                                        })
                                        .into(),
                                    ),
                                    color: Some(rgb(0xffffff).into()),
                                    ..Default::default()
                                },
                            )
                        }),
                    )
                    .collect()
                } else {
                    base
                };
            cell = cell
                .bg(background)
                .when(
                    matches!(line.kind, PatchLineKind::Addition | PatchLineKind::Deletion),
                    |cell| {
                        cell.child(div().absolute().left_0().top_0().bottom_0().w(px(4.)).bg(
                            if line.kind == PatchLineKind::Deletion {
                                pattern_slash(p.diff_removed, 2., 2.)
                            } else {
                                p.added_mark.into()
                            },
                        ))
                    },
                )
                .child(
                    div()
                        .w(px(gutter_width))
                        .flex_shrink_0()
                        .text_right()
                        .pr(px(CODE_DIGIT_WIDTH))
                        .text_color(number_color)
                        .child(number.map(|line| line.to_string()).unwrap_or_default()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.))
                        .when(!self.preferences.wrap, |text| text.whitespace_nowrap())
                        .child(StyledText::new(content).with_highlights(highlights)),
                );
            if anchorable && let Some(number) = number {
                cell = cell
                    .debug_selector(move || {
                        format!(
                            "code-{file}-{hunk}-{}-{number}",
                            if side == DiffSide::Old { "old" } else { "new" }
                        )
                    })
                    .when(file == 0 && side == DiffSide::New && number == 1, |cell| {
                        cell.debug_selector(|| "feedback-line".into())
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                            this.begin_line_selection(
                                (file, hunk, side, number),
                                event.modifiers.shift,
                                cx,
                            );
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.extend_line_selection((file, hunk, side, number), cx);
                        }
                    }));
            }
        } else {
            cell = cell.bg(pattern_slash(p.border_subtle, 1., 6.));
        }
        cell.into_any_element()
    }

    // Like GitButler's native diff: the current card's end pushes its header away.
    fn sticky_header(&self) -> Option<(usize, Pixels)> {
        let top = self.list.logical_scroll_top();
        let section = self
            .file_headers
            .partition_point(|(row, _)| *row <= top.item_ix)
            .checked_sub(1)?;
        let (header, file) = self.file_headers[section];
        if !self.files[file].expanded
            || matches!(self.rows.get(top.item_ix), None | Some(DiffRow::ScrollEnd))
            || (top.item_ix == header && top.offset_in_item <= px(0.))
        {
            return None;
        }
        let end = self
            .file_headers
            .get(section + 1)
            .map_or(self.rows.len() - 2, |(row, _)| row - 1);
        let height = px(FILE_HEADER_HEIGHT + PINNED_HEADER_INSET);
        let lift = self.list.bounds_for_item(end).map_or(px(0.), |bounds| {
            (bounds.top() - self.list.viewport_bounds().top() - height).clamp(-height, px(0.))
        });
        (lift > -height).then_some((file, lift))
    }

    fn render_diff(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let mut panel = div()
            .key_context("PeckerDiff")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(p.background)
            .child(
                div()
                    .debug_selector(|| "diff-toolbar".into())
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .pt(px(ui::PANEL_INSET))
                    .pb(px(ui::PANEL_INSET - 1.))
                    .min_h(px(ui::PANE_HEADER_HEIGHT))
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div().text_size(px(12.)).child(
                            self.scope
                                .as_deref()
                                .map(|oid| format!("Commit {}", short(oid)))
                                .unwrap_or_else(|| "All commits · combined diff".into()),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("split")
                                    .small()
                                    .ghost()
                                    .label("Split")
                                    .selected(self.preferences.split)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.preferences.split {
                                            this.change_split(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("unified")
                                    .small()
                                    .ghost()
                                    .label("Unified")
                                    .selected(!self.preferences.split)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.preferences.split {
                                            this.change_split(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("wrap")
                                    .small()
                                    .ghost()
                                    .label("Wrap")
                                    .selected(self.preferences.wrap)
                                    .on_click(cx.listener(|this, _, _, cx| this.change_wrap(cx))),
                            )
                            .child(
                                Button::new("word-highlights")
                                    .debug_selector(|| "word-highlights".into())
                                    .small()
                                    .ghost()
                                    .label("Word highlights")
                                    .selected(self.preferences.word_highlights)
                                    .tooltip("Toggle changed-word backgrounds in the review and pinned comparison")
                                    .on_click(cx.listener(|this, _, _, cx| this.change_word_highlights(cx))),
                            )
                            .child(Button::new("pin-file").debug_selector(|| "pin-file".into()).small().ghost().label("Pin")
                                .disabled(self.loading || self.selected_file.is_none())
                                .tooltip("Keep selected file beside the review; pin again to replace it")
                                .on_click(cx.listener(|this, _, _, cx| { if let Some(file) = this.selected_file { this.pin_file(file, cx); } })))
                            .child(Button::new("find").small().ghost().label("Find").on_click(
                                cx.listener(|this, _, window, cx| this.open_search(window, cx)),
                            ))
                            .child(self.render_diff_menu(cx)),
                    ),
            );
        if self.show_search {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.editors.search).small()),
                    )
                    .child(
                        Button::new("case")
                            .label("Aa")
                            .small()
                            .ghost()
                            .selected(self.match_case)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.match_case = !this.match_case;
                                this.search(cx);
                            })),
                    )
                    .child(div().text_size(px(11.)).text_color(p.muted).child(format!(
                        "{}/{}",
                        if self.matches.is_empty() {
                            0
                        } else {
                            self.match_index + 1
                        },
                        self.matches.len()
                    )))
                    .child(
                        Button::new("prev-match")
                            .label("↑")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.move_match(true, cx))),
                    )
                    .child(
                        Button::new("next-match")
                            .label("↓")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.move_match(false, cx))),
                    )
                    .child(
                        Button::new("close-search")
                            .label("×")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_search = false;
                                this.focus.focus(window);
                                cx.notify();
                            })),
                    ),
            );
        }
        if self.loading {
            panel = panel.child(ui::loading_diff(p.raised));
        } else if self.rows.is_empty() {
            panel = panel.child(
                ui::empty_state(
                    "No changed files in this scope",
                    "Open the combined diff or leave general feedback.",
                    p.muted,
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when(self.scope.is_some(), |row| {
                            row.child(
                                Button::new("empty-diff-combined")
                                    .small()
                                    .ghost()
                                    .label("Combined diff")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.load_scope(None, cx)),
                                    ),
                            )
                        })
                        .child(
                            Button::new("empty-diff-feedback")
                                .small()
                                .ghost()
                                .label("Write feedback")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.general_prompt(window, cx)
                                })),
                        ),
                ),
            );
        } else {
            let viewport_height = self.list.viewport_bounds().size.height;
            self.scroll_end_height = (viewport_height - px(48.)).max(px(0.));
            let list_state = self.list.clone();
            let end_row = self.rows.len() - 1;
            let pane = self.diff_pane.downgrade();
            let review = cx.entity().downgrade();
            let sticky = self.sticky_header();
            panel = panel.child(
                div()
                    .debug_selector(|| "diff-viewport".into())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("diff-horizontal-scroll")
                            .size_full()
                            .when(!self.preferences.wrap, |viewport| {
                                viewport
                                    .overflow_x_scroll()
                                    .track_scroll(&self.horizontal_scroll)
                            })
                            .when(self.preferences.wrap, |viewport| viewport.overflow_hidden())
                            .child(
                                list(
                                    self.list.clone(),
                                    cx.processor(|this, index, window, cx| {
                                        let row = this.render_diff_row(index, window, cx);
                                        this.with_diff_cursor(index, row, window)
                                    }),
                                )
                                .size_full()
                                .when(!self.preferences.wrap, |list| {
                                    list.min_w(px(self.content_width))
                                }),
                            ),
                    )
                    .children(sticky.map(|(file, lift)| {
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .debug_selector(|| "sticky-header-clip".into())
                            .h((px(FILE_HEADER_HEIGHT + PINNED_HEADER_INSET) + lift).max(px(0.)))
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("sticky-file-header")
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .pt(px(PINNED_HEADER_INSET))
                                    .px(px(12.))
                                    .bg(p.background)
                                    .block_mouse_except_scroll()
                                    .child(self.render_file_header(file, true, cx)),
                            )
                    }))
                    .child(
                        canvas(
                            move |_, window, cx| {
                                let resized =
                                    list_state.viewport_bounds().size.height != viewport_height;
                                if resized {
                                    list_state.splice(end_row..end_row + 1, 1);
                                }
                                // Layout can settle a jump or measure a card's end after render.
                                // Refresh only the diff pane, keeping navigation out of scroll frames.
                                let changed = review.upgrade().is_some_and(|review| {
                                    review.read(cx).sticky_header() != sticky
                                });
                                if (resized || changed)
                                    && let Some(pane) = pane.upgrade()
                                {
                                    cx.notify(pane.entity_id());
                                    window.request_animation_frame();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute(),
                    )
                    .child(Scrollbar::vertical(&self.list))
                    .when(!self.preferences.wrap, |container| {
                        container.child(Scrollbar::horizontal(&self.horizontal_scroll))
                    }),
            );
        }
        panel.into_any_element()
    }

    fn render_diff_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let actions = cx.entity().downgrade();
        let choices = [
            ("Split diff", IconName::PanelLeft, self.preferences.split),
            (
                "Line wrapping",
                IconName::ALargeSmall,
                self.preferences.wrap,
            ),
            (
                "Word highlights",
                IconName::Palette,
                self.preferences.word_highlights,
            ),
        ];
        Button::new("diff-view-menu")
            .debug_selector(|| "diff-view-menu".into())
            .small()
            .ghost()
            .label("View")
            .icon(IconName::Settings2)
            .dropdown_menu(move |mut menu, _, _| {
                for (index, (label, icon, checked)) in choices.iter().cloned().enumerate() {
                    let actions = actions.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| ui::menu_label(label, icon.clone(), ""))
                            .checked(checked)
                            .on_click(move |_, _, cx| {
                                actions
                                    .update(cx, |this, cx| match index {
                                        0 => this.change_split(cx),
                                        1 => this.change_wrap(cx),
                                        _ => this.change_word_highlights(cx),
                                    })
                                    .ok();
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
}

impl Review {
    fn render_round(&self, _cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let round = session::get_session(&self.session).round;
        let mut panel = div().flex().flex_col().gap_3().p_3();
        if let Some(round) = round {
            let journal = round.journal_path.clone();
            panel = panel
                .child(format!("Review round {}", round.number))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child(format!("Session {}", round.session_id)),
                )
                .child(
                    Button::new("copy-journal")
                        .small()
                        .label("Copy journal path")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(journal.clone()))
                        }),
                )
                .child(div().text_size(px(11.)).text_color(p.muted).child(
                    "Agent responses remain proposals until the reviewer checks the new code.",
                ));
            if round.findings.is_empty() {
                panel = panel.child("No findings carried from an earlier review.");
            }
            for carried in round.findings {
                let mut card = div()
                    .p_3()
                    .bg(p.raised)
                    .rounded_md()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.accent)
                            .child(format!("{:?} · Feedback", carried.state)),
                    )
                    .child(carried.finding.title)
                    .child(carried.finding.observation);
                if let Some(anchor) = carried.finding.anchor {
                    card = card.child(div().text_size(px(11.)).text_color(p.muted).child(format!(
                        "{}:{}–{}",
                        match anchor.file.new_path.or(anchor.file.old_path) {
                            Some(pecker::domain::GitPath::Utf8(path)) => path,
                            _ => "file".into(),
                        },
                        anchor.start_line,
                        anchor.end_line
                    )));
                }
                if let Some(resolution) = carried.resolution {
                    card = card
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.accent)
                                .child(format!("{:?}", resolution.disposition)),
                        )
                        .child(resolution.explanation)
                        .child(format!("Next: {}", resolution.next_action));
                    for check in resolution.checks {
                        card = card.child(div().text_size(px(11.)).text_color(p.muted).child(
                            format!(
                                "{} · exit {} · {}",
                                check.command.join(" "),
                                check.exit_code,
                                check.output
                            ),
                        ));
                    }
                    for criterion in resolution.unresolved_criteria {
                        card = card.child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.deleted)
                                .child(format!("Unresolved: {criterion}")),
                        );
                    }
                }
                panel = panel.child(card);
            }
        }
        panel.into_any_element()
    }
}

impl Review {
    fn focus_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_code_visible(cx);
        let feedback = self.editors.feedback.clone();
        cx.defer_in(window, move |_, window, cx| {
            feedback.update(cx, |input, cx| input.focus(window, cx));
        });
    }

    fn invalidate_composer(&self) {
        if let Some(index) = self
            .rows
            .iter()
            .position(|row| matches!(row, DiffRow::Composer))
        {
            self.list.splice(index..index + 1, 1);
        }
    }

    fn reveal_composer(&self) {
        if let Some(index) = self
            .rows
            .iter()
            .position(|row| matches!(row, DiffRow::Composer))
        {
            self.reveal_row(index);
        }
    }

    fn reveal_row(&self, index: usize) {
        self.list.scroll_to_reveal_item(index);
        let inset = if self
            .file_headers
            .first()
            .is_some_and(|(row, _)| *row < index)
        {
            px(FILE_HEADER_HEIGHT + PINNED_HEADER_INSET)
        } else {
            px(0.)
        };
        // Search can target code the list has never measured. A newly inserted
        // composer instead keeps the selection in place while its height settles.
        let hidden = self.list.bounds_for_item(index).map_or_else(
            || matches!(self.rows.get(index), Some(DiffRow::Code { .. })),
            |bounds| bounds.top() < self.list.viewport_bounds().top() + inset,
        );
        if hidden {
            self.list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: -inset,
            });
        }
    }

    fn general_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture(cx);
        if self.composer_open
            && self.draft.anchor.is_some()
            && !self.draft.feedback.trim().is_empty()
        {
            self.error = Some(
                "Save or cancel your current inline feedback before starting a general thread."
                    .into(),
            );
            cx.notify();
            return;
        }
        self.draft.anchor = None;
        self.draft.editing_id = None;
        self.draft.replying_id = None;
        self.composer_open = true;
        self.dialog_open = false;
        self.rebuild(cx);
        self.reveal_composer();
        self.focus_feedback(window, cx);
    }

    fn resume_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(anchor) = &self.draft.anchor {
            let scope = anchor.commit_oid.clone();
            if scope != self.scope {
                self.load_scope(scope, cx);
            } else if let Some(file) = self
                .files
                .iter()
                .position(|file| file.diff.file.file.path == anchor.path)
            {
                self.select_file(file, false, cx);
            }
        }
        self.dialog_open = false;
        self.rebuild(cx);
        self.reveal_composer();
        self.focus_feedback(window, cx);
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_open = false;
        self.selection_pivot = None;
        self.drag_selection = None;
        self.draft.anchor = None;
        self.draft.editing_id = None;
        self.draft.replying_id = None;
        for input in [
            &self.editors.feedback,
            &self.editors.criteria,
            &self.editors.scenario,
            &self.editors.sources,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.focus.focus(window);
        self.save_draft(cx);
        self.rebuild(cx);
    }

    fn reply_to_finding(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.capture(cx);
        if self.composer_open && !self.draft.feedback.trim().is_empty() {
            self.error = Some(
                "Save or cancel your current feedback before replying to another thread.".into(),
            );
            cx.notify();
            return;
        }
        if self.thread_resolved(index) {
            return;
        }
        if self.conversation(index).is_none() {
            let thread = Thread::new(
                self.draft.findings[index].clone(),
                self.session.snapshot.range.tip_oid.as_str().into(),
            );
            self.save_conversation(thread, cx);
        }
        self.draft.replying_id = self.draft.findings[index].id;
        self.draft.editing_id = None;
        self.draft.anchor = self.finding_location(index);
        self.composer_open = true;
        self.composer_details = false;
        self.dialog_open = false;
        self.focused_thread = self.draft.findings[index].id;
        for input in [
            &self.editors.feedback,
            &self.editors.criteria,
            &self.editors.scenario,
            &self.editors.sources,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.rebuild(cx);
        self.reveal_composer();
        self.focus_feedback(window, cx);
    }

    fn submit_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            return;
        }
        if self.dialog_open && self.tab == 0 {
            self.finish(true, cx);
        } else if self.composer_open && !self.dialog_open {
            self.add_finding(window, cx);
        } else {
            self.set_tab(0, window, cx);
        }
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let title = match &self.draft.anchor {
            Some(anchor) => format!(
                "Feedback · {}:{}{} · {} side",
                anchor.path,
                anchor.start_line,
                if anchor.start_line == anchor.end_line {
                    String::new()
                } else {
                    format!("–{}", anchor.end_line)
                },
                if anchor.side == DiffSide::Old {
                    "old"
                } else {
                    "new"
                }
            ),
            None => "General feedback on this review".into(),
        };
        let mut form = div()
            .debug_selector(|| "inline-feedback-prompt".into())
            .key_context("PeckerComposer")
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .w_full()
            .max_w(px(1000.))
            .bg(p.panel)
            .rounded_md()
            .border_1()
            .border_color(p.accent)
            .child(div().text_size(px(12.)).text_color(p.accent).child(title));
        form = form.child(Input::new(&self.editors.feedback).small());
        if self.composer_details && self.draft.replying_id.is_none() {
            form = form
                .child(field("ACCEPTANCE CRITERIA", &self.editors.criteria))
                .child(field("FAILURE SCENARIO", &self.editors.scenario))
                .child(field("SOURCES / EVIDENCE", &self.editors.sources));
            let mut confidence = div().flex().gap_1();
            for (index, label) in CONFIDENCE_LABELS.iter().enumerate() {
                confidence = confidence.child(
                    Button::new(("confidence", index))
                        .small()
                        .ghost()
                        .label(*label)
                        .selected(self.confidence == index)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confidence = index;
                            this.save_draft(cx);
                            cx.notify();
                        })),
                );
            }
            form = form.child(confidence);
        }
        form = form.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .when(self.draft.replying_id.is_none(), |row| {
                    row.child(
                        Button::new("feedback-details")
                            .small()
                            .ghost()
                            .label(if self.composer_details {
                                "Hide details"
                            } else {
                                "Evidence & criteria"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.composer_details = !this.composer_details;
                                this.invalidate_composer();
                                cx.notify();
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_size(px(10.)).text_color(p.muted).child(
                            if cfg!(target_os = "macos") {
                                "⌘↵ Save"
                            } else {
                                "Ctrl+Enter Save"
                            },
                        ))
                        .child(
                            Button::new("cancel-feedback")
                                .small()
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_prompt(window, cx)
                                })),
                        )
                        .child(
                            Button::new("save-feedback")
                                .small()
                                .primary()
                                .label(if self.draft.replying_id.is_some() {
                                    "Reply"
                                } else if self.draft.editing_id.is_some() {
                                    "Save changes"
                                } else {
                                    "Add feedback"
                                })
                                .disabled(self.busy)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.add_finding(window, cx)),
                                ),
                        ),
                ),
        );
        div()
            .w_full()
            .px_4()
            .py_3()
            .font_family(UI_FONT_FAMILY)
            .text_size(px(13.))
            .child(form)
            .into_any_element()
    }

    fn render_inline_finding(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let finding = &self.draft.findings[index];
        let thread_id = finding.thread_id.or(finding.id);
        let resolved = self.thread_resolved(index);
        let expanded =
            !resolved || thread_id.is_some_and(|id| self.expanded_resolved_threads.contains(&id));
        let mut thread = div()
            .debug_selector(|| "saved-feedback-thread".into())
            .w_full()
            .max_w(px(1000.))
            .p_3()
            .bg(p.panel)
            .rounded_md()
            .border_1()
            .border_color(
                if self.focused_thread.is_some() && self.focused_thread == finding.id {
                    p.accent
                } else {
                    p.border
                },
            )
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_color(p.accent).text_size(px(11.)).child(
                        if self.thread_resolved(index) {
                            "Resolved thread"
                        } else {
                            "Open thread"
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new(("edit-feedback", index))
                                    .debug_selector(move || format!("reply-to-thread-{index}"))
                                    .small()
                                    .ghost()
                                    .label("Reply")
                                    .disabled(self.thread_resolved(index))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.reply_to_finding(index, window, cx)
                                    })),
                            )
                            .child(
                                Button::new(("remove-feedback", index))
                                    .debug_selector(move || format!("resolve-thread-{index}"))
                                    .small()
                                    .ghost()
                                    .label(if self.thread_resolved(index) {
                                        "Reopen"
                                    } else {
                                        "Resolve"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.resolve_thread(index, cx);
                                    })),
                            )
                            .when_some(thread_id.filter(|_| resolved), |actions, id| {
                                actions.child(
                                    Button::new(("thread-history", index))
                                        .small()
                                        .ghost()
                                        .debug_selector(move || format!("thread-history-{index}"))
                                        .label(if expanded {
                                            "Hide history"
                                        } else {
                                            "View history"
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.expanded_resolved_threads.remove(&id) {
                                                this.expanded_resolved_threads.insert(id);
                                            }
                                            this.invalidate_thread(index);
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            );
        if expanded {
            if let Some(conversation) = self.conversation(index) {
                if finding.anchor.is_none()
                    && let Some(anchor) = &conversation.finding.anchor
                {
                    thread = thread.child(div().text_size(px(11.)).text_color(p.muted)
                        .child(format!("Original location: {}:{}–{}. The code changed; this conversation remains available here.", anchor.path, anchor.start_line, anchor.end_line)));
                }
                for message in &conversation.messages {
                    let author = match message.author {
                        pecker::domain::ThreadAuthor::Reviewer => "You",
                        pecker::domain::ThreadAuthor::Agent => "AI",
                        pecker::domain::ThreadAuthor::System => "Status",
                    };
                    thread = thread.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .py_2()
                            .child(div().text_size(px(11.)).text_color(p.accent).child(author))
                            .child(message.body.clone()),
                    );
                }
            } else {
                thread = thread.child(finding.observation.clone());
            }
            for criterion in &finding.acceptance_criteria {
                thread = thread.child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child(format!("• {criterion}")),
                );
            }
            if let Some(evidence) = &finding.evidence {
                if !evidence.failure_scenario.is_empty() {
                    thread = thread.child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .child(format!("Scenario: {}", evidence.failure_scenario)),
                    );
                }
                for source in &evidence.sources {
                    thread = thread.child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .child(source.clone()),
                    );
                }
            }
        }
        div()
            .w_full()
            .px_4()
            .py_2()
            .font_family(UI_FONT_FAMILY)
            .text_size(px(13.))
            .child(thread)
            .into_any_element()
    }

    fn filter_matches_scope(&self) -> bool {
        let snapshot = &self.session.snapshot;
        self.navigation_filter.matches(&[
            &navigation::repository_name(snapshot),
            &navigation::branch_name(snapshot),
        ]) || snapshot.commits.iter().any(|commit| {
            self.scope.as_deref() == Some(commit.oid.as_str())
                && self.navigation_filter.matches_commit(commit)
        })
    }

    fn clear_navigation_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editors
            .filter
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.navigation_filter = Default::default();
        self.refresh_tree();
        cx.notify();
    }

    fn navigate_crumb(
        &mut self,
        target: navigation::CrumbTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_navigation_filter(window, cx);
        self.focus.focus(window);
        match target {
            navigation::CrumbTarget::AllCommits => {
                if self.scope.is_some() {
                    self.load_scope(None, cx);
                } else if !self.files.is_empty() {
                    self.select_file(0, true, cx);
                }
            }
            navigation::CrumbTarget::Commit(oid) => {
                if self.scope.as_deref() != Some(oid.as_str()) {
                    self.load_scope(Some(oid), cx);
                } else if let Some(file) = self.selected_file {
                    self.select_file(file, true, cx);
                }
            }
            navigation::CrumbTarget::File(index) => {
                if let Some(file) = self.files.get(index) {
                    let path = &file.diff.file.file.path;
                    self.collapsed_directories
                        .retain(|directory| !path.starts_with(&format!("{directory}/")));
                    self.refresh_tree();
                    self.select_file(index, true, cx);
                }
            }
        }
    }

    fn render_topbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let appearance = self.preferences.appearance();
        let theme_actions = cx.entity().downgrade();
        let layout = self.preferences.pane_layout;
        let layout_actions = cx.entity().downgrade();
        let selected = self.selected_file.and_then(|index| {
            self.files
                .get(index)
                .map(|file| (index, file.diff.file.file.path.as_str()))
        });
        let crumbs =
            navigation::breadcrumbs(&self.session.snapshot, self.scope.as_deref(), selected);
        let mut trail = div()
            .debug_selector(|| "navigation-crumbs".into())
            .flex()
            .items_center()
            .min_w_0()
            .overflow_hidden();
        for (index, crumb) in crumbs.into_iter().enumerate() {
            if index > 0 {
                trail = trail.child(
                    Icon::new(IconName::ChevronRight)
                        .size_3()
                        .text_color(p.muted)
                        .flex_shrink_0(),
                );
            }
            trail = trail.child(
                div()
                    .debug_selector(move || format!("navigation-crumb-{index}"))
                    .min_w_0()
                    .max_w(px(if index == 1 { 125. } else { 240. }))
                    .overflow_hidden()
                    .child(
                        Button::new(("navigation-crumb", index))
                            .small()
                            .ghost()
                            .label(crumb.label)
                            .tooltip(crumb.tooltip)
                            .max_w_full()
                            .overflow_hidden()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.navigate_crumb(crumb.target.clone(), window, cx);
                            })),
                    ),
            );
        }
        div()
            .flex()
            .h(px(40.))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .pr_3()
            .bg(p.canvas)
            .border_b_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_full()
                    .flex_shrink_0()
                    .w(px(self.preferences.sidebar_width + 16. - WORKSPACE_GAP))
                    .pr_2()
                    .child(
                        div()
                            .w(px(if cfg!(target_os = "macos") { 84. } else { 12. }))
                            .h_full()
                            .flex_shrink_0()
                            .window_control_area(WindowControlArea::Drag),
                    )
                    .child(
                        div()
                            .debug_selector(|| "navigation-filter".into())
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.editors.filter).small().cleanable(true)),
                    ),
            )
            .child(
                Button::new("toggle-navigation")
                    .debug_selector(|| "toggle-navigation".into())
                    .small()
                    .ghost()
                    .icon(ui::layout_icon(layout))
                    .label("Navigation")
                    .on_hover(cx.listener(|this, hovered, window, cx| {
                        this.peek_navigation(false, *hovered, window, cx)
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.set_layout(
                            if this.preferences.pane_layout == PaneLayout::Code {
                                PaneLayout::Both
                            } else {
                                PaneLayout::Code
                            },
                            cx,
                        );
                        this.focus.focus(window);
                    })),
            )
            .child(
                Button::new("layout-menu")
                    .debug_selector(|| "layout-menu".into())
                    .small()
                    .ghost()
                    .icon(IconName::ChevronsUpDown)
                    .tooltip("Pane layout")
                    .dropdown_menu(move |mut menu, _, _| {
                        for choice in PaneLayout::ALL {
                            let actions = layout_actions.clone();
                            let shortcut = match choice {
                                PaneLayout::Navigation if cfg!(target_os = "macos") => "⌥⌘B",
                                PaneLayout::Navigation => "Ctrl+Alt+B",
                                PaneLayout::Code if cfg!(target_os = "macos") => "⌘B",
                                PaneLayout::Code => "Ctrl+B",
                                _ => "",
                            };
                            menu = menu.item(
                                PopupMenuItem::element(move |_, _| {
                                    ui::menu_label(
                                        choice.label(),
                                        ui::layout_icon(choice),
                                        shortcut,
                                    )
                                })
                                .checked(layout == choice)
                                .on_click(move |_, window, cx| {
                                    actions
                                        .update(cx, |this, cx| {
                                            this.set_layout(choice, cx);
                                            this.focus.focus(window);
                                        })
                                        .ok();
                                }),
                            );
                        }
                        menu
                    }),
            )
            .child(trail)
            .child(
                div()
                    .flex_1()
                    .min_w(px(12.))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                Button::new("theme")
                    .small()
                    .ghost()
                    .label(appearance.label())
                    .tooltip("Appearance")
                    .dropdown_menu(move |mut menu, _, _| {
                        for (mode, label, icon) in [
                            (Appearance::Nord, "Nord", IconName::Moon),
                            (Appearance::Ayu, "Ayu", IconName::Palette),
                            (Appearance::Light, "Light", IconName::Sun),
                            (Appearance::System, "System", IconName::Settings),
                        ] {
                            let actions = theme_actions.clone();
                            menu = menu.item(
                                PopupMenuItem::element(move |_, _| {
                                    ui::menu_label(label, icon.clone(), "")
                                })
                                .checked(appearance == mode)
                                .on_click(move |_, window, cx| {
                                    actions
                                        .update(cx, |this, cx| {
                                            this.set_appearance(mode, window, cx)
                                        })
                                        .ok();
                                }),
                            );
                        }
                        menu
                    }),
            )
            .into_any_element()
    }

    fn thread_entries(&self) -> Vec<ThreadEntry> {
        let scope_matches = self.filter_matches_scope();
        let mut entries: Vec<_> = self
            .draft
            .findings
            .iter()
            .enumerate()
            .filter_map(|(index, finding)| {
                if self.thread_resolved(index) && !self.show_resolved_threads {
                    return None;
                }
                let path = finding
                    .anchor
                    .as_ref()
                    .or_else(|| {
                        self.conversation(index)
                            .and_then(|thread| thread.finding.anchor.as_ref())
                    })
                    .map(|anchor| anchor.path.as_str())
                    .unwrap_or("General feedback");
                let editing = finding.id.is_some()
                    && (finding.id == self.draft.editing_id
                        || finding.id == self.draft.replying_id);
                let text = if editing {
                    &self.draft.feedback
                } else {
                    &finding.observation
                };
                let conversation = self
                    .conversation(index)
                    .map(|thread| {
                        thread
                            .messages
                            .iter()
                            .map(|message| message.body.as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                (scope_matches
                    || self
                        .navigation_filter
                        .matches(&[path, text, &finding.title, &conversation]))
                .then_some(ThreadEntry::Finding(index))
            })
            .collect();
        if self.composer_open && self.draft.editing_id.is_none() && self.draft.replying_id.is_none()
        {
            let path = self
                .draft
                .anchor
                .as_ref()
                .map(|anchor| anchor.path.as_str())
                .unwrap_or("General feedback");
            if scope_matches
                || self
                    .navigation_filter
                    .matches(&[path, &self.draft.feedback, "Draft"])
            {
                entries.push(ThreadEntry::Draft);
            }
        }
        entries
    }

    fn render_thread_row(
        &self,
        entry: ThreadEntry,
        cursor: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let (text, anchor, selected, draft, id) = match entry {
            ThreadEntry::Finding(index) => {
                let finding = &self.draft.findings[index];
                let editing = finding.id.is_some()
                    && (finding.id == self.draft.editing_id
                        || finding.id == self.draft.replying_id);
                (
                    if editing {
                        &self.draft.feedback
                    } else {
                        &finding.observation
                    },
                    finding.anchor.as_ref().or_else(|| {
                        self.conversation(index)
                            .and_then(|thread| thread.finding.anchor.as_ref())
                    }),
                    editing || (finding.id.is_some() && self.focused_thread == finding.id),
                    editing,
                    format!("thread-entry-{index}"),
                )
            }
            ThreadEntry::Draft => (
                &self.draft.feedback,
                self.draft.anchor.as_ref(),
                true,
                true,
                "draft-thread-entry".into(),
            ),
        };
        let label = text
            .lines()
            .find(|line| !line.trim().is_empty())
            .map(str::trim)
            .unwrap_or("New feedback")
            .to_owned();
        let location = anchor
            .map(|anchor| {
                if anchor.start_line == anchor.end_line {
                    format!("{}:{}", anchor.path, anchor.start_line)
                } else {
                    format!("{}:{}–{}", anchor.path, anchor.start_line, anchor.end_line)
                }
            })
            .unwrap_or_else(|| "General feedback".into());
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id.clone())
            .h(px(62.))
            .w_full()
            .p_2()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |row| row.bg(p.selected))
            .when(!selected, |row| row.hover(|style| style.bg(p.raised)))
            .when(cursor, |row| row.border_1().border_color(p.accent))
            .flex()
            .flex_col()
            .justify_center()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(label),
                    )
                    .when(draft, |row| {
                        row.child(div().text_size(px(10.)).text_color(p.accent).child("Draft"))
                    }),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .truncate()
                    .child(location),
            )
            .on_click(cx.listener(move |this, _, window, cx| match entry {
                ThreadEntry::Finding(index) => {
                    if this.draft.replying_id.is_some()
                        && this.draft.replying_id == this.draft.findings[index].id
                    {
                        this.resume_prompt(window, cx);
                    } else {
                        this.go_to_thread(index, window, cx);
                    }
                }
                ThreadEntry::Draft => this.resume_prompt(window, cx),
            }))
            .into_any_element()
    }

    fn render_threads(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let entries = self.thread_entries();
        let count = entries.len();
        let cursor = self
            .threads_focus
            .is_focused(window)
            .then(|| self.thread_cursor.min(count.saturating_sub(1)));
        div()
            .id("threads-navigation")
            .key_context("PeckerThreads")
            .track_focus(&self.threads_focus)
            .debug_selector(|| "threads-pane".into())
            .size_full()
            .min_h_0()
            .bg(p.panel)
            .text_color(p.text)
            .rounded(px(WORKSPACE_RADIUS))
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(36.))
                    .px_3()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Threads"))
                    .child(
                        Button::new("show-resolved-threads")
                            .small()
                            .ghost()
                            .debug_selector(|| "show-resolved-threads".into())
                            .icon(if self.show_resolved_threads {
                                IconName::EyeOff
                            } else {
                                IconName::Eye
                            })
                            .tooltip(if self.show_resolved_threads {
                                "Hide resolved threads"
                            } else {
                                "Show resolved threads"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_resolved_threads = !this.show_resolved_threads;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .child(count.to_string()),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("new-thread")
                            .small()
                            .ghost()
                            .icon(IconName::Plus)
                            .tooltip("General feedback")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.general_prompt(window, cx)),
                            ),
                    ),
            )
            .when(count == 0, |pane| {
                let filtered = !self.navigation_filter.is_empty();
                let resolved = !filtered
                    && !self.draft.findings.is_empty()
                    && !self.show_resolved_threads
                    && (0..self.draft.findings.len()).all(|index| self.thread_resolved(index));
                pane.child(
                    ui::empty_state(
                        if filtered {
                            "No matching threads"
                        } else if resolved {
                            "All threads resolved"
                        } else {
                            "No feedback yet"
                        },
                        if filtered {
                            "Clear the filter to see every thread."
                        } else if resolved {
                            "Your resolved conversations are kept in history."
                        } else {
                            "Select code or write general feedback."
                        },
                        p.muted,
                    )
                    .child(
                        Button::new("empty-threads-action")
                            .debug_selector(|| "empty-threads-action".into())
                            .small()
                            .ghost()
                            .label(if filtered {
                                "Clear filter"
                            } else if resolved {
                                "Show resolved threads"
                            } else {
                                "Write feedback"
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if filtered {
                                    this.clear_navigation_filter(window, cx);
                                } else if resolved {
                                    this.show_resolved_threads = true;
                                    cx.notify();
                                } else {
                                    this.general_prompt(window, cx);
                                }
                            })),
                    ),
                )
            })
            .child(
                uniform_list(
                    "threads",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|index| entries.get(index).map(|entry| (index, *entry)))
                            .map(|(index, entry)| {
                                this.render_thread_row(entry, cursor == Some(index), cx)
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(self.threads_scroll.clone())
                .size_full()
                .px_2(),
            )
            .into_any_element()
    }

    fn render_navigation(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.preferences.pane_layout == PaneLayout::Top {
            return div()
                .size_full()
                .flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.render_commits(window, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.render_threads(window, cx)),
                )
                .into_any_element();
        }
        // Leave room for the window chrome and the Threads panel at short heights.
        let max = (f32::from(window.viewport_size().height) - 240.).max(160.);
        let height = self.preferences.navigation_height.clamp(160., max);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(height))
                    .flex_shrink_0()
                    .child(self.render_commits(window, cx)),
            )
            .child(
                div()
                    .id("navigation-resize-handle")
                    .debug_selector(|| "navigation-resize-handle".into())
                    .h(px(8.))
                    .flex_shrink_0()
                    .w_full()
                    .cursor_row_resize()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.navigation_resize = Some((event.position.y, height));
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_threads(window, cx)),
            )
            .into_any_element()
    }

    fn render_commits(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let visible = self.visible_commits();
        let visible_count = visible.len();
        let branch = match &self.session.snapshot.vcs {
            VcsSnapshot::GitButler { branch_name, .. } => branch_name.clone(),
            VcsSnapshot::Git => self.session.snapshot.range.head_ref.clone(),
        };
        let repository = Path::new(&self.session.snapshot.repository.worktree)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Repository")
            .to_owned();
        let mut history = div()
            .id("commit-navigation")
            .key_context("PeckerCommits")
            .track_focus(&self.commits_focus)
            .track_scroll(&self.commits_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(30.))
                    .flex_shrink_0()
                    .child(Icon::new(IconName::FolderOpen).size_4().text_color(p.muted))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(repository)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_5()
                    .h(px(30.))
                    .flex_shrink_0()
                    .text_size(px(13.))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size_3()
                            .text_color(p.muted),
                    )
                    .child("Main worktree"),
            )
            .child(
                div()
                    .id("review-branch")
                    .relative()
                    .mx_2()
                    .rounded_md()
                    .pl_6()
                    .pr_2()
                    .h(px(30.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(
                        if self.commits_focus.is_focused(window) {
                            self.commit_cursor == 0
                        } else {
                            self.scope.is_none()
                        },
                        |row| row.bg(p.selected),
                    )
                    .hover(|style| style.bg(p.raised))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.commits_focus.focus(window);
                        this.commit_cursor = 0;
                        this.load_scope(None, cx);
                    }))
                    .child(
                        Icon::new(if visible_count == 0 {
                            IconName::Dash
                        } else {
                            IconName::ChevronDown
                        })
                        .size_3()
                        .text_color(p.muted),
                    )
                    .child(div().text_color(p.accent).child("⑂"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .truncate()
                            .child(branch),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.muted)
                            .child(self.session.snapshot.commits.len().to_string()),
                    )
                    .when(visible_count > 0, |row| {
                        row.child(
                            div()
                                .absolute()
                                .left(px(49.))
                                .top(px(23.))
                                .bottom_0()
                                .w(px(1.))
                                .bg(p.muted.opacity(0.35)),
                        )
                    }),
            );
        let mut commits = div().flex_shrink_0().ml(px(48.)).flex().flex_col();
        let mut matching = 0;
        for index in visible {
            let commit = &self.session.snapshot.commits[index];
            matching += 1;
            let cursor = matching;
            let oid = commit.oid.to_string();
            let timestamp = chrono::DateTime::parse_from_rfc3339(&commit.authored_at)
                .map(|date| date.format("%b %-d %H:%M").to_string())
                .unwrap_or_default();
            let full_timestamp = commit.authored_at.clone();
            let chosen = if self.commits_focus.is_focused(window) {
                self.commit_cursor == cursor
            } else {
                self.scope.as_deref() == Some(oid.as_str())
            };
            commits = commits.child(
                div()
                    .id(("commit", index))
                    .debug_selector(move || format!("commit-row-{index}"))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .h(px(ui::ROW_HEIGHT))
                    .flex_shrink_0()
                    .gap_2()
                    .pl_0()
                    .pr_2()
                    .mr_1()
                    .cursor_pointer()
                    .when(chosen, |row| {
                        row.bg(if self.preferences.light {
                            p.selected
                        } else {
                            p.text
                        })
                        .text_color(if self.preferences.light {
                            p.text
                        } else {
                            p.background
                        })
                    })
                    .when(!chosen, |row| row.hover(|style| style.bg(p.raised)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.commits_focus.focus(window);
                        this.commit_cursor = cursor;
                        this.load_scope(Some(oid.clone()), cx);
                    }))
                    .child(
                        ui::commit_node(
                            matching == visible_count,
                            chosen,
                            if chosen && !self.preferences.light {
                                p.background.opacity(0.4)
                            } else {
                                p.muted.opacity(0.35)
                            },
                            if chosen && !self.preferences.light {
                                p.background
                            } else {
                                p.accent
                            },
                            if chosen && !self.preferences.light {
                                p.text
                            } else if chosen {
                                p.selected
                            } else {
                                p.panel
                            },
                        )
                        .debug_selector(move || format!("commit-node-{index}")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .truncate()
                            .child(ui::matched(&commit.subject, &self.navigation_filter)),
                    )
                    .child(
                        div()
                            .id(("commit-time", index))
                            .debug_selector(move || format!("commit-time-{index}"))
                            .flex_shrink_0()
                            .text_size(px(10.))
                            .text_color(if chosen && !self.preferences.light {
                                p.background
                            } else {
                                p.muted
                            })
                            .tooltip(move |window, cx| {
                                Tooltip::new(full_timestamp.clone()).build(window, cx)
                            })
                            .child(timestamp),
                    ),
            );
        }
        if matching == 0 && !self.navigation_filter.is_empty() {
            commits = commits.child(
                ui::empty_state(
                    "No matching commits",
                    "Clear the filter to see the review history.",
                    p.muted,
                )
                .child(
                    Button::new("empty-commits-clear")
                        .debug_selector(|| "empty-commits-clear".into())
                        .small()
                        .ghost()
                        .label("Clear filter")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_navigation_filter(window, cx)
                        })),
                ),
            );
        } else if self.session.snapshot.commits.is_empty() {
            commits = commits.child(
                ui::empty_state(
                    "No commits in this range",
                    "You can still leave general feedback.",
                    p.muted,
                )
                .child(
                    Button::new("empty-commits-feedback")
                        .small()
                        .ghost()
                        .label("Write feedback")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.general_prompt(window, cx)),
                        ),
                ),
            );
        }
        history = history.child(commits);
        div()
            .debug_selector(|| "commit-pane".into())
            .size_full()
            .bg(p.panel)
            .text_color(p.text)
            .rounded(px(WORKSPACE_RADIUS))
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(history)
            .into_any_element()
    }

    fn refresh_tree(&mut self) {
        let cursor = self
            .tree_cursor
            .and_then(|index| self.file_tree.get(index))
            .cloned();
        (self.file_totals, self.file_tree) = if self.filter_matches_scope() {
            model::file_tree(&self.files, &self.collapsed_directories)
        } else {
            model::filtered_file_tree(
                &self.files,
                &self.collapsed_directories,
                &self.navigation_filter,
            )
        };
        // Filtering reveals ordinary collapsed folders, but completed folders stay tucked away.
        let mut hidden_below = None;
        self.file_tree.retain_mut(|row| {
            let depth = match row {
                model::TreeRow::Directory { depth, .. } | model::TreeRow::File { depth, .. } => {
                    *depth
                }
            };
            if hidden_below.is_some_and(|parent| depth > parent) {
                return false;
            }
            hidden_below = None;
            if let model::TreeRow::Directory {
                path, collapsed, ..
            } = row
                && self.reviewed_directories.contains(path)
                && self.collapsed_directories.contains(path)
            {
                *collapsed = true;
                hidden_below = Some(depth);
            }
            true
        });
        self.tree_cursor = self.file_tree.iter().position(|row| match (&cursor, row) {
            (
                Some(model::TreeRow::Directory { path: before, .. }),
                model::TreeRow::Directory { path, .. },
            ) => before == path,
            (
                Some(model::TreeRow::File { index: before, .. }),
                model::TreeRow::File { index, .. },
            ) => before == index,
            (None, model::TreeRow::File { index, .. }) => self.selected_file == Some(*index),
            _ => false,
        });
        let depths: Vec<_> =
            self.file_tree
                .iter()
                .map(|row| match row {
                    model::TreeRow::Directory { depth, .. }
                    | model::TreeRow::File { depth, .. } => *depth,
                })
                .collect();
        self.tree_guides = navigation::tree_guides(&depths);
    }

    fn visible_commits(&self) -> Vec<usize> {
        let scope_matches = self.filter_matches_scope();
        self.session
            .snapshot
            .commits
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, commit)| scope_matches || self.navigation_filter.matches_commit(commit))
            .map(|(index, _)| index)
            .collect()
    }

    fn move_navigation(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.commits_focus.is_focused(window) {
            let count = self.visible_commits().len();
            self.commit_cursor = if forward {
                (self.commit_cursor + 1).min(count)
            } else {
                self.commit_cursor.saturating_sub(1)
            };
            self.reveal_commit_cursor();
        } else if !self.file_tree.is_empty() {
            let row = self.tree_cursor.map_or(0, |row| {
                if forward {
                    (row + 1).min(self.file_tree.len() - 1)
                } else {
                    row.saturating_sub(1)
                }
            });
            self.tree_cursor = Some(row);
            if let model::TreeRow::File { index, .. } = self.file_tree[row] {
                self.select_file(index, true, cx);
            }
            self.files_scroll
                .scroll_to_item(row, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn activate_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commits_focus.is_focused(window) {
            let scope = self
                .commit_cursor
                .checked_sub(1)
                .and_then(|row| self.visible_commits().get(row).copied())
                .map(|index| self.session.snapshot.commits[index].oid.to_string());
            self.load_scope(scope, cx);
        } else if let Some(row) = self
            .tree_cursor
            .and_then(|row| self.file_tree.get(row))
            .cloned()
        {
            match row {
                model::TreeRow::File { index, .. } => {
                    self.select_file(index, true, cx);
                    self.focus.focus(window);
                }
                model::TreeRow::Directory { path, .. } => self.toggle_directory(&path, cx),
            }
        }
    }

    fn reveal_commit_cursor(&self) {
        // The repository and worktree occupy 30px each, above the branch and commits.
        let start = px(8.
            + if self.commit_cursor == 0 {
                60.
            } else {
                90. + (self.commit_cursor - 1) as f32 * ui::ROW_HEIGHT
            });
        let row_height = px(if self.commit_cursor == 0 {
            30.
        } else {
            ui::ROW_HEIGHT
        });
        let top = -self.commits_scroll.offset().y;
        let height = self.commits_scroll.bounds().size.height;
        let room = px(10.);
        let target = if start < top + room {
            (start - room).max(px(0.))
        } else {
            (start + row_height + room - height).max(top)
        };
        self.commits_scroll.set_offset(point(px(0.), -target));
    }

    fn toggle_directory(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.collapsed_directories.remove(path) {
            self.collapsed_directories.insert(path.into());
        }
        self.refresh_tree();
        cx.notify();
    }

    fn navigate_horizontal(&mut self, expand: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.commits_focus.is_focused(window) {
            if expand {
                self.activate_navigation(window, cx);
            } else {
                self.commit_cursor = 0;
                self.reveal_commit_cursor();
                cx.notify();
            }
            return;
        }
        let Some(index) = self.tree_cursor else {
            return;
        };
        let Some(row) = self.file_tree.get(index).cloned() else {
            return;
        };
        let depth = match row {
            model::TreeRow::Directory {
                ref path,
                collapsed,
                depth,
                ..
            } => {
                if collapsed == expand {
                    self.toggle_directory(path, cx);
                    return;
                }
                depth
            }
            model::TreeRow::File { depth, .. } => depth,
        };
        if expand {
            if matches!(row, model::TreeRow::File { .. }) {
                self.activate_navigation(window, cx);
            } else if index + 1 < self.file_tree.len() {
                self.move_navigation(true, window, cx);
            }
        } else if let Some(parent) = self.file_tree[..index].iter().rposition(
            |row| matches!(row, model::TreeRow::Directory { depth: parent, .. } if *parent < depth),
        ) {
            self.tree_cursor = Some(parent);
            self.files_scroll
                .scroll_to_item(parent, ScrollStrategy::Center);
            cx.notify();
        }
    }

    fn render_tree_row(
        &self,
        row_index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let guides = self
            .tree_guides
            .get(row_index)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let Some(entry) = self.file_tree.get(row_index).cloned() else {
            return div().into_any_element();
        };
        match entry {
            model::TreeRow::Directory {
                path,
                label,
                depth: _,
                stats,
                collapsed,
            } => {
                let reviewed = self.reviewed_directories.contains(&path);
                let mut row = div()
                    .id(("directory", row_index))
                    .debug_selector(move || format!("directory-row-{row_index}"))
                    .flex()
                    .items_center()
                    .gap_0()
                    .rounded_md()
                    .h(px(28.))
                    .w_full()
                    .pl_2()
                    .pr_1()
                    .text_size(px(13.))
                    .cursor_pointer()
                    .hover(|style| style.bg(p.raised))
                    .when(
                        self.tree_cursor == Some(row_index) && self.files_focus.is_focused(window),
                        |row| row.bg(p.selected),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.files_focus.focus(window);
                        this.tree_cursor = Some(row_index);
                        this.toggle_directory(&path, cx);
                    }));
                row = row
                    .child(ui::guides(guides, p.border_subtle))
                    .child(
                        div()
                            .w(px(20.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .child(
                                Icon::new(if collapsed {
                                    IconName::ChevronRight
                                } else {
                                    IconName::ChevronDown
                                })
                                .size_3()
                                .text_color(p.muted),
                            ),
                    )
                    .child(
                        Icon::new(if collapsed {
                            IconName::FolderClosed
                        } else {
                            IconName::FolderOpen
                        })
                        .size_4()
                        .text_color(p.accent),
                    )
                    .child(
                        ui::folder_label(&label, &self.navigation_filter)
                            .flex_1()
                            .ml(px(6.))
                            .text_color(p.muted),
                    )
                    .when(collapsed, |row| row.child(render_stats(stats, false, p)))
                    .when(reviewed, |row| {
                        row.child(
                            div()
                                .w(px(20.))
                                .flex_shrink_0()
                                .flex()
                                .justify_center()
                                .debug_selector(move || format!("reviewed-directory-{row_index}"))
                                .child(Icon::new(IconName::Check).size_3().text_color(p.muted)),
                        )
                    });
                row.into_any_element()
            }
            model::TreeRow::File { index, .. } => {
                let file = &self.files[index];
                let reviewed = self.is_reviewed(index);
                let selected = if self.files_focus.is_focused(window) {
                    self.tree_cursor == Some(row_index)
                } else {
                    self.selected_file == Some(index)
                };
                let solid = selected && self.files_focus.is_focused(window);
                let row_palette = if solid {
                    Palette {
                        text: p.background,
                        muted: p.background.opacity(0.7),
                        accent: p.background.opacity(0.7),
                        added: p.selected_added,
                        deleted: p.selected_deleted,
                        added_mark: p.selected_added,
                        deleted_mark: p.selected_deleted,
                        warning_mark: p.background,
                        border_subtle: p.background.opacity(0.35),
                        ..p
                    }
                } else if reviewed && !selected {
                    Palette {
                        text: p.muted,
                        accent: p.muted,
                        added: p.muted,
                        deleted: p.muted,
                        added_mark: p.muted,
                        deleted_mark: p.muted,
                        ..p
                    }
                } else {
                    p
                };
                let name = Path::new(&file.diff.file.file.path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&file.diff.file.file.path)
                    .to_owned();
                let mut row = div()
                    .id(("file", index))
                    .debug_selector(move || format!("file-row-{index}"))
                    .flex()
                    .items_center()
                    .gap_0()
                    .h(px(28.))
                    .w_full()
                    .pl_2()
                    .pr_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(row_palette.text)
                    .when(selected, |row| {
                        row.bg(p.text.opacity(if solid { 1. } else { 0.1 }))
                    })
                    .when(!selected, |row| {
                        row.hover(|style| style.bg(p.text.opacity(0.05)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.files_focus.focus(window);
                        this.select_file(index, true, cx);
                    }));
                row = row
                    .child(ui::guides(guides, row_palette.border_subtle))
                    .child(
                        div()
                            .w(px(if guides.is_empty() { 20. } else { 6. }))
                            .flex_shrink_0(),
                    )
                    .child(
                        crate::file_icons::file_icon(&file.diff.file.file.path)
                            .when(reviewed && !selected, |icon| icon.opacity(0.55)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .ml(px(6.))
                            .mr(px(8.))
                            .when(reviewed && !selected, |label| label.text_color(p.muted))
                            .child(ui::matched(&name, &self.navigation_filter)),
                    )
                    .child(render_stats(file.presentation.stats, false, row_palette))
                    .child(
                        div()
                            .w(px(20.))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .text_size(px(11.))
                            .text_color(match file.diff.file.file.status {
                                ChangeStatus::Added => row_palette.added_mark,
                                ChangeStatus::Deleted => row_palette.deleted_mark,
                                ChangeStatus::Unmerged => row_palette.warning_mark,
                                _ => row_palette.accent,
                            })
                            .child(if file.diff.file.file.status == ChangeStatus::Unmerged {
                                Icon::new(IconName::TriangleAlert)
                                    .size_3()
                                    .into_any_element()
                            } else if reviewed {
                                Icon::new(IconName::Check)
                                    .size_3()
                                    .text_color(row_palette.added_mark)
                                    .into_any_element()
                            } else {
                                div()
                                    .child(status(file.diff.file.file.status))
                                    .into_any_element()
                            }),
                    );
                row.into_any_element()
            }
        }
    }

    fn render_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let totals = self.file_totals;
        let remaining = self.remaining_files().len();
        let filtering = !self.filter_matches_scope();
        let shown = self
            .file_tree
            .iter()
            .filter(|row| matches!(row, model::TreeRow::File { .. }))
            .count();

        div()
            .track_focus(&self.files_focus)
            .key_context("PeckerFiles")
            .debug_selector(|| "files-pane".into())
            .size_full()
            .bg(p.panel)
            .text_color(p.text)
            .border_r_1()
            .border_color(p.border_subtle)
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector(|| "files-heading".into())
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(ui::PANE_HEADER_HEIGHT))
                    .border_b_1()
                    .border_color(
                        if self.files_scroll.0.borrow().base_handle.offset().y < px(0.) {
                            p.border_subtle
                        } else {
                            p.panel
                        },
                    )
                    .text_size(px(12.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Files"))
                    .child(
                        div()
                            .px_1()
                            .rounded_md()
                            .bg(p.raised)
                            .text_size(px(10.))
                            .child(if self.loading {
                                "…".into()
                            } else if filtering {
                                format!("{shown}/{}", self.files.len())
                            } else {
                                self.files.len().to_string()
                            }),
                    )
                    .when(!self.loading, |header| {
                        header.child(render_stats(totals, false, p))
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("next-unreviewed")
                            .debug_selector(|| "next-unreviewed".into())
                            .small()
                            .ghost()
                            .label(if self.loading {
                                "Loading…".into()
                            } else {
                                format!("{remaining} left →")
                            })
                            .disabled(self.loading || remaining == 0)
                            .tooltip(
                                "Next unreviewed · Space (previous · Shift+Space); respects Filter",
                            )
                            .on_click(
                                cx.listener(|this, _, _, cx| this.next_unreviewed(false, cx)),
                            ),
                    ),
            )
            .when(!self.loading && filtering && shown == 0, |panel| {
                panel.child(
                    ui::empty_state(
                        "No matching files",
                        "Clear the filter to see this scope’s files.",
                        p.muted,
                    )
                    .child(
                        Button::new("empty-files-clear")
                            .debug_selector(|| "empty-files-clear".into())
                            .small()
                            .ghost()
                            .label("Clear filter")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_navigation_filter(window, cx)
                            })),
                    ),
                )
            })
            .when(
                !self.loading && self.files.is_empty() && !filtering,
                |panel| {
                    panel.child(
                        ui::empty_state(
                            "No changed files",
                            "You can review the combined diff or leave feedback.",
                            p.muted,
                        )
                        .child(
                            Button::new("empty-files-action")
                                .small()
                                .ghost()
                                .label(if self.scope.is_some() {
                                    "Combined diff"
                                } else {
                                    "Write feedback"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.scope.is_some() {
                                        this.load_scope(None, cx);
                                    } else {
                                        this.general_prompt(window, cx);
                                    }
                                })),
                        ),
                    )
                },
            )
            .when(self.loading, |panel| {
                panel.child(ui::loading_files(self.loading_file_count, p.raised))
            })
            .when(!self.loading, |panel| {
                panel.child(
                    uniform_list(
                        "file-tree",
                        self.file_tree.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                            range
                                .map(|index| this.render_tree_row(index, window, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .track_scroll(self.files_scroll.clone())
                    .px_3()
                    .mt(px(ui::PANEL_INSET))
                    .mb(px(ui::PANEL_INSET)),
                )
            })
            .into_any_element()
    }

    fn render_review_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let commit = self.scope.as_deref().and_then(|oid| {
            self.session
                .snapshot
                .commits
                .iter()
                .find(|commit| commit.oid.as_str() == oid)
        });
        let (title, metadata) = match commit {
            Some(commit) => (
                commit.subject.clone(),
                format!(
                    "{} · {} · {}{}",
                    commit.author_name,
                    commit.authored_at,
                    short(commit.oid.as_str()),
                    commit
                        .gitbutler_change_id
                        .as_deref()
                        .map(|id| format!(" · Change {id}"))
                        .unwrap_or_default()
                ),
            ),
            None => (
                "Review all commits".into(),
                format!(
                    "{} commits · {} → {}",
                    self.session.snapshot.commits.len(),
                    short(self.session.snapshot.range.merge_base_oid.as_str()),
                    short(self.session.snapshot.range.tip_oid.as_str())
                ),
            ),
        };
        div()
            .w_full()
            .flex_shrink_0()
            .px_4()
            .py_3()
            .bg(p.panel)
            .border_b_1()
            .border_color(p.border_subtle)
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .truncate()
                    .child(metadata),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("general-feedback")
                            .small()
                            .ghost()
                            .label("+ General feedback")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.general_prompt(window, cx)),
                            ),
                    )
                    .when(self.composer_open, |header| {
                        header.child(
                            Button::new("resume-feedback")
                                .small()
                                .ghost()
                                .label("Resume draft")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resume_prompt(window, cx)
                                })),
                        )
                    })
                    .children(
                        ["Round", "Payload"]
                            .into_iter()
                            .enumerate()
                            .map(|(index, label)| {
                                Button::new(("review-details", index))
                                    .small()
                                    .ghost()
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_tab(index + 1, window, cx)
                                    }))
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("review-submit")
                            .small()
                            .primary()
                            .label(format!("Review & submit ({})", self.open_thread_count()))
                            .disabled(self.busy || self.loading)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.set_tab(0, window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Review {
    fn render_review_summary(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(field("REVIEW SUMMARY", &self.editors.summary))
            .child(format!(
                "{} findings · {} files viewed · {} files marked reviewed",
                self.open_thread_count(),
                self.draft.coverage.viewed_files.len(),
                self.draft.coverage.reviewed_files.len()
            ));
        if !self.draft.feedback.trim().is_empty() {
            content =
                content.child(div().text_color(p.accent).child(
                    "You have unsaved inline feedback. Save or cancel it before submitting.",
                ));
        }
        for (index, finding) in self.draft.findings.iter().enumerate() {
            if self.thread_resolved(index) {
                continue;
            }
            let label = finding
                .anchor
                .as_ref()
                .map(|anchor| format!("{}:{}–{}", anchor.path, anchor.start_line, anchor.end_line))
                .unwrap_or_else(|| "General feedback".into());
            content = content.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(p.raised)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.accent)
                            .child(format!("Feedback · {label}")),
                    )
                    .child(finding.observation.clone())
                    .child(
                        div()
                            .debug_selector(move || format!("go-to-thread-{index}"))
                            .flex()
                            .child(
                                Button::new(("show-thread", index))
                                    .small()
                                    .ghost()
                                    .label("Go to thread")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.go_to_thread(index, window, cx);
                                    })),
                            ),
                    ),
            );
        }
        content.into_any_element()
    }

    fn render_details_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let mut tabs = div().flex().flex_wrap().gap_1();
        for (index, label) in ["Review", "Round", "Payload"].into_iter().enumerate() {
            tabs = tabs.child(
                Button::new(("dialog-tab", index))
                    .small()
                    .ghost()
                    .label(label)
                    .selected(self.tab == index)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.set_tab(index, window, cx)),
                    ),
            );
        }
        let content = match self.tab {
            1 => self.render_round(cx),
            2 => div()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    Button::new("copy-payload")
                        .small()
                        .label("Copy JSON")
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                this.editors.payload.read(cx).value().to_string(),
                            ))
                        })),
                )
                .child(Input::new(&self.editors.payload).small().h(px(420.)))
                .into_any_element(),
            _ => self.render_review_summary(cx),
        };
        let mut dialog = div()
            .key_context("PeckerDialog")
            .track_focus(&self.dialog_focus)
            .w(px(760.))
            .h(px(620.))
            .max_h(relative(0.85))
            .max_w(relative(0.9))
            .rounded_lg()
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .flex()
            .flex_col()
            .child(
                div()
                    .p_3()
                    .border_b_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(tabs)
                    .child(
                        Button::new("close-details")
                            .small()
                            .ghost()
                            .label("×")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dialog_open = false;
                                this.focus.focus(window);
                                cx.notify();
                            })),
                    ),
            );
        if let Some(status) = self.render_save_status(cx) {
            dialog = dialog.child(status);
        }
        if let Some(error) = &self.error {
            dialog = dialog.child(
                div()
                    .p_3()
                    .bg(p.deleted_bg)
                    .text_color(p.deleted_on_soft)
                    .child(error.clone()),
            );
        }
        dialog = dialog
            .child(
                div()
                    .id(("details-content", self.tab))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.dialog_scroll)
                    .child(content),
            )
            .child(
                div()
                    .p_3()
                    .border_t_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        Button::new("draft-recovery")
                            .small()
                            .ghost()
                            .selected(
                                self.preferences.persist_drafts || self.session.persist_drafts,
                            )
                            .disabled(self.session.persist_drafts)
                            .label(
                                if self.preferences.persist_drafts || self.session.persist_drafts {
                                    "✓ Recover drafts"
                                } else {
                                    "Enable draft recovery"
                                },
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preferences.persist_drafts = !this.preferences.persist_drafts;
                                this.save_preferences();
                                this.save_draft(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("dialog-cancel-review")
                                    .small()
                                    .label("Cancel review")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.request_cancel(window, cx)
                                    })),
                            )
                            .when(self.tab == 0, |footer| {
                                footer.child(
                                    Button::new("submit-review")
                                        .small()
                                        .primary()
                                        .label(if self.busy {
                                            "Saving…"
                                        } else {
                                            "Submit review"
                                        })
                                        .disabled(self.busy || self.loading)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.finish(true, cx)),
                                        ),
                                )
                            }),
                    ),
            );
        div()
            .id("details-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000088))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(dialog)
            .into_any_element()
    }
}

impl Review {
    fn render_workspace(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let files =
            AnyView::from(self.files_pane.clone()).cached(StyleRefinement::default().size_full());
        let code = if let Some(comparison) = &self.comparison {
            h_resizable("review-and-comparison")
                .child(
                    resizable_panel()
                        .size_range(px(200.)..px(10000.))
                        .child(self.diff_pane.clone()),
                )
                .child(
                    resizable_panel()
                        .size_range(px(200.)..px(10000.))
                        .child(comparison.clone()),
                )
                .into_any_element()
        } else {
            self.diff_pane.clone().into_any_element()
        };
        let header = self.render_review_header(cx);
        let content = match self.preferences.pane_layout {
            PaneLayout::Code => code,
            PaneLayout::Navigation => files.into_any_element(),
            PaneLayout::Both | PaneLayout::Top => h_resizable("files-and-code")
                .on_resize(cx.listener(
                    |this, state: &Entity<gpui_component::resizable::ResizableState>, _, cx| {
                        if let Some(width) = state.read(cx).sizes().first() {
                            this.preferences.files_width = f32::from(*width);
                            this.save_preferences();
                        }
                    },
                ))
                .child(
                    resizable_panel()
                        .size(px(self.preferences.files_width))
                        .size_range(px(180.)..px(520.))
                        .child(files),
                )
                .child(
                    resizable_panel()
                        .size_range(px(400.)..px(10000.))
                        .child(code),
                )
                .into_any_element(),
        };
        div()
            .debug_selector(|| "review-workspace".into())
            .rounded(px(WORKSPACE_RADIUS))
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .child(header)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::new(self.preferences.color_theme());
        let layout = self.preferences.pane_layout;
        let width = self.preferences.sidebar_width.clamp(220., 500.);
        let navigation =
            AnyView::from(self.commits_pane.clone()).cached(StyleRefinement::default().size_full());
        let main = self.render_workspace(cx);
        let mut body = div().relative().size_full();
        body = match layout {
            PaneLayout::Both | PaneLayout::Navigation => body
                .flex()
                .child(
                    div()
                        .relative()
                        .w(px(width))
                        .flex_shrink_0()
                        .h_full()
                        .child(div().size_full().pr(px(WORKSPACE_GAP)).child(navigation))
                        .child(
                            div()
                                .id("sidebar-resize-handle")
                                .debug_selector(|| "sidebar-resize-handle".into())
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .w(px(WORKSPACE_GAP))
                                .cursor_col_resize()
                                .occlude()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                        this.sidebar_resize = Some((event.position.x, width));
                                        cx.stop_propagation();
                                    }),
                                ),
                        ),
                )
                .child(div().flex_1().min_w_0().h_full().child(main)),
            PaneLayout::Code => body.child(main),
            PaneLayout::Top => {
                let height = self.preferences.top_navigation_height.clamp(
                    144.,
                    (f32::from(window.viewport_size().height) * 0.5).max(144.),
                );
                body.flex()
                    .flex_col()
                    .child(div().h(px(height)).flex_shrink_0().child(navigation))
                    .child(
                        div()
                            .id("top-resize-handle")
                            .debug_selector(|| "top-resize-handle".into())
                            .h(px(WORKSPACE_GAP))
                            .flex_shrink_0()
                            .cursor_row_resize()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.top_resize = Some((event.position.y, height));
                                    cx.stop_propagation();
                                }),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(main))
            }
        };
        if layout == PaneLayout::Code && self.peek_open {
            let width = (width + self.preferences.files_width)
                .min(f32::from(window.viewport_size().width) - 32.);
            body = body.child(
                div()
                    .id("navigation-peek")
                    .debug_selector(|| "navigation-peek".into())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(width))
                    .rounded(px(WORKSPACE_RADIUS))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.panel)
                    .shadow_lg()
                    .occlude()
                    .overflow_hidden()
                    .on_hover(cx.listener(|this, hovered, window, cx| {
                        this.peek_navigation(true, *hovered, window, cx)
                    }))
                    .flex()
                    .child(
                        div()
                            .w(px(self.preferences.sidebar_width.clamp(220., 500.)))
                            .flex_shrink_0()
                            .h_full()
                            .child(self.commits_pane.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.files_pane.clone()),
                    ),
            );
        }
        body.into_any_element()
    }
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::new(self.preferences.color_theme());
        let active = self.loading || self.active_save.is_some() || self.busy;
        self.activity.update(cx, |indicator, cx| {
            indicator.set_active(active, p.muted, cx)
        });
        let mut root = keyboard::actions(div(), cx)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.canvas)
            .text_color(p.text)
            .text_size(px(13.))
            .font_family(UI_FONT_FAMILY)
            .key_context("Pecker")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some((origin, width)) = this.sidebar_resize {
                    let max = (f32::from(window.viewport_size().width) - 640.).clamp(220., 500.);
                    this.preferences.sidebar_width =
                        (width + f32::from(event.position.x - origin)).clamp(220., max);
                    cx.notify();
                }
                if let Some((origin, height)) = this.top_resize {
                    this.preferences.top_navigation_height =
                        (height + f32::from(event.position.y - origin)).clamp(
                            144.,
                            (f32::from(window.viewport_size().height) * 0.5).max(144.),
                        );
                    cx.notify();
                }
                if let Some((origin, height)) = this.navigation_resize {
                    let max = (f32::from(window.viewport_size().height) - 240.).max(160.);
                    this.preferences.navigation_height =
                        (height + f32::from(event.position.y - origin)).clamp(160., max);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let horizontal = this.sidebar_resize.take().is_some();
                    let vertical = this.navigation_resize.take().is_some();
                    let top = this.top_resize.take().is_some();
                    if horizontal || vertical || top {
                        this.save_preferences();
                    }
                    this.finish_line_selection(window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let horizontal = this.sidebar_resize.take().is_some();
                    let vertical = this.navigation_resize.take().is_some();
                    let top = this.top_resize.take().is_some();
                    if horizontal || vertical || top {
                        this.save_preferences();
                    }
                    this.finish_line_selection(window, cx);
                }),
            )
            .child(self.render_topbar(cx));
        if !self.dialog_open
            && let Some(status) = self.render_save_status(cx)
        {
            root = root.child(status);
        }
        if let Some(error) = &self.error {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_2()
                    .bg(p.deleted_bg)
                    .text_color(p.deleted_on_soft)
                    .text_size(px(12.))
                    .child(error.clone())
                    .child(
                        Button::new("dismiss-error")
                            .small()
                            .ghost()
                            .label("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        root = root.child(div().flex_1().min_h_0().p_2().child(self.render_body(window, cx)))
            .child(div().flex().items_center().justify_between().gap_2().px_3().h(px(28.)).flex_shrink_0().bg(p.canvas).border_t_1().border_color(p.border_subtle).text_size(px(10.)).text_color(p.muted)
                .child(format!("{} → {} · {} commits · {} open threads", short(self.session.snapshot.range.merge_base_oid.as_str()), short(self.session.snapshot.range.tip_oid.as_str()), self.session.snapshot.commits.len(), self.open_thread_count()))
                .child(div().flex().items_center().gap_2()
                    .when(active, |row| row.child(self.activity.clone()))
                    .child(if self.loading { "Loading review…".to_owned() } else if self.pending_finish.is_some() {
                    "Finishing after saving…".to_owned()
                } else if self.active_save.is_some() {
                    "Saving…".to_owned()
                } else {
                    self.notice.clone().unwrap_or_else(|| "j/k Move · c Comment · v Select lines · Ctrl-h/l Panes · Space Next file · ? Keys".into())
                })));
        if self.dialog_open {
            root = root.child(self.render_details_dialog(cx));
        }
        if self.show_help {
            root = root.child(self.render_help());
        }
        if let Some(palette) = self.render_command_palette(cx) {
            root = root.child(palette);
        }
        if self.confirm_cancel {
            root = root.child(div().id("cancel-backdrop").absolute().inset_0().flex().items_center().justify_center().bg(rgba(0x00000088)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                div().key_context("PeckerConfirm").track_focus(&self.confirm_focus).w(px(440.)).p_5().rounded_lg().bg(p.panel).border_1().border_color(p.border).shadow_lg().flex().flex_col().gap_4()
                    .child("Cancel this review?  (y / n)")
                    .child(div().text_color(p.muted).child(if self.preferences.persist_drafts || self.session.persist_drafts { "A cancellation result will be written. Your local draft will be retained." } else { "A cancellation result will be written. Draft recovery is disabled, so unsent feedback will be lost." }))
                    .child(div().flex().justify_end().gap_2()
                        .child(Button::new("keep-reviewing").small().label("Keep reviewing").on_click(cx.listener(|this, _, _, cx| { this.pending_finish = None; this.confirm_cancel = false; cx.notify(); })))
                        .child(Button::new("confirm-cancel").small().danger().label("Cancel review").on_click(cx.listener(|this, _, _, cx| this.finish(false, cx)))))
            ));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::literal_matches;

    fn contrast(a: gpui::Hsla, b: gpui::Hsla) -> f32 {
        let luminance = |color: gpui::Hsla| {
            let c = color.to_rgb();
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            linear(c.r) * 0.2126 + linear(c.g) * 0.7152 + linear(c.b) * 0.0722
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn status_marks_and_text_read_on_their_own_backgrounds_in_all_themes() {
        for theme in [
            super::ColorTheme::Nord,
            super::ColorTheme::Ayu,
            super::ColorTheme::Light,
        ] {
            let p = super::Palette::new(theme);
            for mark in [p.added_mark, p.deleted_mark, p.warning_mark] {
                assert!(contrast(mark, p.background) >= 3.);
            }
            assert!(contrast(p.added_on_soft, p.added_bg) >= 4.5);
            assert!(contrast(p.deleted_on_soft, p.deleted_bg) >= 4.5);
            assert!(contrast(p.text, p.background) >= 4.5);
            assert!(contrast(p.muted, p.background) >= 4.5);
            assert!(contrast(p.selected_added, p.text) >= 4.5);
            assert!(contrast(p.selected_deleted, p.text) >= 4.5);
        }
    }

    #[test]
    fn ayu_comments_stay_readable_on_context_lines_and_diff_highlights() {
        let p = super::Palette::new(super::ColorTheme::Ayu);
        let comment = gpui::Hsla::from(gpui::rgb(crate::ayu::COMMENT));
        let word_fill =
            |color| gpui::Hsla::from(gpui::rgb(color)).opacity(crate::ayu::WORD_CHANGE_OPACITY);
        for background in [
            p.background,
            p.selected,
            p.added_bg,
            p.deleted_bg,
            p.added_bg.blend(word_fill(crate::ayu::ADDED)),
            p.deleted_bg.blend(word_fill(crate::ayu::REMOVED)),
        ] {
            assert!(
                contrast(comment, background) >= 4.5,
                "Ayu comment contrast: {}",
                contrast(comment, background)
            );
        }
    }

    #[test]
    fn literal_search_keeps_original_utf8_coordinates_when_case_folding_expands() {
        let matches = literal_matches("İSTANBUL and Straße", "İs", false);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0], 0..3);
        assert_eq!(
            literal_matches("αβ ALPHA alpha", "alpha", false),
            [5..10, 11..16]
        );
        assert!(literal_matches("Alpha", "alpha", true).is_empty());
        assert!(literal_matches("anything", "", false).is_empty());
    }
}

#[cfg(test)]
mod interaction_tests {
    use std::path::PathBuf;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32},
    };

    use gpui::{AppContext, Focusable, Modifiers, TestAppContext};
    use pecker::diff::{ChangeStatus, ChangedFile, parse_unified_patch};
    use pecker::domain::{ObjectId, ReviewResult};
    use pecker::session::{AppState, ChangedFileResponse, FileDiffResponse};
    use pecker::vcs::Snapshot;

    use super::Review;
    use crate::model::{DiffRow, FileView};
    use pecker::domain::DiffSide;

    fn review_window<'a>(
        cx: &'a mut TestAppContext,
        patch: &str,
    ) -> (gpui::Entity<Review>, &'a mut gpui::VisualTestContext) {
        review_window_with_store(cx, patch, None)
    }

    fn review_window_with_store<'a>(
        cx: &'a mut TestAppContext,
        patch: &str,
        store: Option<crate::model::Store>,
    ) -> (gpui::Entity<Review>, &'a mut gpui::VisualTestContext) {
        let patch = patch.to_owned();
        cx.update(super::initialize_ui);
        let result: ReviewResult =
            serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                .unwrap();
        let session = Arc::new(AppState {
            snapshot: Snapshot {
                repository: result.repository,
                vcs: result.vcs,
                range: result.range,
                commits: vec![],
                warnings: vec![],
            },
            review_id: result.review_id,
            output: PathBuf::from("unused-ui-test-output"),
            completed: AtomicBool::new(false),
            context: None,
            persist_drafts: false,
            round: None,
        });
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let saved = slot.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|cx| {
                let mut view = Review::with_storage(
                    session,
                    Arc::new(AtomicI32::new(2)),
                    store,
                    None,
                    window,
                    cx,
                );
                view.generation += 1;
                view.loading = false;
                view.files = vec![FileView::new(FileDiffResponse {
                    file: ChangedFileResponse {
                        file: ChangedFile {
                            path: "demo.rs".into(),
                            previous_path: None,
                            status: ChangeStatus::Modified,
                        },
                        revision_oid: ObjectId::parse("a".repeat(40)).unwrap(),
                    },
                    patch: parse_unified_patch(&patch).unwrap(),
                })];
                view.rebuild(cx);
                view
            });
            *saved.borrow_mut() = Some(view.clone());
            gpui_component::Root::new(view, window, cx)
        });
        let view = slot.borrow_mut().take().unwrap();
        (view, cx)
    }

    #[gpui::test]
    fn command_palette_jumps_to_a_file_and_runs_existing_actions(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let mut diff = view.files[0].diff.clone();
                diff.file.file.path = "nested/Extra.rs".into();
                view.files.push(FileView::new(diff));
                view.files[1].expanded = false;
                view.collapsed_directories.insert("nested".into());
                view.refresh_tree();
                view.rebuild(cx);
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(crate::keys::PALETTE_KEY);
        assert!(cx.debug_bounds("command-palette").is_some());
        cx.simulate_input("extra.RS");
        cx.simulate_keystrokes("down enter");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.command_palette.is_none());
            assert_eq!(view.selected_file, Some(1));
            assert!(view.files[1].expanded);
            assert!(!view.collapsed_directories.contains("nested"));
        });

        let split = cx.read(|cx| view.read(cx).preferences.split);
        cx.simulate_keystrokes(crate::keys::PALETTE_KEY);
        cx.simulate_input("split diff");
        cx.simulate_keystrokes("enter");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.command_palette.is_none());
            assert_ne!(view.preferences.split, split);
        });
    }

    #[gpui::test]
    fn command_palette_with_no_matches_preserves_the_previous_text_focus(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.run_until_parked();
        cx.update(|window, cx| {
            let filter = view.read(cx).editors.filter.clone();
            filter.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.simulate_input("demo");
        cx.simulate_keystrokes(crate::keys::PALETTE_KEY);
        cx.simulate_input("not-a-valid-result");
        cx.simulate_keystrokes("up down enter");
        assert!(cx.debug_bounds("palette-empty").is_some());
        cx.read(|cx| assert!(view.read(cx).command_palette.is_some()));
        cx.simulate_keystrokes("escape");
        cx.read(|cx| assert!(view.read(cx).command_palette.is_none()));
        cx.simulate_input(".rs");
        cx.read(|cx| {
            assert_eq!(
                view.read(cx).editors.filter.read(cx).value().as_str(),
                "demo.rs"
            )
        });
    }

    #[gpui::test]
    fn revisiting_a_scope_restores_prepared_files_and_ignores_pending_loads(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let prepared = view.files[0].presentation.lines[&(false, 3)].text.as_ptr();
                view.files[0].context.insert(
                    (0, true),
                    crate::model::ContextChunk {
                        loading: true,
                        ..Default::default()
                    },
                );
                // This commit is absent from the snapshot. Its asynchronous error must be ignored
                // after returning to the combined diff from the cache.
                view.load_scope(Some("b".repeat(40)), cx);
                assert!(view.loading);
                let cancelled = view.pending_scope_load.as_ref().unwrap().clone();
                view.load_scope(None, cx);
                assert!(cancelled.load(super::Ordering::Relaxed));
                assert!(view.pending_scope_load.is_none());
                assert!(!view.loading);
                assert_eq!(
                    view.files[0].presentation.lines[&(false, 3)].text.as_ptr(),
                    prepared
                );
                assert!(!view.files[0].context[&(0, true)].loading);
            })
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.error.is_none(), "{:?}", view.error);
            assert_eq!(view.scope, None);
            assert_eq!(view.selected_file, Some(0));
            assert!(!view.rows.is_empty());
        });
    }

    #[gpui::test]
    fn cached_scope_restores_current_review_marks_from_other_windows(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let store = crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                );
                view.store = Some(store);
                view.toggle_reviewed(0, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let file = view.files[0].diff.file.clone();
                for reviewed in [false, true] {
                    view.load_scope(Some("b".repeat(40)), cx);
                    view.store
                        .as_ref()
                        .unwrap()
                        .mark_reviewed(&file, None, reviewed)
                        .unwrap();
                    view.load_scope(None, cx);
                    assert!(!view.loading);
                    assert_eq!(view.is_reviewed(0), reviewed);
                    assert_eq!(view.files[0].expanded, !reviewed);
                }
            })
        });
        cx.run_until_parked();
        cx.read(|cx| assert!(view.read(cx).error.is_none()));
    }

    #[gpui::test]
    fn word_highlights_toggle_persists_without_moving_review_or_comparison(
        cx: &mut TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                ));
                view.select_file(0, false, cx);
                view.editors
                    .search
                    .update(cx, |input, cx| input.set_value("new", window, cx));
                view.search(cx);
            })
        });
        cx.run_until_parked();
        let before = cx.read(|cx| view.read(cx).list.logical_scroll_top());
        let toggle = cx.debug_bounds("word-highlights").unwrap();
        cx.simulate_click(toggle.center(), Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.preferences.word_highlights);
            assert!(
                !view
                    .store
                    .as_ref()
                    .unwrap()
                    .preferences()
                    .unwrap()
                    .word_highlights
            );
            assert_eq!(view.selected_file, Some(0));
            assert_eq!(view.matches.len(), 1);
            assert_eq!(view.list.logical_scroll_top().item_ix, before.item_ix);
            assert_eq!(
                view.list.logical_scroll_top().offset_in_item,
                before.offset_in_item
            );
        });
        cx.update(|_, cx| view.update(cx, |view, cx| view.pin_file(0, cx)));
        cx.run_until_parked();
        let comparison = cx.read(|cx| view.read(cx).comparison.clone().unwrap());
        let pinned_before = cx.read(|cx| comparison.read(cx).list.logical_scroll_top());
        // The View menu dispatches the same action, including with a comparison open.
        cx.update(|window, cx| window.dispatch_action(Box::new(super::ToggleWordHighlights), cx));
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.preferences.word_highlights);
            assert!(
                view.store
                    .as_ref()
                    .unwrap()
                    .preferences()
                    .unwrap()
                    .word_highlights
            );
            let pane = comparison.read(cx);
            assert_eq!(pane.path, "demo.rs");
            assert_eq!(
                pane.list.logical_scroll_top().item_ix,
                pinned_before.item_ix
            );
            assert_eq!(
                pane.list.logical_scroll_top().offset_in_item,
                pinned_before.offset_in_item
            );
        });
    }

    #[gpui::test]
    fn next_unreviewed_skips_marks_wraps_and_reveals_collapsed_folders(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let diff = view.files[0].diff.clone();
                view.files = ["a.rs", "b.rs", "nested/c.rs"]
                    .map(|path| {
                        let mut diff = diff.clone();
                        diff.file.file.path = path.into();
                        FileView::new(diff)
                    })
                    .into();
                view.set_reviewed(1, true, cx);
                view.collapsed_directories.insert("nested".into());
                view.rebuild(cx);
                view.select_file(0, true, cx);
            })
        });
        cx.run_until_parked();
        let next = cx.debug_bounds("next-unreviewed").unwrap();
        cx.simulate_click(next.center(), Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.selected_file, Some(2));
            assert_eq!(view.remaining_files(), [0, 2]);
            assert!(!view.collapsed_directories.contains("nested"));
            assert!(view.tree_cursor.is_some());
        });
        cx.update(|window, cx| view.read(cx).focus.focus(window));
        cx.simulate_keystrokes("space");
        cx.read(|cx| assert_eq!(view.read(cx).selected_file, Some(0)));
        cx.simulate_keystrokes("shift-space");
        cx.read(|cx| assert_eq!(view.read(cx).selected_file, Some(2)));
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.navigation_filter = crate::navigation::Filter::new("a.rs");
                view.refresh_tree();
                view.next_unreviewed(false, cx);
                assert_eq!(view.selected_file, Some(0));
                assert_eq!(view.remaining_files(), [0]);
                view.set_reviewed(0, true, cx);
                view.next_unreviewed(false, cx);
                assert!(view.notice.as_deref().unwrap().contains("current filter"));
                assert_eq!(view.selected_file, Some(0));
                view.navigation_filter = Default::default();
                view.set_reviewed(2, true, cx);
                view.next_unreviewed(false, cx);
                assert!(view.notice.as_deref().unwrap().contains("All files"));
            })
        });
    }

    #[gpui::test]
    fn unreviewed_shortcuts_leave_input_spaces_alone(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.select_file(0, false, cx);
                view.editors
                    .filter
                    .update(cx, |input, cx| input.focus(window, cx));
            })
        });
        cx.simulate_keystrokes("space");
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.editors.filter.read(cx).value().as_str(), " ");
            assert!(view.notice.is_none());
        });
    }

    #[gpui::test]
    fn pinned_comparison_keeps_content_and_scroll_across_scope_changes(cx: &mut TestAppContext) {
        let patch = format!(
            "@@ -1,80 +1,80 @@\n{}",
            (0..80).map(|i| format!(" line{i}\n")).collect::<String>()
        );
        let (view, cx) = review_window(cx, &patch);
        cx.update(|_, cx| view.update(cx, |view, cx| view.select_file(0, false, cx)));
        cx.run_until_parked();
        let original_toolbar = cx.debug_bounds("diff-toolbar").unwrap();
        let pin = cx.debug_bounds("pin-file").unwrap();
        cx.simulate_click(pin.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("comparison-pane").is_some());
        let comparison = cx.read(|cx| view.read(cx).comparison.clone().unwrap());
        cx.update(|_, cx| {
            comparison.update(cx, |pane, cx| {
                pane.list.scroll_to(gpui::ListOffset {
                    item_ix: 40,
                    offset_in_item: gpui::px(0.),
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
        let pinned_offset = cx.read(|cx| comparison.read(cx).list.logical_scroll_top().item_ix);
        assert!(pinned_offset > 0);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let mut diff = view.files[0].diff.clone();
                diff.file.file.path = "caller.rs".into();
                view.scope = Some("b".repeat(40));
                view.selected_file = None;
                view.install_scope_files(vec![FileView::new(diff)], cx);
                view.preferences.appearance = Some(crate::model::Appearance::Ayu);
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let pane = comparison.read(cx);
            assert_eq!(pane.path, "demo.rs");
            assert_eq!(pane.scope, None);
            assert_eq!(pane.presentation.lines[&(false, 1)].text.as_str(), "line0");
            assert_eq!(pane.list.logical_scroll_top().item_ix, pinned_offset);
            assert_eq!(view.read(cx).files[0].diff.file.file.path, "caller.rs");
        });
        // Pinning another file replaces the snapshot; the close control restores a single pane.
        cx.update(|_, cx| view.update(cx, |view, cx| view.pin_file(0, cx)));
        cx.run_until_parked();
        cx.read(|cx| {
            let pane = view.read(cx).comparison.as_ref().unwrap().read(cx);
            assert_eq!(pane.path, "caller.rs");
            assert_eq!(
                pane.scope.as_deref(),
                Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
            );
        });
        let close = cx.debug_bounds("unpin-file").unwrap();
        cx.simulate_click(close.center(), Modifiers::none());
        cx.run_until_parked();
        cx.read(|cx| assert!(view.read(cx).comparison.is_none()));
        assert_eq!(
            cx.debug_bounds("diff-toolbar").unwrap().size.width,
            original_toolbar.size.width
        );
    }

    #[gpui::test]
    fn loading_placeholders_keep_pane_headers_and_hide_stale_actions(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.run_until_parked();
        let files_heading = cx.debug_bounds("files-heading").unwrap();
        let diff_toolbar = cx.debug_bounds("diff-toolbar").unwrap();
        let file_row = cx.debug_bounds("file-row-0").unwrap();
        let code_line = cx.debug_bounds("feedback-line").unwrap();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.selected_file = None;
                view.loading = true;
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("files-heading").unwrap(), files_heading);
        assert_eq!(cx.debug_bounds("diff-toolbar").unwrap(), diff_toolbar);
        assert!(cx.debug_bounds("files-loading-placeholder").is_some());
        assert!(cx.debug_bounds("diff-loading-placeholder").is_some());
        // GPUI retains old debug bounds; exercise the old hit targets instead.
        cx.simulate_click(file_row.center(), Modifiers::none());
        cx.simulate_click(code_line.center(), Modifiers::none());
        cx.read(|cx| {
            assert!(view.read(cx).selected_file.is_none());
            assert!(view.read(cx).draft.anchor.is_none());
        });
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let diff = view.files[0].diff.clone();
                view.install_scope_files(vec![FileView::new(diff)], cx);
            })
        });
        cx.run_until_parked();
        cx.read(|cx| assert!(!view.read(cx).loading));
        cx.simulate_click(file_row.center(), Modifiers::none());
        cx.read(|cx| assert_eq!(view.read(cx).selected_file, Some(0)));
        cx.simulate_click(code_line.center(), Modifiers::none());
        cx.read(|cx| assert!(view.read(cx).draft.anchor.is_some()));
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.loading = true;
                view.selected_file = None;
                view.install_scope_files(vec![], cx);
            })
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.loading);
            assert!(view.rows.is_empty());
            assert!(view.files.is_empty());
        });
    }

    #[gpui::test]
    fn clicking_code_opens_a_focused_inline_prompt_and_cancel_clears_it(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, "@@ -1,2 +1,2 @@\n first\n-old\n+new\n");
        cx.run_until_parked();
        let file = cx.debug_bounds("file-row-0").expect("file row is rendered");
        cx.simulate_click(file.center(), Modifiers::none());
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert_eq!(view.selected_file, Some(0));
            assert!(view.files_focus.is_focused(window));
        });
        let line = cx
            .debug_bounds("feedback-line")
            .expect("code line is rendered");
        cx.simulate_click(line.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("inline-feedback-prompt").is_some());
        cx.update(|window, cx| {
            assert_eq!(view.read(cx).selected_file, Some(0));
            assert!(!view.read(cx).files_focus.is_focused(window));
            assert!(
                view.read(cx)
                    .editors
                    .feedback
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window),
                "inline editor is focused"
            )
        });
        cx.simulate_input("Explain this change");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.composer_open);
            assert_eq!(view.draft.anchor.as_ref().unwrap().start_line, 1);
            assert_eq!(
                view.editors.feedback.read(cx).value().as_str(),
                "Explain this change"
            );
        });
        cx.update(|window, cx| view.update(cx, |view, cx| view.cancel_prompt(window, cx)));
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.composer_open);
            assert!(view.draft.feedback.is_empty());
            assert!(view.draft.findings.is_empty());
        });
    }

    const RANGE_PATCH: &str = "@@ -1,5 +1,5 @@\n one\n two\n-old\n+new\n four\n five\n";

    #[gpui::test]
    fn layouts_preserve_review_state_and_restore_the_saved_choice(cx: &mut TestAppContext) {
        use crate::model::{PaneLayout, Store};
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                ));
                view.general_prompt(window, cx);
                view.editors.feedback.update(cx, |input, cx| {
                    input.set_value("Keep this draft", window, cx)
                });
            })
        });
        let original_width = cx.debug_bounds("review-workspace").unwrap().size.width;
        let original = cx.read(|cx| {
            let view = view.read(cx);
            (
                view.files[0].presentation.lines[&(false, 3)].text.as_ptr(),
                view.generation,
                view.selected_file,
            )
        });
        for layout in [
            PaneLayout::Code,
            PaneLayout::Navigation,
            PaneLayout::Top,
            PaneLayout::Both,
        ] {
            cx.update(|_, cx| view.update(cx, |view, cx| view.set_layout(layout, cx)));
            cx.run_until_parked();
            cx.read(|cx| {
                let view = view.read(cx);
                assert_eq!(
                    view.store
                        .as_ref()
                        .unwrap()
                        .preferences()
                        .unwrap()
                        .pane_layout,
                    layout
                );
                assert_eq!(
                    view.editors.feedback.read(cx).value().as_str(),
                    "Keep this draft"
                );
                assert_eq!(
                    view.files[0].presentation.lines[&(false, 3)].text.as_ptr(),
                    original.0
                );
                assert_eq!(
                    (view.generation, view.selected_file),
                    (original.1, original.2)
                );
            });
            if layout == PaneLayout::Code {
                assert!(cx.debug_bounds("review-workspace").unwrap().size.width > original_width);
            } else if layout == PaneLayout::Top {
                assert!(
                    cx.debug_bounds("commit-pane").unwrap().bottom()
                        < cx.debug_bounds("review-workspace").unwrap().top()
                );
            }
        }
        cx.update(|_, cx| view.update(cx, |view, cx| view.set_layout(PaneLayout::Code, cx)));
        let snapshot = cx.read(|cx| view.read(cx).session.snapshot.clone());
        let mut app = cx.cx.clone();
        let (reopened, cx) = review_window_with_store(
            &mut app,
            RANGE_PATCH,
            Some(Store::at(directory.path().into(), &snapshot, "feature")),
        );
        cx.read(|cx| assert_eq!(reopened.read(cx).preferences.pane_layout, PaneLayout::Code));
    }

    #[gpui::test]
    fn code_focus_peeks_after_a_delay_without_resizing_and_can_be_pinned(cx: &mut TestAppContext) {
        use crate::model::PaneLayout;
        use std::time::Duration;
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| view.update(cx, |view, cx| view.set_layout(PaneLayout::Code, cx)));
        let width = cx.debug_bounds("review-workspace").unwrap().size.width;
        let toggle = cx.debug_bounds("toggle-navigation").unwrap().center();
        cx.simulate_mouse_move(toggle, None, Modifiers::none());
        cx.executor().advance_clock(Duration::from_millis(299));
        cx.run_until_parked();
        cx.read(|cx| assert!(!view.read(cx).peek_open));
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        cx.read(|cx| assert!(view.read(cx).peek_open));
        assert_eq!(
            cx.debug_bounds("review-workspace").unwrap().size.width,
            width
        );
        let overlay = cx.debug_bounds("navigation-peek").unwrap();
        cx.simulate_mouse_move(overlay.center(), None, Modifiers::none());
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        cx.read(|cx| assert!(view.read(cx).peek_open));
        cx.update(|window, cx| view.read(cx).files_focus.focus(window));
        cx.simulate_mouse_move(
            gpui::point(gpui::px(1300.), gpui::px(850.)),
            None,
            Modifiers::none(),
        );
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        cx.read(|cx| assert!(!view.read(cx).peek_open));
        cx.update(|window, cx| assert!(view.read(cx).focus.is_focused(window)));
        // A short pass over the control must not open it later.
        cx.simulate_mouse_move(toggle, None, Modifiers::none());
        cx.simulate_mouse_move(
            gpui::point(gpui::px(1300.), gpui::px(850.)),
            None,
            Modifiers::none(),
        );
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        cx.read(|cx| assert!(!view.read(cx).peek_open));
        cx.simulate_click(toggle, Modifiers::none());
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(view.read(cx).preferences.pane_layout, PaneLayout::Both);
            assert!(!view.read(cx).peek_open);
        });
    }

    #[gpui::test]
    fn layout_menu_keyboard_and_file_activation_reveal_the_right_panes(cx: &mut TestAppContext) {
        use crate::model::PaneLayout;
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let target = cx.debug_bounds("layout-menu").unwrap().center();
        cx.simulate_click(target, Modifiers::none());
        cx.simulate_keystrokes("down down down enter");
        cx.read(|cx| assert_eq!(view.read(cx).preferences.pane_layout, PaneLayout::Code));
        cx.dispatch_action(super::ToggleNavigation);
        cx.read(|cx| assert_eq!(view.read(cx).preferences.pane_layout, PaneLayout::Both));
        cx.dispatch_action(super::TogglePreview);
        cx.read(|cx| {
            assert_eq!(
                view.read(cx).preferences.pane_layout,
                PaneLayout::Navigation
            )
        });
        let file = cx.debug_bounds("file-row-0").unwrap().center();
        cx.simulate_click(file, Modifiers::none());
        cx.read(|cx| {
            assert_eq!(view.read(cx).preferences.pane_layout, PaneLayout::Both);
            assert_eq!(view.read(cx).selected_file, Some(0));
        });
        let target = cx.debug_bounds("diff-view-menu").unwrap().center();
        cx.simulate_click(target, Modifiers::none());
        cx.simulate_keystrokes("down down down enter");
        cx.read(|cx| assert!(!view.read(cx).preferences.word_highlights));
    }

    #[gpui::test]
    fn empty_states_clear_filters_and_recover_resolved_conversations(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let filter = cx.debug_bounds("navigation-filter").unwrap().center();
        cx.simulate_click(filter, Modifiers::none());
        cx.simulate_input("no-such-file");
        let target = cx.debug_bounds("empty-files-clear").unwrap().center();
        cx.simulate_click(target, Modifiers::none());
        cx.read(|cx| {
            assert!(view.read(cx).navigation_filter.is_empty());
            assert!(view.read(cx).editors.filter.read(cx).value().is_empty());
            assert_eq!(view.read(cx).file_tree.len(), 1);
        });
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                saved_thread(view, 2, None);
                view.resolve_thread(0, cx);
            })
        });
        cx.run_until_parked();
        cx.read(|cx| assert!(view.read(cx).thread_entries().is_empty()));
        let target = cx.debug_bounds("empty-threads-action").unwrap().center();
        cx.simulate_click(target, Modifiers::none());
        cx.read(|cx| {
            assert!(view.read(cx).show_resolved_threads);
            assert_eq!(view.read(cx).thread_entries().len(), 1);
            assert!(view.read(cx).thread_resolved(0));
        });
    }

    #[gpui::test]
    fn messages_and_typing_update_before_background_saves_complete(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                ));
                view.preferences.persist_drafts = true;
                // Hold the queue as though a disk write were still in flight.
                view.active_save = Some(super::SaveJob::Draft(Default::default()));
                view.general_prompt(window, cx);
                for body in ["First message", "Second message", "Third message"] {
                    if !view.draft.findings.is_empty() {
                        view.reply_to_finding(0, window, cx);
                    }
                    view.editors
                        .feedback
                        .update(cx, |input, cx| input.set_value(body, window, cx));
                    view.add_finding(window, cx);
                    assert!(!view.composer_open);
                    assert!(view.editors.feedback.read(cx).value().is_empty());
                }
                assert_eq!(view.conversation(0).unwrap().messages.len(), 3);
                assert!(view.store.as_ref().unwrap().threads().unwrap().is_empty());
                view.general_prompt(window, cx);
                view.editors.feedback.update(cx, |input, cx| {
                    input.set_value("Next unsent message", window, cx)
                });
                view.save_draft(cx);
                assert_eq!(view.draft.feedback, "Next unsent message");
                assert_eq!(
                    view.pending_saves.len(),
                    2,
                    "coalesce conversation and draft snapshots"
                );
                view.finish(false, cx);
                assert_eq!(view.pending_finish, Some(false));
                assert!(!view.busy, "waiting for disk must not block input");
                assert!(!view.session.completed.load(super::Ordering::SeqCst));
                view.pending_finish = None;
                view.active_save = None;
                view.start_save(cx);
            });
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.failed_saves.is_empty());
            assert!(view.active_save.is_none());
            let store = view.store.as_ref().unwrap();
            let saved = store.threads().unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(
                saved[0]
                    .messages
                    .iter()
                    .map(|m| m.body.as_str())
                    .collect::<Vec<_>>(),
                ["First message", "Second message", "Third message"]
            );
            assert_eq!(
                store.draft().unwrap().unwrap().feedback,
                "Next unsent message"
            );
            assert_eq!(
                view.editors.feedback.read(cx).value().as_str(),
                "Next unsent message"
            );
        });
    }

    #[gpui::test]
    fn earlier_save_acknowledgements_preserve_new_replies_and_external_messages(
        cx: &mut TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                ));
                view.active_save = Some(super::SaveJob::Draft(Default::default()));
                view.general_prompt(window, cx);
                view.editors
                    .feedback
                    .update(cx, |input, cx| input.set_value("First message", window, cx));
                view.add_finding(window, cx);
                let original = view.conversation(0).unwrap().clone();
                // The first snapshot has reached disk, but its UI acknowledgement is delayed.
                let saved = view.store.as_ref().unwrap().save_thread(&original).unwrap();
                let mut external = saved.clone();
                external.reply("Reply from another window".into());
                view.store.as_ref().unwrap().save_thread(&external).unwrap();
                view.pending_saves.clear();
                view.active_save = Some(super::SaveJob::Conversation(original));
                view.reply_to_finding(0, window, cx);
                view.editors.feedback.update(cx, |input, cx| {
                    input.set_value("New local reply", window, cx)
                });
                view.add_finding(window, cx);
                view.complete_save(Ok(Some(saved)), cx);
                assert_eq!(
                    view.conversation(0).unwrap().messages.last().unwrap().body,
                    "New local reply"
                );
                assert_eq!(view.conversation(0).unwrap().messages.len(), 2);
            });
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.failed_saves.is_empty());
            let expected = [
                "First message",
                "Reply from another window",
                "New local reply",
            ];
            assert_eq!(
                view.conversation(0)
                    .unwrap()
                    .messages
                    .iter()
                    .map(|m| m.body.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                view.store.as_ref().unwrap().threads().unwrap()[0]
                    .messages
                    .iter()
                    .map(|m| m.body.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
        });
    }

    #[gpui::test]
    fn closing_a_review_waits_for_message_persistence(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let output = directory.path().join("result.json");
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.session = Arc::new(AppState {
                    snapshot: view.session.snapshot.clone(),
                    review_id: view.session.review_id,
                    output: output.clone(),
                    completed: AtomicBool::new(false),
                    context: None,
                    persist_drafts: false,
                    round: None,
                });
                view.store = Some(crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                ));
                view.active_save = Some(super::SaveJob::Draft(Default::default()));
                view.general_prompt(window, cx);
                view.editors.feedback.update(cx, |input, cx| {
                    input.set_value("Save before closing", window, cx)
                });
                view.add_finding(window, cx);
            });
        });
        // Flush programmatic input changes before the user confirms closing.
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.finish(false, cx);
                assert_eq!(view.pending_finish, Some(false));
                assert!(!view.session.completed.load(super::Ordering::SeqCst));
                assert!(!output.exists());
                view.active_save = None;
                view.start_save(cx);
            });
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.session.completed.load(super::Ordering::SeqCst));
            assert!(output.exists());
            assert_eq!(
                view.store.as_ref().unwrap().threads().unwrap()[0].messages[0].body,
                "Save before closing"
            );
        });
    }

    #[gpui::test]
    fn failed_message_saves_retain_text_and_retry_without_duplicates(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let blocked = directory.path().join("blocked");
        std::fs::write(&blocked, "not a directory").unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(crate::model::Store::at(
                    blocked.clone(),
                    &view.session.snapshot,
                    "feature",
                ));
                view.general_prompt(window, cx);
                view.editors.feedback.update(cx, |input, cx| {
                    input.set_value("Keep this message", window, cx)
                });
                view.add_finding(window, cx);
                assert_eq!(
                    view.conversation(0).unwrap().messages[0].body,
                    "Keep this message"
                );
                assert!(!view.composer_open);
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                assert_eq!(view.failed_saves.len(), 1);
                assert!(view.render_save_status(cx).is_some());
                view.finish(false, cx);
                assert!(!view.busy);
                assert!(!view.session.completed.load(super::Ordering::SeqCst));
                view.general_prompt(window, cx);
                view.editors
                    .feedback
                    .update(cx, |input, cx| input.set_value("A newer draft", window, cx));
                std::fs::remove_file(&blocked).unwrap();
            });
        });
        let retry = cx.debug_bounds("retry-saving").unwrap().center();
        cx.simulate_click(retry, Modifiers::none());
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.failed_saves.is_empty());
            assert_eq!(
                view.store.as_ref().unwrap().threads().unwrap()[0]
                    .messages
                    .len(),
                1
            );
            assert_eq!(
                view.editors.feedback.read(cx).value().as_str(),
                "A newer draft"
            );
        });
    }

    #[gpui::test]
    fn posting_anchored_feedback_does_not_wait_for_git_validation(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.general_prompt(window, cx);
                view.draft.anchor = Some(pecker::session::DraftAnchor {
                    path: "missing.rs".into(),
                    commit_oid: None,
                    side: pecker::domain::DiffSide::New,
                    start_line: 1,
                    end_line: 1,
                    hunk_header: "@@ -1 +1 @@".into(),
                });
                view.editors.feedback.update(cx, |input, cx| {
                    input.set_value("Check this line", window, cx)
                });
                view.add_finding(window, cx);
                assert_eq!(
                    view.conversation(0).unwrap().messages[0].body,
                    "Check this line"
                );
                assert!(!view.composer_open);
                assert!(
                    view.failed_saves.is_empty(),
                    "Git validation has not blocked submission"
                );
                assert!(view.active_save.is_some());
            });
        });
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.failed_saves.is_empty());
            assert!(view.active_save.is_none());
            assert_eq!(
                view.conversation(0).unwrap().messages[0].body,
                "Check this line"
            );
            assert_eq!(
                view.draft.findings[0].anchor.as_ref().unwrap().path,
                "missing.rs"
            );
        });
    }

    #[gpui::test]
    fn navigation_and_threads_resize_without_a_divider_line(cx: &mut TestAppContext) {
        use gpui::{MouseButton, point, px};
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let handle = cx.debug_bounds("navigation-resize-handle").unwrap();
        let before = cx.debug_bounds("threads-pane").unwrap();
        let to = handle.center() + point(px(0.), px(40.));
        cx.simulate_mouse_down(handle.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        let after = cx.debug_bounds("threads-pane").unwrap();
        assert_eq!(after.top() - before.top(), px(40.));
        cx.read(|cx| assert!(view.read(cx).navigation_resize.is_none()));
    }

    #[gpui::test]
    fn header_overflow_can_copy_the_file_path(cx: &mut TestAppContext) {
        let (_view, cx) = review_window(cx, RANGE_PATCH);
        let menu = cx.debug_bounds("file-menu-0").unwrap().center();
        cx.simulate_click(menu, Modifiers::none());
        cx.simulate_keystrokes("down down enter");
        cx.read(|cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()),
                Some("demo.rs".into())
            );
        });
    }

    #[gpui::test]
    fn zed_button_opens_the_repository_file_without_changing_its_review_state(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.files[0].diff.file.file.path = "src/café #1?.rs".into();
                view.set_reviewed(0, true, cx);
                view.files[0].expanded = false;
                view.rebuild(cx);
            });
        });
        let button = cx.debug_bounds("open-in-zed-0").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("zed://file/repo/pecker/src/caf%C3%A9%20%231%3F.rs")
        );
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.is_reviewed(0));
            assert!(!view.files[0].expanded);
        });
    }

    #[gpui::test]
    fn restored_review_marks_start_collapsed_including_the_initial_selection(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let directory = tempfile::tempdir().unwrap();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let store = crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                );
                let mut files = Vec::new();
                for (index, path) in ["demo.rs", "other.rs", "unreviewed.rs"]
                    .into_iter()
                    .enumerate()
                {
                    let mut diff = view.files[0].diff.clone();
                    diff.file.file.path = path.into();
                    if index < 2 {
                        store.mark_reviewed(&diff.file, None, true).unwrap();
                    }
                    files.push(FileView::new(diff));
                }
                view.store = Some(store);
                view.install_scope_files(files, cx);
            })
        });
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.selected_file, Some(0));
            assert!(view.is_reviewed(0) && view.is_reviewed(1));
            assert!(!view.files[0].expanded && !view.files[1].expanded);
            assert!(view.files[2].expanded);
            assert!(
                !view
                    .rows
                    .iter()
                    .any(|row| matches!(row, crate::model::DiffRow::Code { file: 0 | 1, .. }))
            );
        });
        let row = cx.debug_bounds("file-row-0").unwrap().center();
        cx.simulate_click(row, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.files[0].expanded && view.is_reviewed(0));
            assert!(!view.files[1].expanded);
        });
    }

    #[gpui::test]
    fn workspace_resizes_from_the_gap_without_a_border_crossing_the_corner(
        cx: &mut TestAppContext,
    ) {
        use gpui::{MouseButton, point, px};
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let handle = cx.debug_bounds("sidebar-resize-handle").unwrap();
        let before = cx.debug_bounds("review-workspace").unwrap();
        assert_eq!(handle.right(), before.left());
        let to = handle.center() + point(px(60.), px(0.));
        cx.simulate_mouse_down(handle.center(), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        let after = cx.debug_bounds("review-workspace").unwrap();
        assert_eq!(after.left() - before.left(), px(60.));
        cx.read(|cx| assert!(view.read(cx).sidebar_resize.is_none()));
    }

    #[gpui::test]
    fn conversations_reload_without_draft_recovery_and_resolve_without_losing_history(
        cx: &mut TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let snapshot = cx.read(|cx| view.read(cx).session.snapshot.clone());
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(crate::model::Store::at(
                    directory.path().into(),
                    &snapshot,
                    "feature",
                ));
                view.general_prompt(window, cx);
            })
        });
        cx.simulate_input("Why does cancellation retry?");
        cx.dispatch_action(super::Submit);
        let original_id = cx.read(|cx| view.read(cx).draft.findings[0].id);
        let reply = cx.debug_bounds("reply-to-thread-0").unwrap().center();
        cx.simulate_click(reply, Modifiers::none());
        cx.simulate_input("Please also cover a closed connection.");
        cx.dispatch_action(super::Submit);
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.draft.findings.len(), 1);
            assert_eq!(view.conversation(0).unwrap().messages.len(), 2);
            assert!(!view.composer_open);
            assert!(!view.preferences.persist_drafts);
        });
        cx.run_until_parked();
        let mut app = cx.cx.clone();
        let store = crate::model::Store::at(directory.path().into(), &snapshot, "feature");
        let (reopened, cx) = review_window_with_store(&mut app, RANGE_PATCH, Some(store));
        let payload = cx.update(|_, cx| reopened.update(cx, |view, cx| view.request(cx)));
        assert_eq!(payload.findings.len(), 1);
        assert_ne!(payload.findings[0].id, original_id);
        assert_eq!(payload.findings[0].thread_id, original_id);
        assert_eq!(payload.findings[0].conversation.len(), 2);
        assert_eq!(
            payload.findings[0].requested_change,
            "Please also cover a closed connection."
        );
        let expanded_height = cx
            .debug_bounds("saved-feedback-thread")
            .unwrap()
            .size
            .height;
        let resolve = cx.debug_bounds("resolve-thread-0").unwrap().center();
        cx.simulate_click(resolve, Modifiers::none());
        let collapsed_height = cx
            .debug_bounds("saved-feedback-thread")
            .unwrap()
            .size
            .height;
        assert!(
            collapsed_height < expanded_height,
            "resolving must collapse the conversation"
        );
        let history = cx.debug_bounds("thread-history-0").unwrap().center();
        cx.simulate_click(history, Modifiers::none());
        assert!(
            cx.debug_bounds("saved-feedback-thread")
                .unwrap()
                .size
                .height
                > collapsed_height
        );
        cx.read(|cx| {
            assert!(
                reopened.read(cx).thread_resolved(0),
                "viewing history must not reopen the thread"
            )
        });
        let payload = cx.update(|_, cx| reopened.update(cx, |view, cx| view.request(cx)));
        assert!(
            payload.findings.is_empty(),
            "closed conversations are not submitted as open feedback"
        );
        cx.read(|cx| {
            let view = reopened.read(cx);
            assert!(view.thread_entries().is_empty());
            assert_eq!(view.conversation(0).unwrap().messages.len(), 3);
        });
        let history = cx.debug_bounds("show-resolved-threads").unwrap().center();
        cx.simulate_click(history, Modifiers::none());
        cx.read(|cx| assert_eq!(reopened.read(cx).thread_entries().len(), 1));
        cx.run_until_parked();
        let saved = crate::model::Store::at(directory.path().into(), &snapshot, "feature")
            .threads()
            .unwrap();
        assert!(saved[0].resolved());
        assert_eq!(saved[0].messages.len(), 3);
    }

    #[gpui::test]
    fn restored_conversations_stay_inline_after_the_tip_and_hunk_change(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let snapshot = cx.read(|cx| view.read(cx).session.snapshot.clone());
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(crate::model::Store::at(
                    directory.path().into(),
                    &snapshot,
                    "feature",
                ));
                for (line, resolved) in [(2, false), (4, true)] {
                    saved_thread(view, line, Some("f".repeat(40)));
                    let mut finding = view.draft.findings.last().unwrap().clone();
                    finding.anchor.as_mut().unwrap().hunk_header =
                        "@@ -1,5 +1,5 @@ previous revision".into();
                    let mut thread = crate::threads::Thread::new(finding, "f".repeat(40));
                    if resolved {
                        thread.set_resolved(true);
                    }
                    view.save_conversation(thread, cx);
                }
            })
        });
        cx.run_until_parked();
        let mut app = cx.cx.clone();
        let store = crate::model::Store::at(directory.path().into(), &snapshot, "feature");
        let (reopened, cx) = review_window_with_store(&mut app, RANGE_PATCH, Some(store));
        cx.read(|cx| {
            let view = reopened.read(cx);
            assert_eq!(view.draft.findings.len(), 2);
            for (index, line) in [(0, 2), (1, 4)] {
                assert!(view.draft.findings[index].anchor.is_none());
                let row = view.rows.iter().position(|row| {
                    matches!(row, crate::model::DiffRow::Finding(i) if *i == index)
                }).unwrap();
                assert!(matches!(&view.rows[row - 1], crate::model::DiffRow::Code { new: Some(code), .. } if code.new_line == Some(line)));
                assert!(view.finding_location(index).unwrap().commit_oid.is_none());
            }
            assert!(view.thread_resolved(1));
        });
        cx.update(|window, cx| {
            reopened.update(cx, |view, cx| {
                view.files[0].expanded = false;
                view.rebuild(cx);
                view.go_to_thread(0, window, cx);
                assert!(view.files[0].expanded);
                assert_eq!(view.focused_thread, view.draft.findings[0].id);
                view.reply_to_finding(0, window, cx);
                let row = view
                    .rows
                    .iter()
                    .position(|row| matches!(row, crate::model::DiffRow::Finding(0)))
                    .unwrap();
                assert!(matches!(
                    view.rows[row + 1],
                    crate::model::DiffRow::Composer
                ));
                let payload = view.request(cx);
                assert_eq!(payload.findings.len(), 1);
                assert!(payload.findings[0].anchor.is_none());
            })
        });
    }

    #[gpui::test]
    fn sticky_headers_follow_scrolling_and_leave_with_their_files(cx: &mut TestAppContext) {
        use gpui::{ListOffset, ScrollDelta, ScrollWheelEvent, point, px};
        let patch = format!(
            "@@ -1,100 +1,100 @@\n{}",
            (1..=100)
                .map(|line| format!(" line {line}\n"))
                .collect::<String>()
        );
        let (view, cx) = review_window(cx, &patch);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let mut second = view.files[0].diff.clone();
                second.file.file.path = "other/demo.rs".into();
                view.files.push(FileView::new(second));
                view.rebuild(cx);
                view.select_file(1, false, cx);
            })
        });
        for (split, wrap) in [(false, true), (true, true), (false, false), (true, false)] {
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.preferences.split = split;
                    view.preferences.wrap = wrap;
                    view.rebuild(cx);
                    view.list.reset(view.rows.len());
                    view.list.scroll_to(ListOffset {
                        item_ix: 10,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let viewport = cx.debug_bounds("diff-viewport").unwrap();
            let header = cx.debug_bounds("sticky-file-header-0").unwrap();
            assert_eq!(
                header.top(),
                viewport.top() + px(super::PINNED_HEADER_INSET)
            );
            cx.read(|cx| {
                let view = view.read(cx);
                assert_eq!(
                    view.selected_file,
                    Some(1),
                    "the pinned file follows scrolling, not selection"
                );
                assert_eq!(view.sticky_header(), Some((0, px(0.))));
            });
            let before = cx.read(|cx| view.read(cx).list.scroll_px_offset_for_scrollbar().y);
            cx.simulate_event(ScrollWheelEvent {
                position: header.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(-40.))),
                ..Default::default()
            });
            let after = cx.read(|cx| view.read(cx).list.scroll_px_offset_for_scrollbar().y);
            assert!((f32::from(after - before).abs() - 40.).abs() < 1.);
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    // The card's bottom clips the header without moving its top edge.
                    let next = view.file_headers[1].0;
                    view.list.scroll_to(ListOffset {
                        item_ix: next - 2,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
            });
            cx.run_until_parked();
            // The test platform has no display-frame callback; draw the requested follow-up.
            cx.refresh().unwrap();
            cx.update(|_, _| {});
            let pushed = cx.debug_bounds("sticky-file-header-0").unwrap();
            assert_eq!(
                pushed.top(),
                viewport.top() + px(super::PINNED_HEADER_INSET)
            );
            let clip = cx.debug_bounds("sticky-header-clip").unwrap();
            assert!(clip.size.height < px(super::FILE_HEADER_HEIGHT + super::PINNED_HEADER_INSET));
            cx.read(|cx| {
                let view = view.read(cx);
                let end = view
                    .list
                    .bounds_for_item(view.file_headers[1].0 - 1)
                    .unwrap();
                assert_eq!(clip.bottom(), end.top());
            });
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    let next = view.file_headers[1].0;
                    view.list.scroll_to(ListOffset {
                        item_ix: next,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
            });
            cx.run_until_parked();
            cx.read(|cx| assert!(view.read(cx).sticky_header().is_none()));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    let next = view.file_headers[1].0;
                    view.list.scroll_to(ListOffset {
                        item_ix: next + 10,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
            });
            cx.run_until_parked();
            assert_eq!(
                cx.debug_bounds("sticky-file-header-1").unwrap().top(),
                viewport.top() + px(super::PINNED_HEADER_INSET)
            );
        }
        let reviewed = cx.debug_bounds("sticky-mark-reviewed-1").unwrap().center();
        cx.simulate_click(reviewed, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.is_reviewed(1));
            assert!(!view.files[1].expanded);
            assert!(!view.is_reviewed(0));
            assert!(view.files[0].expanded);
            assert!(
                !view.composer_open,
                "header clicks must not select the code underneath"
            );
        });
    }

    #[gpui::test]
    fn marking_reviewed_collapses_only_that_file_and_keeps_its_mark_when_reopened(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let mut diff = view.files[0].diff.clone();
                diff.file.file.path = "other.rs".into();
                view.files.push(FileView::new(diff));
                view.rebuild(cx);
                view.select_file(0, false, cx);
            });
        });
        let button = cx.debug_bounds("mark-reviewed-0").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.is_reviewed(0));
            assert!(!view.is_reviewed(1));
            assert!(!view.files[0].expanded);
            assert!(view.files[1].expanded);
            assert!(
                !view
                    .rows
                    .iter()
                    .any(|row| matches!(row, crate::model::DiffRow::Code { file: 0, .. }))
            );
            assert!(view.rows.contains(&crate::model::DiffRow::File(0)));
        });
        let button = cx.debug_bounds("mark-reviewed-0").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.is_reviewed(0));
            assert!(view.files[0].expanded);
            assert!(!view.is_reviewed(1));
            assert!(view.files[1].expanded);
            assert!(
                view.rows
                    .iter()
                    .any(|row| matches!(row, crate::model::DiffRow::Code { file: 0, .. }))
            );
        });
        let button = cx.debug_bounds("mark-reviewed-0").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        // Reopening a reviewed file must not clear its mark.
        let file = cx.debug_bounds("file-row-0").unwrap().center();
        cx.simulate_click(file, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.is_reviewed(0));
            assert!(view.files[0].expanded);
        });
        // Exercise the same action dispatched by F8: unmark, then mark again.
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(super::ToggleReviewed), cx);
        });
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.is_reviewed(0));
            assert!(view.files[0].expanded);
        });
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(super::ToggleReviewed), cx);
        });
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.is_reviewed(0));
            assert!(!view.files[0].expanded);
            assert!(view.files[1].expanded);
        });
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(super::ToggleReviewed), cx);
        });
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.is_reviewed(0));
            assert!(view.files[0].expanded);
            assert!(view.files[1].expanded);
        });
    }

    #[gpui::test]
    fn top_filter_preserves_the_diff_and_draft_and_file_crumb_restores_navigation(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.files[0].diff.file.file.path = "src/health.rs".into();
                let mut diff = view.files[0].diff.clone();
                diff.file.file.path = "tests/health.rs".into();
                view.files.push(FileView::new(diff));
                view.collapsed_directories.insert("tests".into());
                view.refresh_tree();
                view.rebuild(cx);
                view.select_file(0, false, cx);
                view.general_prompt(window, cx);
            })
        });
        cx.simulate_input("Unsent feedback remains intact");
        let before = cx.read(|cx| {
            let view = view.read(cx);
            (view.rows.clone(), view.draft.coverage.viewed_files.clone())
        });
        let filter = cx.debug_bounds("navigation-filter").unwrap().center();
        cx.simulate_click(filter, Modifiers::none());
        cx.simulate_input("TESTS health");
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(
                view.file_tree
                    .iter()
                    .filter_map(|row| match row {
                        crate::model::TreeRow::File { index, .. } => Some(*index),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                [1]
            );
            assert!(view.rows == before.0);
            assert_eq!(view.draft.coverage.viewed_files, before.1);
            assert_eq!(view.selected_file, Some(0));
            assert_eq!(view.draft.feedback, "Unsent feedback remains intact");
        });
        cx.update(|window, cx| window.dispatch_action(Box::new(super::Escape), cx));
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.navigation_filter.is_empty());
            assert!(view.collapsed_directories.contains("tests"));
        });
        cx.simulate_input("missing");
        cx.read(|cx| assert!(view.read(cx).file_tree.is_empty()));
        let crumb = cx.debug_bounds("navigation-crumb-3").unwrap().center();
        cx.simulate_click(crumb, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.navigation_filter.is_empty());
            assert_eq!(view.selected_file, Some(0));
            assert!(view.composer_open);
            assert_eq!(view.draft.feedback, "Unsent feedback remains intact");
        });
        assert!(cx.debug_bounds("diff-file-header-0").is_some());
    }

    #[gpui::test]
    fn threads_panel_jumps_to_saved_feedback_and_resumes_unsent_drafts(cx: &mut TestAppContext) {
        let patch = format!(
            "@@ -1,200 +1,200 @@\n{}",
            (1..=200)
                .map(|line| format!(" line {line}\n"))
                .collect::<String>()
        );
        let (view, cx) = review_window(cx, &patch);
        let saved = cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let id = saved_thread(view, 160, None);
                view.rebuild(cx);
                view.general_prompt(window, cx);
                id
            })
        });
        cx.simulate_input("Explain cancellation before retrying");
        cx.read(|cx| assert_eq!(view.read(cx).thread_entries().len(), 2));
        let nav = cx.debug_bounds("commit-pane").unwrap();
        let threads = cx.debug_bounds("threads-pane").unwrap();
        assert!(threads.top() > nav.bottom());
        let row = cx.debug_bounds("thread-entry-0").unwrap().center();
        cx.simulate_click(row, Modifiers::none());
        cx.read(|cx| assert_eq!(view.read(cx).focused_thread, Some(saved)));
        let feedback = cx.debug_bounds("saved-feedback-thread").unwrap();
        let viewport = cx.debug_bounds("diff-viewport").unwrap();
        assert!(feedback.top() >= viewport.top() && feedback.top() < viewport.bottom());
        let draft = cx.debug_bounds("draft-thread-entry").unwrap().center();
        cx.simulate_click(draft, Modifiers::none());
        cx.update(|window, cx| {
            let state = view.read(cx);
            assert_eq!(state.draft.feedback, "Explain cancellation before retrying");
            assert!(
                state
                    .editors
                    .feedback
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        cx.update(|window, cx| view.update(cx, |view, cx| view.add_finding(window, cx)));
        let general = cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.draft.findings.len(), 2);
            assert!(!view.composer_open);
            assert_eq!(view.thread_entries().len(), 2);
            view.draft.findings[1].id
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("thread-entry-1").is_some());
        let filter = cx.debug_bounds("navigation-filter").unwrap().center();
        cx.simulate_click(filter, Modifiers::none());
        cx.simulate_input("cancellation");
        cx.read(|cx| {
            assert!(matches!(
                view.read(cx).thread_entries().as_slice(),
                [super::ThreadEntry::Finding(1)]
            ))
        });
        let row = cx.debug_bounds("thread-entry-1").unwrap().center();
        cx.simulate_click(row, Modifiers::none());
        cx.read(|cx| assert_eq!(view.read(cx).focused_thread, general));
    }

    #[gpui::test]
    fn sidebar_jumps_to_unmeasured_files_and_expands_folded_files(cx: &mut TestAppContext) {
        let patch = format!(
            "@@ -1,500 +1,500 @@\n{}",
            (1..=500)
                .map(|line| format!(" line {line}\n"))
                .collect::<String>()
        );
        let (view, cx) = review_window(cx, &patch);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                for directory in ["b", "c"] {
                    let mut diff = view.files[0].diff.clone();
                    diff.file.file.path = format!("{directory}/demo.rs");
                    view.files.push(FileView::new(diff));
                }
                let mut short = view.files[0].diff.clone();
                short.file.file.path = "d/demo.rs".into();
                short.patch = parse_unified_patch(RANGE_PATCH).unwrap();
                view.files.push(FileView::new(short));
                view.refresh_tree();
                view.rebuild(cx);
            })
        });
        for (split, wrap) in [(false, true), (true, true), (false, false), (true, false)] {
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.preferences.split = split;
                    view.preferences.wrap = wrap;
                    view.rebuild(cx);
                    view.list.reset(view.rows.len());
                    view.select_file(0, true, cx);
                })
            });
            let header_inset = cx.debug_bounds("diff-file-header-0").unwrap().top()
                - cx.debug_bounds("diff-viewport").unwrap().top();
            let target = cx.debug_bounds("file-row-2").unwrap().center();
            cx.simulate_click(target, Modifiers::none());
            let header = cx
                .debug_bounds("diff-file-header-2")
                .expect("the selected file must be painted even before its rows were measured");
            let viewport = cx.debug_bounds("diff-viewport").unwrap();
            assert!(
                (header.top() - viewport.top() - header_inset).abs() < gpui::px(1.),
                "selected header {:?}, viewport {:?}, original inset {:?}, split {split}, wrap {wrap}",
                header,
                viewport,
                header_inset
            );
            let target = cx.debug_bounds("file-row-3").unwrap().center();
            cx.simulate_click(target, Modifiers::none());
            let header = cx.debug_bounds("diff-file-header-3").unwrap();
            let viewport = cx.debug_bounds("diff-viewport").unwrap();
            assert!(
                (header.top() - viewport.top() - header_inset).abs() < gpui::px(1.),
                "a short final file should also start at the top: header {header:?}, viewport {viewport:?}"
            );
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    assert_eq!(view.selected_file, Some(3));
                    view.files[1].expanded = false;
                    view.rebuild(cx);
                })
            });
            let target = cx.debug_bounds("file-row-1").unwrap().center();
            cx.simulate_click(target, Modifiers::none());
            let header = cx.debug_bounds("diff-file-header-1").unwrap();
            let viewport = cx.debug_bounds("diff-viewport").unwrap();
            assert!((header.top() - viewport.top() - header_inset).abs() < gpui::px(1.));
            cx.read(|cx| {
                let view = view.read(cx);
                assert_eq!(view.selected_file, Some(1));
                assert!(view.files[1].expanded);
            });
        }
    }

    #[gpui::test]
    fn completed_folders_collapse_across_all_descendants_and_reopen_when_unreviewed(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let original = view.files[0].diff.clone();
                view.files = [
                    "src/venue/a.rs",
                    "src/venue/b.rs",
                    "src/models/c.rs",
                    "src-other/d.rs",
                ]
                .into_iter()
                .map(|path| {
                    let mut diff = original.clone();
                    diff.file.file.path = path.into();
                    FileView::new(diff)
                })
                .collect();
                view.refresh_tree();
                view.set_reviewed(0, true, cx);
                assert!(!view.reviewed_directories.contains("src/venue"));
                view.navigation_filter = crate::navigation::Filter::new("a.rs");
                view.refresh_tree();
                assert!(!view.reviewed_directories.contains("src/venue"));
                view.set_reviewed(1, true, cx);
                assert!(view.reviewed_directories.contains("src/venue"));
                assert!(view.collapsed_directories.contains("src/venue"));
                assert!(!view.reviewed_directories.contains("src"));
                assert!(
                    !view
                        .file_tree
                        .iter()
                        .any(|row| matches!(row, crate::model::TreeRow::File { .. }))
                );
                view.navigation_filter = Default::default();
                view.refresh_tree();
                view.set_reviewed(2, true, cx);
                assert!(view.reviewed_directories.contains("src"));
                assert!(view.collapsed_directories.contains("src"));
                assert!(!view.reviewed_directories.contains("src-other"));
                view.rebuild(cx);
            })
        });
        assert!(cx.debug_bounds("reviewed-directory-0").is_some());
        let folder = cx.debug_bounds("directory-row-0").unwrap().center();
        cx.simulate_click(folder, Modifiers::none());
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                assert!(!view.collapsed_directories.contains("src"));
                view.set_reviewed(3, true, cx);
                assert!(
                    !view.collapsed_directories.contains("src"),
                    "an unrelated mark preserves a manual expansion"
                );
                view.set_reviewed(0, false, cx);
                assert!(!view.reviewed_directories.contains("src"));
                assert!(!view.reviewed_directories.contains("src/venue"));
                assert!(!view.collapsed_directories.contains("src/venue"));
                assert!(
                    view.file_tree
                        .iter()
                        .any(|row| matches!(row, crate::model::TreeRow::File { index: 0, .. }))
                );
                view.rebuild(cx);
            })
        });
    }

    #[gpui::test]
    fn restored_marks_collapse_reviewed_folders_and_changed_content_reopens_them(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let directory = tempfile::tempdir().unwrap();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let store = crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                );
                let original = view.files[0].diff.clone();
                let files: Vec<_> = ["pkg/a.rs", "pkg/b.rs"]
                    .into_iter()
                    .map(|path| {
                        let mut diff = original.clone();
                        diff.file.file.path = path.into();
                        store.mark_reviewed(&diff.file, None, true).unwrap();
                        FileView::new(diff)
                    })
                    .collect();
                view.store = Some(store);
                view.install_scope_files(files, cx);
                assert!(view.reviewed_directories.contains("pkg"));
                assert!(view.collapsed_directories.contains("pkg"));
                assert_eq!(view.file_tree.len(), 1);
                let changed = view
                    .files
                    .iter()
                    .enumerate()
                    .map(|(index, file)| {
                        let mut diff = file.diff.clone();
                        if index == 0 {
                            diff.file.revision_oid = ObjectId::parse("b".repeat(40)).unwrap();
                        }
                        FileView::new(diff)
                    })
                    .collect();
                view.install_scope_files(changed, cx);
                assert!(!view.reviewed_directories.contains("pkg"));
                assert!(!view.collapsed_directories.contains("pkg"));
                assert!(view.is_reviewed(1));
                assert!(!view.is_reviewed(0));
                assert!(view.files[0].expanded);
            })
        });
    }

    #[gpui::test]
    fn file_list_and_diff_start_at_the_same_height(cx: &mut TestAppContext) {
        let (_view, cx) = review_window(cx, RANGE_PATCH);
        let file = cx.debug_bounds("file-row-0").unwrap();
        let diff = cx.debug_bounds("diff-file-header-0").unwrap();
        let heading = cx.debug_bounds("files-heading").unwrap();
        let toolbar = cx.debug_bounds("diff-toolbar").unwrap();
        assert!(
            (heading.bottom() - toolbar.bottom()).abs() <= gpui::px(1.),
            "heading {heading:?}, toolbar {toolbar:?}"
        );
        assert!(
            (file.top() - diff.top()).abs() <= gpui::px(1.),
            "file {file:?}, diff {diff:?}"
        );
    }

    #[gpui::test]
    fn filename_selects_without_folding_and_chevron_has_the_full_header_height(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_reviewed(0, true, cx);
                view.files[0].expanded = false;
                view.rebuild(cx);
            })
        });
        let label = cx.debug_bounds("diff-file-select-0").unwrap();
        let header = cx.debug_bounds("diff-file-header-0").unwrap();
        let toggle = cx.debug_bounds("diff-file-toggle-0").unwrap();
        assert!((toggle.size.height - header.size.height).abs() <= gpui::px(2.));
        cx.simulate_click(label.center(), Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.selected_file, Some(0));
            assert!(!view.files[0].expanded);
            assert!(view.is_reviewed(0));
        });
        cx.simulate_click(toggle.center(), Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.files[0].expanded);
            assert!(view.is_reviewed(0));
            assert!(!view.composer_open);
        });
        cx.simulate_keystrokes("enter");
        cx.read(|cx| assert!(!view.read(cx).files[0].expanded));
        cx.simulate_keystrokes("z");
        cx.read(|cx| assert!(view.read(cx).files[0].expanded));
    }

    #[gpui::test]
    fn file_keys_navigate_folders_and_find_follows_focus_without_stealing_input(
        cx: &mut TestAppContext,
    ) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.files[0].diff.file.file.path = "src/a.rs".into();
                let mut second = view.files[0].diff.clone();
                second.file.file.path = "src/b.rs".into();
                view.files.push(FileView::new(second));
                view.refresh_tree();
                view.select_file(0, false, cx);
                view.files_focus.focus(window);
            })
        });
        cx.simulate_keystrokes("j");
        cx.read(|cx| assert_eq!(view.read(cx).selected_file, Some(1)));
        cx.simulate_keystrokes("up");
        cx.read(|cx| assert_eq!(view.read(cx).selected_file, Some(0)));
        cx.simulate_keystrokes("h left");
        cx.read(|cx| assert!(view.read(cx).collapsed_directories.contains("src")));
        cx.simulate_keystrokes("l down");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.collapsed_directories.contains("src"));
            assert_eq!(view.selected_file, Some(0));
        });
        let find = if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        };
        cx.simulate_keystrokes(find);
        cx.update(|window, cx| {
            assert!(
                view.read(cx)
                    .editors
                    .filter
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            assert!(!view.read(cx).show_search);
        });
        cx.simulate_input("src");
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.clear_navigation_filter(window, cx);
                view.files_focus.focus(window);
            })
        });
        cx.simulate_keystrokes("enter");
        cx.simulate_keystrokes(find);
        cx.read(|cx| assert!(view.read(cx).show_search));
        cx.simulate_keystrokes("j k h l z");
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.editors.search.read(cx).value().as_str(), "jkhlz");
            assert_eq!(view.selected_file, Some(0));
            assert!(view.files[0].expanded);
        });
    }

    #[gpui::test]
    fn commit_keys_select_before_opening_and_follow_the_filtered_rows(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let mut snapshot = view.session.snapshot.clone();
                snapshot.commits = ["First change", "Second change"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, subject)| pecker::vcs::CommitSummary {
                        oid: ObjectId::parse(if index == 0 { "a" } else { "b" }.repeat(40))
                            .unwrap(),
                        gitbutler_change_id: None,
                        parent_oids: vec![],
                        author_name: "Reviewer".into(),
                        author_email: "reviewer@example.com".into(),
                        authored_at: format!("2026-11-18T{}:00:00Z", 11 + index),
                        subject: subject.into(),
                    })
                    .collect();
                view.session = Arc::new(AppState {
                    snapshot,
                    review_id: view.session.review_id,
                    output: view.session.output.clone(),
                    completed: AtomicBool::new(false),
                    context: None,
                    persist_drafts: false,
                    round: None,
                });
                view.commits_focus.focus(window);
                cx.notify();
            })
        });
        assert!(
            cx.debug_bounds("commit-row-1").unwrap().top()
                < cx.debug_bounds("commit-row-0").unwrap().top()
        );
        assert!(cx.debug_bounds("commit-time-1").unwrap().size.width > gpui::px(0.));
        cx.simulate_keystrokes("down j");
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.commit_cursor, 2);
            assert!(view.scope.is_none());
        });
        cx.simulate_keystrokes("up enter");
        cx.read(|cx| {
            assert_eq!(
                view.read(cx).scope.as_deref(),
                Some("b".repeat(40).as_str())
            )
        });
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        });
        cx.simulate_input("First");
        cx.update(|window, cx| {
            view.update(cx, |view, _| {
                assert_eq!(view.visible_commits(), [0]);
                assert_eq!(view.commit_cursor, 0);
                view.commits_focus.focus(window);
            })
        });
        cx.simulate_keystrokes("j enter");
        cx.read(|cx| {
            assert_eq!(
                view.read(cx).scope.as_deref(),
                Some("a".repeat(40).as_str())
            )
        });
        cx.simulate_keystrokes(crate::keys::PALETTE_KEY);
        cx.simulate_input("second change");
        cx.simulate_keystrokes("enter");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.command_palette.is_none());
            assert_eq!(view.scope.as_deref(), Some("b".repeat(40).as_str()));
            assert!(view.navigation_filter.is_empty());
        });
    }

    #[gpui::test]
    fn appearance_menu_saves_an_explicit_choice_and_system_resolves_the_window(
        cx: &mut TestAppContext,
    ) {
        use crate::model::Appearance;
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let directory = tempfile::tempdir().unwrap();
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.store = Some(crate::model::Store::at(
                    directory.path().into(),
                    &view.session.snapshot,
                    "feature",
                ));
                view.set_appearance(Appearance::Nord, window, cx);
                view.sync_appearance(window, cx);
                assert!(!view.preferences.light);
                assert_eq!(
                    view.store
                        .as_ref()
                        .unwrap()
                        .preferences()
                        .unwrap()
                        .appearance(),
                    Appearance::Nord
                );
                view.set_appearance(Appearance::Ayu, window, cx);
                view.sync_appearance(window, cx);
                assert!(!view.preferences.light);
                assert_eq!(view.preferences.color_theme(), super::ColorTheme::Ayu);
                assert_eq!(
                    view.store
                        .as_ref()
                        .unwrap()
                        .preferences()
                        .unwrap()
                        .appearance(),
                    Appearance::Ayu
                );
                let expected = super::Palette::new(super::ColorTheme::Ayu);
                assert_eq!(
                    gpui_component::Theme::global(cx).colors.background,
                    expected.background
                );
                assert_eq!(
                    gpui_component::Theme::global(cx).colors.popover,
                    expected.panel
                );
                view.set_appearance(Appearance::Light, window, cx);
                view.sync_appearance(window, cx);
                assert!(view.preferences.light);
                view.set_appearance(Appearance::System, window, cx);
                assert_eq!(view.preferences.light, super::system_is_light(window));
                assert_eq!(
                    view.store
                        .as_ref()
                        .unwrap()
                        .preferences()
                        .unwrap()
                        .appearance(),
                    Appearance::System
                );
            })
        });
    }

    #[gpui::test]
    fn saved_ayu_theme_is_applied_when_the_review_window_starts(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let result: ReviewResult =
            serde_json::from_str(include_str!("../../tests/fixtures/review-result-v1.json"))
                .unwrap();
        let snapshot = Snapshot {
            repository: result.repository,
            vcs: result.vcs,
            range: result.range,
            commits: vec![],
            warnings: vec![],
        };
        let store = crate::model::Store::at(directory.path().into(), &snapshot, "feature");
        store
            .save_preferences(&crate::model::Preferences {
                appearance: Some(crate::model::Appearance::Ayu),
                ..Default::default()
            })
            .unwrap();
        let (view, cx) = review_window_with_store(cx, RANGE_PATCH, Some(store));
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.preferences.appearance(), crate::model::Appearance::Ayu);
            assert!(!view.preferences.light);
            let expected = super::Palette::new(super::ColorTheme::Ayu);
            assert_eq!(
                gpui_component::Theme::global(cx).colors.background,
                expected.background
            );
            assert_eq!(
                gpui_component::Theme::global(cx).colors.primary,
                expected.accent
            );
        });
    }

    #[gpui::test]
    fn selecting_headers_keeps_same_named_files_distinct_when_folded(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.files[0].diff.file.file.path = "b2c2/health_test.go".into();
                let mut second = view.files[0].diff.clone();
                second.file.file.path = "cumberland/health_test.go".into();
                view.files.push(FileView::new(second));
                view.refresh_tree();
                view.rebuild(cx);
                view.select_file(1, false, cx);
            });
        });
        let first = cx.debug_bounds("diff-file-toggle-0").unwrap().center();
        cx.simulate_click(first, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.selected_file, Some(0));
            assert!(!view.files[0].expanded);
            assert!(view.files[1].expanded);
        });
        let second = cx.debug_bounds("diff-file-toggle-1").unwrap().center();
        cx.simulate_click(second, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.selected_file, Some(1));
            assert!(!view.files[0].expanded);
            assert!(!view.files[1].expanded);
        });
        let first_row = cx.debug_bounds("file-row-0").unwrap().center();
        cx.simulate_click(first_row, Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.selected_file, Some(0));
            assert!(view.files[0].expanded);
            assert!(!view.files[1].expanded);
        });
    }

    #[gpui::test]
    fn dragging_lines_keeps_the_view_stable_until_release(cx: &mut TestAppContext) {
        use gpui::MouseButton;
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let first = cx.debug_bounds("feedback-line").unwrap().center();
        let last = cx.debug_bounds("code-0-0-new-5").unwrap().center();
        cx.simulate_mouse_down(first, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(last, Some(MouseButton::Left), Modifiers::none());
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.composer_open, "the editor must not interrupt a drag");
            let anchor = view.draft.anchor.as_ref().unwrap();
            assert_eq!((anchor.start_line, anchor.end_line), (1, 5));
        });
        cx.simulate_mouse_up(last, MouseButton::Left, Modifiers::none());
        cx.read(|cx| assert!(view.read(cx).composer_open));
        cx.update(|window, cx| view.update(cx, |view, cx| view.cancel_prompt(window, cx)));
        let first = cx.debug_bounds("feedback-line").unwrap().center();
        let last = cx.debug_bounds("code-0-0-new-5").unwrap().center();
        cx.simulate_mouse_down(last, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(first, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(first, MouseButton::Left, Modifiers::none());
        cx.read(|cx| {
            let anchor = view.read(cx).draft.anchor.as_ref().unwrap();
            assert_eq!((anchor.start_line, anchor.end_line), (1, 5));
        });
    }

    #[gpui::test]
    fn shift_click_extends_and_shrinks_about_the_original_pivot(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let two = cx.debug_bounds("code-0-0-new-2").unwrap().center();
        cx.simulate_click(two, Modifiers::none());
        let five = cx.debug_bounds("code-0-0-new-5").unwrap().center();
        cx.simulate_click(
            five,
            Modifiers {
                shift: true,
                ..Modifiers::none()
            },
        );
        cx.read(|cx| {
            let anchor = view.read(cx).draft.anchor.as_ref().unwrap();
            assert_eq!((anchor.start_line, anchor.end_line), (2, 5));
        });
        let three = cx.debug_bounds("code-0-0-new-3").unwrap().center();
        cx.simulate_click(
            three,
            Modifiers {
                shift: true,
                ..Modifiers::none()
            },
        );
        cx.read(|cx| {
            let anchor = view.read(cx).draft.anchor.as_ref().unwrap();
            assert_eq!((anchor.start_line, anchor.end_line), (2, 3));
        });
    }

    fn saved_thread(view: &mut Review, line: u32, commit_oid: Option<String>) -> uuid::Uuid {
        let id = uuid::Uuid::now_v7();
        view.draft.findings.push(pecker::session::DraftFinding {
            id: Some(id),
            thread_id: None,
            conversation: vec![],
            intent: pecker::domain::FindingIntent::Feedback,
            category: pecker::domain::FindingCategory::Other,
            title: "Thread".into(),
            observation: "Why does this change?".into(),
            requested_change: "Why does this change?".into(),
            anchor: Some(pecker::session::DraftAnchor {
                path: "demo.rs".into(),
                side: pecker::domain::DiffSide::New,
                start_line: line,
                end_line: line,
                hunk_header: view.files[0].diff.patch.hunks[0].header.clone(),
                commit_oid,
            }),
            acceptance_criteria: vec![],
            evidence: None,
        });
        id
    }

    #[gpui::test]
    fn go_to_thread_expands_the_file_and_scrolls_to_the_feedback(cx: &mut TestAppContext) {
        let patch = format!(
            "@@ -1,200 +1,200 @@\n{}",
            (1..=200)
                .map(|line| format!(" line {line}\n"))
                .collect::<String>()
        );
        let (view, cx) = review_window(cx, &patch);
        let id = cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                let id = saved_thread(view, 160, None);
                view.files[0].diff.file.file.path = "src/demo.rs".into();
                view.draft.findings[0].anchor.as_mut().unwrap().path = "src/demo.rs".into();
                view.collapsed_directories.insert("src".into());
                view.files[0].expanded = false;
                view.dialog_open = true;
                view.rebuild(cx);
                id
            })
        });
        let button = cx.debug_bounds("go-to-thread-0").unwrap();
        cx.simulate_click(
            button.origin + gpui::point(gpui::px(20.), gpui::px(10.)),
            Modifiers::none(),
        );
        cx.run_until_parked();
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.files[0].expanded);
            assert!(!view.collapsed_directories.contains("src"));
            assert!(!view.dialog_open);
            assert_eq!(view.focused_thread, Some(id));
            let target = view
                .rows
                .iter()
                .position(|row| matches!(row, crate::model::DiffRow::Finding(0)))
                .unwrap();
            assert_eq!(view.list.logical_scroll_top().item_ix, target);
        });
        let thread = cx
            .debug_bounds("saved-feedback-thread")
            .expect("target feedback is painted");
        let viewport = cx.debug_bounds("diff-viewport").unwrap();
        assert!(
            thread.top()
                >= viewport.top()
                    + gpui::px(super::FILE_HEADER_HEIGHT + super::PINNED_HEADER_INSET)
                && thread.top() < viewport.bottom()
        );
        cx.update(|window, cx| view.update(cx, |view, cx| view.open_search(window, cx)));
        cx.simulate_input("line 150");
        cx.run_until_parked();
        let viewport = cx.debug_bounds("diff-viewport").unwrap();
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.matches.len(), 1);
            let target = view
                .list
                .bounds_for_item(view.matches[0].row)
                .expect("search target is rendered");
            assert!(
                target.top()
                    >= viewport.top()
                        + gpui::px(super::FILE_HEADER_HEIGHT + super::PINNED_HEADER_INSET)
            );
            assert!(target.bottom() <= viewport.bottom());
        });
    }

    #[gpui::test]
    fn go_to_thread_reveals_its_target_after_another_commit_loads(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        let target_scope = "a".repeat(40);
        let (id, files) = cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let id = saved_thread(view, 4, Some(target_scope.clone()));
                let files = std::mem::take(&mut view.files);
                view.go_to_thread(0, window, cx);
                assert_eq!(view.pending_thread, Some(id));
                assert_eq!(view.scope.as_deref(), Some(target_scope.as_str()));
                // Use the same completion handler as the worker and invalidate the fixture's Git request.
                view.generation += 1;
                (id, files)
            })
        });
        cx.update(|_, cx| view.update(cx, |view, cx| view.install_scope_files(files, cx)));
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.pending_thread, None);
            assert_eq!(view.focused_thread, Some(id));
            assert!(
                view.rows
                    .iter()
                    .any(|row| matches!(row, crate::model::DiffRow::Finding(0)))
            );
        });
    }

    #[gpui::test]
    fn pixel_scrolling_uses_the_platform_distance_without_rescaling(cx: &mut TestAppContext) {
        use gpui::{ScrollDelta, ScrollWheelEvent, point, px};
        let patch = format!(
            "@@ -1,1000 +1,1000 @@\n{}",
            (1..=1000)
                .map(|line| format!(" line {line}\n"))
                .collect::<String>()
        );
        let (view, cx) = review_window(cx, &patch);
        let viewport = cx.debug_bounds("diff-viewport").unwrap();
        let before = cx.read(|cx| view.read(cx).list.scroll_px_offset_for_scrollbar().y);
        let renders_before = cx.read(|cx| {
            let view = view.read(cx);
            (
                view.commits_pane.read(cx).render_count,
                view.files_pane.read(cx).render_count,
                view.diff_pane.read(cx).render_count,
            )
        });
        let start = std::time::Instant::now();
        for _ in 0..20 {
            cx.simulate_event(ScrollWheelEvent {
                position: viewport.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(-20.))),
                ..Default::default()
            });
        }
        let after = cx.read(|cx| view.read(cx).list.scroll_px_offset_for_scrollbar().y);
        let renders_after = cx.read(|cx| {
            let view = view.read(cx);
            (
                view.commits_pane.read(cx).render_count,
                view.files_pane.read(cx).render_count,
                view.diff_pane.read(cx).render_count,
            )
        });
        assert_eq!(
            renders_before.0, renders_after.0,
            "scrolling redrew navigation"
        );
        assert_eq!(renders_before.1, renders_after.1, "scrolling redrew files");
        assert!(renders_after.2 > renders_before.2, "diff did not redraw");
        assert!(
            (f32::from(after - before).abs() - 400.).abs() < 1.,
            "scrolling should preserve 400 platform pixels, got {:?}",
            after - before
        );
        eprintln!(
            "20 native scroll frames over 1,000 lines: {:?}",
            start.elapsed()
        );
    }

    #[gpui::test]
    fn dragging_old_lines_in_a_split_diff_keeps_the_old_side(cx: &mut TestAppContext) {
        use gpui::MouseButton;
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|_, cx| view.update(cx, |view, cx| view.change_split(cx)));
        let first = cx.debug_bounds("code-0-0-old-1").unwrap().center();
        let last = cx.debug_bounds("code-0-0-old-5").unwrap().center();
        cx.simulate_mouse_down(first, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(last, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(last, MouseButton::Left, Modifiers::none());
        cx.read(|cx| {
            let anchor = view.read(cx).draft.anchor.as_ref().unwrap();
            assert_eq!(anchor.side, pecker::domain::DiffSide::Old);
            assert_eq!((anchor.start_line, anchor.end_line), (1, 5));
        });
    }

    #[gpui::test]
    fn questions_are_saved_as_feedback_for_the_agent_to_interpret(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| view.update(cx, |view, cx| view.general_prompt(window, cx)));
        cx.simulate_input("Why is cancellation retried?");
        cx.update(|window, cx| view.update(cx, |view, cx| view.add_finding(window, cx)));
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.draft.findings.len(), 1, "{:?}", view.error);
            assert_eq!(
                view.draft.findings[0].intent,
                pecker::domain::FindingIntent::Feedback
            );
            assert_eq!(
                view.draft.findings[0].observation,
                "Why is cancellation retried?"
            );
            assert!(!view.composer_open);
        });
    }

    fn submit_keys() -> &'static str {
        if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        }
    }

    fn cursor_row(view: &gpui::Entity<Review>, cx: &mut gpui::VisualTestContext) -> DiffRow {
        cx.read(|cx| {
            let view = view.read(cx);
            view.rows[view.diff_cursor.expect("the diff has a cursor")].clone()
        })
    }

    #[gpui::test]
    fn diff_cursor_selects_lines_and_comments_without_the_mouse(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| view.read(cx).focus.focus(window));
        cx.simulate_keystrokes("j");
        assert!(matches!(cursor_row(&view, cx), DiffRow::File(0)));
        assert!(cx.debug_bounds("diff-cursor").is_some());
        cx.simulate_keystrokes("j j");
        assert!(matches!(
            cursor_row(&view, cx),
            DiffRow::Code { new: Some(line), .. } if line.new_line == Some(2)
        ));
        // Extending across the deleted line keeps the selection on the new side.
        cx.simulate_keystrokes("v j j");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.visual);
            let anchor = view.draft.anchor.as_ref().unwrap();
            assert_eq!((anchor.start_line, anchor.end_line), (2, 3));
            assert_eq!(anchor.side, DiffSide::New);
        });
        cx.simulate_keystrokes("c");
        cx.run_until_parked();
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(view.composer_open && !view.visual);
            assert!(
                view.editors
                    .feedback
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        cx.simulate_input("Cover the rename");
        cx.simulate_keystrokes(submit_keys());
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.draft.findings.len(), 1, "{:?}", view.error);
            let anchor = view.draft.findings[0].anchor.as_ref().unwrap();
            assert_eq!((anchor.start_line, anchor.end_line), (2, 3));
        });
        cx.update(|window, cx| view.read(cx).focus.focus(window));
        cx.simulate_keystrokes("g g ] t");
        assert!(matches!(cursor_row(&view, cx), DiffRow::Finding(0)));
        cx.simulate_keystrokes("x");
        cx.read(|cx| assert!(view.read(cx).thread_resolved(0)));
        cx.simulate_keystrokes("x");
        cx.read(|cx| assert!(!view.read(cx).thread_resolved(0)));
        cx.simulate_keystrokes("shift-g");
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(
                view.diff_cursor,
                (0..view.rows.len())
                    .rev()
                    .find(|&row| super::keyboard::cursor_stop(&view.rows[row]))
            );
        });
    }

    #[gpui::test]
    fn escape_returns_to_the_draft_and_keys_fold_and_jump_between_files(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let mut second = view.files[0].diff.clone();
                second.file.file.path = "other.rs".into();
                view.files.push(FileView::new(second));
                view.refresh_tree();
                view.rebuild(cx);
                view.focus.focus(window);
            })
        });
        cx.simulate_keystrokes("shift-j");
        assert!(matches!(cursor_row(&view, cx), DiffRow::File(1)));
        cx.simulate_keystrokes("[ f");
        assert!(matches!(cursor_row(&view, cx), DiffRow::File(0)));
        cx.simulate_keystrokes("enter");
        cx.read(|cx| assert!(!view.read(cx).files[0].expanded));
        cx.simulate_keystrokes("o j ] c");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(view.files[0].expanded);
            assert!(matches!(
                view.rows[view.diff_cursor.unwrap()],
                DiffRow::Code { file: 1, .. }
            ));
        });
        cx.simulate_keystrokes("i");
        cx.run_until_parked();
        cx.simulate_input("Draft note");
        cx.simulate_keystrokes("escape");
        assert!(matches!(cursor_row(&view, cx), DiffRow::Composer));
        cx.update(|window, cx| assert!(view.read(cx).focus.is_focused(window)));
        cx.simulate_keystrokes("d");
        cx.read(|cx| assert!(view.read(cx).composer_details));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(
                view.editors
                    .feedback
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        cx.simulate_keystrokes("ctrl-n");
        cx.run_until_parked();
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(
                view.editors
                    .criteria
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        cx.simulate_keystrokes("escape x");
        cx.read(|cx| {
            let view = view.read(cx);
            assert!(!view.composer_open);
            assert!(view.draft.feedback.is_empty());
        });
    }

    #[gpui::test]
    fn ctrl_hjkl_moves_between_panes_and_reveals_hidden_ones(cx: &mut TestAppContext) {
        use crate::model::PaneLayout;
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.set_layout(PaneLayout::Code, cx);
                view.focus.focus(window);
            })
        });
        cx.simulate_keystrokes("ctrl-h");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert_eq!(view.preferences.pane_layout, PaneLayout::Both);
            assert!(view.files_focus.is_focused(window));
        });
        cx.simulate_keystrokes("ctrl-h");
        cx.update(|window, cx| assert!(view.read(cx).commits_focus.is_focused(window)));
        cx.simulate_keystrokes("ctrl-j");
        cx.update(|window, cx| assert!(view.read(cx).threads_focus.is_focused(window)));
        cx.simulate_keystrokes("ctrl-w k");
        cx.update(|window, cx| assert!(view.read(cx).commits_focus.is_focused(window)));
        cx.simulate_keystrokes("ctrl-l ctrl-w l");
        cx.update(|window, cx| assert!(view.read(cx).focus.is_focused(window)));
        cx.simulate_keystrokes("ctrl-w w");
        cx.update(|window, cx| assert!(view.read(cx).commits_focus.is_focused(window)));
        let width = cx.read(|cx| view.read(cx).preferences.sidebar_width);
        cx.simulate_keystrokes("ctrl-w >");
        cx.read(|cx| assert!(view.read(cx).preferences.sidebar_width > width));
        cx.simulate_keystrokes(", l");
        cx.read(|cx| {
            assert_eq!(
                view.read(cx).preferences.pane_layout,
                PaneLayout::Navigation
            )
        });
    }

    #[gpui::test]
    fn threads_pane_moves_opens_and_resolves_from_the_keyboard(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                saved_thread(view, 1, None);
                saved_thread(view, 3, None);
                view.rebuild(cx);
                view.threads_focus.focus(window);
            })
        });
        cx.simulate_keystrokes("j");
        cx.read(|cx| assert_eq!(view.read(cx).thread_cursor, 1));
        assert!(cx.debug_bounds("threads-pane").is_some());
        cx.simulate_keystrokes("g g x");
        cx.read(|cx| assert!(view.read(cx).thread_resolved(0)));
        // Hidden once resolved, so the cursor now sits on the other thread.
        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(view.focus.is_focused(window));
            assert_eq!(view.focused_thread, view.draft.findings[1].id);
        });
        cx.update(|window, cx| view.read(cx).threads_focus.focus(window));
        cx.simulate_keystrokes("shift-r");
        cx.read(|cx| assert!(view.read(cx).show_resolved_threads));
    }

    #[gpui::test]
    fn help_dialogs_and_cancel_confirmation_work_from_the_keyboard(cx: &mut TestAppContext) {
        let (view, cx) = review_window(cx, RANGE_PATCH);
        cx.update(|window, cx| view.read(cx).focus.focus(window));
        cx.simulate_keystrokes("shift-/");
        assert!(cx.debug_bounds("keyboard-help").is_some());
        cx.simulate_keystrokes("escape");
        cx.read(|cx| assert!(!view.read(cx).show_help));
        cx.simulate_keystrokes("shift-s");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(view.dialog_open && view.tab == 0);
            assert!(view.dialog_focus.is_focused(window));
        });
        cx.simulate_keystrokes("3");
        cx.read(|cx| {
            let view = view.read(cx);
            assert_eq!(view.tab, 2);
            assert!(!view.editors.payload.read(cx).value().is_empty());
        });
        cx.simulate_keystrokes("h h i");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert_eq!(view.tab, 0);
            assert!(
                view.editors
                    .summary
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        cx.simulate_input("Looks right");
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(view.dialog_open);
            assert!(view.dialog_focus.is_focused(window));
        });
        cx.simulate_keystrokes("escape");
        cx.read(|cx| assert!(!view.read(cx).dialog_open));
        cx.simulate_keystrokes("q");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(view.confirm_cancel);
            assert!(view.confirm_focus.is_focused(window));
        });
        cx.simulate_keystrokes("n");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(!view.confirm_cancel);
            assert!(view.focus.is_focused(window));
        });
    }
}

fn render_header_stats(stats: model::ChangeStats, p: Palette) -> AnyElement {
    let mut counts = div()
        .flex()
        .items_center()
        .gap(px(4.))
        .flex_shrink_0()
        .font(CODE_FONT.clone())
        .text_size(px(11.));
    if stats.added > 0 {
        counts = counts.child(div().text_color(p.added).child(format!("+{}", stats.added)));
    }
    if stats.removed > 0 {
        counts = counts.child(
            div()
                .text_color(p.deleted)
                .child(format!("-{}", stats.removed)),
        );
    }
    if stats.total() > 0 {
        let green = ((stats.added as f32 / stats.total() as f32 * 5.).round() as usize).clamp(
            usize::from(stats.added > 0),
            5 - usize::from(stats.removed > 0),
        );
        counts = counts.child(
            div()
                .flex()
                .gap(px(1.))
                .ml(px(4.))
                .children((0..5).map(|index| {
                    div().size(px(5.)).bg(if index < green {
                        p.added_mark
                    } else {
                        p.deleted_mark
                    })
                })),
        );
    }
    counts.into_any_element()
}

fn render_stats(stats: model::ChangeStats, blocks: bool, p: Palette) -> AnyElement {
    let mut group = div()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(10.))
        .flex_shrink_0();
    if stats.added > 0 {
        group = group.child(div().text_color(p.added).child(format!("+{}", stats.added)));
    }
    if stats.removed > 0 {
        group = group.child(
            div()
                .text_color(p.deleted)
                .child(format!("−{}", stats.removed)),
        );
    }
    if blocks {
        group = group.child(
            div()
                .flex()
                .gap(px(1.))
                .children(stats.blocks().into_iter().map(|kind| {
                    div().w(px(4.)).h(px(6.)).bg(match kind {
                        1 => p.added,
                        -1 => p.deleted,
                        _ => p.border,
                    })
                })),
        );
    }
    group.into_any_element()
}
