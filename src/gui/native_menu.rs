use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::c_void,
    mem,
    panic::{self, AssertUnwindSafe},
    sync::{Mutex, OnceLock},
};

use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSApplication, NSApplicationDelegate,
    NSApplicationTerminateReply, NSButton, NSEvent, NSEventModifierFlags, NSImage, NSMenu,
    NSMenuDelegate, NSMenuItem, NSTextAlignment, NSTextField, NSView,
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use tracing::error;
use winit::{
    dpi::PhysicalPosition,
    event_loop::EventLoopProxy,
    keyboard::{KeyCode, ModifiersState},
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
};

use crate::{
    gui::{
        Context, OverflowProfile,
        handlers::Action,
        uniforms::{SIDEBAR_WIDTH, TOOLBAR_HEIGHT, has_dark_primary_text},
        widgets::{
            FONT_SIZE_MAX, FONT_SIZE_MIN, MENU_ITEM_HEIGHT, MENU_STEPPER_BUTTON_SIZE,
            MENU_STEPPER_GAP, MENU_STEPPER_RIGHT_PADDING, MENU_STEPPER_VALUE_WIDTH, MENU_WIDTH,
            MenuItem, MenuStepperKind, SCALE_FACTOR_MAX, SCALE_FACTOR_MIN, format_font_size,
            format_scale_factor, stepped_font_size, stepped_scale_factor,
        },
    },
    manifest::{KeyBinding, Keymap, TabBarPosition},
};

/// A deferred event produced by a native macOS menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeMenuEvent {
    Action(Action),
    Step(MenuStepperKind, i8),
}

static PENDING_EVENTS: OnceLock<Mutex<VecDeque<NativeMenuEvent>>> = OnceLock::new();

fn pending_events() -> &'static Mutex<VecDeque<NativeMenuEvent>> {
    PENDING_EVENTS.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Pops the next event chosen from a deferred macOS native context menu.
pub fn take_pending_event() -> Option<NativeMenuEvent> {
    pending_events()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pop_front()
}

pub(crate) struct TerminationDelegateIvars {
    proxy: EventLoopProxy,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TerminationDelegateIvars]
    pub(crate) struct NavixTerminationDelegate;

    unsafe impl NSObjectProtocol for NavixTerminationDelegate {}

    unsafe impl NSApplicationDelegate for NavixTerminationDelegate {
        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(
            &self,
            _sender: &NSApplication,
        ) -> NSApplicationTerminateReply {
            handle_app_termination_request(|| self.ivars().proxy.wake_up())
        }
    }
);

impl NavixTerminationDelegate {
    fn new(mtm: MainThreadMarker, proxy: EventLoopProxy) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TerminationDelegateIvars { proxy });
        unsafe { msg_send![super(this), init] }
    }
}

/// Routes AppKit termination requests through Navix's deferred action queue
/// instead of allowing AppKit to terminate immediately.
fn handle_app_termination_request(wake: impl FnOnce()) -> NSApplicationTerminateReply {
    pending_events()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back(NativeMenuEvent::Action(Action::Quit));
    wake();
    NSApplicationTerminateReply::TerminateCancel
}

/// Installs the main app's termination delegate. The returned delegate must be
/// kept alive for as long as the event loop runs.
pub(crate) fn install_termination_delegate(
    proxy: EventLoopProxy,
) -> Option<Retained<NavixTerminationDelegate>> {
    let mtm = MainThreadMarker::new()?;
    let delegate = NavixTerminationDelegate::new(mtm, proxy);
    let app = NSApplication::sharedApplication(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    Some(delegate)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NativeStepperValue {
    ScaleFactor(f64),
    FontSize(f32),
}

impl NativeStepperValue {
    fn parse(kind: MenuStepperKind, raw: &str) -> Option<Self> {
        let number = raw.trim().trim_end_matches('x').parse::<f64>().ok()?;
        let value = match kind {
            MenuStepperKind::ScaleFactor => Self::ScaleFactor(number),
            MenuStepperKind::FontSize => Self::FontSize(number as f32),
        };
        Some(value)
    }

    fn kind(self) -> MenuStepperKind {
        match self {
            Self::ScaleFactor(_) => MenuStepperKind::ScaleFactor,
            Self::FontSize(_) => MenuStepperKind::FontSize,
        }
    }

    fn display(self) -> String {
        match self {
            Self::ScaleFactor(value) => format_scale_factor(value),
            Self::FontSize(value) => format_font_size(value),
        }
    }

    fn can_dec(self) -> bool {
        match self {
            Self::ScaleFactor(value) => value > SCALE_FACTOR_MIN + f64::EPSILON,
            Self::FontSize(value) => value > FONT_SIZE_MIN + f32::EPSILON,
        }
    }

    fn can_inc(self) -> bool {
        match self {
            Self::ScaleFactor(value) => value < SCALE_FACTOR_MAX - f64::EPSILON,
            Self::FontSize(value) => value < FONT_SIZE_MAX - f32::EPSILON,
        }
    }

    fn step(&mut self, delta: i8) -> bool {
        let next = match *self {
            Self::ScaleFactor(value) => Self::ScaleFactor(stepped_scale_factor(value, delta)),
            Self::FontSize(value) => Self::FontSize(stepped_font_size(value, delta)),
        };
        let changed = match (*self, next) {
            (Self::ScaleFactor(current), Self::ScaleFactor(next)) => {
                (next - current).abs() > f64::EPSILON
            },
            (Self::FontSize(current), Self::FontSize(next)) => {
                (next - current).abs() > f32::EPSILON
            },
            _ => false,
        };
        if changed {
            *self = next;
        }
        changed
    }
}

struct NativeStepperRow {
    view: Retained<NSView>,
    value: NativeStepperValue,
    value_field: Retained<NSTextField>,
    minus_button: Retained<NSButton>,
    plus_button: Retained<NSButton>,
}

impl NativeStepperRow {
    fn refresh(&self) {
        self.value_field
            .setStringValue(&NSString::from_str(&self.value.display()));
        self.minus_button.setEnabled(self.value.can_dec());
        self.plus_button.setEnabled(self.value.can_inc());
    }
}

struct MenuTargetIvars {
    selected: Cell<Option<usize>>,
    stepper_rows: RefCell<Vec<NativeStepperRow>>,
    stepper_clicked: Cell<bool>,
    proxy: EventLoopProxy,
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

        #[unsafe(method(stepperClicked:))]
        fn stepper_clicked(&self, sender: &NSButton) {
            let tag = sender.tag();
            if tag < 0 {
                return;
            }
            let tag = tag as usize;
            let row_index = tag >> 1;
            let delta = if tag & 1 == 1 { 1 } else { -1 };
            let kind = {
                let mut rows = self.ivars().stepper_rows.borrow_mut();
                let Some(row) = rows.get_mut(row_index) else {
                    return;
                };
                if !row.value.step(delta) {
                    return;
                }
                row.refresh();
                row.value.kind()
            };
            self.ivars().stepper_clicked.set(true);
            pending_events()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_back(NativeMenuEvent::Step(kind, delta));
            // Apply the step while the native menu is still open instead of
            // waiting for menu tracking to return to the winit event loop.
            self.ivars().proxy.wake_up();
        }
    }
);

impl NavixMenuTarget {
    fn new(mtm: MainThreadMarker, proxy: EventLoopProxy) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(MenuTargetIvars {
            selected: Cell::new(None),
            stepper_rows: RefCell::new(Vec::new()),
            stepper_clicked: Cell::new(false),
            proxy,
        });
        unsafe { msg_send![super(this), init] }
    }

    fn set_appearance(&self, appearance: Option<&NSAppearance>) {
        for row in self.ivars().stepper_rows.borrow().iter() {
            row.view.setAppearance(appearance);
        }
    }
}

