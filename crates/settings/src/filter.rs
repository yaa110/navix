//! Fuzzy filtering for the settings TUI.
//!
//! Uses [`SkimMatcherV2`](fuzzy_matcher::skim::SkimMatcherV2) — the same
//! matcher family the Helix editor uses — over display name, description,
//! and dotted path.

use std::cmp::Reverse;

use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use navix_schema::FieldMeta;

/// Fields matching `query`, best score first: `(score, field)`.
///
/// An empty/blank query returns every field with score `0`, preserving
/// schema order so the single-page layout stays stable.
pub fn rank_fields<'a>(fields: &'a [FieldMeta], query: &str) -> Vec<(i64, &'a FieldMeta)> {
    let query = query.trim();
    if query.is_empty() {
        return fields.iter().map(|f| (0, f)).collect();
    }
    let matcher = SkimMatcherV2::default().smart_case().ignore_case();
    let mut hits: Vec<(i64, &FieldMeta)> = fields
        .iter()
        .filter_map(|f| {
            let haystack = format!("{} {} {}", f.display_name, f.description, f.path);
            matcher
                .fuzzy_match(&haystack, query)
                .map(|score| (score, f))
        })
        .collect();
    hits.sort_by_key(|a| Reverse(a.0));
    hits
}
