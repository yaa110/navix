use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Result, anyhow};
use winit::{
    raw_window_handle::{HasWindowHandle as _, RawWindowHandle},
    window::Window,
};
use x11rb::{
    connection::Connection as _,
    protocol::{
        Event,
        randr::ConnectionExt as _,
        xproto::{
            self, Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, GrabMode,
            InputFocus, Keycode, ModMask, PropMode, Window as XWindow,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use crate::{
    manifest::{KeyBinding, QuickTerminalScreen},
    quick_terminal::{
        events::{QuickEvent, QuickEventQueue},
        geometry::RectF64,
        platform::{PlatformCapabilities, binding_to_x11_hotkey, platform_capabilities},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusToken {
    pub window: u32,
}

pub struct HotkeyRegistration {
    stop: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl Drop for HotkeyRegistration {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub fn is_wayland_session() -> bool {
    match std::env::var("WINIT_UNIX_BACKEND").ok().as_deref() {
        Some("x11") => false,
        Some("wayland") => true,
        _ => std::env::var_os("WAYLAND_DISPLAY").is_some(),
    }
}

fn portal_available() -> bool {
    // Wayland GlobalShortcuts portal integration is best-effort; when no
    // portal session/binding is available we report the explicit fallback.
    false
}

pub fn capabilities() -> PlatformCapabilities {
    platform_capabilities(is_wayland_session(), portal_available())
}

pub fn runtime_warning() -> Option<String> {
    capabilities().warning
}

pub fn configure_process() -> Result<()> {
    Ok(())
}

pub fn configure_window(window: &dyn Window) -> Result<()> {
    if is_wayland_session() {
        if let Some(warning) = runtime_warning() {
            tracing::warn!("{warning}");
        }
        return Ok(());
    }
    configure_x11_window(window)
}

fn configure_x11_window(window: &dyn Window) -> Result<()> {
    let handle = window
        .window_handle()
        .map_err(|err| anyhow!("failed to get X11 window handle: {err}"))?;
    let window_id = match handle.as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Err(anyhow!("window is not an X11 window")),
    };
    let (conn, _screen_num, root) =
        connect_x11().ok_or_else(|| anyhow!("failed to connect to X11"))?;
    let wm_type = intern_atom(&conn, "_NET_WM_WINDOW_TYPE")
        .ok_or_else(|| anyhow!("missing _NET_WM_WINDOW_TYPE atom"))?;
    let utility = intern_atom(&conn, "_NET_WM_WINDOW_TYPE_UTILITY")
        .ok_or_else(|| anyhow!("missing _NET_WM_WINDOW_TYPE_UTILITY atom"))?;
    let wm_state =
        intern_atom(&conn, "_NET_WM_STATE").ok_or_else(|| anyhow!("missing _NET_WM_STATE atom"))?;
    let above = intern_atom(&conn, "_NET_WM_STATE_ABOVE")
        .ok_or_else(|| anyhow!("missing _NET_WM_STATE_ABOVE atom"))?;
    let skip_taskbar = intern_atom(&conn, "_NET_WM_STATE_SKIP_TASKBAR")
        .ok_or_else(|| anyhow!("missing _NET_WM_STATE_SKIP_TASKBAR atom"))?;
    let skip_pager = intern_atom(&conn, "_NET_WM_STATE_SKIP_PAGER")
        .ok_or_else(|| anyhow!("missing _NET_WM_STATE_SKIP_PAGER atom"))?;

    conn.change_property32(
        PropMode::REPLACE,
        window_id,
        wm_type,
        AtomEnum::ATOM,
        &[utility],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        window_id,
        wm_state,
        AtomEnum::ATOM,
        &[above, skip_taskbar, skip_pager],
    )?;
    // Notify the window manager as well, in case the window is already mapped.
    let message = ClientMessageEvent::new(
        32,
        window_id,
        wm_state,
        [1, above, skip_taskbar, skip_pager, 0],
    );
    let _ = send_root_message(&conn, root, message);
    conn.flush()?;
    Ok(())
}

pub fn display_work_area(
    screen: QuickTerminalScreen,
    pointer: Option<(f64, f64)>,
    scale_factor: f64,
) -> Option<RectF64> {
    if is_wayland_session() {
        return None;
    }
    let (conn, screen_num, root) = connect_x11()?;
    let scale = scale_factor.max(1.0);
    let monitor_count = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.monitors.len())
        .unwrap_or(0);
    let monitor_rect = selected_monitor_rect(&conn, root, screen, pointer);
    if monitor_count <= 1 {
        let current_desktop = intern_atom(&conn, "_NET_CURRENT_DESKTOP")
            .and_then(|atom| cardinal_property(&conn, root, atom))
            .and_then(|values| values.first().copied())
            .unwrap_or(0) as usize;
        if let Some(atom) = intern_atom(&conn, "_NET_WORKAREA")
            && let Some(values) = cardinal_property(&conn, root, atom)
        {
            let offset = current_desktop.saturating_mul(4);
            if values.len() >= offset + 4 {
                let width = values[offset + 2] as f64;
                let height = values[offset + 3] as f64;
                if width > 0.0 && height > 0.0 {
                    return Some(RectF64 {
                        x: values[offset] as f64 / scale,
                        y: values[offset + 1] as f64 / scale,
                        width: width / scale,
                        height: height / scale,
                    });
                }
            }
        }
    }
    if let Some(rect) = monitor_rect {
        return Some(RectF64 {
            x: rect.x / scale,
            y: rect.y / scale,
            width: rect.width / scale,
            height: rect.height / scale,
        });
    }
    let root_screen = &conn.setup().roots[screen_num];
    Some(RectF64 {
        x: 0.0,
        y: 0.0,
        width: f64::from(root_screen.width_in_pixels) / scale,
        height: f64::from(root_screen.height_in_pixels) / scale,
    })
}

fn selected_monitor_rect(
    conn: &RustConnection,
    root: XWindow,
    screen: QuickTerminalScreen,
    pointer: Option<(f64, f64)>,
) -> Option<RectF64> {
    let reply = conn.randr_get_monitors(root, true).ok()?.reply().ok()?;
    let monitors = &reply.monitors;
    if monitors.is_empty() {
        return None;
    }
    let pointer_match = if matches!(screen, QuickTerminalScreen::Mouse)
        && let Some((px, py)) = pointer
    {
        monitors.iter().find(|monitor| {
            let x = f64::from(monitor.x);
            let y = f64::from(monitor.y);
            let width = f64::from(monitor.width);
            let height = f64::from(monitor.height);
            px >= x && px < x + width && py >= y && py < y + height
        })
    } else {
        None
    };
    let monitor = pointer_match
        .or_else(|| monitors.iter().find(|monitor| monitor.primary))
        .unwrap_or(&monitors[0]);
    Some(RectF64 {
        x: f64::from(monitor.x),
        y: f64::from(monitor.y),
        width: f64::from(monitor.width),
        height: f64::from(monitor.height),
    })
}

pub fn pointer_location() -> Option<(f64, f64)> {
    if is_wayland_session() {
        return None;
    }
    let (conn, _screen_num, root) = connect_x11()?;
    let reply = conn.query_pointer(root).ok()?.reply().ok()?;
    Some((f64::from(reply.root_x), f64::from(reply.root_y)))
}

pub fn save_focus() -> Option<FocusToken> {
    if is_wayland_session() {
        return None;
    }
    let (conn, _screen_num, root) = connect_x11()?;
    if let Some(atom) = intern_atom(&conn, "_NET_ACTIVE_WINDOW")
        && let Some(values) = cardinal_property(&conn, root, atom)
        && let Some(&window) = values.first()
        && window != 0
    {
        return Some(FocusToken { window });
    }
    let focus = conn.get_input_focus().ok()?.reply().ok()?.focus;
    if focus != 0 && focus != root {
        Some(FocusToken { window: focus })
    } else {
        None
    }
}

pub fn restore_focus(token: FocusToken) {
    if is_wayland_session() || token.window == 0 {
        return;
    }
    let Some((conn, _screen_num, root)) = connect_x11() else {
        return;
    };
    if let Some(active) = intern_atom(&conn, "_NET_ACTIVE_WINDOW") {
        let message = ClientMessageEvent::new(32, token.window, active, [1, 0, 0, 0, 0]);
        let _ = send_root_event(&conn, root, message);
    }
    let _ = conn.set_input_focus(
        InputFocus::POINTER_ROOT,
        token.window,
        xproto::Time::CURRENT_TIME,
    );
    let _ = conn.flush();
}

pub fn register_hotkey(
    binding: KeyBinding,
    queue: Arc<QuickEventQueue>,
) -> Result<HotkeyRegistration> {
    if is_wayland_session() {
        return Err(anyhow!(runtime_warning().unwrap_or_else(|| {
            "Wayland GlobalShortcuts portal unavailable".to_owned()
        })));
    }
    let hotkey = binding_to_x11_hotkey(&binding).map_err(|err| anyhow!(err))?;
    let (conn, _screen_num, root) =
        connect_x11().ok_or_else(|| anyhow!("failed to connect to X11 display"))?;
    let setup = conn.setup();
    let min_keycode = setup.min_keycode;
    let max_keycode = setup.max_keycode;
    let count = max_keycode.saturating_sub(min_keycode).saturating_add(1);
    let mapping = conn
        .get_keyboard_mapping(min_keycode, count)
        .map_err(|err| anyhow!("failed to query X11 keyboard mapping: {err}"))?
        .reply()
        .map_err(|err| anyhow!("failed to read X11 keyboard mapping: {err}"))?;
    let per_keycode = usize::from(mapping.keysyms_per_keycode);
    if per_keycode == 0 {
        return Err(anyhow!("X11 keyboard mapping is empty"));
    }
    let keycode = mapping
        .keysyms
        .chunks(per_keycode)
        .enumerate()
        .find_map(|(index, keysyms)| {
            keysyms
                .contains(&hotkey.keysym)
                .then_some(min_keycode.saturating_add(index as u8))
        })
        .ok_or_else(|| {
            anyhow!(
                "unsupported Quick Terminal shortcut keysym 0x{:x} on this X11 keyboard",
                hotkey.keysym
            )
        })?;

    let masks = hotkey_modifier_variants(hotkey.modifiers);
    for &mask in &masks {
        if let Err(err) = conn.grab_key(
            true,
            root,
            ModMask::from(mask),
            keycode,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        ) {
            for &previous in &masks {
                if previous == mask {
                    break;
                }
                let _ = conn.ungrab_key(keycode, root, ModMask::from(previous));
            }
            return Err(anyhow!(
                "failed to grab Quick Terminal shortcut (it may be in use by another application): {err}"
            ));
        }
    }
    conn.sync().map_err(|err| {
        for &mask in &masks {
            let _ = conn.ungrab_key(keycode, root, ModMask::from(mask));
        }
        anyhow!(
            "failed to register Quick Terminal shortcut (it may be in use by another application): {err}"
        )
    })?;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let join = thread::Builder::new()
        .name("navix-quick-hotkey".to_owned())
        .spawn(move || {
            let mut last_release: Option<(u8, u32)> = None;
            while !stop_thread.load(Ordering::Acquire) {
                match conn.poll_for_event() {
                    Ok(Some(Event::KeyRelease(release))) => {
                        last_release = Some((release.detail, release.time));
                    },
                    Ok(Some(Event::KeyPress(press))) => {
                        if last_release == Some((press.detail, press.time)) {
                            // X11 auto-repeat emits Release+Press with the same timestamp.
                            last_release = None;
                        } else {
                            last_release = None;
                            queue.push(QuickEvent::Toggle);
                        }
                    },
                    Ok(Some(_)) => {},
                    Ok(None) => thread::sleep(Duration::from_millis(15)),
                    Err(_) => break,
                }
            }
            for mask in masks {
                let _ = conn.ungrab_key(keycode as Keycode, root, ModMask::from(mask));
            }
            let _ = conn.flush();
        })?;
    Ok(HotkeyRegistration {
        stop,
        join: Some(join),
    })
}

fn hotkey_modifier_variants(modifiers: u16) -> Vec<u16> {
    let mut variants = Vec::new();
    for extra in [0, 1 << 1, 1 << 4, (1 << 1) | (1 << 4)] {
        let mask = modifiers | extra;
        if !variants.contains(&mask) {
            variants.push(mask);
        }
    }
    variants
}

fn connect_x11() -> Option<(RustConnection, usize, XWindow)> {
    let (conn, screen_num) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen_num)?.root;
    Some((conn, screen_num, root))
}

fn intern_atom(conn: &RustConnection, name: &str) -> Option<Atom> {
    conn.intern_atom(false, name.as_bytes())
        .ok()?
        .reply()
        .ok()
        .map(|reply| reply.atom)
}

fn cardinal_property(conn: &RustConnection, window: XWindow, property: Atom) -> Option<Vec<u32>> {
    let reply = conn
        .get_property(false, window, property, AtomEnum::CARDINAL, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    if reply.format != 32 {
        return None;
    }
    Some(
        reply
            .value
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_ne_bytes(*chunk))
            .collect(),
    )
}

fn send_root_message(
    conn: &RustConnection,
    root: XWindow,
    event: ClientMessageEvent,
) -> Option<()> {
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )
    .ok()?;
    Some(())
}

fn send_root_event(conn: &RustConnection, root: XWindow, event: ClientMessageEvent) -> Option<()> {
    send_root_message(conn, root, event)?;
    conn.flush().ok()
}

const DESKTOP_ENTRY_ID: &str = "navix.desktop";

/// Registers Navix as the preferred terminal in the XDG terminal list
/// (`$XDG_CONFIG_HOME/xdg-terminals.list`). Returns an error instead of
/// panicking when the configuration directory cannot be resolved or written.
pub fn set_default_terminal() -> Result<()> {
    let outcome =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(set_default_terminal_inner));
    match outcome {
        Ok(result) => result,
        Err(_) => Err(anyhow!(
            "failed to set Navix as the default terminal: platform call panicked"
        )),
    }
}

fn set_default_terminal_inner() -> Result<()> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })
        .ok_or_else(|| anyhow!("unable to resolve XDG_CONFIG_HOME or HOME"))?;
    update_xdg_terminals_list(&config_home)
}

