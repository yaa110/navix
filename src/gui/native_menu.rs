use std::{
    cell::Cell,
    collections::VecDeque,
    panic,
    panic::AssertUnwindSafe,
    sync::{Mutex, OnceLock},
};

use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject},
    sel,
};
use objc2_app_kit::{NSImage, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{MainThreadMarker, NSPoint, NSString};
use tracing::error;
use winit::{
    dpi::PhysicalPosition,
    event_loop::EventLoopProxy,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
};

use crate::gui::{
    Context,
    handlers::Action,
    widgets::{MENU_WIDTH, MenuItem},
};

static PENDING_ACTIONS: OnceLock<Mutex<VecDeque<Action>>> = OnceLock::new();

fn pending_actions() -> &'static Mutex<VecDeque<Action>> {
    PENDING_ACTIONS.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Pops the next action chosen from a deferred macOS native context menu.
pub fn take_pending_action() -> Option<Action> {
    pending_actions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pop_front()
}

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

/// `NSMenuItemImageVisibilityVisible` from the macOS 27 AppKit SDK.
const NS_MENU_ITEM_IMAGE_VISIBILITY_VISIBLE: isize = 1;

/// macOS 27 hides menu-item symbol images by default. Opt this item back in
/// when the setter exists, while remaining compatible with older macOS versions
/// where the property is unavailable.
fn force_menu_item_image_visible(item: &NSMenuItem) {
    let selector = sel!(setPreferredImageVisibility:);
    let responds: bool = unsafe { msg_send![item, respondsToSelector: selector] };
    if responds {
        let _: () = unsafe {
            msg_send![item, setPreferredImageVisibility: NS_MENU_ITEM_IMAGE_VISIBILITY_VISIBLE]
        };
    }
}

fn build_menu(
    mtm: MainThreadMarker,
    items: &[MenuItem],
) -> Option<(Retained<NSMenu>, Retained<NavixMenuTarget>, Vec<Action>)> {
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
                        force_menu_item_image_visible(&ns_item);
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
            MenuItem::DialogTitle { .. }
            | MenuItem::DialogMessage { .. }
            | MenuItem::DialogButton { .. }
            | MenuItem::Checkbox { .. }
            | MenuItem::Stepper { .. }
            | MenuItem::SearchInput { .. }
            | MenuItem::Shortcut { .. }
            | MenuItem::SectionHeader { .. }
            | MenuItem::ShortcutsFooter { .. } => {},
        }
    }

    if actions.is_empty() {
        return None;
    }
    Some((ns_menu, target, actions))
}

struct DeferredMenuIvars {
    menu: Retained<NSMenu>,
    item_target: Retained<NavixMenuTarget>,
    view: Retained<NSView>,
    actions: Vec<Action>,
    x: f64,
    y: f64,
    proxy: EventLoopProxy,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DeferredMenuIvars]
    struct NavixDeferredMenu;

    impl NavixDeferredMenu {
        #[unsafe(method(fire:))]
        fn fire(&self, _sender: Option<&AnyObject>) {
            // This method is invoked from AppKit after the winit event callback
            // has returned, so presenting the modal menu cannot re-enter winit.
            // Guard the Objective-C boundary against any residual Rust panic.
            let result = panic::catch_unwind(AssertUnwindSafe(|| {
                let ivars = self.ivars();
                let location = NSPoint::new(ivars.x, ivars.y);
                let _ = ivars.menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    location,
                    Some(&ivars.view),
                );
                if let Some(idx) = ivars.item_target.ivars().selected.get()
                    && let Some(&action) = ivars.actions.get(idx)
                {
                    pending_actions()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push_back(action);
                    ivars.proxy.wake_up();
                }
            }));
            if result.is_err() {
                error!("native context menu handler panicked");
            }
        }
    }
);

impl NavixDeferredMenu {
    fn new(mtm: MainThreadMarker, ivars: DeferredMenuIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }
}

/// Schedules a native macOS `NSMenu` context menu for the next main-runloop
/// turn. Presenting an `NSMenu` synchronously inside a winit event callback
/// spins a nested AppKit event loop that re-enters winit and panics
/// ("tried to handle event while another event is currently being handled").
/// The selected action is queued and delivered through `proxy_wake_up`.
pub fn defer_context_menu(
    ctx: &Context,
    position: PhysicalPosition<f64>,
    items: &[MenuItem],
) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Ok(handle) = ctx.window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return false;
    };
    let Some(view) = (unsafe { Retained::retain(appkit.ns_view.as_ptr().cast::<NSView>()) }) else {
        return false;
    };
    let Some((menu, item_target, actions)) = build_menu(mtm, items) else {
        return false;
    };

    let window_scale = ctx.window.scale_factor().max(1.0);
    let x = position.x / window_scale;
    let y_top = position.y / window_scale;
    let y = if view.isFlipped() {
        y_top
    } else {
        view.bounds().size.height - y_top
    };

    let deferred = NavixDeferredMenu::new(
        mtm,
        DeferredMenuIvars {
            menu,
            item_target,
            view,
            actions,
            x,
            y,
            proxy: ctx.event_loop_proxy.clone(),
        },
    );
    // `performSelector:withObject:afterDelay:` retains the receiver until the
    // scheduled selector fires, keeping the menu and its target alive while
    // avoiding the nested event loop during the current winit callback.
    unsafe {
        let _: () = msg_send![
            &*deferred,
            performSelector: sel!(fire:),
            withObject: Option::<&AnyObject>::None,
            afterDelay: 0.0f64
        ];
    }
    true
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
        Action::SetDefaultTerminal => "terminal",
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
