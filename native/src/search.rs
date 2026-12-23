use std::ops::Range;

pub struct LiteralSearch {
    needle: String,
    match_case: bool,
}

impl LiteralSearch {
    pub fn new(needle: &str, match_case: bool) -> Self {
        Self {
            needle: if match_case {
                needle.to_owned()
            } else {
                needle.to_lowercase()
            },
            match_case,
        }
    }

    pub fn find(&self, haystack: &str) -> Vec<Range<usize>> {
        if self.needle.is_empty() {
            return vec![];
        }
        if self.match_case {
            return haystack
                .match_indices(&self.needle)
                .map(|(start, text)| start..start + text.len())
                .collect();
        }
        if haystack.is_ascii() {
            return haystack
                .to_ascii_lowercase()
                .match_indices(&self.needle)
                .map(|(start, text)| start..start + text.len())
                .collect();
        }
        // Only expanding Unicode folds need a mapping back to original byte coordinates.
        let mut folded = String::with_capacity(haystack.len());
        let mut offsets = Vec::with_capacity(haystack.len());
        for (index, ch) in haystack.char_indices() {
            for lower in ch.to_lowercase() {
                let start = folded.len();
                folded.push(lower);
                offsets.extend(std::iter::repeat_n(
                    (index, index + ch.len_utf8()),
                    folded.len() - start,
                ));
            }
        }
        folded
            .match_indices(&self.needle)
            .map(|(start, text)| offsets[start].0..offsets[start + text.len() - 1].1)
            .collect()
    }

    pub fn display_ranges(&self, haystack: &str) -> Vec<Range<usize>> {
        let mut ranges = self.find(haystack);
        if ranges.is_empty() {
            return ranges;
        }
        let tabs: Vec<_> = haystack
            .match_indices('\t')
            .map(|(index, _)| index)
            .collect();
        for range in &mut ranges {
            let start = range.start + 3 * tabs.partition_point(|&tab| tab < range.start);
            let end = range.end + 3 * tabs.partition_point(|&tab| tab < range.end);
            *range = start..end;
        }
        ranges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_matching_is_non_overlapping_and_preserves_case_options() {
        assert_eq!(
            LiteralSearch::new("quote", false).find("Quote QUOTE quote"),
            [0..5, 6..11, 12..17]
        );
        assert_eq!(
            LiteralSearch::new("Quote", true).find("Quote QUOTE quote"),
            [0..5]
        );
        assert_eq!(LiteralSearch::new("aa", false).find("aaaaa"), [0..2, 2..4]);
        assert!(LiteralSearch::new("", false).find("anything").is_empty());
        assert!(LiteralSearch::new("café", false).find("cafe").is_empty());
    }

    #[test]
    fn unicode_folds_and_tab_expansion_keep_the_displayed_coordinates() {
        let text = "\tİSTANBUL\tαβ Straße";
        assert_eq!(LiteralSearch::new("İs", false).find(text), [1..4]);
        assert_eq!(LiteralSearch::new("İs", false).display_ranges(text), [4..7]);
        assert_eq!(
            LiteralSearch::new("αβ", false).display_ranges(text),
            [17..21]
        );
        for text in ["\tfoo\tFOO\tfoo", "\tαβ\tαβ", "\t\t\t"] {
            let query =
                LiteralSearch::new(text.trim_matches('\t').split('\t').next().unwrap(), false);
            let expected: Vec<_> = query
                .find(text)
                .iter()
                .map(|range| {
                    crate::syntax::display_offset(text, range.start)
                        ..crate::syntax::display_offset(text, range.end)
                })
                .collect();
            assert_eq!(query.display_ranges(text), expected);
        }
    }

    #[test]
    #[ignore = "manual code search workload measurement"]
    fn literal_search_workload() {
        use std::{hint::black_box, time::Instant};
        let lines: Vec<_> = (0..30_000)
            .map(|i| format!("\tquote := RegisterQuoteListener(quoteID, updates) // quote {i}"))
            .collect();
        let started = Instant::now();
        let before: Vec<_> = lines
            .iter()
            .map(|line| {
                legacy_matches(line, "quote")
                    .into_iter()
                    .map(|range| {
                        crate::syntax::display_offset(line, range.start)
                            ..crate::syntax::display_offset(line, range.end)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let legacy = started.elapsed();
        let query = LiteralSearch::new("quote", false);
        let started = Instant::now();
        let after: Vec<_> = lines
            .iter()
            .map(|line| query.display_ranges(line))
            .collect();
        let prepared = started.elapsed();
        assert_eq!(before, after);
        black_box(after);
        eprintln!(
            "30,000 ASCII code lines: previous search {legacy:?}; prepared search {prepared:?}"
        );
    }

    fn legacy_matches(haystack: &str, needle: &str) -> Vec<Range<usize>> {
        let mut folded = String::new();
        let mut offsets = Vec::new();
        for (index, ch) in haystack.char_indices() {
            for lower in ch.to_lowercase() {
                let start = folded.len();
                folded.push(lower);
                offsets.extend(std::iter::repeat_n(
                    (index, index + ch.len_utf8()),
                    folded.len() - start,
                ));
            }
        }
        folded
            .match_indices(&needle.to_lowercase())
            .map(|(start, text)| offsets[start].0..offsets[start + text.len() - 1].1)
            .collect()
    }
}