struct MainMenuTargetIvars {
    proxy: EventLoopProxy,
    actions: Vec<Action>,
    items: RefCell<Vec<(Retained<NSMenuItem>, Action)>>,
    app_menu: RefCell<Option<Retained<NSMenu>>>,
    hide_bound: Cell<bool>,
    hide_others_bound: Cell<bool>,
}

const _: () = assert!(
    mem::size_of::<Sel>() == mem::size_of::<*const c_void>()
        && mem::align_of::<Sel>() == mem::align_of::<*const c_void>()
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MainMenuTargetIvars]
    struct NavixMainMenuTarget;

    unsafe impl NSObjectProtocol for NavixMainMenuTarget {}
    unsafe impl NSMenuDelegate for NavixMainMenuTarget {}

    impl NavixMainMenuTarget {
        #[unsafe(method(mainMenuItemClicked:))]
        fn main_menu_item_clicked(&self, sender: &NSMenuItem) {
            let tag = sender.tag();
            if tag < 0 {
                return;
            }
            let Some(&action) = self.ivars().actions.get(tag as usize) else {
                return;
            };
            pending_events()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_back(NativeMenuEvent::Action(action));
            self.ivars().proxy.wake_up();
        }

        /// Prevents AppKit from intercepting Navix shortcuts (keeping Keymap
        /// Editor recording, Find bar, tab rename, Helix mode, and TUI apps
        /// intact) while still rendering native right-aligned shortcut glyphs
        /// on every menu item and preserving native macOS Hide (`⌘H` / `⌥⌘H`)
        /// unless explicitly rebound in Navix.
        #[unsafe(method(menuHasKeyEquivalent:forEvent:target:action:))]
        fn menu_has_key_equivalent(
            &self,
            menu: &NSMenu,
            event: &NSEvent,
            target_out: *mut *const AnyObject,
            action_out: *mut *const c_void,
        ) -> Bool {
            let is_app_menu = self
                .ivars()
                .app_menu
                .borrow()
                .as_ref()
                .is_some_and(|am| std::ptr::eq(&**am, menu));
            if !is_app_menu {
                return Bool::NO;
            }
            let mods = event.modifierFlags() & NSEventModifierFlags::DeviceIndependentFlagsMask;
            let is_h = event
                .charactersIgnoringModifiers()
                .is_some_and(|s| s.to_string().eq_ignore_ascii_case("h"));
            if !is_h {
                return Bool::NO;
            }
            let selector = if mods == NSEventModifierFlags::Command && !self.ivars().hide_bound.get()
            {
                Some(sel!(hide:))
            } else if mods == (NSEventModifierFlags::Command | NSEventModifierFlags::Option)
                && !self.ivars().hide_others_bound.get()
            {
                Some(sel!(hideOtherApplications:))
            } else {
                None
            };
            if let Some(selector) = selector {
                let app = NSApplication::sharedApplication(self.mtm());
                if !target_out.is_null() {
                    unsafe { *target_out = (&*app as *const NSApplication).cast() };
                }
                if !action_out.is_null() {
                    unsafe { action_out.cast::<Sel>().write(selector) };
                }
                Bool::YES
            } else {
                Bool::NO
            }
        }
    }
);

impl NavixMainMenuTarget {
    fn new(mtm: MainThreadMarker, proxy: EventLoopProxy, actions: Vec<Action>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(MainMenuTargetIvars {
            proxy,
            actions,
            items: RefCell::new(Vec::new()),
            app_menu: RefCell::new(None),
            hide_bound: Cell::new(false),
            hide_others_bound: Cell::new(false),
        });
        unsafe { msg_send![super(this), init] }
    }
}

