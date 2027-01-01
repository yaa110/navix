use std::{collections::BTreeMap, fs};

use navix_schema::FieldKind;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
};
use serde_json::Value;

use crate::palette::Palette;

pub(crate) fn keycap(label: &'static str, p: &Palette) -> Span<'static> {
    Span::styled(
        label,
        Style::default()
            .fg(p.keycap_fg)
            .bg(p.keycap_bg)
            .add_modifier(Modifier::BOLD),
    )
}

pub(crate) fn category_icon(title: &str) -> &'static str {
    match title {
        "Terminal" => "⌘",
        "Window" => "▣",
        "Quick Terminal" => "⚡",
        "Tabs" => "▤",
        "Panes" => "◫",
        "Fonts" => "A",
        "Cursor" => "▎",
        "Shell" => "▸",
        "Linux Machine" => "⬡",
        _ => "•",
    }
}

/// Formats a field value for the settings row display.
///
/// Scrollback size is stored as bytes, so present it with grouping separators
/// and an explicit unit while keeping the raw numeric string for editing.
pub(crate) fn format_display_value(path: &str, val: &str) -> String {
    if path == "terminal.scrollback_size" {
        format_scrollback_bytes(val)
    } else {
        val.to_owned()
    }
}

fn format_scrollback_bytes(val: &str) -> String {
    let trimmed = val.trim();
    let Ok(bytes) = trimmed.parse::<u64>() else {
        return val.to_owned();
    };
    let digits = bytes.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{grouped} Bytes")
}

pub(crate) fn format_modern_control(
    kind: &FieldKind,
    val: &str,
    is_edit: bool,
    p: &Palette,
) -> Vec<Span<'static>> {
    let val_color = if is_edit {
        p.accent
    } else if val == "(unset)" {
        p.text_muted
    } else {
        p.text
    };

    match kind {
        FieldKind::Bool => {
            let on = val.eq_ignore_ascii_case("true");
            if on {
                vec![Span::styled(
                    " [ ● ON  ] ",
                    Style::default()
                        .fg(p.accent_fg)
                        .bg(p.accent)
                        .add_modifier(Modifier::BOLD),
                )]
            } else {
                vec![Span::styled(
                    " [ OFF ○ ] ",
                    Style::default().fg(p.pill_fg).bg(p.pill_bg),
                )]
            }
        },
        FieldKind::Int {
            min: Some(lo),
            max: Some(hi),
        } if *hi > *lo => {
            let cur = val.parse::<i128>().unwrap_or(*lo).clamp(*lo, *hi);
            let ratio = (cur - *lo) as f64 / (*hi - *lo) as f64;
            slider_spans(ratio, val, val_color, p)
        },
        FieldKind::Float {
            min: Some(lo),
            max: Some(hi),
        } if *hi > *lo => {
            let cur = val.parse::<f64>().unwrap_or(*lo).clamp(*lo, *hi);
            let ratio = (cur - *lo) / (*hi - *lo);
            slider_spans(ratio, val, val_color, p)
        },
        FieldKind::Enum { .. } => vec![
            Span::styled(" [ ▾ ", Style::default().fg(p.text_muted)),
            Span::styled(val.to_owned(), Style::default().fg(val_color)),
            Span::styled(" ]", Style::default().fg(p.text_muted)),
        ],
        FieldKind::Color => {
            let swatch = parse_swatch_color(val, p.text_muted);
            vec![
                Span::styled(" ██ ", Style::default().fg(swatch)),
                Span::styled(val.to_owned(), Style::default().fg(val_color)),
            ]
        },
        FieldKind::StringList => {
            let n = parse_seq(val).len();
            vec![Span::styled(
                format!(" [ {n} item(s) ▸ ] "),
                Style::default().fg(val_color),
            )]
        },
        FieldKind::StringMap => {
            let n = parse_map(val).len();
            vec![Span::styled(
                format!(" [ {n} entry(s) ▸ ] "),
                Style::default().fg(val_color),
            )]
        },
        FieldKind::MountList => {
            let n = parse_mounts(val).len();
            vec![Span::styled(
                format!(" [ {n} mount(s) ▸ ] "),
                Style::default().fg(val_color),
            )]
        },
        FieldKind::KeyBinding => vec![
            Span::styled(" [ ⌨ ", Style::default().fg(p.text_muted)),
            Span::styled(val.to_owned(), Style::default().fg(val_color)),
            Span::styled(" ]", Style::default().fg(p.text_muted)),
        ],
        _ => vec![
            Span::styled(" [ ", Style::default().fg(p.text_muted)),
            Span::styled(val.to_owned(), Style::default().fg(val_color)),
            Span::styled(" ]", Style::default().fg(p.text_muted)),
        ],
    }
}

fn slider_spans(ratio: f64, val: &str, val_color: Color, p: &Palette) -> Vec<Span<'static>> {
    const WIDTH: usize = 12;
    let filled = ((ratio.clamp(0.0, 1.0)) * WIDTH as f64).round() as usize;
    let left = "━".repeat(filled.min(WIDTH));
    let right = "─".repeat(WIDTH.saturating_sub(filled));
    vec![
        Span::styled(format!(" {left}"), Style::default().fg(p.accent)),
        Span::styled("●", Style::default().fg(p.text)),
        Span::styled(right, Style::default().fg(p.border)),
        Span::styled(format!("  {val}"), Style::default().fg(val_color)),
    ]
}

