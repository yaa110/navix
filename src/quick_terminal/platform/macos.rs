use std::{ffi::c_void, mem, panic, panic::AssertUnwindSafe, path::Path, process, ptr, sync::Arc};

use anyhow::{Result, anyhow};
use objc2::{msg_send, rc::Retained, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy, NSEvent,
    NSFloatingWindowLevel, NSRunningApplication, NSScreen, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSBundle, NSString, NSURL};
#[cfg(test)]
use tempfile::Builder;
use winit::{
    keyboard::{KeyCode, ModifiersState},
    raw_window_handle::{HasWindowHandle as _, RawWindowHandle},
    window::Window,
};

use crate::{
    manifest::{KeyBinding, QuickTerminalScreen},
    quick_terminal::{
        events::{QuickEvent, QuickEventQueue},
        geometry::RectF64,
        platform::PlatformCapabilities,
    },
};

pub fn capabilities() -> PlatformCapabilities {
    PlatformCapabilities {
        supports_anchor: true,
        supports_animation: true,
        supports_global_shortcut: true,
        warning: None,
    }
}

pub fn runtime_warning() -> Option<String> {
    None
}

// Carbon virtual key codes (Events.h / HIToolbox).
const KEY_A: u32 = 0;
const KEY_S: u32 = 1;
const KEY_D: u32 = 2;
const KEY_F: u32 = 3;
const KEY_H: u32 = 4;
const KEY_G: u32 = 5;
const KEY_Z: u32 = 6;
const KEY_X: u32 = 7;
const KEY_C: u32 = 8;
const KEY_V: u32 = 9;
const KEY_B: u32 = 11;
const KEY_Q: u32 = 12;
const KEY_W: u32 = 13;
const KEY_E: u32 = 14;
const KEY_R: u32 = 15;
const KEY_Y: u32 = 16;
const KEY_T: u32 = 17;
const KEY_1: u32 = 18;
const KEY_2: u32 = 19;
const KEY_3: u32 = 20;
const KEY_4: u32 = 21;
const KEY_6: u32 = 22;
const KEY_5: u32 = 23;
const KEY_EQUAL: u32 = 24;
const KEY_9: u32 = 25;
const KEY_7: u32 = 26;
const KEY_MINUS: u32 = 27;
const KEY_8: u32 = 28;
const KEY_0: u32 = 29;
const KEY_BRACKET_RIGHT: u32 = 30;
const KEY_O: u32 = 31;
const KEY_U: u32 = 32;
const KEY_BRACKET_LEFT: u32 = 33;
const KEY_I: u32 = 34;
const KEY_P: u32 = 35;
const KEY_ENTER: u32 = 36;
const KEY_L: u32 = 37;
const KEY_J: u32 = 38;
const KEY_QUOTE: u32 = 39;
const KEY_K: u32 = 40;
const KEY_SEMICOLON: u32 = 41;
const KEY_BACKSLASH: u32 = 42;
const KEY_COMMA: u32 = 43;
const KEY_SLASH: u32 = 44;
const KEY_N: u32 = 45;
const KEY_M: u32 = 46;
const KEY_PERIOD: u32 = 47;
const KEY_TAB: u32 = 48;
const KEY_SPACE: u32 = 49;
const KEY_GRAVE: u32 = 50;
const KEY_BACKSPACE: u32 = 51;
const KEY_ESCAPE: u32 = 53;
const KEY_F5: u32 = 96;
const KEY_F6: u32 = 97;
const KEY_F7: u32 = 98;
const KEY_F3: u32 = 99;
const KEY_F8: u32 = 100;
const KEY_F9: u32 = 101;
const KEY_F11: u32 = 103;
const KEY_F10: u32 = 109;
const KEY_F12: u32 = 111;
const KEY_HOME: u32 = 115;
const KEY_PAGE_UP: u32 = 116;
const KEY_DELETE: u32 = 117;
const KEY_F4: u32 = 118;
const KEY_END: u32 = 119;
const KEY_F2: u32 = 120;
const KEY_PAGE_DOWN: u32 = 121;
const KEY_F1: u32 = 122;
const KEY_ARROW_LEFT: u32 = 123;
const KEY_ARROW_RIGHT: u32 = 124;
const KEY_ARROW_DOWN: u32 = 125;
const KEY_ARROW_UP: u32 = 126;

// Carbon modifier masks.
const CARBON_CMD: u32 = 0x0100;
const CARBON_SHIFT: u32 = 0x0200;
const CARBON_OPTION: u32 = 0x0800;
const CARBON_CONTROL: u32 = 0x1000;