std::thread_local! {
    static MAIN_MENU_TARGET: RefCell<Option<Retained<NavixMainMenuTarget>>> =
        const { RefCell::new(None) };
}

enum MainMenuEntry {
    Item(&'static str, Action),
    Submenu(&'static str, Vec<MainMenuEntry>),
    Separator,
}

fn standard_macos_menu_bar_spec() -> Vec<(&'static str, Vec<MainMenuEntry>)> {
    use MainMenuEntry::{Item, Separator, Submenu};
    vec![
        (
            "File",
            vec![
                Item("New Tab", Action::TabNew(None)),
                Item("New Linux Machine", Action::TabNewLinux),
                Separator,
                Item("Split Vertically", Action::PaneSplitVertical(None)),
                Item("Split Horizontally", Action::PaneSplitHorizontal(None)),
                Item("New Stack Pane", Action::PaneStackAdd(None)),
                Separator,
                Item("Save Scrollback", Action::Save),
                Item("Capture Screen", Action::CaptureScreenshot),
                Separator,
                Item("Close Pane", Action::PaneClose(None)),
                Item("Close Tab", Action::TabClose(None)),
                Item("Close Other Tabs", Action::TabCloseOthers(None)),
            ],
        ),
        (
            "Edit",
            vec![
                Item("Copy", Action::Copy),
                Item("Paste", Action::Paste),
                Item("Select All", Action::SelectAll),
                Separator,
                Item("Find…", Action::Search),
                Item("Find Next", Action::SearchNext),
                Item("Find Previous", Action::SearchPrevious),
                Item("Clear Find", Action::SearchClear),
                Separator,
                Item("Clear Terminal", Action::Clear),
                Item("Reset Terminal", Action::Reset),
            ],
        ),
        (
            "View",
            vec![
                Item("Toggle Fullscreen", Action::WindowFullscreen),
                Item("Toggle Tab Bar", Action::ToggleTabBar),
                Submenu(
                    "Tab Bar Position",
                    vec![
                        Item("Top", Action::MoveTabBarTop),
                        Item("Bottom", Action::MoveTabBarBottom),
                        Item("Left", Action::MoveTabBarLeft),
                        Item("Right", Action::MoveTabBarRight),
                    ],
                ),
                Separator,
                Item("Increase Font Size", Action::FontSizeIncrease),
                Item("Decrease Font Size", Action::FontSizeDecrease),
                Item("Reset Font Size", Action::FontSizeReset),
                Separator,
                Item("Helix Scrollback Mode", Action::ToggleHelixMode),
                Item("Toggle Floating Pane", Action::PaneOpenFloating),
            ],
        ),
        (
            "Tab",
            vec![
                Item("Pin / Unpin Tab", Action::TabPin(None)),
                Separator,
                Item("Next Tab", Action::TabGotoNext),
                Item("Previous Tab", Action::TabGotoPrevious),
                Item("First Tab", Action::TabGotoFirst),
                Item("Last Tab", Action::TabGotoLast),
            ],
        ),
        (
            "Pane",
            vec![
                Item("Focus Up", Action::PaneGotoUp),
                Item("Focus Down", Action::PaneGotoDown),
                Item("Focus Left", Action::PaneGotoLeft),
                Item("Focus Right", Action::PaneGotoRight),
                Separator,
                Item("Swap Up", Action::PaneSwapUp),
                Item("Swap Down", Action::PaneSwapDown),
                Item("Swap Left", Action::PaneSwapLeft),
                Item("Swap Right", Action::PaneSwapRight),
                Separator,
                Item("Zoom Pane", Action::PaneZoom(None)),
                Item("Equalize Panes", Action::PaneResizeEqualize),
                Item("Broadcast Input", Action::PaneBroadcast),
            ],
        ),
        (
            "Window",
            vec![
                Item("Minimize", Action::WindowMinimize),
                Item("Maximize", Action::WindowMaximize),
            ],
        ),
        (
            "Help",
            vec![
                Item("Keyboard Shortcuts", Action::KeyboardShortcuts),
                Item("GitHub Repository", Action::About),
            ],
        ),
    ]
}

fn collect_menu_actions(entries: &[MainMenuEntry], out: &mut Vec<Action>) {
    for entry in entries {
        match entry {
            MainMenuEntry::Item(_, action) => out.push(*action),
            MainMenuEntry::Submenu(_, children) => collect_menu_actions(children, out),
            MainMenuEntry::Separator => {},
        }
    }
}

fn binding_to_cocoa_key_equivalent(
    binding: &KeyBinding,
) -> Option<(&'static str, NSEventModifierFlags)> {
    let key = match binding.key {
        KeyCode::KeyA => "a",
        KeyCode::KeyB => "b",
        KeyCode::KeyC => "c",
        KeyCode::KeyD => "d",
        KeyCode::KeyE => "e",
        KeyCode::KeyF => "f",
        KeyCode::KeyG => "g",
        KeyCode::KeyH => "h",
        KeyCode::KeyI => "i",
        KeyCode::KeyJ => "j",
        KeyCode::KeyK => "k",
        KeyCode::KeyL => "l",
        KeyCode::KeyM => "m",
        KeyCode::KeyN => "n",
        KeyCode::KeyO => "o",
        KeyCode::KeyP => "p",
        KeyCode::KeyQ => "q",
        KeyCode::KeyR => "r",
        KeyCode::KeyS => "s",
        KeyCode::KeyT => "t",
        KeyCode::KeyU => "u",
        KeyCode::KeyV => "v",
        KeyCode::KeyW => "w",
        KeyCode::KeyX => "x",
        KeyCode::KeyY => "y",
        KeyCode::KeyZ => "z",
        KeyCode::Digit0 | KeyCode::Numpad0 => "0",
        KeyCode::Digit1 | KeyCode::Numpad1 => "1",
        KeyCode::Digit2 | KeyCode::Numpad2 => "2",
        KeyCode::Digit3 | KeyCode::Numpad3 => "3",
        KeyCode::Digit4 | KeyCode::Numpad4 => "4",
        KeyCode::Digit5 | KeyCode::Numpad5 => "5",
        KeyCode::Digit6 | KeyCode::Numpad6 => "6",
        KeyCode::Digit7 | KeyCode::Numpad7 => "7",
        KeyCode::Digit8 | KeyCode::Numpad8 => "8",
        KeyCode::Digit9 | KeyCode::Numpad9 => "9",
        KeyCode::Equal => "=",
        KeyCode::NumpadAdd => "+",
        KeyCode::Minus | KeyCode::NumpadSubtract => "-",
        KeyCode::Comma => ",",
        KeyCode::Period | KeyCode::NumpadDecimal => ".",
        KeyCode::Slash | KeyCode::NumpadDivide => "/",
        KeyCode::Backslash => "\\",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "'",
        KeyCode::Backquote => "`",
        KeyCode::Enter | KeyCode::NumpadEnter => "\r",
        KeyCode::Tab => "\t",
        KeyCode::Space => " ",
        KeyCode::Backspace => "\u{0008}",
        KeyCode::Delete => "\u{f728}",
        KeyCode::Escape => "\u{001b}",
        KeyCode::ArrowUp => "\u{f700}",
        KeyCode::ArrowDown => "\u{f701}",
        KeyCode::ArrowLeft => "\u{f702}",
        KeyCode::ArrowRight => "\u{f703}",
        KeyCode::F1 => "\u{f704}",
        KeyCode::F2 => "\u{f705}",
        KeyCode::F3 => "\u{f706}",
        KeyCode::F4 => "\u{f707}",
        KeyCode::F5 => "\u{f708}",
        KeyCode::F6 => "\u{f709}",
        KeyCode::F7 => "\u{f70a}",
        KeyCode::F8 => "\u{f70b}",
        KeyCode::F9 => "\u{f70c}",
        KeyCode::F10 => "\u{f70d}",
        KeyCode::F11 => "\u{f70e}",
        KeyCode::F12 => "\u{f70f}",
        KeyCode::Home => "\u{f729}",
        KeyCode::End => "\u{f72b}",
        KeyCode::PageUp => "\u{f72c}",
        KeyCode::PageDown => "\u{f72d}",
        _ => return None,
    };

    let mut mask = NSEventModifierFlags::empty();
    if binding.modifiers.meta_key() {
        mask |= NSEventModifierFlags::Command;
    }
    if binding.modifiers.control_key() {
        mask |= NSEventModifierFlags::Control;
    }
    if binding.modifiers.alt_key() {
        mask |= NSEventModifierFlags::Option;
    }
    if binding.modifiers.shift_key() {
        mask |= NSEventModifierFlags::Shift;
    }
    Some((key, mask))
}

fn apply_item_shortcut(item: &NSMenuItem, binding: Option<&KeyBinding>) {
    if let Some((key, mask)) = binding.and_then(binding_to_cocoa_key_equivalent) {
        item.setKeyEquivalent(&NSString::from_str(key));
        item.setKeyEquivalentModifierMask(mask);
    } else {
        item.setKeyEquivalent(&NSString::new());
        item.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
    }
}

fn populate_main_submenu(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    entries: &[MainMenuEntry],
    target_obj: &AnyObject,
    delegate: &ProtocolObject<dyn NSMenuDelegate>,
    tracked_items: &mut Vec<(Retained<NSMenuItem>, Action)>,
    next_tag: &mut isize,
) {
    let empty_key = NSString::new();
    for entry in entries {
        match entry {
            MainMenuEntry::Item(title, action) => {
                let ns_title = NSString::from_str(title);
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &ns_title,
                        Some(sel!(mainMenuItemClicked:)),
                        &empty_key,
                    )
                };
                unsafe { item.setTarget(Some(target_obj)) };
                item.setTag(*next_tag);
                *next_tag += 1;
                menu.addItem(&item);
                tracked_items.push((item, *action));
            },
            MainMenuEntry::Submenu(title, children) => {
                let ns_title = NSString::from_str(title);
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &ns_title,
                        None,
                        &empty_key,
                    )
                };
                let submenu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns_title);
                submenu.setDelegate(Some(delegate));
                populate_main_submenu(
                    mtm,
                    &submenu,
                    children,
                    target_obj,
                    delegate,
                    tracked_items,
                    next_tag,
                );
                item.setSubmenu(Some(&submenu));
                menu.addItem(&item);
            },
            MainMenuEntry::Separator => {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            },
        }
    }
}

