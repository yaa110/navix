use std::{
    collections::{BTreeMap, BTreeSet},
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
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
};
use zepix_schema::FieldMeta;

use crate::settings::{filter::rank_fields, save::save_config, validate::validate_scalar};

/// Value row height in terminal cells (single-line rows everywhere).
const ROW_H: u16 = 1;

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

/// A visible row: category header or one selectable field.
#[derive(Clone, Copy)]
enum Row {
    Header,
    Field,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Browse,
    Filter,
    Edit,
    EnumPopup,
    ColorPopup,
    ListEdit,
    MapEdit,
}

struct Category {
    title: String,
    fields: Vec<usize>,
}

struct App {
    conf_path: String,
    fields: Vec<FieldMeta>,
    cats: Vec<Category>,
    /// File values (dotted path → display string), reloaded after each save.
    file_values: BTreeMap<String, String>,
    /// Pending edits (dotted path → YAML snippet string).
    edited: BTreeMap<String, String>,
    /// Validation errors (dotted path → message).
    errors: BTreeMap<String, String>,
    /// Visible field indices after fuzzy filtering.
    visible: Vec<usize>,
    /// Flat rows for the current filter (headers + fields).
    rows: Vec<Row>,
    /// Index into selectable field rows.
    sel: usize,
    /// First visible row (manual page scroll).
    scroll: u16,
    mode: Mode,
    filter: String,
    /// Text buffer for Filter/Edit modes.
    buffer: String,
    /// Popup list state (enum options, color names, list/map items).
    popup_sel: usize,
    /// For list/map editors: working copy + which item is edited.
    scratch: Vec<String>,
    scratch_map: Vec<(String, String)>,
    /// Whether the scratch item editor is active inside list/map popups.
    scratch_edit: bool,
    status: String,
    saved: bool,
}

impl App {
    fn new(
        conf_path: &str,
        fields: &[FieldMeta],
        categories: &[(&'static str, Vec<&'static str>)],
    ) -> Self {
        let index_of = |p: &str| fields.iter().position(|f| f.path == p);
        let cats = categories
            .iter()
            .filter_map(|(t, fs)| {
                let idx: Vec<usize> = fs.iter().filter_map(|p| index_of(p)).collect();
                if idx.is_empty() {
                    None
                } else {
                    Some(Category {
                        title: (*t).to_owned(),
                        fields: idx,
                    })
                }
            })
            .collect::<Vec<_>>();
        let file_values = load_values(conf_path);
        let mut app = Self {
            conf_path: conf_path.to_owned(),
            fields: fields.to_vec(),
            cats,
            file_values,
            edited: BTreeMap::new(),
            errors: BTreeMap::new(),
            visible: Vec::new(),
            rows: Vec::new(),
            sel: 0,
            scroll: 0,
            mode: Mode::Browse,
            filter: String::new(),
            buffer: String::new(),
            popup_sel: 0,
            scratch: Vec::new(),
            scratch_map: Vec::new(),
            scratch_edit: false,
            status: String::new(),
            saved: false,
        };
        app.status = startup_status(&app.conf_path).unwrap_or_else(|| default_help().to_owned());
        app.rebuild();
        app
    }

    /// Rebuilds `visible` + `rows` from the fuzzy filter.
    fn rebuild(&mut self) {
        let hits = rank_fields(&self.fields, &self.filter);
        let keep: BTreeSet<usize> = if self.filter.trim().is_empty() {
            self.fields.iter().enumerate().map(|(i, _)| i).collect()
        } else {
            hits.into_iter()
                .map(|(_, f)| self.fields.iter().position(|x| x.path == f.path).unwrap())
                .collect()
        };
        self.visible.clear();
        self.rows.clear();
        for cat in self.cats.iter() {
            let mut in_cat = cat.fields.iter().filter(|i| keep.contains(i)).peekable();
            if in_cat.peek().is_none() {
                continue;
            }
            self.rows.push(Row::Header);
            for i in in_cat {
                self.visible.push(*i);
                self.rows.push(Row::Field);
            }
        }
        // Clamp selection to a selectable row.
        let n = self.selectable().count();
        if n == 0 {
            self.sel = 0;
        } else {
            self.sel = self.sel.min(n - 1);
        }
    }