// Carbon event constants.
const K_EVENT_CLASS_KEYBOARD: u32 = 0x6b65_7962; // 'keyb'
const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = 0x2d2d_2d2d; // '----'
const TYPE_EVENT_HOT_KEY_ID: u32 = 0x686b_6964; // 'hkid'
const HOTKEY_SIGNATURE: u32 = 0x4e56_5851; // 'NVXQ'
const HOTKEY_ID: u32 = 1;

type OSStatus = i32;
type EventHandlerCallRef = *mut c_void;
type EventRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHotKeyRef = *mut c_void;
type EventTargetRef = *mut c_void;
type EventHandlerUPP = extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OSStatus;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerUPP,
        num_types: usize,
        types: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> OSStatus;
    fn RemoveEventHandler(handler_ref: EventHandlerRef) -> OSStatus;
    fn RegisterEventHotKey(
        hot_key_code: u32,
        modifiers: u32,
        hot_key_id: EventHotKeyID,
        target: EventTargetRef,
        options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> OSStatus;
    fn UnregisterEventHotKey(hot_key_ref: EventHotKeyRef) -> OSStatus;
    fn GetEventParameter(
        event: EventRef,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        max_size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
    ) -> OSStatus;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacHotkey {
    pub key_code: u32,
    pub modifiers: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusToken {
    pub pid: i32,
    pub bundle_id: Option<String>,
}

pub struct HotkeyRegistration {
    hotkey_ref: EventHotKeyRef,
    handler_ref: EventHandlerRef,
    callback_data: *mut QuickEventQueue,
}

impl Drop for HotkeyRegistration {
    fn drop(&mut self) {
        unsafe {
            if !self.hotkey_ref.is_null() {
                UnregisterEventHotKey(self.hotkey_ref);
            }
            if !self.handler_ref.is_null() {
                RemoveEventHandler(self.handler_ref);
            }
            if !self.callback_data.is_null() {
                drop(Box::from_raw(self.callback_data));
            }
        }
    }
}

extern "C" fn hotkey_handler(
    _call: EventHandlerCallRef,
    event: EventRef,
    user_data: *mut c_void,
) -> OSStatus {
    if user_data.is_null() {
        return 0;
    }
    let mut hotkey_id = EventHotKeyID {
        signature: 0,
        id: 0,
    };
    let status = unsafe {
        GetEventParameter(
            event,
            K_EVENT_PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOT_KEY_ID,
            ptr::null_mut(),
            mem::size_of::<EventHotKeyID>(),
            ptr::null_mut(),
            (&mut hotkey_id as *mut EventHotKeyID).cast(),
        )
    };
    if status == 0 && hotkey_id.signature == HOTKEY_SIGNATURE && hotkey_id.id == HOTKEY_ID {
        let queue = unsafe { &*(user_data as *const QuickEventQueue) };
        queue.push(QuickEvent::Toggle);
    }
    0
}

fn virtual_keycode(key: KeyCode) -> Option<u32> {
    Some(match key {
        KeyCode::KeyA => KEY_A,
        KeyCode::KeyB => KEY_B,
        KeyCode::KeyC => KEY_C,
        KeyCode::KeyD => KEY_D,
        KeyCode::KeyE => KEY_E,
        KeyCode::KeyF => KEY_F,
        KeyCode::KeyG => KEY_G,
        KeyCode::KeyH => KEY_H,
        KeyCode::KeyI => KEY_I,
        KeyCode::KeyJ => KEY_J,
        KeyCode::KeyK => KEY_K,
        KeyCode::KeyL => KEY_L,
        KeyCode::KeyM => KEY_M,
        KeyCode::KeyN => KEY_N,
        KeyCode::KeyO => KEY_O,
        KeyCode::KeyP => KEY_P,
        KeyCode::KeyQ => KEY_Q,
        KeyCode::KeyR => KEY_R,
        KeyCode::KeyS => KEY_S,
        KeyCode::KeyT => KEY_T,
        KeyCode::KeyU => KEY_U,
        KeyCode::KeyV => KEY_V,
        KeyCode::KeyW => KEY_W,
        KeyCode::KeyX => KEY_X,
        KeyCode::KeyY => KEY_Y,
        KeyCode::KeyZ => KEY_Z,
        KeyCode::Digit0 => KEY_0,
        KeyCode::Digit1 => KEY_1,
        KeyCode::Digit2 => KEY_2,
        KeyCode::Digit3 => KEY_3,
        KeyCode::Digit4 => KEY_4,
        KeyCode::Digit5 => KEY_5,
        KeyCode::Digit6 => KEY_6,
        KeyCode::Digit7 => KEY_7,
        KeyCode::Digit8 => KEY_8,
        KeyCode::Digit9 => KEY_9,
        KeyCode::Minus => KEY_MINUS,
        KeyCode::Equal => KEY_EQUAL,
        KeyCode::BracketLeft => KEY_BRACKET_LEFT,
        KeyCode::BracketRight => KEY_BRACKET_RIGHT,
        KeyCode::Backslash => KEY_BACKSLASH,
        KeyCode::Semicolon => KEY_SEMICOLON,
        KeyCode::Quote => KEY_QUOTE,
        KeyCode::Comma => KEY_COMMA,
        KeyCode::Period => KEY_PERIOD,
        KeyCode::Slash => KEY_SLASH,
        KeyCode::Backquote => KEY_GRAVE,
        KeyCode::Enter => KEY_ENTER,
        KeyCode::Tab => KEY_TAB,
        KeyCode::Space => KEY_SPACE,
        KeyCode::Backspace => KEY_BACKSPACE,
        KeyCode::Escape => KEY_ESCAPE,
        KeyCode::Delete => KEY_DELETE,
        KeyCode::ArrowLeft => KEY_ARROW_LEFT,
        KeyCode::ArrowRight => KEY_ARROW_RIGHT,
        KeyCode::ArrowUp => KEY_ARROW_UP,
        KeyCode::ArrowDown => KEY_ARROW_DOWN,
        KeyCode::Home => KEY_HOME,
        KeyCode::End => KEY_END,
        KeyCode::PageUp => KEY_PAGE_UP,
        KeyCode::PageDown => KEY_PAGE_DOWN,
        KeyCode::F1 => KEY_F1,
        KeyCode::F2 => KEY_F2,
        KeyCode::F3 => KEY_F3,
        KeyCode::F4 => KEY_F4,
        KeyCode::F5 => KEY_F5,
        KeyCode::F6 => KEY_F6,
        KeyCode::F7 => KEY_F7,
        KeyCode::F8 => KEY_F8,
        KeyCode::F9 => KEY_F9,
        KeyCode::F10 => KEY_F10,
        KeyCode::F11 => KEY_F11,
        KeyCode::F12 => KEY_F12,
        _ => return None,
    })
}

pub fn binding_to_hotkey(binding: &KeyBinding) -> Result<MacHotkey, String> {
    if matches!(binding.key, KeyCode::Unidentified) {
        return Err("quick terminal shortcut is disabled or unset".to_owned());
    }
    let key_code = virtual_keycode(binding.key)
        .ok_or_else(|| format!("unsupported Quick Terminal shortcut key: {:?}", binding.key))?;
    let mut modifiers = 0u32;
    if binding.modifiers.contains(ModifiersState::CONTROL) {
        modifiers |= CARBON_CONTROL;
    }
    if binding.modifiers.contains(ModifiersState::ALT) {
        modifiers |= CARBON_OPTION;
    }
    if binding.modifiers.contains(ModifiersState::SHIFT) {
        modifiers |= CARBON_SHIFT;
    }
    if binding.modifiers.contains(ModifiersState::META) {
        modifiers |= CARBON_CMD;
    }
    Ok(MacHotkey {
        key_code,
        modifiers,
    })
}

pub fn register_hotkey(
    binding: KeyBinding,
    queue: Arc<QuickEventQueue>,
) -> Result<HotkeyRegistration> {
    let hotkey = binding_to_hotkey(&binding).map_err(|err| anyhow!(err))?;
    let callback_data = Box::into_raw(Box::new((*queue).clone()));
    let types = EventTypeSpec {
        event_class: K_EVENT_CLASS_KEYBOARD,
        event_kind: K_EVENT_HOT_KEY_PRESSED,
    };
    let mut handler_ref: EventHandlerRef = ptr::null_mut();
    let target = unsafe { GetApplicationEventTarget() };
    if target.is_null() {
        unsafe { drop(Box::from_raw(callback_data)) };
        return Err(anyhow!("no Carbon application event target is available"));
    }
    let install_status = unsafe {
        InstallEventHandler(
            target,
            hotkey_handler,
            1,
            &types,
            callback_data.cast(),
            &mut handler_ref,
        )
    };
    if install_status != 0 {
        unsafe { drop(Box::from_raw(callback_data)) };
        return Err(anyhow!(
            "failed to install Quick Terminal hotkey handler (OSStatus {install_status})"
        ));
    }
    let mut hotkey_ref: EventHotKeyRef = ptr::null_mut();
    let register_status = unsafe {
        RegisterEventHotKey(
            hotkey.key_code,
            hotkey.modifiers,
            EventHotKeyID {
                signature: HOTKEY_SIGNATURE,
                id: HOTKEY_ID,
            },
            target,
            0,
            &mut hotkey_ref,
        )
    };
    if register_status != 0 {
        unsafe {
            RemoveEventHandler(handler_ref);
            drop(Box::from_raw(callback_data));
        }
        return Err(anyhow!(
            "failed to register Quick Terminal global shortcut (OSStatus {register_status})"
        ));
    }
    Ok(HotkeyRegistration {
        hotkey_ref,
        handler_ref,
        callback_data,
    })
}

pub fn configure_process() -> Result<()> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| anyhow!("macOS activation policy must be configured on the main thread"))?;
    let app = NSApplication::sharedApplication(mtm);
    // A helper bundled with LSUIElement already starts as an accessory app;
    // AppKit rejects a redundant setActivationPolicy in that case.
    if app.activationPolicy() != NSApplicationActivationPolicy::Accessory
        && !app.setActivationPolicy(NSApplicationActivationPolicy::Accessory)
    {
        return Err(anyhow!(
            "failed to set accessory activation policy (current: {:?})",
            app.activationPolicy()
        ));
    }
    Ok(())
}