/// Installs Navix's standard macOS application menu bar (Navix, File, Edit,
/// View, Tab, Pane, Window, Help) and populates live shortcuts from `keymap`.
pub fn install_main_menu(proxy: EventLoopProxy, keymap: &Keymap) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(main_menu) = app.mainMenu() else {
        return false;
    };
    let Some(app_item) = main_menu.itemAtIndex(0) else {
        return false;
    };
    let Some(app_menu) = app_item.submenu() else {
        return false;
    };
    if app_menu
        .itemWithTitle(&NSString::from_str("Settings…"))
        .is_some()
    {
        update_main_menu_shortcuts(keymap);
        return true;
    }

    let app_entries = [
        ("Settings…", Action::SettingsOpen),
        ("Reload Config", Action::ConfigReload),
        ("Set as Default Terminal", Action::SetDefaultTerminal),
    ];
    let top_menus = standard_macos_menu_bar_spec();

    let mut actions = Vec::new();
    for (_, action) in app_entries {
        actions.push(action);
    }
    for (_, entries) in &top_menus {
        collect_menu_actions(entries, &mut actions);
    }

    let target = NavixMainMenuTarget::new(mtm, proxy, actions);
    let target_obj: &AnyObject = &target;
    let delegate: &ProtocolObject<dyn NSMenuDelegate> = ProtocolObject::from_ref(&*target);
    let empty_key = NSString::new();
    let mut next_tag = 0isize;
    let mut tracked_items: Vec<(Retained<NSMenuItem>, Action)> = Vec::new();

    // Track the stock Quit item so rebinding `quit` updates its displayed shortcut too.
    for i in 0..app_menu.numberOfItems() {
        if let Some(existing) = app_menu.itemAtIndex(i)
            && existing.action() == Some(sel!(terminate:))
        {
            tracked_items.push((existing, Action::Quit));
        }
    }

    let mut index = app_menu.numberOfItems().min(2);
    for (title, action) in app_entries {
        let title = NSString::from_str(title);
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &title,
                Some(sel!(mainMenuItemClicked:)),
                &empty_key,
            )
        };
        unsafe { item.setTarget(Some(target_obj)) };
        item.setTag(next_tag);
        next_tag += 1;
        app_menu.insertItem_atIndex(&item, index);
        tracked_items.push((item, action));
        index += 1;
    }
    app_menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), index);
    app_menu.setDelegate(Some(delegate));

    // Replace any extra default top-level menus (keep index 0 = App menu).
    while main_menu.numberOfItems() > 1 {
        main_menu.removeItemAtIndex(main_menu.numberOfItems() - 1);
    }

    for (title, entries) in &top_menus {
        let ns_title = NSString::from_str(title);
        let top_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &ns_title,
                None,
                &empty_key,
            )
        };
        let submenu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns_title);
        submenu.setDelegate(Some(delegate));
        populate_main_submenu(
            mtm,
            &submenu,
            entries,
            target_obj,
            delegate,
            &mut tracked_items,
            &mut next_tag,
        );
        top_item.setSubmenu(Some(&submenu));
        main_menu.addItem(&top_item);
        if *title == "Window" {
            app.setWindowsMenu(Some(&submenu));
        } else if *title == "Help" {
            app.setHelpMenu(Some(&submenu));
        }
    }

    *target.ivars().app_menu.borrow_mut() = Some(app_menu);
    *target.ivars().items.borrow_mut() = tracked_items;
    MAIN_MENU_TARGET.with(|slot| *slot.borrow_mut() = Some(target));
    update_main_menu_shortcuts(keymap);
    true
}

