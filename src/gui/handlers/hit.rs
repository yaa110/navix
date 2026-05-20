use navix_bsp_tree::NodeId;

use crate::gui::{handlers::Action, widgets::TabId};

pub enum HitObject {
    CloseButton,
    MaximizeButton,
    MinimizeButton,
    MenuAction(Action),
    MenuOutside,
    MenuSplitter,
    Overflow,
    Tab(TabId, bool),
    TabCloseButton(TabId),
    TabsScrollbarThumb,
    TabsScrollbarTrack,
    Pane(NodeId),
    Toolbar,
    None,
}
