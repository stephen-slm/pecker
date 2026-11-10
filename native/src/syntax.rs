use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use peeker::diff::{FilePatch, PatchLine, PatchLineKind};
use syntect::{
    easy::HighlightLines,
    highlighting::{Color, StyleModifier, Theme, ThemeItem, ThemeSet, ThemeSettings},
    parsing::SyntaxSet,
};

use crate::nord;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);
static NORD: LazyLock<Theme> = LazyLock::new(|| Theme {
    name: Some("GitButler Nord".into()),
    settings: ThemeSettings {
        foreground: Some(color(nord::FOREGROUND)),
        background: Some(color(nord::BACKGROUND)),
        ..Default::default()
    },
    scopes: [
        ("comment", nord::COMMENT),
        ("string", nord::ADDED),
        ("constant, variable.language", nord::ACCENT),
        ("keyword, storage", nord::KEYWORD),
        (
            "entity.name.function, support.function, variable.function",
            nord::FUNCTION,
        ),
        (
            "entity.name.type, entity.name.class, support.type, support.class, storage.type",
            nord::TYPE,
        ),
        ("storage.type.function, storage.type.class", nord::KEYWORD),
        ("entity.name.tag", nord::TAG),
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
});

fn color(hex: u32) -> Color {
    let [_, r, g, b] = hex.to_be_bytes();
    Color { r, g, b, a: 255 }
}

#[derive(Clone)]
pub struct Span {
    pub range: Range<usize>,
    pub dark: u32,
    pub light: u32,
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
    for old in [true, false] {
        let mut dark = HighlightLines::new(syntax, &NORD);
        let mut light = HighlightLines::new(syntax, &THEMES.themes["InspiredGitHub"]);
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
            let (Ok(dark), Ok(light)) = (
                dark.highlight_line(&source, &SYNTAXES),
                light.highlight_line(&source, &SYNTAXES),
            ) else {
                continue;
            };
            let mut position = 0;
            let mut light_position = 0;
            let light_runs: Vec<_> = light
                .into_iter()
                .map(|(style, text)| {
                    let start = light_position;
                    light_position += text.len();
                    (start..light_position, style.foreground)
                })
                .collect();
            let mut spans = Vec::new();
            for (style, text) in dark {
                let start = position;
                position += text.len();
                for (range, color) in &light_runs {
                    let start = start.max(range.start);
                    let end = position.min(range.end).min(line.content.len());
                    if start < end {
                        spans.push(Span {
                            range: start..end,
                            dark: rgb(style.foreground),
                            light: rgb(*color),
                        });
                    }
                }
            }
            output.insert((old, number), spans);
        }
    }
}

fn rgb(color: syntect::highlighting::Color) -> u32 {
    ((color.r as u32) << 16) | ((color.g as u32) << 8) | color.b as u32
}

pub fn display_offset(content: &str, offset: usize) -> usize {
    content[..offset]
        .chars()
        .map(|ch| if ch == '\t' { 4 } else { ch.len_utf8() })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use peeker::diff::parse_unified_patch;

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
    fn go_syntax_uses_gitbutler_nord_semantic_colors() {
        let patch = parse_unified_patch(
            "@@ -0,0 +1,3 @@\n+package main\n+var message = \"hello\"\n+// note\n",
        )
        .unwrap();
        let highlighted = highlight_patch("main.go", &patch);
        for (number, offset, expected) in [
            (1, 0, nord::KEYWORD),
            (2, 15, nord::ADDED),
            (3, 3, nord::COMMENT),
        ] {
            let span = highlighted[&(false, number)]
                .iter()
                .find(|span| span.range.contains(&offset))
                .unwrap();
            assert_eq!(span.dark, expected, "line {number}, byte {offset}");
        }
    }
}
