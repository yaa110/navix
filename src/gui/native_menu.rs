use std::cell::Cell;

use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject},
    sel,
};
use objc2_app_kit::{NSApplication, NSImage, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{MainThreadMarker, NSPoint, NSString};
use winit::{
    dpi::PhysicalPosition,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
};

use crate::gui::{
    Context,
    handlers::Action,
    widgets::{MENU_WIDTH, MenuItem},
};

struct MenuTargetIvars {
    selected: Cell<Option<usize>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MenuTargetIvars]
    struct NavixMenuTarget;

    impl NavixMenuTarget {
        #[unsafe(method(menuItemClicked:))]
        fn menu_item_clicked(&self, sender: &NSMenuItem) {
            let tag = sender.tag();
            if tag >= 0 {
                self.ivars().selected.set(Some(tag as usize));
            }
        }
    }
);

impl NavixMenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(MenuTargetIvars {
            selected: Cell::new(None),
        });
        unsafe { msg_send![super(this), init] }
    }
}

/// Presents a native macOS `NSMenu` context menu at the given physical window
/// position and returns the selected `Action`, if any.
pub fn show_context_menu(
    ctx: &Context,
    position: PhysicalPosition<f64>,
    items: &[MenuItem],
) -> Option<Action> {
    let mtm = MainThreadMarker::new()?;
    let handle = ctx.window.window_handle().ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };

    let target = NavixMenuTarget::new(mtm);
    let target_obj: &AnyObject = &target;
    let ns_menu = NSMenu::new(mtm);
    ns_menu.setMinimumWidth(MENU_WIDTH as f64);
    let empty_key = NSString::new();

    let mut actions: Vec<Action> = Vec::new();
    for item in items {
        match item {
            MenuItem::Action { action, label, .. } => {
                let idx = actions.len();
                actions.push(*action);
                let title = NSString::from_str(label);
                let ns_item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &title,
                        Some(sel!(menuItemClicked:)),
                        &empty_key,
                    )
                };
                unsafe { ns_item.setTarget(Some(target_obj)) };
                ns_item.setTag(idx as isize);
                if let Some(symbol) = sf_symbol_for(*action, label) {
                    let sym_name = NSString::from_str(symbol);
                    if let Some(image) =
                        NSImage::imageWithSystemSymbolName_accessibilityDescription(&sym_name, None)
                    {
                        ns_item.setImage(Some(&image));
                    }
                }
                ns_menu.addItem(&ns_item);
            },
            MenuItem::Splitter => {
                ns_menu.addItem(&NSMenuItem::separatorItem(mtm));
            },
            MenuItem::Header { text } => {
                let title = NSString::from_str(text);
                let header = NSMenuItem::sectionHeaderWithTitle(&title, mtm);
                ns_menu.addItem(&header);
            },
            MenuItem::Stepper { .. }
            | MenuItem::SearchInput { .. }
            | MenuItem::Shortcut { .. }
            | MenuItem::SectionHeader { .. }
            | MenuItem::ShortcutsFooter { .. } => {},
        }
    }

    if actions.is_empty() {
        return None;
    }

    // Use `popUpContextMenu:withEvent:forView:` with the active right-mouse-down
    // NSEvent so AppKit presents the context menu immediately with native
    // animation and click-or-drag tracking. Fall back to location-based popup
    // only if no current event is available.
    let app = NSApplication::sharedApplication(mtm);
    if let Some(event) = app.currentEvent() {
        NSMenu::popUpContextMenu_withEvent_forView(&ns_menu, &event, view);
    } else {
        let window_scale = ctx.window.scale_factor().max(1.0);
        let x = position.x / window_scale;
        let y_top = position.y / window_scale;
        let y = if view.isFlipped() {
            y_top
        } else {
            view.bounds().size.height - y_top
        };
        let location = NSPoint::new(x, y);
        let _ = ns_menu.popUpMenuPositioningItem_atLocation_inView(None, location, Some(view));
    }

    target
        .ivars()
        .selected
        .get()
        .and_then(|idx| actions.get(idx).copied())
}

/// Maps a context menu action to its macOS SF Symbol name.
fn sf_symbol_for(action: Action, label: &str) -> Option<&'static str> {
    Some(match action {
        Action::Copy => "doc.on.doc",
        Action::Paste => "doc.on.clipboard",
        Action::PaneSplitHorizontal(_) => "rectangle.split.1x2",
        Action::PaneSplitVertical(_) => "rectangle.split.2x1",
        Action::PaneStackAdd(_) => "square.stack",
        Action::PaneResizeEqualize => "equal.square",
        Action::PaneZoom(_) => "arrow.up.left.and.arrow.down.right",
        Action::PaneOpenFloating => {
            if label.starts_with("Close") {
                "xmark"
            } else {
                "macwindow.on.rectangle"
            }
        },
        Action::PaneBroadcast => "dot.radiowaves.left.and.right",
        Action::PaneClose(_) | Action::TabClose(_) => "xmark",
        Action::PaneCloseOthers(_) | Action::TabCloseOthers(_) => "xmark.rectangle",
        Action::Reset => "arrow.counterclockwise",
        Action::TabNew(_) => "plus.square",
        Action::TabPin(_) => {
            if label == "Unpin" {
                "pin.slash"
            } else {
                "pin"
            }
        },
        _ => return None,
    })
}
