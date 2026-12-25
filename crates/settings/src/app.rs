use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Stdout, stdout},
    marker::PhantomData,
};

use crossterm::{
    event::{
        self, Event, KeyCode, KeyModifiers, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use navix_schema::{FieldKind, FieldMeta};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Clear, List, ListItem, ListState, Padding, Paragraph,
        Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap,
    },
};

use crate::{
    Host,
    filter::rank_fields,
    keymap_editor::{KeymapEditor, KeymapOutcome},
    save::save_config,
    validate::{validate_pending_edit, validate_scalar},
};

/// Runs the fullscreen settings editor for `conf_path`.
pub fn run<H: Host>(
    conf_path: &str,
    fields: &[FieldMeta],
    categories: &[(&'static str, Vec<&'static str>)],
) -> anyhow::Result<()> {
    let mut app = App::<H>::new(conf_path, fields, categories);
    enable_raw_mode()?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen)?;
    let _ = execute!(
        out,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    let backend = CrosstermBackend::new(out);
    let mut term = Terminal::new(backend)?;
    let res = app.event_loop(&mut term);
    if app.recording_kitty_pushed {
        let _ = execute!(term.backend_mut(), PopKeyboardEnhancementFlags);
    }
    let _ = execute!(term.backend_mut(), PopKeyboardEnhancementFlags);
    disable_raw_mode()?;
    execute!(term.backend_mut(), LeaveAlternateScreen)?;
    term.show_cursor()?;
    // Notify a hosting `navix` GUI (which polls the config mtime) that a save happened.
    if app.saved {
        println!("\x1b]1337;navix-config-saved={conf_path}\x07");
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
    ThemePicker,
    KeymapEditor,
}

struct Category {
    title: String,
    fields: Vec<usize>,
}

struct App<H: Host> {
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
    /// Fuzzy search query and selection state for the Theme Picker sub-page.
    theme_query: String,
    theme_sel: usize,
    theme_scroll: usize,
    /// Active Keymap Editor sub-page state.
    keymap_editor: Option<KeymapEditor>,
    /// Whether `REPORT_ALL_KEYS_AS_ESCAPE_CODES` is currently pushed for key recording.
    recording_kitty_pushed: bool,
    status: String,
    saved: bool,
    /// Host lookups are associated functions, so only the type is carried.
    _host: PhantomData<H>,
}

impl<H: Host> App<H> {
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
            theme_query: String::new(),
            theme_sel: 0,
            theme_scroll: 0,
            keymap_editor: None,
            recording_kitty_pushed: false,
            status: String::new(),
            saved: false,
            _host: PhantomData,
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

    /// Display value: pending edit, else file value (ignoring legacy `data/...`
    /// default paths), else host built-in default, else dim placeholder.
    fn shown(&self, path: &str) -> (String, bool) {
        if let Some(v) = self.edited.get(path) {
            return (v.clone(), true);
        }
        if let Some(v) = self.file_values.get(path)
            && !v.trim().is_empty()
            && !is_legacy_default_path(path, v)
        {
            return (v.clone(), false);
        }
        if let Some(def) = H::default_value(path) {
            return (def, false);
        }
        ("(unset)".to_owned(), false)
    }

    /// Returns true when `path` is currently using its built-in default value.
    fn is_using_default(&self, path: &str) -> bool {
        if self.edited.contains_key(path) {
            return false;
        }
        let has_explicit = self
            .file_values
            .get(path)
            .is_some_and(|v| !v.trim().is_empty() && !is_legacy_default_path(path, v));
        !has_explicit && H::default_value(path).is_some()
    }

    /// Returns the explicit custom keymap path (if any), excluding built-in defaults.
    fn explicit_keymap_path(&self) -> Option<String> {
        let raw = self
            .edited
            .get("keymap")
            .or_else(|| self.file_values.get("keymap"))?;
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("default")
            || is_legacy_default_path("keymap", trimmed)
        {
            None
        } else {
            Some(trimmed.to_owned())
        }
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
            if let Err(e) = validate_pending_edit::<H>(&meta.kind, val) {
                problems.push((path.clone(), e));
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
            navix_schema::FieldKind::Bool => {
                let next = if cur == "true" { "false" } else { "true" };
                self.edited.insert(path, next.to_owned());
                self.errors.remove(meta.path);
            },
            navix_schema::FieldKind::Enum { .. } => {
                self.mode = Mode::EnumPopup;
                self.popup_sel = 0;
            },
            navix_schema::FieldKind::Color => {
                self.mode = Mode::ColorPopup;
                self.popup_sel = 0;
                self.buffer.clear();
            },
            navix_schema::FieldKind::StringList => {
                self.scratch = parse_seq(&cur);
                self.popup_sel = 0;
                self.scratch_edit = false;
                self.buffer.clear();
                self.mode = Mode::ListEdit;
            },
            navix_schema::FieldKind::StringMap => {
                self.scratch_map = parse_map(&cur);
                self.popup_sel = 0;
                self.scratch_edit = false;
                self.buffer.clear();
                self.mode = Mode::MapEdit;
            },
            _ if meta.path == "theme.dark" || meta.path == "theme.light" => {
                self.theme_query.clear();
                self.theme_scroll = 0;
                let all = H::theme_names();
                self.theme_sel = all
                    .iter()
                    .position(|&name| name.eq_ignore_ascii_case(&cur))
                    .unwrap_or(0);
                self.mode = Mode::ThemePicker;
            },
            _ if meta.path == "keymap" => {
                let explicit = self.explicit_keymap_path();
                let data = H::load_keymap(&self.conf_path, explicit.as_deref(), None);
                self.keymap_editor = Some(KeymapEditor::new(data));
                self.mode = Mode::KeymapEditor;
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
        match validate_scalar::<H>(&meta.kind, &val) {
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
            navix_schema::FieldKind::Enum { type_name } => H::enum_variants(type_name)
                .unwrap_or(&[])
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn color_options(&self) -> Vec<String> {
        H::enum_variants("Tint")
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
            let probe = navix_schema::FieldKind::Color;
            match validate_scalar::<H>(&probe, &hex) {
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
            let want_record_kitty = self
                .keymap_editor
                .as_ref()
                .is_some_and(|e| e.recording.is_some());
            if want_record_kitty != self.recording_kitty_pushed {
                if want_record_kitty {
                    let _ = execute!(
                        term.backend_mut(),
                        PushKeyboardEnhancementFlags(
                            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                                | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                        )
                    );
                } else {
                    let _ = execute!(term.backend_mut(), PopKeyboardEnhancementFlags);
                }
                self.recording_kitty_pushed = want_record_kitty;
            }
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
                        KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Browse,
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
                        KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Browse,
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
                Mode::ThemePicker => {
                    self.theme_picker_key(k.code, k.modifiers);
                },
                Mode::KeymapEditor => {
                    self.keymap_editor_key(k.code, k.modifiers);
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
                    (KeyCode::Left, _) | (KeyCode::Char('h'), _) => self.step_numeric(-1),
                    (KeyCode::Right, _) | (KeyCode::Char('l'), _) => self.step_numeric(1),
                    (KeyCode::Tab, _) => self.jump_category(1),
                    (KeyCode::BackTab, _) => self.jump_category(-1),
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
                            .is_some_and(|m| matches!(m.kind, navix_schema::FieldKind::Bool))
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
            KeyCode::Esc | KeyCode::Char('q') => self.close_list_editor(),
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
            KeyCode::Esc | KeyCode::Char('q') => self.close_map_editor(),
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

    /// Increments or decrements a numeric or boolean field inline via ◄ / ►.
    fn step_numeric(&mut self, dir: i32) {
        let Some(meta) = self.field_at_sel().cloned() else {
            return;
        };
        let (shown, _) = self.shown(meta.path);
        match &meta.kind {
            FieldKind::Bool => {
                self.start_edit();
            },
            FieldKind::Int { min, max } => {
                let lo = min.unwrap_or(0);
                let hi = max.unwrap_or(i128::MAX);
                let cur = shown.parse::<i128>().unwrap_or(lo);
                let step = if hi.saturating_sub(lo) >= 1000 {
                    100
                } else {
                    1
                };
                let next = cur.saturating_add(i128::from(dir) * step).clamp(lo, hi);
                self.edited.insert(meta.path.to_owned(), next.to_string());
                self.errors.remove(meta.path);
            },
            FieldKind::Float { min, max } => {
                let lo = min.unwrap_or(0.0);
                let hi = max.unwrap_or(100.0);
                let cur = shown.parse::<f64>().unwrap_or(lo);
                let step = if (hi - lo) <= 4.0 { 0.1 } else { 1.0 };
                let next = ((cur + f64::from(dir) * step) * 100.0).round() / 100.0;
                let clamped = next.clamp(lo, hi);
                self.edited
                    .insert(meta.path.to_owned(), format!("{clamped:.1}"));
                self.errors.remove(meta.path);
            },
            _ => {},
        }
    }

    /// Jumps selection to the first field of the next/previous visible category.
    fn jump_category(&mut self, dir: i32) {
        if self.visible.is_empty() {
            return;
        }
        let mut cat_starts: Vec<usize> = Vec::new();
        for cat in &self.cats {
            if let Some(pos) = self.visible.iter().position(|fi| cat.fields.contains(fi)) {
                cat_starts.push(pos);
            }
        }
        if cat_starts.is_empty() {
            return;
        }
        let cur_idx = cat_starts
            .iter()
            .rposition(|&start| start <= self.sel)
            .unwrap_or(0);
        let next_idx = (cur_idx as i32 + dir).rem_euclid(cat_starts.len() as i32) as usize;
        self.sel = cat_starts[next_idx];
    }

    fn theme_picker_matches(&self) -> Vec<&'static str> {
        fuzzy_rank_themes::<H>(&self.theme_query)
    }

    fn theme_picker_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        let matches = self.theme_picker_matches();
        let n = matches.len();
        match (code, mods) {
            (KeyCode::Esc, _) => {
                self.mode = Mode::Browse;
            },
            (KeyCode::Enter, _) => {
                if let Some(&chosen) = matches.get(self.theme_sel)
                    && let Some(meta) = self.field_at_sel()
                {
                    let path = meta.path.to_owned();
                    self.edited.insert(path.clone(), chosen.to_owned());
                    self.errors.remove(path.as_str());
                    self.status = format!("selected theme '{chosen}' for {path}");
                }
                self.mode = Mode::Browse;
            },
            (KeyCode::Up, _) => {
                self.theme_sel = self.theme_sel.saturating_sub(1);
            },
            (KeyCode::Down, _) => {
                if n > 0 {
                    self.theme_sel = (self.theme_sel + 1).min(n - 1);
                }
            },
            (KeyCode::PageUp, _) => {
                self.theme_sel = self.theme_sel.saturating_sub(10);
            },
            (KeyCode::PageDown, _) => {
                if n > 0 {
                    self.theme_sel = (self.theme_sel + 10).min(n - 1);
                }
            },
            (KeyCode::Char('u'), m) if m.contains(KeyModifiers::CONTROL) => {
                self.theme_query.clear();
                self.theme_sel = 0;
                self.theme_scroll = 0;
            },
            (KeyCode::Backspace, _) => {
                self.theme_query.pop();
                self.theme_sel = 0;
                self.theme_scroll = 0;
            },
            (KeyCode::Char(c), m) if !m.contains(KeyModifiers::CONTROL) => {
                self.theme_query.push(c);
                self.theme_sel = 0;
                self.theme_scroll = 0;
            },
            _ => {},
        }
    }

    fn keymap_editor_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        let explicit = self.explicit_keymap_path();
        let outcome = match self.keymap_editor.as_mut() {
            Some(editor) => {
                editor.handle_key::<H>(code, mods, &self.conf_path, explicit.as_deref())
            },
            None => KeymapOutcome::Close,
        };
        match outcome {
            KeymapOutcome::Stay => {},
            KeymapOutcome::Save => {
                if let Some(editor) = self.keymap_editor.as_mut() {
                    match H::save_keymap(&self.conf_path, explicit.as_deref(), &editor.data) {
                        Ok(saved_path) => {
                            editor.data.file_path = saved_path.clone();
                            // Ensure `spec.keymap` in `config.yaml` points to the saved keymap file
                            // and trigger live reload in the hosting GUI window.
                            let mut cfg_edit = BTreeMap::new();
                            cfg_edit.insert("keymap".to_owned(), saved_path.clone());
                            if let Err(err) = save_config(&self.conf_path, &cfg_edit) {
                                editor.status =
                                    format!("Saved keymap, but config update failed: {err:#}");
                            } else {
                                self.saved = true;
                                self.file_values = load_values(&self.conf_path);
                                self.edited.remove("keymap");
                                if !editor.status.starts_with("Saved ") {
                                    editor.status = format!("✓ Saved to {saved_path}");
                                }
                            }
                        },
                        Err(err) => {
                            editor.status = format!("Save failed: {err:#}");
                        },
                    }
                }
            },
            KeymapOutcome::Close => {
                self.keymap_editor = None;
                self.mode = Mode::Browse;
            },
        }
    }

    #[allow(clippy::too_many_lines)]
    fn render(&mut self, f: &mut ratatui::Frame) {
        if self.mode == Mode::ThemePicker {
            self.render_theme_picker(f);
            return;
        }
        if self.mode == Mode::KeymapEditor {
            if let Some(editor) = self.keymap_editor.as_mut() {
                editor.render(f);
            }
            return;
        }

        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const BORDER_DIM: Color = Color::Rgb(68, 76, 88);
        const TEXT_MUTED: Color = Color::Rgb(140, 148, 162);

        let area = f.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(8),
                Constraint::Length(2),
            ])
            .split(area);

        // Modern header bar with title badge, search pill, and dirty status pill.
        let dirty = self
            .edited
            .iter()
            .filter(|(p, v)| Some(*v) != self.file_values.get(*p))
            .count();
        let header_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(30), Constraint::Length(32)])
            .split(chunks[0]);

        let title = Line::from(vec![
            Span::styled(
                " ⚙ NAVIX SETTINGS ",
                Style::default()
                    .fg(Color::Rgb(15, 20, 24))
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}  ", self.conf_path),
                Style::default().fg(TEXT_MUTED),
            ),
            if dirty > 0 {
                Span::styled(
                    format!(" ● {dirty} unsaved "),
                    Style::default()
                        .fg(Color::Rgb(20, 18, 10))
                        .bg(Color::Rgb(250, 204, 21))
                        .add_modifier(Modifier::BOLD),
                )
            } else if self.saved {
                Span::styled(
                    " ✓ saved ",
                    Style::default()
                        .fg(Color::Rgb(15, 20, 24))
                        .bg(ACCENT)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(" ✓ clean ", Style::default().fg(ACCENT))
            },
        ]);
        f.render_widget(
            Paragraph::new(title).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(BORDER_DIM)),
            ),
            header_chunks[0],
        );

        let search_active = self.mode == Mode::Filter;
        let search_line = if search_active {
            Line::from(vec![
                Span::styled(
                    " / ",
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{}▌", self.filter),
                    Style::default().fg(Color::White),
                ),
            ])
        } else if !self.filter.is_empty() {
            Line::from(vec![
                Span::styled(" / ", Style::default().fg(ACCENT)),
                Span::styled(self.filter.clone(), Style::default().fg(Color::White)),
                Span::styled(
                    format!(" ({}/{})", self.visible.len(), self.fields.len()),
                    Style::default().fg(TEXT_MUTED),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(" / ", Style::default().fg(TEXT_MUTED)),
                Span::styled("Search settings…", Style::default().fg(TEXT_MUTED)),
            ])
        };
        f.render_widget(
            Paragraph::new(search_line).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(if search_active {
                        ACCENT
                    } else {
                        BORDER_DIM
                    })),
            ),
            header_chunks[1],
        );

        // Main body: left category sidebar (on >= 76 cols) + right form & inspector.
        let body = chunks[1];
        let right_area = if body.width >= 76 {
            let split = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(24), Constraint::Min(40)])
                .split(body);
            self.render_sidebar(f, split[0]);
            split[1]
        } else {
            body
        };

        let right_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(6), Constraint::Length(5)])
            .split(right_area);

        self.render_fields_pane(f, right_chunks[0]);
        self.render_inspector(f, right_chunks[1]);

        if self.mode == Mode::EnumPopup {
            self.render_enum_popup(f, area);
        } else if self.mode == Mode::ColorPopup {
            self.render_color_popup(f, area);
        } else if self.mode == Mode::ListEdit {
            self.render_list_popup(f, area);
        } else if self.mode == Mode::MapEdit {
            self.render_map_popup(f, area);
        }

        // Modern keycap footer bar.
        let footer = if self.mode == Mode::Filter {
            Line::from(vec![
                keycap(" Type "),
                Span::styled(" filter  ", Style::default().fg(TEXT_MUTED)),
                keycap(" Enter/Esc "),
                Span::styled(" done", Style::default().fg(TEXT_MUTED)),
            ])
        } else if self.mode == Mode::Edit {
            Line::from(vec![
                keycap(" Enter "),
                Span::styled(" apply  ", Style::default().fg(TEXT_MUTED)),
                keycap(" Esc "),
                Span::styled(" cancel  ", Style::default().fg(TEXT_MUTED)),
                Span::styled(
                    format!("│  editing: {}▌", self.buffer),
                    Style::default().fg(Color::Cyan),
                ),
            ])
        } else {
            Line::from(vec![
                keycap(" ↑↓ "),
                Span::styled(" move ", Style::default().fg(TEXT_MUTED)),
                keycap(" ◄► "),
                Span::styled(" step ", Style::default().fg(TEXT_MUTED)),
                keycap(" Tab "),
                Span::styled(" section ", Style::default().fg(TEXT_MUTED)),
                keycap(" Enter "),
                Span::styled(" edit ", Style::default().fg(TEXT_MUTED)),
                keycap(" Space "),
                Span::styled(" toggle ", Style::default().fg(TEXT_MUTED)),
                keycap(" Ctrl+S "),
                Span::styled(" save ", Style::default().fg(TEXT_MUTED)),
                keycap(" r/R "),
                Span::styled(" reset ", Style::default().fg(TEXT_MUTED)),
                keycap(" q "),
                Span::styled(" quit", Style::default().fg(TEXT_MUTED)),
            ])
        };
        let status_line = Line::from(Span::styled(
            format!(" {}", self.status),
            Style::default().fg(if self.errors.is_empty() {
                TEXT_MUTED
            } else {
                Color::LightRed
            }),
        ));
        f.render_widget(Paragraph::new(vec![footer, status_line]), chunks[2]);
    }

    fn render_sidebar(&self, f: &mut ratatui::Frame, area: Rect) {
        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const BORDER_DIM: Color = Color::Rgb(68, 76, 88);
        const SEL_BG: Color = Color::Rgb(36, 43, 56);
        const TEXT_MUTED: Color = Color::Rgb(140, 148, 162);

        let active_cat = self.current_row();
        let mut items = Vec::with_capacity(self.cats.len());
        for (ci, cat) in self.cats.iter().enumerate() {
            let count = cat
                .fields
                .iter()
                .filter(|fi| self.filter.trim().is_empty() || self.visible.contains(fi))
                .count();
            let dirty = cat
                .fields
                .iter()
                .any(|&fi| self.fields.get(fi).is_some_and(|m| self.is_dirty(m.path)));
            let is_active = active_cat == Some(ci);
            let icon = category_icon(&cat.title);
            let bar = if is_active { "▎" } else { " " };
            let dot = if dirty { "●" } else { " " };
            let spans = vec![
                Span::styled(
                    bar,
                    Style::default().fg(if is_active { ACCENT } else { BORDER_DIM }),
                ),
                Span::styled(
                    format!(" {icon} "),
                    Style::default().fg(if is_active { ACCENT } else { TEXT_MUTED }),
                ),
                Span::styled(
                    format!("{:<12}", cat.title),
                    Style::default()
                        .fg(if is_active {
                            Color::White
                        } else if count == 0 {
                            BORDER_DIM
                        } else {
                            Color::Rgb(200, 206, 218)
                        })
                        .add_modifier(if is_active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    format!("{dot} {count:>2}"),
                    Style::default().fg(if dirty { Color::Yellow } else { TEXT_MUTED }),
                ),
            ];
            let mut item = ListItem::new(Line::from(spans));
            if is_active {
                item = item.style(Style::default().bg(SEL_BG));
            }
            items.push(item);
        }
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(BORDER_DIM))
            .title(Span::styled(
                " Categories ",
                Style::default().fg(TEXT_MUTED).add_modifier(Modifier::BOLD),
            ));
        f.render_widget(List::new(items).block(block), area);
    }

    #[allow(clippy::too_many_lines)]
    fn render_fields_pane(&mut self, f: &mut ratatui::Frame, area: Rect) {
        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const BORDER_DIM: Color = Color::Rgb(68, 76, 88);
        const SEL_BG: Color = Color::Rgb(36, 43, 56);
        const TEXT_MUTED: Color = Color::Rgb(140, 148, 162);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(BORDER_DIM))
            .padding(Padding::horizontal(1))
            .title(Span::styled(
                " Settings ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(area);
        f.render_widget(block, area);

        if self.visible.is_empty() {
            let msg = Paragraph::new("No matching settings — press Esc to clear filter.")
                .style(Style::default().fg(TEXT_MUTED));
            f.render_widget(msg, inner);
            return;
        }

        // Build flat visual lines: category section headers + rich inline widget rows.
        let mut items: Vec<ListItem<'static>> = Vec::new();
        let mut selected_visual_idx: usize = 0;

        for cat in &self.cats {
            let cat_fields: Vec<usize> = cat
                .fields
                .iter()
                .copied()
                .filter(|fi| self.filter.trim().is_empty() || self.visible.contains(fi))
                .collect();
            if cat_fields.is_empty() {
                continue;
            }
            let header = Line::from(vec![
                Span::styled(
                    format!(
                        "{} {} ",
                        category_icon(&cat.title),
                        cat.title.to_uppercase()
                    ),
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "─".repeat(inner.width.saturating_sub(cat.title.len() as u16 + 6) as usize),
                    Style::default().fg(Color::Rgb(50, 56, 68)),
                ),
            ]);
            items.push(ListItem::new(header));

            for fi in cat_fields {
                let field = &self.fields[fi];
                let (val, is_edit) = self.shown(field.path);
                let dirty = self.is_dirty(field.path);
                let err = self.errors.get(field.path);
                let sel_no = self.visible.iter().position(|v| *v == fi);
                let selected = sel_no.is_some_and(|s| s == self.sel);
                if selected {
                    selected_visual_idx = items.len();
                }

                let mut spans = vec![
                    Span::styled(
                        if selected { "▸ " } else { "  " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(
                        if dirty { "● " } else { "  " },
                        Style::default().fg(Color::Yellow),
                    ),
                    Span::styled(
                        format!("{:<22}", field.display_name),
                        Style::default()
                            .fg(if selected {
                                Color::White
                            } else {
                                Color::Rgb(210, 215, 224)
                            })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ];

                if self.mode == Mode::Edit && selected {
                    spans.push(Span::styled(
                        format!(" [ {}▌ ]", self.buffer),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ));
                } else if field.path == "keymap" {
                    let is_def = self.is_using_default("keymap");
                    let badge = if is_def {
                        " [ ⌨ default · edit shortcuts ▸ ] "
                    } else {
                        " [ ⌨ custom · edit shortcuts ▸ ] "
                    };
                    spans.push(Span::styled(
                        badge,
                        Style::default()
                            .fg(if is_def { ACCENT } else { Color::Cyan })
                            .add_modifier(Modifier::BOLD),
                    ));
                } else if field.path == "theme.dark" || field.path == "theme.light" {
                    let is_def = self.is_using_default(field.path);
                    spans.push(Span::styled(" [ ◈ ", Style::default().fg(ACCENT)));
                    spans.push(Span::styled(
                        val.clone(),
                        Style::default().fg(if is_edit { Color::Yellow } else { Color::White }),
                    ));
                    spans.push(Span::styled(" ▸ ]", Style::default().fg(TEXT_MUTED)));
                    if is_def {
                        spans.push(Span::styled("  default", Style::default().fg(TEXT_MUTED)));
                    }
                } else {
                    spans.extend(format_modern_control(&field.kind, &val, is_edit));
                    if self.is_using_default(field.path) {
                        spans.push(Span::styled("  default", Style::default().fg(TEXT_MUTED)));
                    }
                }

                if let Some(e) = err {
                    spans.push(Span::styled(
                        format!("  ✗ {e}"),
                        Style::default().fg(Color::LightRed),
                    ));
                }

                let mut item = ListItem::new(Line::from(spans));
                if selected {
                    item = item.style(Style::default().bg(SEL_BG));
                }
                items.push(item);
            }
        }

        let total_items = items.len();
        let mut state = ListState::default();
        state.select(Some(selected_visual_idx));
        // Keep viewport scroll centered around selection.
        let view_h = inner.height as usize;
        if view_h > 0 && selected_visual_idx >= self.scroll as usize + view_h {
            self.scroll = (selected_visual_idx + 1).saturating_sub(view_h) as u16;
        } else if selected_visual_idx < self.scroll as usize {
            self.scroll = selected_visual_idx as u16;
        }
        *state.offset_mut() = self.scroll as usize;

        f.render_stateful_widget(List::new(items), inner, &mut state);

        if total_items > view_h {
            let mut sb_state = ScrollbarState::new(total_items).position(selected_visual_idx);
            let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .thumb_style(Style::default().fg(ACCENT))
                .track_style(Style::default().fg(Color::Rgb(45, 50, 60)));
            f.render_stateful_widget(sb, area, &mut sb_state);
        }
    }

    fn render_inspector(&self, f: &mut ratatui::Frame, area: Rect) {
        const BORDER_DIM: Color = Color::Rgb(68, 76, 88);
        const TEXT_MUTED: Color = Color::Rgb(140, 148, 162);

        let lines = if let Some(field) = self.field_at_sel() {
            let constraint = if field.path == "keymap" {
                "keymap  (Enter to open interactive shortcut editor)".to_owned()
            } else if field.path == "theme.dark" || field.path == "theme.light" {
                "theme  (Enter to open theme picker with live preview)".to_owned()
            } else {
                match &field.kind {
                    FieldKind::Int {
                        min: Some(lo),
                        max: Some(hi),
                    } => format!("int  {lo}..={hi}"),
                    FieldKind::Float {
                        min: Some(lo),
                        max: Some(hi),
                    } => format!("float  {lo}..={hi}"),
                    FieldKind::Bool => "bool  (Space / ◄► to toggle)".to_owned(),
                    FieldKind::Enum { .. } => "enum  (Enter to choose)".to_owned(),
                    FieldKind::Color => "color  (named tint or #RRGGBB)".to_owned(),
                    FieldKind::Duration => "duration  (e.g. 530ms, 1s)".to_owned(),
                    FieldKind::StringList => "list  (Enter to edit items)".to_owned(),
                    FieldKind::StringMap => "map  (Enter to edit key=value pairs)".to_owned(),
                    _ => "text  (Enter to edit)".to_owned(),
                }
            };
            let mut out = vec![
                Line::from(vec![
                    Span::styled(
                        field.display_name,
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("  ({})", field.path),
                        Style::default().fg(Color::Cyan),
                    ),
                    Span::styled(
                        format!("  ·  {constraint}"),
                        Style::default().fg(TEXT_MUTED),
                    ),
                ]),
                Line::from(Span::styled(
                    field.description,
                    Style::default().fg(Color::Rgb(190, 196, 208)),
                )),
            ];
            if let Some(err) = self.errors.get(field.path) {
                out.push(Line::from(Span::styled(
                    format!("✗ {err}"),
                    Style::default()
                        .fg(Color::LightRed)
                        .add_modifier(Modifier::BOLD),
                )));
            }
            out
        } else {
            vec![Line::from(Span::styled(
                "Select a setting to view details.",
                Style::default().fg(TEXT_MUTED),
            ))]
        };

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(BORDER_DIM))
            .padding(Padding::horizontal(1))
            .title(Span::styled(" Details ", Style::default().fg(TEXT_MUTED)));
        f.render_widget(
            Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
            area,
        );
    }

    fn render_enum_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const SEL_BG: Color = Color::Rgb(36, 43, 56);

        let cur_val = self
            .field_at_sel()
            .map(|m| self.shown(m.path).0)
            .unwrap_or_default();
        let opts = self.enum_options();
        let items: Vec<ListItem> = opts
            .into_iter()
            .enumerate()
            .map(|(i, o)| {
                let active = o == cur_val;
                let selected = i == self.popup_sel;
                let line = Line::from(vec![
                    Span::styled(
                        if active { " ✓ " } else { "   " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(
                        o,
                        Style::default()
                            .fg(if selected {
                                Color::White
                            } else {
                                Color::Rgb(200, 206, 218)
                            })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ]);
                ListItem::new(line)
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
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " Select option (Enter · Esc) ",
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(ACCENT)),
                )
                .highlight_style(Style::default().bg(SEL_BG)),
            popup,
            &mut state,
        );
    }

    fn render_color_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const SEL_BG: Color = Color::Rgb(36, 43, 56);

        let mut names = self.color_options();
        let custom_idx = names.len();
        names.push("custom hex…".to_owned());
        let items: Vec<ListItem> = names
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let swatch = parse_swatch_color(&n);
                if i == custom_idx && self.popup_sel == i {
                    let custom_swatch = parse_swatch_color(&self.buffer);
                    ListItem::new(Line::from(vec![
                        Span::styled(" ██ ", Style::default().fg(custom_swatch)),
                        Span::raw(format!("{n}  ")),
                        Span::styled(
                            format!("{}▌", self.buffer),
                            Style::default()
                                .fg(Color::Cyan)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled(" ██ ", Style::default().fg(swatch)),
                        Span::raw(n),
                    ]))
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel));
        let popup = centered(area, 48, (items.len() as u16 + 2).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " Color picker (Enter · Esc) ",
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(ACCENT)),
                )
                .highlight_style(Style::default().bg(SEL_BG)),
            popup,
            &mut state,
        );
    }

    fn render_list_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const SEL_BG: Color = Color::Rgb(36, 43, 56);

        let items: Vec<ListItem> = self
            .scratch
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if self.scratch_edit && i == self.popup_sel {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {i:>2} │ "), Style::default().fg(ACCENT)),
                        Span::styled(
                            format!("{}▌", self.buffer),
                            Style::default().fg(Color::Cyan),
                        ),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {i:>2} │ "), Style::default().fg(Color::DarkGray)),
                        Span::raw(s.clone()),
                    ]))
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
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " List — a add · d delete · Enter edit · Esc done ",
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(ACCENT)),
                )
                .highlight_style(Style::default().bg(SEL_BG)),
            popup,
            &mut state,
        );
    }

    fn render_map_popup(&self, f: &mut ratatui::Frame, area: Rect) {
        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const SEL_BG: Color = Color::Rgb(36, 43, 56);

        let items: Vec<ListItem> = self
            .scratch_map
            .iter()
            .enumerate()
            .map(|(i, (k, v))| {
                if self.scratch_edit && i == self.popup_sel {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {k} = "), Style::default().fg(ACCENT)),
                        Span::styled(
                            format!("{}▌", self.buffer),
                            Style::default().fg(Color::Cyan),
                        ),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {k}"), Style::default().fg(Color::Cyan)),
                        Span::styled(" = ", Style::default().fg(Color::DarkGray)),
                        Span::raw(v.clone()),
                    ]))
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel.min(items.len().saturating_sub(1))));
        let popup = centered(area, 68, (items.len() as u16 + 4).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " Map — a add · d delete · Enter edit · Esc done ",
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(ACCENT)),
                )
                .highlight_style(Style::default().bg(SEL_BG)),
            popup,
            &mut state,
        );
    }

    #[allow(clippy::too_many_lines)]
    fn render_theme_picker(&mut self, f: &mut ratatui::Frame) {
        const ACCENT: Color = Color::Rgb(74, 222, 128);
        const BORDER_DIM: Color = Color::Rgb(68, 76, 88);
        const SEL_BG: Color = Color::Rgb(36, 43, 56);
        const TEXT_MUTED: Color = Color::Rgb(140, 148, 162);

        let area = f.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(10),
                Constraint::Length(2),
            ])
            .split(area);

        let target_path = self.field_at_sel().map(|m| m.path).unwrap_or("theme");
        let active_theme = self.shown(target_path).0;
        let matches = self.theme_picker_matches();
        let total = H::theme_names().len();
        if !matches.is_empty() {
            self.theme_sel = self.theme_sel.min(matches.len() - 1);
        } else {
            self.theme_sel = 0;
        }

        // Header + live fuzzy search bar.
        let header_split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(28), Constraint::Length(36)])
            .split(chunks[0]);

        let title = Line::from(vec![
            Span::styled(
                " ◈ THEME PICKER ",
                Style::default()
                    .fg(Color::Rgb(15, 20, 24))
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {target_path}  "),
                Style::default().fg(Color::Cyan),
            ),
            Span::styled(
                format!("({}/{total} themes)", matches.len()),
                Style::default().fg(TEXT_MUTED),
            ),
        ]);
        f.render_widget(
            Paragraph::new(title).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(BORDER_DIM)),
            ),
            header_split[0],
        );

        let search_line = Line::from(vec![
            Span::styled(
                " / ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            if self.theme_query.is_empty() {
                Span::styled(
                    "Type to fuzzy-search themes…▌",
                    Style::default().fg(TEXT_MUTED),
                )
            } else {
                Span::styled(
                    format!("{}▌", self.theme_query),
                    Style::default().fg(Color::White),
                )
            },
        ]);
        f.render_widget(
            Paragraph::new(search_line).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(ACCENT)),
            ),
            header_split[1],
        );

        // Main split: left theme list + right live taste preview.
        let body_split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(34), Constraint::Min(38)])
            .split(chunks[1]);

        let list_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(BORDER_DIM))
            .title(Span::styled(
                " Themes ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ));
        let list_inner = list_block.inner(body_split[0]);
        f.render_widget(list_block, body_split[0]);

        let list_items: Vec<ListItem> = matches
            .iter()
            .enumerate()
            .map(|(i, &name)| {
                let is_active = name.eq_ignore_ascii_case(&active_theme);
                let is_sel = i == self.theme_sel;
                let line = Line::from(vec![
                    Span::styled(
                        if is_sel { "▸ " } else { "  " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(
                        if is_active { "✓ " } else { "  " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(
                        name,
                        Style::default()
                            .fg(if is_sel {
                                Color::White
                            } else {
                                Color::Rgb(200, 206, 218)
                            })
                            .add_modifier(if is_sel {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ]);
                let mut item = ListItem::new(line);
                if is_sel {
                    item = item.style(Style::default().bg(SEL_BG));
                }
                item
            })
            .collect();

        let view_h = list_inner.height as usize;
        if view_h > 0 {
            if self.theme_sel >= self.theme_scroll + view_h {
                self.theme_scroll = self.theme_sel + 1 - view_h;
            } else if self.theme_sel < self.theme_scroll {
                self.theme_scroll = self.theme_sel;
            }
        }
        let mut state = ListState::default();
        if !list_items.is_empty() {
            state.select(Some(self.theme_sel));
            *state.offset_mut() = self.theme_scroll;
        }
        f.render_stateful_widget(List::new(list_items), list_inner, &mut state);
        if matches.len() > view_h {
            let mut sb_state = ScrollbarState::new(matches.len()).position(self.theme_sel);
            f.render_stateful_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .thumb_style(Style::default().fg(ACCENT))
                    .track_style(Style::default().fg(Color::Rgb(45, 50, 60))),
                body_split[0],
                &mut sb_state,
            );
        }

        // Right column: Live Theme Preview ("Taste").
        let preview_name = matches.get(self.theme_sel).copied();
        let preview_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(ACCENT))
            .padding(Padding::uniform(1))
            .title(Span::styled(
                format!(" Preview: {} ", preview_name.unwrap_or("none")),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ));
        let preview_inner = preview_block.inner(body_split[1]);
        f.render_widget(preview_block, body_split[1]);

        if let Some(name) = preview_name {
            let theme = H::theme_preview(name);
            let bg = to_tui_color(theme.background);
            let fg = to_tui_color(theme.foreground);
            let sel_bg = to_tui_color(theme.selection_background);
            let sel_fg = to_tui_color(theme.selection_foreground);
            let cur_bg = to_tui_color(theme.cursor_background);
            let cur_fg = to_tui_color(theme.cursor_foreground);
            let n = &theme.normal;
            let b = &theme.bright;

            let c_blk = to_tui_color(n[0]);
            let c_red = to_tui_color(n[1]);
            let c_grn = to_tui_color(n[2]);
            let c_yel = to_tui_color(n[3]);
            let c_blu = to_tui_color(n[4]);
            let c_mag = to_tui_color(n[5]);
            let c_cyn = to_tui_color(n[6]);
            let c_wht = to_tui_color(n[7]);

            let b_blk = to_tui_color(b[0]);
            let b_red = to_tui_color(b[1]);
            let b_grn = to_tui_color(b[2]);
            let b_yel = to_tui_color(b[3]);
            let b_blu = to_tui_color(b[4]);
            let b_mag = to_tui_color(b[5]);
            let b_cyn = to_tui_color(b[6]);
            let b_wht = to_tui_color(b[7]);

            let base = Style::default().bg(bg).fg(fg);
            let preview_lines = vec![
                Line::from(vec![
                    Span::styled(
                        "~/projects/navix ",
                        Style::default()
                            .bg(bg)
                            .fg(c_blu)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("main ", Style::default().bg(bg).fg(c_mag)),
                    Span::styled("✓ ", Style::default().bg(bg).fg(c_grn)),
                ]),
                Line::from(vec![
                    Span::styled(
                        "❯ ",
                        Style::default()
                            .bg(bg)
                            .fg(b_grn)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("cargo ", Style::default().bg(bg).fg(c_cyn)),
                    Span::styled("test ", Style::default().bg(bg).fg(fg)),
                    Span::styled("--release", Style::default().bg(sel_bg).fg(sel_fg)),
                    Span::styled(" ", Style::default().bg(bg).fg(fg)),
                    Span::styled(" ", Style::default().bg(cur_bg).fg(cur_fg)),
                ]),
                Line::from(Span::styled("", base)),
                Line::from(vec![
                    Span::styled(
                        "   Compiling ",
                        Style::default()
                            .bg(bg)
                            .fg(c_grn)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("navix v1.0.0", base),
                ]),
                Line::from(vec![
                    Span::styled(
                        "     warning ",
                        Style::default()
                            .bg(bg)
                            .fg(c_yel)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("unused variable `tmp`", base),
                ]),
                Line::from(vec![
                    Span::styled(
                        "       error ",
                        Style::default()
                            .bg(bg)
                            .fg(c_red)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("example error highlight", base),
                ]),
                Line::from(vec![
                    Span::styled(
                        "+ pub fn render_frame() ",
                        Style::default().bg(bg).fg(b_grn),
                    ),
                    Span::styled("// added", Style::default().bg(bg).fg(b_blk)),
                ]),
                Line::from(Span::styled(
                    "- pub fn old_render()",
                    Style::default().bg(bg).fg(b_red),
                )),
                Line::from(Span::styled("", base)),
                Line::from(vec![
                    Span::styled("Normal  ", Style::default().bg(bg).fg(b_blk)),
                    Span::styled("███ ", Style::default().bg(bg).fg(c_blk)),
                    Span::styled("███ ", Style::default().bg(bg).fg(c_red)),
                    Span::styled("███ ", Style::default().bg(bg).fg(c_grn)),
                    Span::styled("███ ", Style::default().bg(bg).fg(c_yel)),
                    Span::styled("███ ", Style::default().bg(bg).fg(c_blu)),
                    Span::styled("███ ", Style::default().bg(bg).fg(c_mag)),
                    Span::styled("███ ", Style::default().bg(bg).fg(c_cyn)),
                    Span::styled("███", Style::default().bg(bg).fg(c_wht)),
                ]),
                Line::from(vec![
                    Span::styled("Bright  ", Style::default().bg(bg).fg(b_blk)),
                    Span::styled("███ ", Style::default().bg(bg).fg(b_blk)),
                    Span::styled("███ ", Style::default().bg(bg).fg(b_red)),
                    Span::styled("███ ", Style::default().bg(bg).fg(b_grn)),
                    Span::styled("███ ", Style::default().bg(bg).fg(b_yel)),
                    Span::styled("███ ", Style::default().bg(bg).fg(b_blu)),
                    Span::styled("███ ", Style::default().bg(bg).fg(b_mag)),
                    Span::styled("███ ", Style::default().bg(bg).fg(b_cyn)),
                    Span::styled("███", Style::default().bg(bg).fg(b_wht)),
                ]),
            ];
            f.render_widget(Paragraph::new(preview_lines).style(base), preview_inner);
        }

        // Footer keycaps.
        let footer = Line::from(vec![
            keycap(" Type "),
            Span::styled(" fuzzy search ", Style::default().fg(TEXT_MUTED)),
            keycap(" ↑↓ "),
            Span::styled(" move ", Style::default().fg(TEXT_MUTED)),
            keycap(" PgUp/Dn "),
            Span::styled(" jump ", Style::default().fg(TEXT_MUTED)),
            keycap(" Ctrl+U "),
            Span::styled(" clear ", Style::default().fg(TEXT_MUTED)),
            keycap(" Enter "),
            Span::styled(" apply theme ", Style::default().fg(TEXT_MUTED)),
            keycap(" Esc "),
            Span::styled(" back", Style::default().fg(TEXT_MUTED)),
        ]);
        f.render_widget(Paragraph::new(footer), chunks[2]);
    }
}

fn to_tui_color(c: [u8; 3]) -> Color {
    Color::Rgb(c[0], c[1], c[2])
}

pub(crate) fn fuzzy_rank_themes<H: Host>(query: &str) -> Vec<&'static str> {
    let q = query.trim().to_ascii_lowercase();
    let all = H::theme_names();
    if q.is_empty() {
        return all.to_vec();
    }
    let mut scored: Vec<(i32, &'static str)> = all
        .iter()
        .filter_map(|&name| {
            let lower = name.to_ascii_lowercase();
            let score = if lower == q {
                1000
            } else if lower.starts_with(&q) {
                800 - lower.len() as i32
            } else if let Some(idx) = lower.find(&q) {
                600 - idx as i32 * 2 - lower.len() as i32
            } else {
                // Subsequence fuzzy match.
                let mut qi = q.chars().peekable();
                let mut streak = 0i32;
                let mut bonus = 0i32;
                for ch in lower.chars() {
                    if qi.peek().copied() == Some(ch) {
                        qi.next();
                        streak += 1;
                        bonus += streak * 5;
                    } else {
                        streak = 0;
                    }
                }
                if qi.peek().is_none() {
                    200 + bonus - lower.len() as i32
                } else {
                    return None;
                }
            };
            Some((score, name))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    scored.into_iter().map(|(_, n)| n).collect()
}

fn keycap(label: &'static str) -> Span<'static> {
    Span::styled(
        label,
        Style::default()
            .fg(Color::White)
            .bg(Color::Rgb(50, 56, 70))
            .add_modifier(Modifier::BOLD),
    )
}

fn category_icon(title: &str) -> &'static str {
    match title {
        "Appearance" => "◐",
        "Window" => "▣",
        "Tabs" => "▤",
        "Panes" => "⊞",
        "Terminal" => "⌘",
        "Shell" => "▸",
        "Theme" => "◈",
        "Keymap" => "⌨",
        _ => "•",
    }
}

fn format_modern_control(kind: &FieldKind, val: &str, is_edit: bool) -> Vec<Span<'static>> {
    const ACCENT: Color = Color::Rgb(74, 222, 128);
    const TEXT_MUTED: Color = Color::Rgb(140, 148, 162);
    let val_color = if is_edit {
        ACCENT
    } else if val == "(unset)" {
        TEXT_MUTED
    } else {
        Color::White
    };

    match kind {
        FieldKind::Bool => {
            let on = val.eq_ignore_ascii_case("true");
            if on {
                vec![Span::styled(
                    " [ ● ON  ] ",
                    Style::default()
                        .fg(Color::Rgb(15, 20, 24))
                        .bg(ACCENT)
                        .add_modifier(Modifier::BOLD),
                )]
            } else {
                vec![Span::styled(
                    " [ OFF ○ ] ",
                    Style::default()
                        .fg(Color::Rgb(180, 186, 198))
                        .bg(Color::Rgb(50, 56, 68)),
                )]
            }
        },
        FieldKind::Int {
            min: Some(lo),
            max: Some(hi),
        } if *hi > *lo => {
            let cur = val.parse::<i128>().unwrap_or(*lo).clamp(*lo, *hi);
            let ratio = (cur - *lo) as f64 / (*hi - *lo) as f64;
            slider_spans(ratio, val, val_color)
        },
        FieldKind::Float {
            min: Some(lo),
            max: Some(hi),
        } if *hi > *lo => {
            let cur = val.parse::<f64>().unwrap_or(*lo).clamp(*lo, *hi);
            let ratio = (cur - *lo) / (*hi - *lo);
            slider_spans(ratio, val, val_color)
        },
        FieldKind::Enum { .. } => vec![
            Span::styled(" [ ▾ ", Style::default().fg(TEXT_MUTED)),
            Span::styled(val.to_owned(), Style::default().fg(val_color)),
            Span::styled(" ]", Style::default().fg(TEXT_MUTED)),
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
        _ => vec![
            Span::styled(" [ ", Style::default().fg(TEXT_MUTED)),
            Span::styled(val.to_owned(), Style::default().fg(val_color)),
            Span::styled(" ]", Style::default().fg(TEXT_MUTED)),
        ],
    }
}

fn slider_spans(ratio: f64, val: &str, val_color: Color) -> Vec<Span<'static>> {
    const WIDTH: usize = 12;
    const ACCENT: Color = Color::Rgb(74, 222, 128);
    let filled = ((ratio.clamp(0.0, 1.0)) * WIDTH as f64).round() as usize;
    let left = "━".repeat(filled.min(WIDTH));
    let right = "─".repeat(WIDTH.saturating_sub(filled));
    vec![
        Span::styled(format!(" {left}"), Style::default().fg(ACCENT)),
        Span::styled("●", Style::default().fg(Color::White)),
        Span::styled(right, Style::default().fg(Color::Rgb(68, 76, 88))),
        Span::styled(format!("  {val}"), Style::default().fg(val_color)),
    ]
}

fn parse_swatch_color(name: &str) -> Color {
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

fn is_legacy_default_path(path: &str, val: &str) -> bool {
    let v = val.trim();
    match path {
        "theme.dark" => v == "data/theme-dark.yaml",
        "theme.light" => v == "data/theme-light.yaml",
        "keymap" => v == "data/keymap.yaml",
        _ => false,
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
pub fn render_value(path: &str, stored: &str, editing: Option<(&str, &str)>) -> String {
    if let Some((edit_path, buf)) = editing
        && edit_path == path
    {
        return buf.to_owned();
    }
    stored.to_owned()
}

/// Banner shown at startup when the config file exists but cannot be parsed.
/// `None` means "no banner" (missing file is fine — defaults apply).
pub fn startup_status(conf_path: &str) -> Option<String> {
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
