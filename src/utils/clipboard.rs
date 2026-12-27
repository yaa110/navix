//! Cross-platform clipboard helpers with Linux Wayland/X11 fallbacks.
//!
//! `arboard` is used first. On Linux Wayland systems where the data-control
//! protocol or display connection is unavailable, or where only an X11/XWayland
//! display is exposed, fall back to the standard command-line clipboard tools so
//! copy/paste (including the context-menu Paste action) keeps working.

use std::cell::RefCell;
#[cfg(target_os = "linux")]
use std::io::Write;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

thread_local! {
    /// On X11/Wayland, `arboard`'s clipboard handle owns the selection and
    /// serves paste requests from a background thread; dropping it immediately
    /// loses the copied text. Keep one handle alive per thread (all clipboard
    /// call sites run on the main thread).
    static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

fn with_arboard<T>(
    mut op: impl FnMut(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Option<T> {
    CLIPBOARD.with(|slot| {
        for attempt in 0..2 {
            let mut guard = slot.borrow_mut();
            if guard.is_none() {
                *guard = arboard::Clipboard::new().ok();
            }
            let clipboard = guard.as_mut()?;
            match op(clipboard) {
                Ok(value) => return Some(value),
                Err(_) if attempt == 0 => {
                    *guard = None;
                },
                Err(_) => return None,
            }
        }
        None
    })
}

/// Writes `text` to the system clipboard. Returns whether a backend succeeded.
pub fn write_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if with_arboard(|clipboard| clipboard.set_text(text.to_owned())).is_some() {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        write_text_linux_tools(text)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Reads UTF-8 text from the system clipboard, if available.
pub fn read_text() -> Option<String> {
    if let Some(text) = with_arboard(|clipboard| clipboard.get_text())
        && !text.is_empty()
    {
        return Some(text);
    }
    #[cfg(target_os = "linux")]
    {
        read_text_linux_tools()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
fn write_text_linux_tools(text: &str) -> bool {
    const CANDIDATES: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for (program, args) in CANDIDATES {
        let Ok(mut child) = Command::new(program)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let mut ok = false;
        if let Some(mut stdin) = child.stdin.take() {
            ok = stdin.write_all(text.as_bytes()).is_ok();
        }
        if ok && child.wait().is_ok_and(|status| status.success()) {
            return true;
        }
        let _ = child.kill();
    }
    false
}

#[cfg(target_os = "linux")]
fn read_text_linux_tools() -> Option<String> {
    const CANDIDATES: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-selection", "clipboard", "-out"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    for (program, args) in CANDIDATES {
        let Ok(output) = Command::new(program)
            .args(*args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if output.status.success()
            && let Ok(text) = String::from_utf8(output.stdout)
            && !text.is_empty()
        {
            return Some(text);
        }
    }
    None
}