/// Refreshes displayed macOS top-bar menu shortcuts to match the current
/// [`Keymap`] (called on startup and after any config or keymap reload).
pub fn update_main_menu_shortcuts(keymap: &Keymap) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    MAIN_MENU_TARGET.with(|slot| {
        let guard = slot.borrow();
        let Some(target) = guard.as_ref() else {
            return;
        };
        target
            .ivars()
            .hide_bound
            .set(keymap.has_direct_binding(&KeyBinding {
                key: KeyCode::KeyH,
                modifiers: ModifiersState::META,
            }));
        target
            .ivars()
            .hide_others_bound
            .set(keymap.has_direct_binding(&KeyBinding {
                key: KeyCode::KeyH,
                modifiers: ModifiersState::META | ModifiersState::ALT,
            }));
        for (item, action) in target.ivars().items.borrow().iter() {
            let binding = keymap.direct_binding_for(*action);
            apply_item_shortcut(item, binding.as_ref());
        }
    });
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

fn build_stepper_view(
    mtm: MainThreadMarker,
    target_obj: &AnyObject,
    row_index: usize,
    kind: MenuStepperKind,
    label: &str,
    initial_value: &str,
) -> Option<(Retained<NSView>, NativeStepperRow)> {
    let value = NativeStepperValue::parse(kind, initial_value)?;
    let width = MENU_WIDTH as f64;
    let height = MENU_ITEM_HEIGHT as f64;
    let control_size = MENU_STEPPER_BUTTON_SIZE as f64;
    let row_y = (height - control_size) * 0.5;
    let right_pad = MENU_STEPPER_RIGHT_PADDING as f64;
    let gap = MENU_STEPPER_GAP as f64;
    let plus_x = width - right_pad - control_size;
    let value_x = plus_x - gap - MENU_STEPPER_VALUE_WIDTH as f64;
    let minus_x = value_x - gap - control_size;

    let view = NSView::new(mtm);
    view.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(width, height),
    ));

    let label_field = NSTextField::labelWithString(&NSString::from_str(label), mtm);
    label_field.setFrame(NSRect::new(
        NSPoint::new(12.0, row_y),
        NSSize::new((minus_x - 16.0).max(40.0), control_size),
    ));
    view.addSubview(&label_field);

    let value_field = NSTextField::labelWithString(&NSString::from_str(initial_value), mtm);
    value_field.setFrame(NSRect::new(
        NSPoint::new(value_x, row_y),
        NSSize::new(MENU_STEPPER_VALUE_WIDTH as f64, control_size),
    ));
    value_field.setAlignment(NSTextAlignment::Center);
    view.addSubview(&value_field);

    let make_button = |symbol: &str, fallback: &str, tag: usize, x: f64| -> Retained<NSButton> {
        let button = if let Some(image) =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(symbol),
                None,
            ) {
            unsafe {
                NSButton::buttonWithImage_target_action(
                    &image,
                    Some(target_obj),
                    Some(sel!(stepperClicked:)),
                    mtm,
                )
            }
        } else {
            unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(fallback),
                    Some(target_obj),
                    Some(sel!(stepperClicked:)),
                    mtm,
                )
            }
        };
        button.setBordered(false);
        button.setTag(tag as isize);
        button.setFrame(NSRect::new(
            NSPoint::new(x, row_y),
            NSSize::new(control_size, control_size),
        ));
        button
    };

    let minus_button = make_button("minus", "−", row_index * 2, minus_x);
    view.addSubview(&minus_button);

    let plus_button = make_button("plus", "+", row_index * 2 + 1, plus_x);
    view.addSubview(&plus_button);

    let row = NativeStepperRow {
        view: view.clone(),
        value,
        value_field,
        minus_button,
        plus_button,
    };
    row.refresh();
    Some((view, row))
}