fn update_xdg_terminals_list(config_home: &Path) -> Result<()> {
    std::fs::create_dir_all(config_home).map_err(|err| {
        anyhow!(
            "failed to create config directory {}: {err}",
            config_home.display()
        )
    })?;
    let list_path = config_home.join("xdg-terminals.list");
    let existing = match std::fs::read_to_string(&list_path) {
        Ok(contents) => contents,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            return Err(anyhow!("failed to read {}: {err}", list_path.display()));
        },
    };

    let mut lines = Vec::new();
    lines.push(DESKTOP_ENTRY_ID.to_owned());
    for line in existing.lines() {
        let trimmed = line.trim();
        let entry_id = trimmed.split(':').next().map(str::trim).unwrap_or("");
        if entry_id == DESKTOP_ENTRY_ID {
            continue;
        }
        lines.push(line.to_owned());
    }
    while lines.len() > 1 && lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }

    let mut content = lines.join("\n");
    content.push('\n');
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let tmp_path = config_home.join(format!(
        ".xdg-terminals.list.{}.{}.tmp",
        std::process::id(),
        nonce
    ));
    if let Err(err) = std::fs::write(&tmp_path, content) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(anyhow!("failed to write {}: {err}", tmp_path.display()));
    }
    if let Err(err) = std::fs::rename(&tmp_path, &list_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(anyhow!("failed to replace {}: {err}", list_path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_terminals_list_prepends_navix_and_is_idempotent() {
        let config = tempfile::tempdir().expect("temp config dir");
        let list = config.path().join("xdg-terminals.list");
        std::fs::write(
            &list,
            "# existing entries\nalacritty.desktop\nnavix.desktop:new-window\nfoot.desktop\n",
        )
        .expect("seed xdg-terminals.list");

        update_xdg_terminals_list(config.path()).expect("first update");
        let first = std::fs::read_to_string(&list).expect("read xdg-terminals.list");
        assert_eq!(
            first,
            "navix.desktop\n# existing entries\nalacritty.desktop\nfoot.desktop\n"
        );

        update_xdg_terminals_list(config.path()).expect("second update");
        let second = std::fs::read_to_string(&list).expect("read xdg-terminals.list");
        assert_eq!(second, first);
    }

    #[test]
    fn xdg_terminals_list_is_created_when_missing() {
        let config = tempfile::tempdir().expect("temp config dir");
        update_xdg_terminals_list(config.path()).expect("create list");
        assert_eq!(
            std::fs::read_to_string(config.path().join("xdg-terminals.list"))
                .expect("read xdg-terminals.list"),
            "navix.desktop\n"
        );
    }
}
