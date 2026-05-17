use crate::{gui::widgets::TabId, manifest::Action};

pub enum HitObject {
    CloseButton,
    MaximizeButton,
    MinimizeButton,
    MenuAction(Action),
    MenuOutside,
    MenuSplitter,
    Overflow,
    Tab(TabId),
    TabCloseButton(TabId),
    TabsScrollbarThumb,
    TabsScrollbarTrack,
    Toolbar,
    None,
}