fn build_menu(
    mtm: MainThreadMarker,
    items: &[MenuItem],
    proxy: EventLoopProxy,
) -> Option<(Retained<NSMenu>, Retained<NavixMenuTarget>, Vec<Action>)> {
    let target = NavixMenuTarget::new(mtm, proxy);
    let target_obj: &AnyObject = &target;
    let ns_menu = NSMenu::new(mtm);
    ns_menu.setMinimumWidth(MENU_WIDTH as f64);
    ns_menu.setAutoenablesItems(false);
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
            MenuItem::Stepper {
                kind, label, value, ..
            } => {
                let row_index = target.ivars().stepper_rows.borrow().len();
                if let Some((view, row)) =
                    build_stepper_view(mtm, target_obj, row_index, *kind, label, value)
                {
                    let ns_item = NSMenuItem::new(mtm);
                    ns_item.setView(Some(&view));
                    ns_menu.addItem(&ns_item);
                    target.ivars().stepper_rows.borrow_mut().push(row);
                }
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
            | MenuItem::SearchInput { .. }
            | MenuItem::Shortcut { .. }
            | MenuItem::SectionHeader { .. }
            | MenuItem::ShortcutsFooter { .. } => {},
        }
    }

    if actions.is_empty() && target.ivars().stepper_rows.borrow().is_empty() {
        return None;
    }
    ns_menu.update();
    Some((ns_menu, target, actions))
}

struct CachedOverflowMenu {
    menu: Retained<NSMenu>,
    target: Retained<NavixMenuTarget>,
    actions: Vec<Action>,
    item_count: usize,
}

impl CachedOverflowMenu {
    fn matches_items(&self, items: &[MenuItem]) -> bool {
        if self.item_count != items.len() {
            return false;
        }
        let rows = self.target.ivars().stepper_rows.borrow();
        let mut action_index = 0usize;
        let mut stepper_index = 0usize;
        for item in items {
            match item {
                MenuItem::Action { action, .. } => {
                    if self.actions.get(action_index) != Some(action) {
                        return false;
                    }
                    action_index += 1;
                },
                MenuItem::Stepper { kind, .. } => {
                    if rows.get(stepper_index).map(|row| row.value.kind()) != Some(*kind) {
                        return false;
                    }
                    stepper_index += 1;
                },
                MenuItem::Splitter | MenuItem::Header { .. } => {},
                _ => return false,
            }
        }
        action_index == self.actions.len() && stepper_index == rows.len()
    }

    fn refresh_stepper_values(&self, items: &[MenuItem]) {
        let mut rows = self.target.ivars().stepper_rows.borrow_mut();
        for item in items {
            let MenuItem::Stepper { kind, value, .. } = item else {
                continue;
            };
            let Some(parsed) = NativeStepperValue::parse(*kind, value) else {
                continue;
            };
            if let Some(row) = rows.iter_mut().find(|row| row.value.kind() == *kind)
                && row.value != parsed
            {
                row.value = parsed;
                row.refresh();
            }
        }
    }
}

std::thread_local! {
    /// Build the overflow menu once per window profile and reuse its AppKit
    /// menu/items/controls on subsequent opens. Only the two stepper values are
    /// refreshed, avoiding per-open symbol and control allocations.
    static OVERFLOW_MENU_CACHE: RefCell<[Option<CachedOverflowMenu>; 2]> =
        const { RefCell::new([None, None]) };
}

fn overflow_profile_index(profile: OverflowProfile) -> usize {
    match profile {
        OverflowProfile::Main => 0,
        OverflowProfile::Quick => 1,
    }
}