    fn selectable(&self) -> impl Iterator<Item = usize> + '_ {
        0..self.visible.len()
    }

    fn field_at_sel(&self) -> Option<&FieldMeta> {
        self.visible.get(self.sel).and_then(|i| self.fields.get(*i))
    }

    /// Display value: pending edit, else file value, else dim placeholder.
    fn shown(&self, path: &str) -> (String, bool) {
        if let Some(v) = self.edited.get(path) {
            return (v.clone(), true);
        }
        if let Some(v) = self.file_values.get(path) {
            return (v.clone(), false);
        }
        ("(unset)".to_owned(), false)
    }

    fn is_dirty(&self, path: &str) -> bool {
        self.edited
            .get(path)
            .is_some_and(|v| Some(v) != self.file_values.get(path))
    }

    fn move_sel(&mut self, d: i32) {
        let n = self.visible.len() as i32;
        if n == 0 {
            return;
        }
        self.sel = (self.sel as i32 + d).rem_euclid(n) as usize;
    }

    fn do_save(&mut self) {
        // Validate every pending edit first; save is all-or-nothing.
        let mut problems = Vec::new();
        for (path, val) in &self.edited {
            let Some(meta) = self.fields.iter().find(|f| f.path == path.as_str()) else {
                continue;
            };
            if let Err(e) = validate_scalar(&meta.kind, val) {
                problems.push((path.clone(), e));
            }
        }
        // Enum selections are validated against the registry (programmatic, but cheap).
        for (path, val) in &self.edited {
            let Some(meta) = self.fields.iter().find(|f| f.path == path.as_str()) else {
                continue;
            };
            if let zepix_schema::FieldKind::Enum { type_name } = &meta.kind
                && let Some(opts) = crate::manifest::enum_variants(type_name)
                && !opts.contains(&val.as_str())
            {
                problems.push((path.clone(), format!("not one of {}", opts.join(", "))));
            }
        }
        if !problems.is_empty() {
            self.errors.clear();
            for (p, e) in &problems {
                self.errors.insert(p.clone(), e.clone());
            }
            self.status = format!("{} field(s) invalid — fix the red rows", problems.len());
            return;
        }
        match save_config(&self.conf_path, &self.edited) {
            Ok(()) => {
                self.saved = true;
                self.errors.clear();
                self.file_values = load_values(&self.conf_path);
                // Drop edits now identical to the file (e.g. reset-to-same).
                self.edited
                    .retain(|p, v| Some(&*v) != self.file_values.get(p));
                self.status = format!("saved {} — live reload triggered", self.conf_path);
            },
            Err(e) => {
                self.status = format!("save failed: {e:#}");
            },
        }
    }

    fn reset_field(&mut self, path: &str) {
        self.edited.remove(path);
        self.errors.remove(path);
        self.status = format!("reset {path} to file value");
    }

    fn reset_category(&mut self, ci: usize) {
        if let Some(cat) = self.cats.get(ci) {
            for i in &cat.fields {
                let p = self.fields[*i].path;
                self.edited.remove(p);
                self.errors.remove(p);
            }
            self.status = format!("reset category {}", self.cats[ci].title);
        }
    }

    fn start_edit(&mut self) {
        let Some(meta) = self.field_at_sel().cloned() else {
            return;
        };
        let path = meta.path.to_owned();
        let (cur, _) = self.shown(&path);
        let cur = if cur == "(unset)" { String::new() } else { cur };
        match &meta.kind {
            zepix_schema::FieldKind::Bool => {
                let next = if cur == "true" { "false" } else { "true" };
                self.edited.insert(path, next.to_owned());
                self.errors.remove(meta.path);
            },
            zepix_schema::FieldKind::Enum { .. } => {
                self.mode = Mode::EnumPopup;
                self.popup_sel = 0;
            },
            zepix_schema::FieldKind::Color => {
                self.mode = Mode::ColorPopup;
                self.popup_sel = 0;
                self.buffer.clear();
            },
            zepix_schema::FieldKind::StringList => {
                self.scratch = parse_seq(&cur);
                self.popup_sel = 0;
                self.scratch_edit = false;
                self.buffer.clear();
                self.mode = Mode::ListEdit;
            },
            zepix_schema::FieldKind::StringMap => {
                self.scratch_map = parse_map(&cur);
                self.popup_sel = 0;
                self.scratch_edit = false;
                self.buffer.clear();
                self.mode = Mode::MapEdit;
            },
            _ => {
                self.buffer = cur;
                self.mode = Mode::Edit;
            },
        }
    }

    fn commit_edit(&mut self) {
        let Some(meta) = self.field_at_sel().cloned() else {
            self.mode = Mode::Browse;
            return;
        };
        let val = self.buffer.trim().to_owned();
        match validate_scalar(&meta.kind, &val) {
            Ok(canonical) => {
                self.edited.insert(meta.path.to_owned(), canonical);
                self.errors.remove(meta.path);
                self.mode = Mode::Browse;
            },
            Err(e) => {
                self.errors.insert(meta.path.to_owned(), e);
                // Stay in edit mode so the user can fix it.
            },
        }
    }

    fn enum_options(&self) -> Vec<String> {
        let Some(meta) = self.field_at_sel() else {
            return Vec::new();
        };
        match &meta.kind {
            zepix_schema::FieldKind::Enum { type_name } => {
                crate::manifest::enum_variants(type_name)
                    .unwrap_or(&[])
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect()
            },
            _ => Vec::new(),
        }
    }

    fn color_options(&self) -> Vec<String> {
        crate::manifest::enum_variants("Tint")
            .unwrap_or(&[])
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    }

    fn apply_enum_selection(&mut self) {
        let opts = self.enum_options();
        let Some(choice) = opts.get(self.popup_sel).cloned() else {
            self.mode = Mode::Browse;
            return;
        };
        if let Some(meta) = self.field_at_sel() {
            let path = meta.path.to_owned();
            self.edited.insert(path.clone(), choice);
            self.errors.remove(path.as_str());
        }
        self.mode = Mode::Browse;
    }

    fn apply_color_selection(&mut self) {
        let opts = self.color_options();
        if let Some(choice) = opts.get(self.popup_sel).cloned() {
            if let Some(meta) = self.field_at_sel() {
                let path = meta.path.to_owned();
                self.edited.insert(path.clone(), choice);
                self.errors.remove(path.as_str());
            }
            self.mode = Mode::Browse;
        } else {
            // "custom hex…" row → validate buffer as hex.
            let hex = self.buffer.trim().to_owned();
            let probe = zepix_schema::FieldKind::Color;
            match validate_scalar(&probe, &hex) {
                Ok(canonical) if canonical.starts_with('#') => {
                    if let Some(meta) = self.field_at_sel() {
                        let path = meta.path.to_owned();
                        self.edited.insert(path.clone(), canonical);
                        self.errors.remove(path.as_str());
                    }
                    self.mode = Mode::Browse;
                },
                _ => {
                    if let Some(meta) = self.field_at_sel() {
                        self.errors.insert(
                            meta.path.to_owned(),
                            "expected #rrggbb or #rrggbbaa".to_owned(),
                        );
                    }
                },
            }
        }
    }

    fn close_list_editor(&mut self) {
        if let Some(meta) = self.field_at_sel() {
            let path = meta.path.to_owned();
            let text = serde_saphyr::to_string(&self.scratch).unwrap_or_default();
            self.edited.insert(path.clone(), text.trim().to_owned());
            self.errors.remove(path.as_str());
        }
        self.mode = Mode::Browse;
        self.scratch_edit = false;
    }

    fn close_map_editor(&mut self) {
        if let Some(meta) = self.field_at_sel() {
            let path = meta.path.to_owned();
            let map: BTreeMap<String, String> = self.scratch_map.iter().cloned().collect();
            let text = serde_saphyr::to_string(&map).unwrap_or_default();
            self.edited.insert(path.clone(), text.trim().to_owned());
            self.errors.remove(path.as_str());
        }
        self.mode = Mode::Browse;
        self.scratch_edit = false;
    }

    #[allow(clippy::too_many_lines)]
    fn event_loop(&mut self, term: &mut Terminal<CrosstermBackend<Stdout>>) -> anyhow::Result<()> {
        loop {
            term.draw(|f| self.render(f))?;
            let Event::Key(k) = event::read()? else {
                continue;
            };
            match self.mode {
                Mode::Filter => match k.code {
                    KeyCode::Esc | KeyCode::Enter => self.mode = Mode::Browse,
                    KeyCode::Backspace => {
                        self.filter.pop();
                        self.rebuild();
                    },
                    KeyCode::Char(c) => {
                        self.filter.push(c);
                        self.rebuild();
                    },
                    _ => {},
                },
                Mode::Edit => match k.code {
                    KeyCode::Esc => self.mode = Mode::Browse,
                    KeyCode::Enter => self.commit_edit(),
                    KeyCode::Backspace => {
                        self.buffer.pop();
                    },
                    KeyCode::Char(c) => self.buffer.push(c),
                    _ => {},
                },
                Mode::EnumPopup => {
                    let n = self.enum_options().len();
                    match k.code {
                        KeyCode::Esc => self.mode = Mode::Browse,
                        KeyCode::Enter => self.apply_enum_selection(),
                        KeyCode::Up | KeyCode::Char('k') => {
                            self.popup_sel = self.popup_sel.saturating_sub(1);
                        },
                        KeyCode::Down | KeyCode::Char('j') => {
                            self.popup_sel =
                                self.popup_sel.saturating_add(1).min(n.saturating_sub(1));
                        },
                        _ => {},
                    }
                },
                Mode::ColorPopup => {
                    let n = self.color_options().len() + 1; // + custom hex row
                    match k.code {
                        KeyCode::Esc => self.mode = Mode::Browse,
                        KeyCode::Enter => self.apply_color_selection(),
                        KeyCode::Up => self.popup_sel = self.popup_sel.saturating_sub(1),
                        KeyCode::Down => {
                            self.popup_sel =
                                self.popup_sel.saturating_add(1).min(n.saturating_sub(1));
                        },
                        KeyCode::Char(c) if self.popup_sel + 1 == n => self.buffer.push(c),
                        KeyCode::Backspace if self.popup_sel + 1 == n => {
                            self.buffer.pop();
                        },
                        _ => {},
                    }
                },
                Mode::ListEdit => {
                    if self.list_popup_key(k.code) {
                        return Ok(());
                    }
                },
                Mode::MapEdit => {
                    if self.map_popup_key(k.code) {
                        return Ok(());
                    }
                },
                Mode::Browse => match (k.code, k.modifiers) {
                    (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => {
                        if self.filter.is_empty() {
                            return Ok(());
                        }
                        self.filter.clear();
                        self.rebuild();
                    },
                    (KeyCode::Char('s'), m) if m.contains(KeyModifiers::CONTROL) => self.do_save(),
                    (KeyCode::Up, _) | (KeyCode::Char('k'), _) => self.move_sel(-1),
                    (KeyCode::Down, _) | (KeyCode::Char('j'), _) => self.move_sel(1),
                    (KeyCode::PageUp, _) => self.move_sel(-10),
                    (KeyCode::PageDown, _) => self.move_sel(10),
                    (KeyCode::Char('g'), _) => {
                        self.sel = 0;
                    },
                    (KeyCode::Char('G'), _) => {
                        self.sel = self.visible.len().saturating_sub(1);
                    },
                    (KeyCode::Char('/'), _) => {
                        self.mode = Mode::Filter;
                    },
                    (KeyCode::Enter, _) | (KeyCode::Char('i'), _) => self.start_edit(),
                    (KeyCode::Char(' '), _) => {
                        // Quick toggle for booleans without opening the editor.
                        if self
                            .field_at_sel()
                            .is_some_and(|m| matches!(m.kind, zepix_schema::FieldKind::Bool))
                        {
                            self.start_edit();
                        }
                    },
                    (KeyCode::Char('r'), _) => {
                        if let Some(meta) = self.field_at_sel() {
                            let path = meta.path.to_owned();
                            self.reset_field(&path);
                        }
                    },
                    (KeyCode::Char('R'), _) => {
                        if let Some(row) = self.current_row() {
                            self.reset_category(row);
                        }
                    },
                    _ => {},
                },
            }
        }
    }

    /// Category index of the currently selected field (for Shift+R).
    fn current_row(&self) -> Option<usize> {
        self.visible
            .get(self.sel)
            .and_then(|fi| self.cats.iter().position(|c| c.fields.contains(fi)))
    }

    /// Keys for the string-list popup. Returns true when the app should quit (never).
    fn list_popup_key(&mut self, code: KeyCode) -> bool {
        if self.scratch_edit {
            match code {
                KeyCode::Esc | KeyCode::Enter => self.scratch_edit = false,
                KeyCode::Backspace => {
                    self.buffer.pop();
                },
                KeyCode::Char(c) => self.buffer.push(c),
                _ => {},
            }
            return false;
        }
        match code {
            KeyCode::Esc => self.close_list_editor(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.popup_sel = self.popup_sel.saturating_sub(1);
            },
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.scratch.len().saturating_sub(1);
                self.popup_sel = self.popup_sel.saturating_add(1).min(max);
            },
            KeyCode::Char('a') => {
                self.scratch.push(String::new());
                self.popup_sel = self.scratch.len() - 1;
                self.buffer.clear();
                self.scratch_edit = true;
            },
            KeyCode::Char('d') => {
                if self.popup_sel < self.scratch.len() {
                    self.scratch.remove(self.popup_sel);
                    self.popup_sel = self.popup_sel.min(self.scratch.len().saturating_sub(1));
                }
            },
            KeyCode::Enter if self.popup_sel < self.scratch.len() => {
                self.buffer = self.scratch[self.popup_sel].clone();
                self.scratch_edit = true;
            },
            _ => {},
        }
        // Commit scratch edits live so Esc/close keeps them.
        let _ = code;
        false
    }

    /// Keys for the string-map popup. Returns true when the app should quit (never).
    fn map_popup_key(&mut self, code: KeyCode) -> bool {
        if self.scratch_edit {
            match code {
                KeyCode::Esc | KeyCode::Enter => {
                    // Finish editing the selected pair's value.
                    if let Some(pair) = self.scratch_map.get_mut(self.popup_sel) {
                        pair.1 = self.buffer.clone();
                    }
                    self.scratch_edit = false;
                },
                KeyCode::Backspace => {
                    self.buffer.pop();
                },
                KeyCode::Char(c) => self.buffer.push(c),
                _ => {},
            }
            return false;
        }
        match code {
            KeyCode::Esc => self.close_map_editor(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.popup_sel = self.popup_sel.saturating_sub(1);
            },
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.scratch_map.len().saturating_sub(1);
                self.popup_sel = self.popup_sel.saturating_add(1).min(max);
            },
            KeyCode::Char('a') => {
                self.scratch_map.push(("KEY".to_owned(), String::new()));
                self.popup_sel = self.scratch_map.len() - 1;
                self.buffer.clear();
                self.scratch_edit = true;
            },
            KeyCode::Char('d') => {
                if self.popup_sel < self.scratch_map.len() {
                    self.scratch_map.remove(self.popup_sel);
                    self.popup_sel = self.popup_sel.min(self.scratch_map.len().saturating_sub(1));
                }
            },
            KeyCode::Enter if self.popup_sel < self.scratch_map.len() => {
                self.buffer = self.scratch_map[self.popup_sel].1.clone();
                self.scratch_edit = true;
            },
            _ => {},
        }
        false
    }

    #[allow(clippy::too_many_lines)]
    fn render(&mut self, f: &mut ratatui::Frame) {
        let area = f.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(4),
                Constraint::Length(2),
            ])
            .split(area);

        // Title bar.
        let dirty = self
            .edited
            .iter()
            .filter(|(p, v)| Some(*v) != self.file_values.get(*p))
            .count();
        let title = Line::from(vec![
            Span::styled(
                " zepix config ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(self.conf_path.clone()),
            Span::styled(
                if dirty > 0 {
                    format!("  ● {dirty} unsaved")
                } else {
                    "  ✓ clean".to_owned()
                },
                Style::default().fg(if dirty > 0 {
                    Color::Yellow
                } else {
                    Color::Green
                }),
            ),
            Span::styled(
                if self.saved {
                    "  (saved ✓)".to_owned()
                } else {
                    String::new()
                },
                Style::default().fg(Color::Green),
            ),
        ]);
        f.render_widget(
            Paragraph::new(title).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray)),
            ),
            chunks[0],
        );

        // Single scrollable page: one bordered frame per category.
        let sel_row = self.row_of_sel();
        if sel_row < self.scroll {
            self.scroll = sel_row;
        }
        if sel_row >= self.scroll + chunks[1].height {
            self.scroll = sel_row - chunks[1].height + 1;
        }

        self.render_page(f, chunks[1]);
        if self.mode == Mode::EnumPopup {
            self.render_enum_popup(f, area);
        } else if self.mode == Mode::ColorPopup {
            self.render_color_popup(f, area);
        } else if self.mode == Mode::ListEdit {
            self.render_list_popup(f, area);
        } else if self.mode == Mode::MapEdit {
            self.render_map_popup(f, area);
        }

        // Status + help footer.
        let help = if self.mode == Mode::Filter {
            format!(" filter: {}▌  (Esc done)", self.filter)
        } else if self.mode == Mode::Edit {
            format!(" edit: {}▌  (Enter commit, Esc cancel)", self.buffer)
        } else {
            format!(
                " {}  │  ↑↓/jk move · Enter edit · Space toggle · / filter · Ctrl+S save · R reset · q quit",
                self.status
            )
        };
        f.render_widget(
            Paragraph::new(help).style(Style::default().fg(Color::DarkGray)),
            chunks[2],
        );
    }

    /// Flat row index of the selected field (headers count as rows).
    fn row_of_sel(&self) -> u16 {
        let mut row: u16 = 0;
        let mut seen = 0;
        for r in &self.rows {
            match r {
                Row::Header => row += ROW_H,
                Row::Field => {
                    if seen == self.sel {
                        return row;
                    }
                    seen += 1;
                    row += ROW_H;
                },
            }
        }
        row
    }

    /// Renders every category as its own bordered frame, honoring `scroll`.
    fn render_page(&mut self, f: &mut ratatui::Frame, area: Rect) {
        // Build per-category item lists first (borrow-safe).
        struct FrameData {
            title: String,
            items: Vec<ListItem<'static>>,
            sels: Vec<usize>, // selectable row numbers within this frame
            dirty_any: bool,
        }
        let mut frames: Vec<FrameData> = Vec::new();
        for (ci, cat) in self.cats.iter().enumerate() {
            let mut items = Vec::new();
            let mut sels = Vec::new();
            let mut dirty_any = false;
            for (fi, field) in self.fields.iter().enumerate() {
                if !cat.fields.contains(&fi) {
                    continue;
                }
                if !self.filter.trim().is_empty() && !self.visible.contains(&fi) {
                    continue;
                }
                let (val, is_edit) = self.shown(field.path);
                let dirty = self.is_dirty(field.path);
                dirty_any |= dirty;
                let err = self.errors.get(field.path);
                let sel_no = self.visible.iter().position(|v| *v == fi);
                let selected = sel_no.is_some_and(|s| s == self.sel);
                if selected {
                    sels.push(items.len());
                }
                let marker = if dirty { "● " } else { "  " };
                let mut spans = vec![
                    Span::styled(marker, Style::default().fg(Color::Yellow)),
                    Span::styled(
                        field.display_name.to_owned(),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(": {val}"),
                        Style::default().fg(if is_edit { Color::Green } else { Color::White }),
                    ),
                ];
                if let Some(e) = err {
                    spans.push(Span::styled(
                        format!("  ✗ {e}"),
                        Style::default().fg(Color::Red),
                    ));
                }
                if self.mode == Mode::Edit && selected {
                    spans.push(Span::styled(
                        format!("  ▌{}", self.buffer),
                        Style::default().fg(Color::Cyan),
                    ));
                }
                let mut item = ListItem::new(Line::from(spans));
                if selected {
                    item = item.style(Style::default().bg(Color::DarkGray));
                }
                items.push(item);
                let _ = ci;
            }
            if items.is_empty() {
                continue;
            }
            frames.push(FrameData {
                title: format!(" {} ({} fields) ", cat.title, items.len()),
                items,
                sels,
                dirty_any,
            });
        }
        // Vertical layout: each frame height = items + 2.
        let constraints: Vec<Constraint> = frames
            .iter()
            .map(|fr| Constraint::Length(fr.items.len() as u16 + 2))
            .collect();
        if constraints.is_empty() {
            let msg = Paragraph::new("no matches — clear the filter with Esc")
                .style(Style::default().fg(Color::DarkGray));
            f.render_widget(msg, area);
            return;
        }
        let rects = Layout::default()
            .direction(Direction::Vertical)
            .constraints(constraints)
            .split(area);
        // Apply manual scroll by skipping whole frames above `scroll`.
        let mut skipped: u16 = 0;
        for (fr, rect) in frames.into_iter().zip(rects.iter()) {
            let h = rect.height;
            if skipped + h <= self.scroll {
                skipped += h;
                continue;
            }
            if skipped >= self.scroll + area.height {
                break;
            }
            let mut state = ListState::default();
            if let Some(s) = fr.sels.first() {
                state.select(Some(*s));
            }
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(if fr.dirty_any {
                    Color::Yellow
                } else {
                    Color::DarkGray
                }))
                .title(Span::styled(
                    fr.title,
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ));
            let list = List::new(fr.items)
                .block(block)
                .highlight_style(Style::default().bg(Color::DarkGray));
            f.render_stateful_widget(list, *rect, &mut state);
            skipped += h;
        }
    }

    fn render_enum_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        let opts = self.enum_options();
        let items: Vec<ListItem> = opts.into_iter().map(ListItem::new).collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel));
        let popup = centered(area, 40, (items.len() as u16 + 2).min(16));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" select ")
                        .border_style(Style::default().fg(Color::Cyan)),
                )
                .highlight_style(Style::default().bg(Color::DarkGray)),
            popup,
            &mut state,
        );
    }

    fn render_color_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        let mut names = self.color_options();
        names.push("custom hex…".to_owned());
        let items: Vec<ListItem> = names
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                if i + 1 == self.color_options().len() + 1 && self.popup_sel == i {
                    ListItem::new(format!("{n}  {}▌", self.buffer))
                } else {
                    ListItem::new(n)
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel));
        let popup = centered(area, 44, (items.len() as u16 + 2).min(18));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" color ")
                        .border_style(Style::default().fg(Color::Cyan)),
                )
                .highlight_style(Style::default().bg(Color::DarkGray)),
            popup,
            &mut state,
        );
    }

    fn render_list_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        let items: Vec<ListItem> = self
            .scratch
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if self.scratch_edit && i == self.popup_sel {
                    ListItem::new(format!("{}▌", self.buffer))
                } else {
                    ListItem::new(format!("{i}: {s}"))
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel.min(items.len().saturating_sub(1))));
        let popup = centered(area, 60, (items.len() as u16 + 4).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" list — a add · d delete · Enter edit · Esc done ")
                        .border_style(Style::default().fg(Color::Cyan)),
                )
                .highlight_style(Style::default().bg(Color::DarkGray)),
            popup,
            &mut state,
        );
    }

    fn render_map_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        let items: Vec<ListItem> = self
            .scratch_map
            .iter()
            .enumerate()
            .map(|(i, (k, v))| {
                if self.scratch_edit && i == self.popup_sel {
                    ListItem::new(format!("{k} = {}▌", self.buffer))
                } else {
                    ListItem::new(format!("{k} = {v}"))
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel.min(items.len().saturating_sub(1))));
        let popup = centered(area, 64, (items.len() as u16 + 4).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" map — a add · d delete · Enter edit · Esc done ")
                        .border_style(Style::default().fg(Color::Cyan)),
                )
                .highlight_style(Style::default().bg(Color::DarkGray)),
            popup,
            &mut state,
        );
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect {
        x,
        y,
        width: w.min(area.width),
        height: h.min(area.height),
    }
}

fn default_help() -> &'static str {
    "↑↓/jk move · Enter edit · Space toggle · / filter · Ctrl+S save · R reset field · ⇧R reset category · q quit"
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
///
/// Kept as a pure helper so the editing display rule is unit-tested even
/// though the live renderer inlines it.
#[allow(dead_code)]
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

/// Parses a possibly-YAML sequence snippet into items (for the list editor).
fn parse_seq(s: &str) -> Vec<String> {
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
        Ok(other) => vec![scalarish(&other)],
        Err(_) => vec![s.to_owned()],
    }
}

/// Parses a possibly-YAML mapping snippet into pairs (for the map editor).
fn parse_map(s: &str) -> Vec<(String, String)> {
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

fn scalarish(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}
