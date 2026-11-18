use crate::{
    model::{ChangeStats, word_changes},
    syntax::{Highlights, Span},
};
use gpui::{HighlightStyle, SharedString, combine_highlights, rgb};
use peeker::diff::{FilePatch, PatchLine};
use std::{collections::BTreeMap, ops::Range};

pub const DARK_ADDED: u32 = crate::nord::ADDED;
pub const DARK_REMOVED: u32 = crate::nord::REMOVED;
pub const LIGHT_ADDED: u32 = crate::light::DIFF_ADDED;
pub const LIGHT_REMOVED: u32 = crate::light::DIFF_REMOVED;

pub struct PreparedLine {
    pub text: SharedString,
    pub dark: Vec<(Range<usize>, HighlightStyle)>,
    pub light: Vec<(Range<usize>, HighlightStyle)>,
}

pub struct FilePresentation {
    pub lines: BTreeMap<(bool, u32), PreparedLine>,
    pub stats: ChangeStats,
    pub max_columns: usize,
    pub max_line: u32,
}

impl FilePresentation {
    pub fn new(patch: &FilePatch, highlights: &Highlights) -> Self {
        let changes = word_changes(patch);
        let mut output = Self {
            lines: BTreeMap::new(),
            stats: ChangeStats::for_patch(patch),
            max_columns: 0,
            max_line: 0,
        };
        for line in patch.hunks.iter().flat_map(|hunk| &hunk.lines) {
            for old in [true, false] {
                if let Some(number) = if old { line.old_line } else { line.new_line } {
                    output.max_line = output.max_line.max(number);
                    output.lines.insert(
                        (old, number),
                        prepare_line(
                            &line.content,
                            highlights
                                .get(&(old, number))
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
                            changes.get(&(old, number)).cloned(),
                            old,
                        ),
                    );
                }
            }
        }
        output.max_columns = output
            .lines
            .values()
            .map(|line| line.text.chars().count())
            .max()
            .unwrap_or(0);
        output
    }

    pub fn extend_context(&mut self, lines: &[PatchLine], highlights: &Highlights) {
        for line in lines {
            self.max_columns = self.max_columns.max(
                line.content
                    .chars()
                    .map(|ch| if ch == '\t' { 4 } else { 1 })
                    .sum(),
            );
            for old in [true, false] {
                if let Some(number) = if old { line.old_line } else { line.new_line } {
                    self.max_line = self.max_line.max(number);
                    self.lines.insert(
                        (old, number),
                        prepare_line(
                            &line.content,
                            highlights
                                .get(&(old, number))
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
                            None,
                            old,
                        ),
                    );
                }
            }
        }
    }
}

fn prepare_line(
    content: &str,
    spans: &[Span],
    change: Option<Range<usize>>,
    old: bool,
) -> PreparedLine {
    let mut offsets = vec![0; content.len() + 1];
    let mut text = String::with_capacity(content.len());
    for (index, ch) in content.char_indices() {
        offsets[index] = text.len();
        if ch == '\t' {
            text.push_str("    ");
        } else {
            text.push(ch);
        }
        offsets[index + ch.len_utf8()] = text.len();
    }
    let range = |range: &Range<usize>| offsets[range.start]..offsets[range.end];
    let styles = |light: bool| {
        let syntax = spans.iter().map(|span| {
            (
                range(&span.range),
                HighlightStyle {
                    color: Some(rgb(if light { span.light } else { span.dark }).into()),
                    ..Default::default()
                },
            )
        });
        let change = change.iter().map(|change| {
            (
                range(change),
                HighlightStyle {
                    background_color: Some(
                        gpui::Hsla::from(rgb(match (old, light) {
                            (true, false) => DARK_REMOVED,
                            (false, false) => DARK_ADDED,
                            (true, true) => LIGHT_REMOVED,
                            (false, true) => LIGHT_ADDED,
                        }))
                        .opacity(if light { 0.15 } else { 0.2 }),
                    ),
                    ..Default::default()
                },
            )
        });
        combine_highlights(syntax, change).collect()
    };
    let dark = styles(false);
    let light = styles(true);
    PreparedLine {
        text: if text.is_empty() {
            " ".into()
        } else {
            text.into()
        },
        dark,
        light,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peeker::{diff::parse_unified_patch, domain::DiffSide};

    #[test]
    fn cached_highlights_match_replacement_coordinates_and_expand_tabs_once() {
        let patch =
            parse_unified_patch("@@ -1 +1 @@\n-\tlet café = before;\n+\tlet café = after;\n")
                .unwrap();
        let spans = crate::syntax::highlight_patch("test.rs", &patch);
        let cache = FilePresentation::new(&patch, &spans);
        assert_eq!(
            cache.lines[&(false, 1)].text.as_str(),
            "    let café = after;"
        );
        let changes = crate::model::word_change(&patch.hunks[0], DiffSide::New, 1).unwrap();
        let expected =
            crate::syntax::display_offset(&patch.hunks[0].lines[1].content, changes.start)
                ..crate::syntax::display_offset(&patch.hunks[0].lines[1].content, changes.end);
        assert!(
            cache.lines[&(false, 1)]
                .dark
                .iter()
                .any(|(range, style)| *range == expected && style.background_color.is_some())
        );
    }
}
