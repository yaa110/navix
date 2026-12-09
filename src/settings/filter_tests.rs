use zepix_schema::ConfigMeta as _;

use crate::settings::filter::rank_fields;

#[test]
fn test_fuzzy_filter_ranks_display_name_matches_first() {
    let fields = crate::manifest::Config::fields();
    let hits = rank_fields(&fields, "font size");
    assert!(!hits.is_empty());
    assert_eq!(hits[0].1.path, "terminal.font_size");
}

#[test]
fn test_fuzzy_filter_matches_description_and_path() {
    let fields = crate::manifest::Config::fields();
    assert!(
        rank_fields(&fields, "arabic")
            .iter()
            .any(|(_, f)| f.path.contains("font_family"))
    );
    assert!(rank_fields(&fields, "zzz-no-such-setting").is_empty());
    // Empty query returns everything, unranked but stable.
    assert_eq!(rank_fields(&fields, "").len(), fields.len());
}
