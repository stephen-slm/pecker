use crate::{
    model::{ChangeStats, ColorTheme, word_changes},
    syntax::{Highlights, Span},
};
use gpui::{HighlightStyle, SharedString, combine_highlights, rgb};
use peeker::diff::{FilePatch, PatchLine};
use std::{collections::BTreeMap, ops::Range};

pub const DARK_ADDED: u32 = crate::nord::ADDED;
pub const DARK_REMOVED: u32 = crate::nord::REMOVED;
pub const LIGHT_ADDED: u32 = crate::light::DIFF_ADDED;
pub const LIGHT_REMOVED: u32 = crate::light::DIFF_REMOVED;

#[derive(Clone)]
pub struct PreparedLine {
    pub text: SharedString,
    pub dark: Vec<(Range<usize>, HighlightStyle)>,
    pub ayu: Vec<(Range<usize>, HighlightStyle)>,
    pub light: Vec<(Range<usize>, HighlightStyle)>,
    // The same styles with word-change backgrounds removed. Precomputed so the
    // per-frame render path returns a clone without re-stripping every row.
    pub dark_plain: Vec<(Range<usize>, HighlightStyle)>,
    pub ayu_plain: Vec<(Range<usize>, HighlightStyle)>,
    pub light_plain: Vec<(Range<usize>, HighlightStyle)>,
}

impl PreparedLine {
    pub fn highlights(
        &self,
        theme: ColorTheme,
        word_highlights: bool,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        match (theme, word_highlights) {
            (ColorTheme::Nord, true) => &self.dark,
            (ColorTheme::Nord, false) => &self.dark_plain,
            (ColorTheme::Ayu, true) => &self.ayu,
            (ColorTheme::Ayu, false) => &self.ayu_plain,
            (ColorTheme::Light, true) => &self.light,
            (ColorTheme::Light, false) => &self.light_plain,
        }
        .clone()
    }
}

fn without_backgrounds(
    styles: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    styles
        .iter()
        .map(|(range, style)| {
            let mut style = *style;
            style.background_color = None;
            (range.clone(), style)
        })
        .collect()
}

#[derive(Clone)]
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
                            changes
                                .get(&(old, number))
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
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
                            &[],
                            old,
                        ),
                    );
                }
            }
        }
    }
}

fn prepare_line(content: &str, spans: &[Span], change: &[Range<usize>], old: bool) -> PreparedLine {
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
    let styles = |theme: ColorTheme| -> Vec<(Range<usize>, HighlightStyle)> {
        let syntax = spans.iter().map(|span| {
            (
                range(&span.range),
                HighlightStyle {
                    color: Some(rgb(span.color(theme)).into()),
                    ..Default::default()
                },
            )
        });
        let change = change.iter().map(|change| {
            (
                range(change),
                HighlightStyle {
                    background_color: Some(
                        gpui::Hsla::from(rgb(match (old, theme) {
                            (true, ColorTheme::Nord) => DARK_REMOVED,
                            (false, ColorTheme::Nord) => DARK_ADDED,
                            (true, ColorTheme::Ayu) => crate::ayu::REMOVED,
                            (false, ColorTheme::Ayu) => crate::ayu::ADDED,
                            (true, ColorTheme::Light) => LIGHT_REMOVED,
                            (false, ColorTheme::Light) => LIGHT_ADDED,
                        }))
                        .opacity(match theme {
                            ColorTheme::Light => 0.15,
                            ColorTheme::Ayu => crate::ayu::WORD_CHANGE_OPACITY,
                            ColorTheme::Nord => 0.2,
                        }),
                    ),
                    ..Default::default()
                },
            )
        });
        combine_highlights(syntax, change).collect()
    };
    let dark = styles(ColorTheme::Nord);
    let ayu = styles(ColorTheme::Ayu);
    let light = styles(ColorTheme::Light);
    let dark_plain = without_backgrounds(&dark);
    let ayu_plain = without_backgrounds(&ayu);
    let light_plain = without_backgrounds(&light);
    PreparedLine {
        text: if text.is_empty() {
            " ".into()
        } else {
            text.into()
        },
        dark,
        ayu,
        light,
        dark_plain,
        ayu_plain,
        light_plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peeker::{diff::parse_unified_patch, domain::DiffSide};

    #[test]
    fn disabling_word_highlights_preserves_syntax_and_cached_styles_in_all_themes() {
        let patch =
            parse_unified_patch("@@ -1 +1 @@\n-\tlet café = before;\n+\tlet café = after;\n")
                .unwrap();
        let cache =
            FilePresentation::new(&patch, &crate::syntax::highlight_patch("test.rs", &patch));
        for old in [true, false] {
            let line = &cache.lines[&(old, 1)];
            for theme in [ColorTheme::Nord, ColorTheme::Ayu, ColorTheme::Light] {
                let enabled = line.highlights(theme, true);
                let disabled = line.highlights(theme, false);
                assert!(
                    enabled
                        .iter()
                        .any(|(_, style)| style.background_color.is_some())
                );
                assert!(
                    disabled
                        .iter()
                        .all(|(_, style)| style.background_color.is_none())
                );
                assert!(disabled.iter().any(|(_, style)| style.color.is_some()));
                assert_eq!(enabled.len(), disabled.len());
                for ((before_range, before), (after_range, after)) in enabled.iter().zip(&disabled)
                {
                    assert_eq!(before_range, after_range);
                    assert_eq!(before.color, after.color);
                }
                assert!(
                    line.highlights(theme, true)
                        .iter()
                        .any(|(_, style)| style.background_color.is_some())
                );
            }
        }
    }

    #[test]
    fn distinct_word_edits_keep_separate_backgrounds_in_every_theme() {
        let patch =
            parse_unified_patch("@@ -1 +1 @@\n-\tlet red = keep(3);\n+\tlet blue = keep(4);\n")
                .unwrap();
        let cache =
            FilePresentation::new(&patch, &crate::syntax::highlight_patch("test.rs", &patch));
        let line = &cache.lines[&(false, 1)];
        for theme in [ColorTheme::Nord, ColorTheme::Ayu, ColorTheme::Light] {
            let changed: Vec<_> = line
                .highlights(theme, true)
                .iter()
                .filter(|(_, style)| style.background_color.is_some())
                .map(|(range, _)| &line.text[range.clone()])
                .collect();
            assert_eq!(changed, ["blue", "4"]);
        }
    }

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
