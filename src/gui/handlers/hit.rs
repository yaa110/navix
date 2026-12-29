use navix_bsp_tree::{NodeId, Split};

use crate::gui::{
    handlers::{Action, ShortcutTarget},
    widgets::{DialogButton, MenuStepperKind, TabId},
};

/// Identifies which UI element was hit by a mouse interaction.
#[derive(PartialEq)]
pub enum HitObject {
    CloseButton,
    MaximizeButton,
    MinimizeButton,
    MenuAction(Action),
    MenuDialogButton(DialogButton),
    MenuCheckbox,
    MenuShortcut(ShortcutTarget),
    MenuStep(MenuStepperKind, i8),
    MenuOutside,
    MenuSplitter,
    SearchToggleCase,
    Overflow,
    PaneBorder(NodeId, Split),
    Pane(NodeId),
    Tab(TabId, bool),
    TabBarEmpty,
    TabCloseButton(TabId),
    TabNewButton,
    TabsScrollbarThumb,
    TabsScrollbarTrack,
    /// Click on the auto-hiding toast bar (outside its action button).
    Toast,
    /// Click on the toast bar's trailing action button (e.g. Open, Restart).
    ToastAction,
    Toolbar,
    FloatingPaneClose,
    FloatingPaneTopBar,
    FloatingPaneBody,
    FloatingPaneResize,
    None,
}
