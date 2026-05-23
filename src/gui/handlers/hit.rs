use navix_bsp_tree::{NodeId, Split};

use crate::gui::{handlers::Action, widgets::TabId};

pub enum HitObject {
    CloseButton,
    MaximizeButton,
    MinimizeButton,
    MenuAction(Action),
    MenuOutside,
    MenuSplitter,
    Overflow,
    PaneBorder(NodeId, Split),
    Pane(NodeId),
    Tab(TabId, bool),
    TabCloseButton(TabId),
    TabsScrollbarThumb,
    TabsScrollbarTrack,
    Toolbar,
    None,
}
