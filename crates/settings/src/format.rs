use std::collections::BTreeMap;

use navix_schema::FieldKind;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
};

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
        "Appearance" => "◐",
        "Window" => "▣",
        "Tabs" => "▤",
        "Panes" => "⊞",
        "Terminal" => "⌘",
        "Shell" => "▸",
        "Theme" | "Theme Dark" | "Theme Light" => "◈",
        "Keymap" => "⌨",
        _ => "•",
    }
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
            let swatch = parse_swatch_color(val);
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

pub(crate) fn parse_swatch_color(name: &str) -> Color {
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
                Color::DarkGray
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
        "theme.dark" => v == "data/theme-dark.yaml",
        "theme.light" => v == "data/theme-light.yaml",
        "keymap" => v == "data/keymap.yaml",
        _ => false,
    }
}

pub(crate) fn default_help() -> &'static str {
    "↑↓/jk move · Enter edit · Space toggle · / filter · Ctrl+S save · R reset field · ⇧R reset category · q quit"
}

pub(crate) fn load_values(conf_path: &str) -> BTreeMap<String, String> {
    let Ok(raw) = std::fs::read_to_string(conf_path) else {
        return BTreeMap::new();
    };
    let Ok(doc): Result<serde_json::Value, _> = serde_saphyr::from_str(&raw) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    if let Some(spec) = doc.get("spec") {
        flatten(spec, String::new(), &mut out);
    }
    out
}

fn flatten(v: &serde_json::Value, prefix: String, out: &mut BTreeMap<String, String>) {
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

fn scalar_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Parses a possibly-YAML sequence snippet into items (for the list editor).
pub(crate) fn parse_seq(s: &str) -> Vec<String> {
    if s.trim().is_empty() {
        return Vec::new();
    }
    match serde_saphyr::from_str::<serde_json::Value>(s) {
        Ok(serde_json::Value::Array(a)) => a
            .into_iter()
            .map(|v| match v {
                serde_json::Value::String(s) => s,
                other => other.to_string(),
            })
            .collect(),
        Ok(other) => vec![scalar_to_string(&other)],
        Err(_) => vec![s.to_owned()],
    }
}

/// Parses a possibly-YAML mapping snippet into pairs (for the map editor).
pub(crate) fn parse_map(s: &str) -> Vec<(String, String)> {
    if s.trim().is_empty() {
        return Vec::new();
    }
    match serde_saphyr::from_str::<serde_json::Value>(s) {
        Ok(serde_json::Value::Object(o)) => o
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    match v {
                        serde_json::Value::String(s) => s,
                        other => other.to_string(),
                    },
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}
