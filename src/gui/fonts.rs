use cosmic_text::{Attrs, Family};

/// Font attributes for UI text.
pub static FONT_UI: Attrs<'static> = Attrs::new().family(Family::Name("Inter"));
/// Font attributes for icons.
pub static FONT_ICON: Attrs<'static> = Attrs::new().family(Family::Name("lucide"));
