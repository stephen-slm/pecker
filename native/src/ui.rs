use gpui::{Div, HighlightStyle, Hsla, StyledText, UnderlineStyle, div, prelude::*, px, relative};
use std::ops::Range;

use crate::navigation::{Filter, Guide};

pub const ROW_HEIGHT: f32 = 28.;
pub const PANEL_INSET: f32 = 12.;
pub const PANE_HEADER_HEIGHT: f32 = 48.;
pub const TREE_STEP: f32 = 14.;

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
