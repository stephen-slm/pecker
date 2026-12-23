use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use pecker::diff::{FilePatch, PatchLine, PatchLineKind};
use syntect::{
    highlighting::{
        Color, HighlightState, Highlighter, RangedHighlightIterator, StyleModifier, Theme,
        ThemeItem, ThemeSettings,
    },
    parsing::{ParseState, ScopeStack, SyntaxSet},
};

use crate::{ayu, light, model::ColorTheme, nord};

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
static NORD: LazyLock<Theme> = LazyLock::new(|| {
    semantic_theme(
        "GitButler Nord",
        nord::FOREGROUND,
        nord::BACKGROUND,
        [
            nord::COMMENT,
            nord::ADDED,
            nord::ACCENT,
            nord::KEYWORD,
            nord::FUNCTION,
            nord::TYPE,
            nord::TAG,
        ],
    )
});
static LIGHT: LazyLock<Theme> = LazyLock::new(|| {
    semantic_theme(
        "GitButler Light",
        light::FOREGROUND,
        light::BACKGROUND,
        [
            light::COMMENT,
            light::STRING,
            light::CONSTANT,
            light::KEYWORD,
            light::FUNCTION,
            light::TYPE,
            light::TAG,
        ],
    )
});
static AYU: LazyLock<Theme> = LazyLock::new(|| {
    semantic_theme(
        "Ayu",
        ayu::FOREGROUND,
        ayu::BACKGROUND,
        [
            ayu::COMMENT,
            ayu::ADDED,
            ayu::CONSTANT,
            ayu::KEYWORD,
            ayu::FUNCTION,
            ayu::TYPE,
            ayu::REMOVED,
        ],
    )
});

fn semantic_theme(name: &str, foreground: u32, background: u32, tokens: [u32; 7]) -> Theme {
    let [comment, string, constant, keyword, function, type_name, tag] = tokens;
    Theme {
        name: Some(name.into()),
        settings: ThemeSettings {
            foreground: Some(color(foreground)),
            background: Some(color(background)),
            ..Default::default()
        },
        scopes: [
            ("comment", comment),
            ("string", string),
            ("constant, variable.language", constant),
            ("keyword, storage", keyword),
            (
                "entity.name.function, support.function, variable.function",
                function,
            ),
            (
                "entity.name.type, entity.name.class, support.type, support.class, storage.type",
                type_name,
            ),
            ("storage.type.function, storage.type.class", keyword),
            ("entity.name.tag", tag),
        ]
        .into_iter()
        .map(|(scope, foreground)| ThemeItem {
            scope: scope.parse().expect("valid built-in syntax selector"),
            style: StyleModifier {
                foreground: Some(color(foreground)),
                ..Default::default()
            },
        })
        .collect(),
        ..Default::default()
    }
}

fn color(hex: u32) -> Color {
    let [_, r, g, b] = hex.to_be_bytes();
    Color { r, g, b, a: 255 }
}

#[derive(Clone)]
pub struct Span {
    pub range: Range<usize>,
    pub dark: u32,
    pub ayu: u32,
    pub light: u32,
}

impl Span {
    pub fn color(&self, theme: ColorTheme) -> u32 {
        match theme {
            ColorTheme::Nord => self.dark,
            ColorTheme::Ayu => self.ayu,
            ColorTheme::Light => self.light,
        }
    }
}

pub type Highlights = BTreeMap<(bool, u32), Vec<Span>>;

pub fn highlight_patch(path: &str, patch: &FilePatch) -> Highlights {
    let mut output = BTreeMap::new();
    for hunk in &patch.hunks {
        highlight_lines(path, &hunk.lines, &mut output);
    }
    output
}

pub fn highlight_lines(path: &str, lines: &[PatchLine], output: &mut Highlights) {
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let syntax = SYNTAXES
        .find_syntax_by_extension(extension)
        .or_else(|| {
            matches!(extension, "ts" | "tsx" | "jsx")
                .then(|| SYNTAXES.find_syntax_by_extension("js"))
                .flatten()
        })
        .unwrap_or_else(|| SYNTAXES.find_syntax_plain_text());
    let dark = Highlighter::new(&NORD);
    let ayu = Highlighter::new(&AYU);
    let light = Highlighter::new(&LIGHT);
    for old in [true, false] {
        let mut parser = ParseState::new(syntax);
        let mut dark_state = HighlightState::new(&dark, ScopeStack::new());
        let mut ayu_state = HighlightState::new(&ayu, ScopeStack::new());
        let mut light_state = HighlightState::new(&light, ScopeStack::new());
        for line in lines {
            let number = if old { line.old_line } else { line.new_line };
            let Some(number) = number else {
                continue;
            };
            if line.kind == PatchLineKind::NoNewlineMarker {
                continue;
            }
            let source = format!("{}\n", line.content);
            // Keep pathological generated lines responsive and readable as plain text.
            if source.len() > 16_384 {
                continue;
            }
            let Ok(ops) = parser.parse_line(&source, &SYNTAXES) else {
                continue;
            };
            // All themes use the same syntax operations and token boundaries.
            // Parse once, then pair their colors without scanning every run again.
            let dark_runs = RangedHighlightIterator::new(&mut dark_state, &ops, &source, &dark);
            let light_runs = RangedHighlightIterator::new(&mut light_state, &ops, &source, &light);
            let ayu_runs = RangedHighlightIterator::new(&mut ayu_state, &ops, &source, &ayu);
            let spans = dark_runs
                .zip(light_runs)
                .zip(ayu_runs)
                .filter_map(
                    |(((dark, _, range), (light, _, light_range)), (ayu, _, ayu_range))| {
                        debug_assert_eq!(range, light_range);
                        debug_assert_eq!(range, ayu_range);
                        let end = range.end.min(line.content.len());
                        (range.start < end).then_some(Span {
                            range: range.start..end,
                            dark: rgb(dark.foreground),
                            ayu: rgb(ayu.foreground),
                            light: rgb(light.foreground),
                        })
                    },
                )
                .collect();
            output.insert((old, number), spans);
        }
    }
}