fn cached_overflow_menu(
    mtm: MainThreadMarker,
    profile: OverflowProfile,
    items: &[MenuItem],
    proxy: EventLoopProxy,
) -> Option<(Retained<NSMenu>, Retained<NavixMenuTarget>, Vec<Action>)> {
    OVERFLOW_MENU_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let slot = &mut cache[overflow_profile_index(profile)];
        if let Some(cached) = slot.as_ref()
            && cached.matches_items(items)
        {
            cached.refresh_stepper_values(items);
            return Some((
                cached.menu.clone(),
                cached.target.clone(),
                cached.actions.clone(),
            ));
        }
        let built = build_menu(mtm, items, proxy);
        let result = built
            .as_ref()
            .map(|(menu, target, actions)| (menu.clone(), target.clone(), actions.clone()));
        *slot = built.map(|(menu, target, actions)| CachedOverflowMenu {
            menu,
            target,
            actions,
            item_count: items.len(),
        });
        result
    })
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
                ivars.item_target.ivars().selected.set(None);
                ivars.item_target.ivars().stepper_clicked.set(false);
                let location = NSPoint::new(ivars.x, ivars.y);
                let _ = ivars.menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    location,
                    Some(&ivars.view),
                );
                let mut has_pending_event = ivars.item_target.ivars().stepper_clicked.get();
                if let Some(idx) = ivars.item_target.ivars().selected.get()
                    && let Some(&action) = ivars.actions.get(idx)
                {
                    pending_events()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push_back(NativeMenuEvent::Action(action));
                    has_pending_event = true;
                }
                if has_pending_event {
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

#[derive(Clone, Copy)]
enum MenuPlacement {
    Pointer(PhysicalPosition<f64>),
    Overflow {
        tab_position: TabBarPosition,
        ui_scale: f64,
    },
}

fn menu_theme(dark_theme: bool) -> Option<Retained<NSAppearance>> {
    let name = NSString::from_str(if dark_theme {
        "NSAppearanceNameDarkAqua"
    } else {
        "NSAppearanceNameAqua"
    });
    NSAppearance::appearanceNamed(&name)
}

fn defer_menu_popup(
    ctx: &Context,
    placement: MenuPlacement,
    mtm: MainThreadMarker,
    menu: Retained<NSMenu>,
    item_target: Retained<NavixMenuTarget>,
    actions: Vec<Action>,
) -> bool {
    let appearance = menu_theme(!has_dark_primary_text(ctx.active_theme()));
    menu.setAppearance(appearance.as_deref());
    item_target.set_appearance(appearance.as_deref());
    let Ok(handle) = ctx.window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return false;
    };
    let Some(view) = (unsafe { Retained::retain(appkit.ns_view.as_ptr().cast::<NSView>()) }) else {
        return false;
    };

    let view_size = view.bounds().size;
    let (x, y) = match placement {
        MenuPlacement::Pointer(position) => {
            let window_scale = ctx.window.scale_factor().max(1.0);
            let x = position.x / window_scale;
            let y_top = position.y / window_scale;
            let y = if view.isFlipped() {
                y_top
            } else {
                view_size.height - y_top
            };
            (x, y)
        },
        MenuPlacement::Overflow {
            tab_position,
            ui_scale,
        } => {
            let scale = ui_scale.max(f64::MIN_POSITIVE);
            let toolbar_height = f64::from(TOOLBAR_HEIGHT) * scale;
            let gap = 4.0 * scale;
            let edge_padding = 8.0 * scale;
            let menu_size = menu.size();
            let menu_width = menu_size.width.max(f64::from(MENU_WIDTH));
            let menu_height = menu_size.height.max(0.0);
            let right_edge = match tab_position {
                TabBarPosition::Left => (f64::from(SIDEBAR_WIDTH) - 8.0) * scale,
                _ => view_size.width - edge_padding,
            };
            let x = (right_edge - menu_width).max(0.0);
            let y_from_top = match tab_position {
                TabBarPosition::Bottom => {
                    (view_size.height - toolbar_height - menu_height - gap).max(0.0)
                },
                _ => toolbar_height + gap,
            };
            let y = if view.isFlipped() {
                y_from_top
            } else {
                view_size.height - y_from_top
            };
            (x, y)
        },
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
    let Some((menu, item_target, actions)) = build_menu(mtm, items, ctx.event_loop_proxy.clone())
    else {
        return false;
    };
    defer_menu_popup(
        ctx,
        MenuPlacement::Pointer(position),
        mtm,
        menu,
        item_target,
        actions,
    )
}

/// Schedules the native overflow menu using a cached `NSMenu` per window
/// profile so repeated opens avoid rebuilding AppKit items and custom stepper
/// controls.
pub fn defer_overflow_menu(ctx: &Context, profile: OverflowProfile, items: &[MenuItem]) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Some((menu, item_target, actions)) =
        cached_overflow_menu(mtm, profile, items, ctx.event_loop_proxy.clone())
    else {
        return false;
    };
    defer_menu_popup(
        ctx,
        MenuPlacement::Overflow {
            tab_position: ctx.config.tab.position,
            ui_scale: ctx.config.scale_factor,
        },
        mtm,
        menu,
        item_target,
        actions,
    )
}

