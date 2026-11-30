use gpui::{Div, HighlightStyle, Hsla, StyledText, UnderlineStyle, div, prelude::*, px, relative};
use std::ops::Range;

use crate::model::PaneLayout;
use crate::navigation::{Filter, Guide};
use gpui_component::{Icon, IconName};

pub const ROW_HEIGHT: f32 = 28.;
pub const PANEL_INSET: f32 = 12.;
pub const PANE_HEADER_HEIGHT: f32 = 44.;
pub const TREE_STEP: f32 = 14.;

pub fn layout_icon(layout: PaneLayout) -> IconName {
    match layout {
        PaneLayout::Both => IconName::LayoutDashboard,
        PaneLayout::Navigation => IconName::PanelLeft,
        PaneLayout::Code => IconName::Maximize,
        PaneLayout::Top => IconName::PanelBottom,
    }
}

pub fn menu_label(label: &'static str, icon: IconName, shortcut: &'static str) -> Div {
    div()
        .flex()
        .flex_1()
        .items_center()
        .gap_2()
        .child(Icon::new(icon).size_3().flex_shrink_0())
        .child(div().flex_1().min_w(px(140.)).child(label))
        .child(
            div()
                .w(px(64.))
                .flex_shrink_0()
                .text_right()
                .text_size(px(11.))
                .child(shortcut),
        )
}

pub fn empty_state(title: &'static str, detail: &'static str, muted: Hsla) -> Div {
    div()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .text_size(px(12.))
        .child(div().font_weight(gpui::FontWeight::MEDIUM).child(title))
        .child(div().text_color(muted).child(detail))
}

/// A commit sits on its history line, which ends at the last visible node.
pub fn commit_node(last: bool, selected: bool, line: Hsla, node: Hsla, surface: Hsla) -> Div {
    div()
        .relative()
        .w(px(20.))
        .h_full()
        .flex_shrink_0()
        .child(
            div()
                .absolute()
                .left(px(9.))
                .top_0()
                .w(px(1.))
                .h(if last { relative(0.5) } else { relative(1.) })
                .bg(line),
        )
        .child(
            div()
                .absolute()
                .left(px(5.))
                .top(relative(0.5))
                .mt(px(-4.))
                .size(px(9.))
                .rounded_full()
                .bg(surface)
                .border_1()
                .border_color(node)
                .when(selected, |dot| dot.bg(node)),
        )
}

pub fn matched(text: &str, filter: &Filter) -> StyledText {
    highlighted(text, filter.ranges(text))
}

fn highlighted(text: &str, ranges: Vec<Range<usize>>) -> StyledText {
    let highlights = ranges.into_iter().map(|range| {
        (
            range,
            HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                ..Default::default()
            },
        )
    });
    StyledText::new(text.to_owned()).with_highlights(highlights)
}

// Keep the final folder visible while the leading path gives up its space.
pub fn folder_label(text: &str, filter: &Filter) -> Div {
    let mut label = div().flex().min_w_0().overflow_hidden().whitespace_nowrap();
    if let Some(split) = text.rfind('/') {
        let split = split + 1;
        let ranges = filter.ranges(text);
        let before = clipped_ranges(&ranges, 0..split);
        let after = clipped_ranges(&ranges, split..text.len());
        label = label
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(highlighted(&text[..split], before)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(highlighted(&text[split..], after)),
            );
    } else {
        label = label.child(div().min_w_0().truncate().child(matched(text, filter)));
    }
    label
}

fn clipped_ranges(ranges: &[Range<usize>], part: Range<usize>) -> Vec<Range<usize>> {
    ranges
        .iter()
        .filter_map(|range| {
            let start = range.start.max(part.start);
            let end = range.end.min(part.end);
            (start < end)
                .then_some(start.saturating_sub(part.start)..end.saturating_sub(part.start))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_crossing_the_truncated_directory_split_keep_both_parts_underlined() {
        let matches = Filter::new("src/venue").ranges("pkg/src/venue");
        assert_eq!(clipped_ranges(&matches, 0..8), [4..8]);
        assert_eq!(clipped_ranges(&matches, 8..13), [0..5]);
    }
}

pub fn guides(guides: &[Guide], color: Hsla) -> Div {
    div()
        .flex()
        .h_full()
        .flex_shrink_0()
        .children(guides.iter().map(|guide| {
            div()
                .relative()
                .w(px(TREE_STEP))
                .h_full()
                .when(*guide != Guide::Blank, |cell| {
                    cell.child(
                        div()
                            .absolute()
                            .left(px(6.))
                            .top_0()
                            .w(px(1.))
                            .h(if *guide == Guide::Last {
                                relative(0.5)
                            } else {
                                relative(1.)
                            })
                            .bg(color),
                    )
                })
                .when(*guide == Guide::Last, |cell| {
                    cell.child(
                        div()
                            .absolute()
                            .left(px(6.))
                            .right_0()
                            .top(relative(0.5))
                            .h(px(1.))
                            .bg(color),
                    )
                })
        }))
}

fn skeleton_bar(width: f32, height: f32, color: Hsla) -> Div {
    div()
        .w(relative(width))
        .h(px(height))
        .flex_shrink_0()
        .rounded_sm()
        .bg(color)
}

pub fn loading_files(count: usize, color: Hsla) -> Div {
    div()
        .debug_selector(|| "files-loading-placeholder".into())
        .flex()
        .flex_col()
        .px_3()
        .mt(px(PANEL_INSET))
        .overflow_hidden()
        .children((0..count).map(|index| {
            div()
                .h(px(ROW_HEIGHT))
                .flex_shrink_0()
                .flex()
                .items_center()
                .pl(px(if index % 4 == 0 { 0. } else { TREE_STEP }))
                .child(skeleton_bar([0.72, 0.54, 0.83, 0.63][index % 4], 9., color))
        }))
}

pub fn loading_diff(color: Hsla) -> Div {
    div()
        .debug_selector(|| "diff-loading-placeholder".into())
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_4()
        .p_3()
        .overflow_hidden()
        .children((0..3).map(|_| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .flex_shrink_0()
                .child(
                    div()
                        .h(px(38.))
                        .flex()
                        .items_center()
                        .px_3()
                        .border_1()
                        .border_color(color)
                        .rounded_md()
                        .child(skeleton_bar(0.45, 10., color)),
                )
                .children([0.7, 0.85, 0.5, 0.78, 0.6].map(|width| {
                    div()
                        .h(px(20.))
                        .pl(px(52.))
                        .flex()
                        .items_center()
                        .child(skeleton_bar(width, 8., color))
                }))
        }))
}