fn rgb(color: syntect::highlighting::Color) -> u32 {
    ((color.r as u32) << 16) | ((color.g as u32) << 8) | color.b as u32
}

#[cfg(test)]
pub fn display_offset(content: &str, offset: usize) -> usize {
    content[..offset]
        .chars()
        .map(|ch| if ch == '\t' { 4 } else { ch.len_utf8() })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pecker::diff::parse_unified_patch;

    #[test]
    fn shared_parsing_matches_independent_themes_across_multiline_changes() {
        use syntect::easy::HighlightLines;
        let patch = parse_unified_patch(
            "@@ -1,5 +1,5 @@\n /* comment\n- * before\n+ * after\n  */\n-let café = \"before\";\n+let coffee = \"after\";\n // done\n"
        ).unwrap();
        for extension in ["rs", "go", "js", "py", "txt"] {
            let actual = highlight_patch(&format!("demo.{extension}"), &patch);
            let syntax = SYNTAXES
                .find_syntax_by_extension(extension)
                .unwrap_or_else(|| SYNTAXES.find_syntax_plain_text());
            for old in [true, false] {
                for (theme, choice) in [
                    (&*NORD, ColorTheme::Nord),
                    (&*AYU, ColorTheme::Ayu),
                    (&*LIGHT, ColorTheme::Light),
                ] {
                    let mut reference = HighlightLines::new(syntax, theme);
                    for line in &patch.hunks[0].lines {
                        let Some(number) = (if old { line.old_line } else { line.new_line }) else {
                            continue;
                        };
                        let source = format!("{}\n", line.content);
                        let colors: Vec<_> = reference
                            .highlight_line(&source, &SYNTAXES)
                            .unwrap()
                            .into_iter()
                            .flat_map(|(style, text)| {
                                std::iter::repeat_n(rgb(style.foreground), text.len())
                            })
                            .collect();
                        let actual_colors: Vec<_> = actual[&(old, number)]
                            .iter()
                            .flat_map(|span| {
                                std::iter::repeat_n(span.color(choice), span.range.len())
                            })
                            .collect();
                        assert_eq!(
                            actual_colors,
                            colors[..line.content.len()],
                            "{extension}, old={old}, theme={choice:?}, line={number}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn tabs_and_unicode_keep_search_highlights_on_the_displayed_text() {
        let source = "\tα\ttext";
        let displayed = source.replace('\t', "    ");
        let range = display_offset(source, 4)..display_offset(source, 8);
        assert_eq!(&displayed[range], "text");
    }

    #[test]
    fn replacement_syntax_uses_separate_old_and_new_line_numbers() {
        let patch = parse_unified_patch("@@ -1 +1 @@\n-let old = 1;\n+let new = 2;\n").unwrap();
        let highlighted = highlight_patch("demo.rs", &patch);
        for key in [(true, 1), (false, 1)] {
            let spans = &highlighted[&key];
            assert!(!spans.is_empty());
            assert!(spans.iter().all(|span| span.range.end <= 12));
        }
    }

    #[test]
    fn go_syntax_uses_semantic_colors_in_all_themes() {
        let patch = parse_unified_patch(
            "@@ -0,0 +1,3 @@\n+package main\n+var message = \"hello\"\n+// note\n",
        )
        .unwrap();
        let highlighted = highlight_patch("main.go", &patch);
        for (number, offset, dark, ayu, light) in [
            (1, 0, nord::KEYWORD, ayu::KEYWORD, light::KEYWORD),
            (2, 15, nord::ADDED, ayu::ADDED, light::STRING),
            (3, 3, nord::COMMENT, ayu::COMMENT, light::COMMENT),
        ] {
            let span = highlighted[&(false, number)]
                .iter()
                .find(|span| span.range.contains(&offset))
                .unwrap();
            assert_eq!(span.dark, dark, "dark line {number}, byte {offset}");
            assert_eq!(span.ayu, ayu, "ayu line {number}, byte {offset}");
            assert_eq!(span.light, light, "light line {number}, byte {offset}");
        }
    }
}