pub(crate) fn parse_swatch_color(name: &str, fallback: Color) -> Color {
    match name.trim().to_ascii_lowercase().as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "white" => Color::White,
        hex => {
            let s = hex.strip_prefix('#').unwrap_or(hex);
            if s.len() >= 6
                && let (Ok(r), Ok(g), Ok(b)) = (
                    u8::from_str_radix(&s[0..2], 16),
                    u8::from_str_radix(&s[2..4], 16),
                    u8::from_str_radix(&s[4..6], 16),
                )
            {
                Color::Rgb(r, g, b)
            } else {
                fallback
            }
        },
    }
}

pub(crate) fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect {
        x,
        y,
        width: w.min(area.width),
        height: h.min(area.height),
    }
}

pub(crate) fn is_legacy_default_path(path: &str, val: &str) -> bool {
    let v = val.trim();
    match path {
        "theme" => v == "data/theme-dark.yaml" || v == "data/theme-light.yaml",
        "keymap" => v == "data/keymap.yaml",
        _ => false,
    }
}

pub(crate) fn load_values(conf_path: &str) -> BTreeMap<String, String> {
    let Ok(raw) = fs::read_to_string(conf_path) else {
        return BTreeMap::new();
    };
    let Ok(doc): Result<Value, _> = serde_saphyr::from_str(&raw) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    if let Some(spec) = doc.get("spec") {
        flatten(spec, String::new(), &mut out);
    }
    out
}

fn flatten(v: &Value, prefix: String, out: &mut BTreeMap<String, String>) {
    if let Some(obj) = v.as_object() {
        for (k, sub) in obj {
            let p = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            if sub.is_object() {
                flatten(sub, p, out);
            } else {
                out.insert(p, scalar_to_string(sub));
            }
        }
    }
}

fn scalar_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Parses a possibly-YAML sequence snippet into items (for the list editor).
pub(crate) fn parse_seq(s: &str) -> Vec<String> {
    if s.trim().is_empty() {
        return Vec::new();
    }
    match serde_saphyr::from_str::<Value>(s) {
        Ok(Value::Array(a)) => a
            .into_iter()
            .map(|v| match v {
                Value::String(s) => s,
                other => other.to_string(),
            })
            .collect(),
        Ok(other) => vec![scalar_to_string(&other)],
        Err(_) => vec![s.to_owned()],
    }
}

/// Editable host-to-guest mount entry for `FieldKind::MountList`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MountItem {
    pub host: String,
    pub guest: String,
    pub mode: String,
}

/// Parses a YAML/JSON mount list snippet into structured mount items.
pub(crate) fn parse_mounts(s: &str) -> Vec<MountItem> {
    if s.trim().is_empty() || s.trim() == "(unset)" {
        return Vec::new();
    }
    let Ok(Value::Array(items)) = serde_saphyr::from_str::<Value>(s) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| {
            let obj = v.as_object()?;
            let host = obj
                .get("host")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let guest = obj
                .get("guest")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let mode = match obj.get("mode").and_then(Value::as_str) {
                Some(m) if m.eq_ignore_ascii_case("rw") => "rw".to_owned(),
                _ => "ro".to_owned(),
            };
            Some(MountItem { host, guest, mode })
        })
        .collect()
}

/// Serializes structured mount items into a YAML/JSON sequence string.
pub(crate) fn serialize_mounts(items: &[MountItem]) -> String {
    let arr: Vec<Value> = items
        .iter()
        .filter(|m| !m.host.trim().is_empty() && !m.guest.trim().is_empty())
        .map(|m| {
            let mode = if m.mode.eq_ignore_ascii_case("rw") {
                "rw"
            } else {
                "ro"
            };
            serde_json::json!({
                "host": m.host.trim(),
                "guest": m.guest.trim(),
                "mode": mode,
            })
        })
        .collect();
    serde_saphyr::to_string(&arr)
        .unwrap_or_else(|_| "[]".to_owned())
        .trim()
        .to_owned()
}

/// Parses a possibly-YAML mapping snippet into pairs (for the map editor).
pub(crate) fn parse_map(s: &str) -> Vec<(String, String)> {
    if s.trim().is_empty() {
        return Vec::new();
    }
    match serde_saphyr::from_str::<Value>(s) {
        Ok(Value::Object(o)) => o
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    match v {
                        Value::String(s) => s,
                        other => other.to_string(),
                    },
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod display_value_tests {
    use super::format_display_value;

    #[test]
    fn formats_scrollback_size_with_separators_and_bytes_unit() {
        assert_eq!(
            format_display_value("terminal.scrollback_size", "16777216"),
            "16,777,216 Bytes"
        );
        assert_eq!(
            format_display_value("terminal.scrollback_size", "2000000"),
            "2,000,000 Bytes"
        );
        assert_eq!(
            format_display_value("terminal.scrollback_size", "65536"),
            "65,536 Bytes"
        );
        assert_eq!(
            format_display_value("terminal.scrollback_size", "(unset)"),
            "(unset)"
        );
    }

    #[test]
    fn leaves_other_fields_unchanged() {
        assert_eq!(format_display_value("terminal.font_size", "14.0"), "14.0");
    }
}