fn ns_window_for(window: &dyn Window) -> Result<Retained<NSWindow>> {
    let _mtm = MainThreadMarker::new()
        .ok_or_else(|| anyhow!("NSWindow access requires the main thread"))?;
    let handle = window
        .window_handle()
        .map_err(|err| anyhow!("failed to get macOS window handle: {err}"))?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return Err(anyhow!("window is not an AppKit window"));
    };
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    view.window()
        .ok_or_else(|| anyhow!("AppKit view is not attached to an NSWindow"))
}

pub fn configure_window(window: &dyn Window) -> Result<()> {
    let ns_window = ns_window_for(window)?;
    ns_window.setLevel(NSFloatingWindowLevel);
    let behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::Stationary
        | NSWindowCollectionBehavior::IgnoresCycle;
    ns_window.setCollectionBehavior(behavior);
    ns_window.setHidesOnDeactivate(false);
    ns_window.setHasShadow(false);
    ns_window.setMovable(false);
    ns_window.setMovableByWindowBackground(false);
    Ok(())
}

/// Converts a Cocoa screen-space rect (bottom-left origin) into global
/// top-left logical coordinates used by the window manager.
pub fn cocoa_rect_to_top_left(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    primary_height: f64,
) -> RectF64 {
    RectF64 {
        x,
        y: primary_height - (y + height),
        width,
        height,
    }
}

