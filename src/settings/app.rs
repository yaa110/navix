use std::{
    collections::BTreeMap,
    io::{Stdout, stdout},
};

use crossterm::{
    event::{self, Event, KeyCode, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
};
use zepix_schema::{CategoryMeta, FieldMeta};

use crate::settings::save::save_config;

/// Runs the fullscreen settings editor for `conf_path`.
pub fn run(
    conf_path: &str,
    fields: &[FieldMeta],
    categories: &[(&'static str, Vec<&'static str>)],
) -> anyhow::Result<()> {
    let mut app = App::new(conf_path, fields, categories);
    enable_raw_mode()?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(out);
    let mut term = Terminal::new(backend)?;
    let res = app.event_loop(&mut term);
    disable_raw_mode()?;
    execute!(term.backend_mut(), LeaveAlternateScreen)?;
    term.show_cursor()?;
    // Notify a hosting `zepix` GUI (which polls the config mtime) that a save happened.
    if app.saved {
        println!("\x1b]1337;zepix-config-saved={conf_path}\x07");
    }
    res
}

struct App {
    conf_path: String,
    fields: Vec<FieldMeta>,
    cats: Vec<CategoryMetaOwned>,
    cat_state: ListState,
    field_state: ListState,
    values: BTreeMap<String, String>,
    editing: Option<String>,
    status: String,
    saved: bool,
}

struct CategoryMetaOwned {
    title: String,
    fields: Vec<String>,
}

impl App {
    fn new(
        conf_path: &str,
        fields: &[FieldMeta],
        categories: &[(&'static str, Vec<&'static str>)],
    ) -> Self {
        let values = load_values(conf_path);
        let cats = categories
            .iter()
            .map(|(t, fs)| CategoryMetaOwned {
                title: (*t).to_owned(),
                fields: fs.iter().map(|s| (*s).to_owned()).collect(),
            })
            .collect::<Vec<_>>();
        let mut cat_state = ListState::default();
        if !cats.is_empty() {
            cat_state.select(Some(0));
        }
        let mut field_state = ListState::default();
        field_state.select(Some(0));
        let status = startup_status(conf_path)
            .unwrap_or_else(|| "↑↓ navigate · Enter edit · Ctrl+S save · q quit".to_owned());
        Self {
            conf_path: conf_path.to_owned(),
            fields: fields.to_vec(),
            cats,
            cat_state,
            field_state,
            values,
            editing: None,
            status,
            saved: false,
        }
    }

    fn visible_fields(&self) -> Vec<&FieldMeta> {
        let Some(ci) = self.cat_state.selected() else {
            return Vec::new();
        };
        let Some(cat) = self.cats.get(ci) else {
            return Vec::new();
        };
        cat.fields
            .iter()
            .filter_map(|p| self.fields.iter().find(|f| f.path == p.as_str()))
            .collect()
    }

    fn selected_path(&self) -> Option<String> {
        let vis = self.visible_fields();
        self.field_state
            .selected()
            .and_then(|i| vis.get(i))
            .map(|f| f.path.to_owned())
    }

    #[allow(clippy::too_many_lines)]
    fn event_loop(&mut self, term: &mut Terminal<CrosstermBackend<Stdout>>) -> anyhow::Result<()> {
        loop {
            term.draw(|f| self.render(f))?;
            let Event::Key(k) = event::read()? else {
                continue;
            };
            // While editing a value, route keys to the input buffer.
            if let Some(buf) = self.editing.clone() {
                match k.code {
                    KeyCode::Esc | KeyCode::Enter => self.editing = None,
                    KeyCode::Backspace => {
                        let mut b = buf;
                        b.pop();
                        self.editing = Some(b);
                    },
                    KeyCode::Char(c) => {
                        // Ctrl+S while editing also saves.
                        if c == 's' && k.modifiers.contains(KeyModifiers::CONTROL) {
                            self.editing = None;
                            self.do_save();
                        } else {
                            let mut b = buf;
                            b.push(c);
                            self.editing = Some(b);
                        }
                    },
                    _ => {},
                }
                continue;
            }
            match (k.code, k.modifiers) {
                (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => return Ok(()),
                (KeyCode::Char('s'), m) if m.contains(KeyModifiers::CONTROL) => self.do_save(),
                (KeyCode::Up, _) | (KeyCode::Char('k'), _) => self.move_field(-1),
                (KeyCode::Down, _) | (KeyCode::Char('j'), _) => self.move_field(1),
                (KeyCode::Left, _) | (KeyCode::Char('h'), _) => self.move_cat(-1),
                (KeyCode::Right, _) | (KeyCode::Char('l'), _) => self.move_cat(1),
                (KeyCode::Enter, _) | (KeyCode::Char('i'), _) => {
                    if let Some(p) = self.selected_path() {
                        let cur = self.values.get(&p).cloned().unwrap_or_default();
                        self.editing = Some(cur);
                    }
                },
                (KeyCode::Char('r'), _) => {
                    if let Some(p) = self.selected_path() {
                        self.values.remove(&p);
                        self.status = format!("reset {p} to default");
                    }
                },
                _ => {},
            }
        }
    }

    fn move_field(&mut self, d: i32) {
        let n = self.visible_fields().len() as i32;
        if n == 0 {
            return;
        }
        let cur = self.field_state.selected().unwrap_or(0) as i32;
        self.field_state
            .select(Some((cur + d).rem_euclid(n) as usize));
    }

    fn move_cat(&mut self, d: i32) {
        if self.cats.is_empty() {
            return;
        }
        let n = self.cats.len() as i32;
        let cur = self.cat_state.selected().unwrap_or(0) as i32;
        self.cat_state
            .select(Some((cur + d).rem_euclid(n) as usize));
        self.field_state.select(Some(0));
    }

    fn do_save(&mut self) {
        // Only persist fields the user touched (non-empty edits); untouched
        // fields keep whatever the file (or defaults) already had.
        match save_config(&self.conf_path, &self.values) {
            Ok(()) => {
                self.saved = true;
                self.status = format!("saved {} (reload triggered on close)", self.conf_path);
            },
            Err(e) => {
                self.status = format!("save failed: {e:#}");
            },
        }
    }

    fn render(&mut self, f: &mut ratatui::Frame) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(3), Constraint::Length(1)])
            .split(f.area());
        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(20), Constraint::Min(10)])
            .split(chunks[0]);

        let cat_items = self
            .cats
            .iter()
            .map(|c| ListItem::new(c.title.clone()))
            .collect::<Vec<_>>();
        let cats = List::new(cat_items)
            .block(Block::default().borders(Borders::ALL).title("Categories"))
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
        f.render_stateful_widget(cats, body[0], &mut self.cat_state);

        let vis = self.visible_fields();
        let edit_path = self.selected_path();
        let items = vis
            .iter()
            .map(|m| {
                let stored = self.values.get(m.path).cloned().unwrap_or_default();
                let shown = match (self.editing.as_ref(), edit_path.as_deref()) {
                    (Some(buf), Some(sel)) => render_value(m.path, &stored, Some((sel, buf))),
                    _ => stored,
                };
                ListItem::new(format!("{}: {shown}", m.display_name))
            })
            .collect::<Vec<_>>();
        let detail = self.selected_path().and_then(|p| {
            self.fields.iter().find(|m| m.path == p).map(|m| {
                let v = self.values.get(&p).cloned().unwrap_or_default();
                format!("{} — {}\n[current: {}]", m.display_name, m.description, v)
            })
        });
        let title = detail.unwrap_or_else(|| "Settings".to_owned());
        let list = List::new(items)
            .block(Block::default().borders(Borders::ALL).title(title.as_str()))
            .highlight_style(Style::default().fg(Color::Yellow));
        f.render_stateful_widget(list, body[1], &mut self.field_state);

        let status = Paragraph::new(self.status.clone());
        f.render_widget(status, chunks[1]);
    }
}

fn load_values(conf_path: &str) -> BTreeMap<String, String> {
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

/// Value shown for a row: the in-progress edit buffer when this row is being
/// edited, otherwise the stored value.
pub(crate) fn render_value(path: &str, stored: &str, editing: Option<(&str, &str)>) -> String {
    if let Some((edit_path, buf)) = editing
        && edit_path == path
    {
        return buf.to_owned();
    }
    stored.to_owned()
}

/// Banner shown at startup when the config file exists but cannot be parsed.
/// `None` means "no banner" (missing file is fine — defaults apply).
pub(crate) fn startup_status(conf_path: &str) -> Option<String> {
    match std::fs::read_to_string(conf_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(format!("config unreadable ({e}); showing defaults")),
        Ok(raw) => {
            let parsed: Result<serde_json::Value, _> = serde_saphyr::from_str(&raw);
            if parsed.is_err() {
                Some("config is corrupt; showing defaults — saving overwrites it".to_owned())
            } else {
                None
            }
        },
    }
}

#[allow(dead_code)]
fn _use_meta(_: &FieldMeta, _: &CategoryMeta) {}