/// Builds the native overflow menu ahead of the first click to keep opening
/// latency minimal.
pub fn prewarm_overflow_menu(ctx: &Context) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let items = match ctx.profile.overflow_profile {
        OverflowProfile::Main => {
            MenuItem::overflow_items(ctx.config.scale_factor, ctx.config.terminal.font_size)
        },
        OverflowProfile::Quick => MenuItem::quick_overflow_items(),
    };
    let _ = cached_overflow_menu(
        mtm,
        ctx.profile.overflow_profile,
        &items,
        ctx.event_loop_proxy.clone(),
    );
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
        Action::ConfigReload => "arrow.clockwise",
        Action::SetDefaultTerminal => "terminal",
        Action::TabNew(_) => "plus.square",
        Action::TabNewLinux => "desktopcomputer",
        Action::TabPin(_) => {
            if label == "Unpin" {
                "pin.slash"
            } else {
                "pin"
            }
        },
        Action::WindowFullscreen => "arrow.up.left.and.arrow.down.right",
        Action::ToggleTabBar => {
            if label == "Hide Tab Bar" {
                "eye.slash"
            } else {
                "menubar.rectangle"
            }
        },
        Action::MoveTabBarTop => "arrow.up.to.line",
        Action::MoveTabBarLeft => "arrow.left.to.line",
        Action::MoveTabBarRight => "arrow.right.to.line",
        Action::MoveTabBarBottom => "arrow.down.to.line",
        Action::CaptureScreenshot => "camera",
        Action::SettingsOpen => "gearshape",
        Action::KeyboardShortcuts => "keyboard",
        Action::About => "link",
        Action::Quit => "power",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use objc2_app_kit::NSApplicationTerminateReply;

    use super::{
        Action, MenuStepperKind, NativeMenuEvent, NativeStepperValue,
        handle_app_termination_request, sf_symbol_for, take_pending_event,
    };
    use crate::{gui::widgets::MenuItem, manifest::TabBarPosition};

    #[test]
    fn app_termination_request_is_deferred_to_quit_action() {
        while take_pending_event().is_some() {}
        let mut woke = false;
        let reply = handle_app_termination_request(|| woke = true);
        assert_eq!(reply, NSApplicationTerminateReply::TerminateCancel);
        assert!(woke, "wake-up callback should run");
        assert_eq!(
            take_pending_event(),
            Some(NativeMenuEvent::Action(Action::Quit))
        );
        assert_eq!(take_pending_event(), None);
    }

    #[test]
    fn all_overflow_menu_actions_have_sf_symbol_icons() {
        for items in [
            MenuItem::overflow_items(1.0, 14.0),
            MenuItem::quick_overflow_items(),
        ] {
            for item in items {
                if let MenuItem::Action { action, label, .. } = item {
                    assert!(
                        sf_symbol_for(action, label).is_some(),
                        "missing native icon for {action:?} ({label})"
                    );
                }
            }
        }
    }

    #[test]
    fn all_context_menu_actions_have_sf_symbol_icons() {
        for item in MenuItem::context_items(0.0, 0.0, true) {
            if let MenuItem::Action { action, label, .. } = item {
                assert!(
                    sf_symbol_for(action, label).is_some(),
                    "missing native icon for {action:?} ({label})"
                );
            }
        }
    }

    #[test]
    fn tab_bar_context_menu_actions_have_sf_symbol_icons() {
        for current in [
            TabBarPosition::Top,
            TabBarPosition::Left,
            TabBarPosition::Right,
            TabBarPosition::Bottom,
        ] {
            for item in MenuItem::tab_bar_context_items(current) {
                if let MenuItem::Action { action, label, .. } = item {
                    assert!(
                        sf_symbol_for(action, label).is_some(),
                        "missing native icon for {action:?} ({label})"
                    );
                }
            }
        }
    }

    #[test]
    fn native_stepper_values_parse_step_and_format() {
        let mut scale = NativeStepperValue::parse(MenuStepperKind::ScaleFactor, "1.0x")
            .expect("valid scale factor");
        assert_eq!(scale.kind(), MenuStepperKind::ScaleFactor);
        assert_eq!(scale.display(), "1.0x");
        assert!(!scale.can_dec());
        assert!(scale.can_inc());
        assert!(scale.step(1));
        assert_eq!(scale, NativeStepperValue::ScaleFactor(1.1));
        assert_eq!(scale.display(), "1.1x");
        assert!(scale.step(-1));
        assert_eq!(scale, NativeStepperValue::ScaleFactor(1.0));
        assert!(!scale.step(-1));

        let mut font =
            NativeStepperValue::parse(MenuStepperKind::FontSize, "14").expect("valid font size");
        assert_eq!(font.kind(), MenuStepperKind::FontSize);
        assert_eq!(font.display(), "14");
        assert!(font.can_dec());
        assert!(font.can_inc());
        assert!(font.step(1));
        assert_eq!(font, NativeStepperValue::FontSize(15.0));
        assert_eq!(font.display(), "15");
    }

    #[test]
    fn cocoa_key_equivalents_map_direct_bindings_and_clear_in_prefix_mode() {
        use objc2_app_kit::NSEventModifierFlags;
        use winit::keyboard::{KeyCode, ModifiersState};

        use super::binding_to_cocoa_key_equivalent;
        use crate::manifest::{KeyBinding, KeyMapping, Keymap};

        let direct = Keymap::with_mapping(KeyMapping::Direct);
        let new_tab = direct
            .direct_binding_for(Action::TabNew(None))
            .expect("TabNew bound in Direct mode");
        let (key, mask) = binding_to_cocoa_key_equivalent(&new_tab).expect("mappable key");
        assert_eq!(key, "t");
        assert_eq!(mask, NSEventModifierFlags::Command);

        let new_linux = direct
            .direct_binding_for(Action::TabNewLinux)
            .expect("TabNewLinux bound in Direct mode");
        let (lkey, lmask) = binding_to_cocoa_key_equivalent(&new_linux).expect("mappable key");
        assert_eq!(lkey, "l");
        assert_eq!(
            lmask,
            NSEventModifierFlags::Command | NSEventModifierFlags::Shift
        );

        let arrow = KeyBinding {
            key: KeyCode::ArrowUp,
            modifiers: ModifiersState::META | ModifiersState::ALT,
        };
        assert_eq!(
            binding_to_cocoa_key_equivalent(&arrow),
            Some((
                "\u{f700}",
                NSEventModifierFlags::Command | NSEventModifierFlags::Option
            ))
        );

        assert_eq!(
            binding_to_cocoa_key_equivalent(&KeyBinding {
                key: KeyCode::Backspace,
                modifiers: ModifiersState::META,
            }),
            Some(("\u{0008}", NSEventModifierFlags::Command))
        );
        assert_eq!(
            binding_to_cocoa_key_equivalent(&KeyBinding {
                key: KeyCode::Delete,
                modifiers: ModifiersState::META,
            }),
            Some(("\u{f728}", NSEventModifierFlags::Command))
        );

        assert!(!direct.has_direct_binding(&KeyBinding {
            key: KeyCode::KeyH,
            modifiers: ModifiersState::META,
        }));
        assert!(direct.has_direct_binding(&new_tab));

        let prefix = Keymap::with_mapping(KeyMapping::Prefix);
        assert!(prefix.direct_binding_for(Action::TabNew(None)).is_none());
        assert!(!prefix.has_direct_binding(&new_tab));

        let disabled = Keymap::with_mapping(KeyMapping::None);
        assert!(disabled.direct_binding_for(Action::TabNew(None)).is_none());
    }
}