pub type CocoaRect = (f64, f64, f64, f64);
pub type CocoaScreenRects = (CocoaRect, CocoaRect);

/// Picks the usable display work area. `screens` contains `(frame, visible)`
/// tuples in Cocoa coordinates; `pointer` is in top-left global coordinates.
pub fn pick_work_area(
    primary_height: f64,
    screens: &[CocoaScreenRects],
    screen: QuickTerminalScreen,
    pointer: Option<(f64, f64)>,
) -> Option<RectF64> {
    let primary_raw = screens.first()?.1;
    let primary = cocoa_rect_to_top_left(
        primary_raw.0,
        primary_raw.1,
        primary_raw.2,
        primary_raw.3,
        primary_height,
    );
    if matches!(screen, QuickTerminalScreen::Mouse)
        && let Some((pointer_x, pointer_y)) = pointer
    {
        for (frame, visible) in screens {
            let frame_rect =
                cocoa_rect_to_top_left(frame.0, frame.1, frame.2, frame.3, primary_height);
            if pointer_x >= frame_rect.x
                && pointer_x <= frame_rect.x + frame_rect.width
                && pointer_y >= frame_rect.y
                && pointer_y <= frame_rect.y + frame_rect.height
            {
                return Some(cocoa_rect_to_top_left(
                    visible.0,
                    visible.1,
                    visible.2,
                    visible.3,
                    primary_height,
                ));
            }
        }
    }
    Some(primary)
}

