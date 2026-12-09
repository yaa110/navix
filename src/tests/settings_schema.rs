use crate::manifest::Config;
use zepix_schema::ConfigMeta as _;

#[test]
fn test_every_leaf_has_description_and_category() {
    for f in Config::fields() {
        assert!(
            !f.display_name.is_empty(),
            "missing display_name {}",
            f.path
        );
        assert!(!f.description.is_empty(), "missing description {}", f.path);
    }
    let cats = Config::categories();
    assert_eq!(cats.len(), 8);
    assert!(cats.iter().any(|(t, _)| *t == "Theme Dark"));
}
