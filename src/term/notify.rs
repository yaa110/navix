#[cfg(target_os = "linux")]
use std::env;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, Stdio};

const MAX_TITLE_CHARS: usize = 256;
const MAX_BODY_CHARS: usize = 1024;

/// Sanitizes notification text by stripping control characters (except spaces)
/// and capping length.
fn sanitize(input: &str, max_chars: usize) -> String {
    input
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Escapes a string for safe inclusion inside an AppleScript double-quoted literal.
#[cfg(any(target_os = "macos", test))]
fn escape_applescript(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out
}

/// Sends a non-blocking OS desktop notification with the Navix app icon.
///
/// - **macOS**: uses native `NSUserNotificationCenter` when running inside the `Navix.app` bundle
///   (which automatically displays `Navix.icns`), falling back to `osascript` for bare CLI/dev
///   binaries.
/// - **Linux**: passes a cached PNG of the embedded Navix icon to `notify-send`.
pub fn send_desktop_notification(title: &str, body: &str) {
    let clean_title = sanitize(title, MAX_TITLE_CHARS);
    let clean_body = sanitize(body, MAX_BODY_CHARS);
    if clean_title.is_empty() && clean_body.is_empty() {
        return;
    }
    let effective_title = if clean_title.is_empty() {
        "Navix"
    } else {
        clean_title.as_str()
    };

    #[cfg(target_os = "macos")]
    {
        if send_macos_bundled_notification(effective_title, &clean_body) {
            return;
        }
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            escape_applescript(&clean_body),
            escape_applescript(effective_title),
        );
        let _ = Command::new("osascript")
            .args(["-e", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("notify-send");
        cmd.arg("--app-name=Navix");
        if let Some(icon_path) = linux_icon_path() {
            cmd.arg(format!("--icon={}", icon_path.display()));
        } else {
            cmd.arg("--icon=navix");
        }
        let _ = cmd
            .args(["--", effective_title, &clean_body])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Delivers a native macOS Notification Center banner when running inside a
/// `.app` bundle (`NSBundle.mainBundle.bundleIdentifier != nil`), which
/// automatically shows the bundle's `Navix.icns` icon.
#[cfg(target_os = "macos")]
fn send_macos_bundled_notification(title: &str, body: &str) -> bool {
    use objc2::{
        msg_send,
        runtime::{AnyClass, AnyObject},
    };
    use objc2_foundation::NSString;

    unsafe {
        let Some(bundle_cls) = AnyClass::get(c"NSBundle") else {
            return false;
        };
        let main_bundle: *mut AnyObject = msg_send![bundle_cls, mainBundle];
        if main_bundle.is_null() {
            return false;
        }
        let bundle_id: *mut AnyObject = msg_send![main_bundle, bundleIdentifier];
        if bundle_id.is_null() {
            return false;
        }

        let Some(notif_cls) = AnyClass::get(c"NSUserNotification") else {
            return false;
        };
        let Some(center_cls) = AnyClass::get(c"NSUserNotificationCenter") else {
            return false;
        };
        let center: *mut AnyObject = msg_send![center_cls, defaultUserNotificationCenter];
        if center.is_null() {
            return false;
        }

        let notif: *mut AnyObject = msg_send![notif_cls, new];
        if notif.is_null() {
            return false;
        }
        let ns_title = NSString::from_str(title);
        let ns_body = NSString::from_str(body);
        let _: () = msg_send![notif, setTitle: &*ns_title];
        let _: () = msg_send![notif, setInformativeText: &*ns_body];
        let _: () = msg_send![center, deliverNotification: notif];
        let _: () = msg_send![notif, release];
        true
    }
}

#[cfg(target_os = "linux")]
fn linux_icon_path() -> Option<&'static PathBuf> {
    use std::sync::OnceLock;
    static ICON_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    ICON_PATH
        .get_or_init(|| {
            const ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");
            let path = env::temp_dir().join("navix-notification-icon.png");
            if path.is_file() || fs::write(&path, ICON_PNG).is_ok() {
                Some(path)
            } else {
                None
            }
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_control_chars_and_newlines() {
        assert_eq!(sanitize("hello\nworld\x07!", 64), "hello world!");
        assert_eq!(sanitize("   trimmed  ", 64), "trimmed");
    }

    #[test]
    fn escapes_applescript_quotes_and_backslashes() {
        assert_eq!(
            escape_applescript(r#"build "ok" \ done"#),
            r#"build \"ok\" \\ done"#
        );
    }
}