pub fn display_work_area(
    screen: QuickTerminalScreen,
    pointer: Option<(f64, f64)>,
    _scale_factor: f64,
) -> Option<RectF64> {
    let mtm = MainThreadMarker::new()?;
    let ns_screens = NSScreen::screens(mtm);
    let count = ns_screens.count();
    if count == 0 {
        return None;
    }
    let mut screens = Vec::with_capacity(count);
    let mut primary_height = 0.0;
    for index in 0..count {
        let ns_screen = ns_screens.objectAtIndex(index);
        let frame = ns_screen.frame();
        let visible = ns_screen.visibleFrame();
        if index == 0 {
            primary_height = frame.size.height;
        }
        screens.push((
            (
                frame.origin.x,
                frame.origin.y,
                frame.size.width,
                frame.size.height,
            ),
            (
                visible.origin.x,
                visible.origin.y,
                visible.size.width,
                visible.size.height,
            ),
        ));
    }
    let pointer = pointer.or_else(pointer_location);
    pick_work_area(primary_height, &screens, screen, pointer)
}

pub fn pointer_location() -> Option<(f64, f64)> {
    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm);
    let first = screens.firstObject()?;
    let primary_height = first.frame().size.height;
    let point = NSEvent::mouseLocation();
    Some((point.x, primary_height - point.y))
}

pub fn save_focus() -> Option<FocusToken> {
    let workspace = NSWorkspace::sharedWorkspace();
    let app = workspace.frontmostApplication()?;
    let pid = app.processIdentifier();
    if pid == process::id() as i32 {
        return None;
    }
    let bundle_id = app.bundleIdentifier().map(|id| id.to_string());
    Some(FocusToken { pid, bundle_id })
}

pub fn restore_focus(token: FocusToken) {
    let app =
        NSRunningApplication::runningApplicationWithProcessIdentifier(token.pid).or_else(|| {
            let bundle_id = token.bundle_id?;
            let ns_bundle = NSString::from_str(&bundle_id);
            NSRunningApplication::runningApplicationsWithBundleIdentifier(&ns_bundle)
                .iter()
                .next()
        });
    if let Some(app) = app {
        let _ = app.unhide();
        let _ = app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
}

const DEFAULT_TERMINAL_PROBE_PATH: &str = "/usr/bin/true";

/// Sets Navix as the default handler for executable files (`public.unix-executable`),
/// matching how macOS selects the default terminal. Returns an error instead of
/// panicking when running outside a `.app` bundle or on an unsupported OS version.
pub fn set_default_terminal() -> Result<()> {
    let outcome = panic::catch_unwind(AssertUnwindSafe(set_default_terminal_inner));
    match outcome {
        Ok(result) => result,
        Err(_) => Err(anyhow!(
            "failed to set Navix as the default terminal: platform call panicked"
        )),
    }
}

fn set_default_terminal_inner() -> Result<()> {
    if MainThreadMarker::new().is_none() {
        return Err(anyhow!(
            "setting the default terminal must run on the main thread"
        ));
    }
    let bundle = NSBundle::mainBundle();
    let app_url = bundle.bundleURL();
    let app_path = app_url
        .path()
        .ok_or_else(|| anyhow!("could not resolve the Navix app bundle path"))?;
    validate_app_bundle_path(Path::new(&app_path.to_string()))?;

    let workspace = NSWorkspace::sharedWorkspace();
    let selector = sel!(setDefaultApplicationAtURL:toOpenContentTypeOfFileAtURL:completionHandler:);
    let responds: bool = unsafe { msg_send![&*workspace, respondsToSelector: selector] };
    if !responds {
        return Err(anyhow!(
            "setting the default terminal requires macOS 12 or newer"
        ));
    }

    let probe_path = NSString::from_str(DEFAULT_TERMINAL_PROBE_PATH);
    let probe_url = NSURL::fileURLWithPath(&probe_path);
    workspace.setDefaultApplicationAtURL_toOpenContentTypeOfFileAtURL_completionHandler(
        &app_url, &probe_url, None,
    );
    Ok(())
}

fn validate_app_bundle_path(path: &Path) -> Result<()> {
    if path.is_dir() && path.extension().and_then(|ext| ext.to_str()) == Some("app") {
        Ok(())
    } else {
        Err(anyhow!(
            "Navix must run from a .app bundle to become the default terminal (bundle path: {})",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_terminal_requires_an_app_bundle_directory() {
        let app = Builder::new()
            .suffix(".app")
            .tempdir()
            .expect("temp app bundle");
        assert!(validate_app_bundle_path(app.path()).is_ok());

        let not_app = tempfile::tempdir().expect("temp directory");
        assert!(validate_app_bundle_path(not_app.path()).is_err());

        let app_file = Builder::new()
            .suffix(".app")
            .tempfile()
            .expect("temp app file");
        assert!(validate_app_bundle_path(app_file.path()).is_err());

        assert!(validate_app_bundle_path(Path::new("/usr/local/bin/navix")).is_err());
    }
}
