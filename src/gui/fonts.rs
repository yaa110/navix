use cosmic_text::{Attrs, Family, Weight};

/// Font attributes for UI text (embedded Inter 18pt Regular).
pub static FONT_UI: Attrs<'static> = Attrs::new().family(Family::Name("Inter 18pt"));
/// Font attributes for emphasized UI text such as the selected tab title.
pub static FONT_UI_MEDIUM: Attrs<'static> = Attrs::new()
    .family(Family::Name("Inter 18pt"))
    .weight(Weight::MEDIUM);
/// Font attributes for icons.
pub static FONT_ICON: Attrs<'static> = Attrs::new().family(Family::Name("lucide"));
