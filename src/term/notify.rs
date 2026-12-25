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

/// Sends a non-blocking OS desktop notification (macOS Notification Center via
/// `osascript`, Linux via `notify-send`).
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
        let _ = Command::new("notify-send")
            .args(["--app-name=Navix", "--", effective_title, &clean_body])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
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
