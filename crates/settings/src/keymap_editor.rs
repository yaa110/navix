use crossterm::event::{KeyCode, KeyModifiers, ModifierKeyCode};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Clear, List, ListItem, ListState, Padding, Paragraph,
        Scrollbar, ScrollbarOrientation, ScrollbarState,
    },
};

use crate::{Host, KeymapData, palette::Palette};

/// Target currently being recorded in the keymap editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordTarget {
    /// Index into `KeymapEditor::data.entries`.
    Action(usize),
    /// The prefix key (`spec.prefix_key`).
    PrefixKey,
}

/// One selectable row in the keymap editor pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectableRow {
    Mode,
    PrefixKey,
    Entry(usize),
}

/// Outcome returned by [`KeymapEditor::handle_key`].
pub enum KeymapOutcome {
    /// Stay in the keymap editor.
    Stay,
    /// Persist `data` to `keymap.yaml` and update `spec.keymap` in `config.yaml`.
    Save,
    /// Exit back to the main settings screen.
    Close,
}

/// Interactive categorized keymap editor sub-page.
pub struct KeymapEditor {
    pub data: KeymapData,
    pub categories: Vec<String>,
    pub cat_idx: usize,
    pub query: String,
    pub searching: bool,
    pub sel: usize,
    pub scroll: usize,
    pub recording: Option<RecordTarget>,
    pub captured: Option<String>,
    pub held_modifier: Option<String>,
    pub status: String,
}

impl KeymapEditor {
    /// Creates a new editor from loaded [`KeymapData`].
    pub fn new(data: KeymapData) -> Self {
        let mut categories = vec!["All".to_owned()];
        for entry in &data.entries {
            if !categories.contains(&entry.category) {
                categories.push(entry.category.clone());
            }
        }
        Self {
            data,
            categories,
            cat_idx: 0,
            query: String::new(),
            searching: false,
            sel: 0,
            scroll: 0,
            recording: None,
            captured: None,
            held_modifier: None,
            status: "Enter record binding · u unbind · r reset · m mode · / search · Esc back"
                .to_owned(),
        }
    }

    /// Indices into `self.data.entries` matching the active category and query.
    pub fn filtered_indices(&self) -> Vec<usize> {
        let active_cat = self.categories.get(self.cat_idx).map(String::as_str);
        let q = self.query.trim().to_ascii_lowercase();
        self.data
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if let Some(cat) = active_cat
                    && cat != "All"
                    && e.category != cat
                {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                e.label.to_ascii_lowercase().contains(&q)
                    || e.action_id.to_ascii_lowercase().contains(&q)
                    || e.category.to_ascii_lowercase().contains(&q)
                    || format_binding_plain(&e.binding)
                        .to_ascii_lowercase()
                        .contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn selectable_rows(&self) -> Vec<SelectableRow> {
        let filtered = self.filtered_indices();
        let mut rows = Vec::with_capacity(filtered.len() + 2);
        if self.query.trim().is_empty() {
            rows.push(SelectableRow::Mode);
            if self.data.mapping == "prefix" {
                rows.push(SelectableRow::PrefixKey);
            }
        }
        rows.extend(filtered.into_iter().map(SelectableRow::Entry));
        rows
    }

    fn toggle_mode<H: Host>(
        &mut self,
        conf_path: &str,
        keymap_path: Option<&str>,
    ) -> KeymapOutcome {
        let next = if self.data.mapping == "prefix" {
            "direct"
        } else {
            "prefix"
        };
        let reloaded = H::load_keymap(conf_path, keymap_path, Some(next));
        self.data = reloaded;
        self.status = format!("Switched keymap mode to \"{next}\" — saving…");
        KeymapOutcome::Save
    }

    /// Handles a key event while in the keymap editor.
    pub fn handle_key<H: Host>(
        &mut self,
        code: KeyCode,
        mods: KeyModifiers,
        conf_path: &str,
        keymap_path: Option<&str>,
    ) -> KeymapOutcome {
        if let Some(target) = self.recording {
            return self.handle_record_key(target, code, mods);
        }

        if self.searching {
            match code {
                KeyCode::Esc => {
                    self.searching = false;
                    self.query.clear();
                    self.sel = 0;
                    self.scroll = 0;
                },
                KeyCode::Enter => {
                    self.searching = false;
                },
                KeyCode::Backspace => {
                    self.query.pop();
                    self.sel = 0;
                    self.scroll = 0;
                },
                KeyCode::Char(c) => {
                    self.query.push(c);
                    self.sel = 0;
                    self.scroll = 0;
                },
                _ => {},
            }
            return KeymapOutcome::Stay;
        }

        let rows = self.selectable_rows();
        let count = rows.len();
        let current_row = rows.get(self.sel).copied();

        match (code, mods) {
            (KeyCode::Esc, _) | (KeyCode::Char('q'), _) => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.sel = 0;
                    self.scroll = 0;
                    return KeymapOutcome::Stay;
                }
                return KeymapOutcome::Close;
            },
            (KeyCode::Char('/'), _) => {
                self.searching = true;
            },
            (KeyCode::Up, _) | (KeyCode::Char('k'), _) => {
                if count > 0 {
                    self.sel = if self.sel == 0 {
                        count - 1
                    } else {
                        self.sel - 1
                    };
                }
            },
            (KeyCode::Down, _) | (KeyCode::Char('j'), _) => {
                if count > 0 {
                    self.sel = (self.sel + 1) % count;
                }
            },
            (KeyCode::PageUp, _) => {
                self.sel = self.sel.saturating_sub(10);
            },
            (KeyCode::PageDown, _) => {
                if count > 0 {
                    self.sel = (self.sel + 10).min(count - 1);
                }
            },
            (KeyCode::Left, _)
            | (KeyCode::Right, _)
            | (KeyCode::Char('h'), _)
            | (KeyCode::Char('l'), _)
            | (KeyCode::Char(' '), _)
                if current_row == Some(SelectableRow::Mode) =>
            {
                return self.toggle_mode::<H>(conf_path, keymap_path);
            },
            (KeyCode::Tab, _) | (KeyCode::Right, _) | (KeyCode::Char('l'), _) => {
                if !self.categories.is_empty() {
                    self.cat_idx = (self.cat_idx + 1) % self.categories.len();
                    self.sel = 0;
                    self.scroll = 0;
                }
            },
            (KeyCode::BackTab, _) | (KeyCode::Left, _) | (KeyCode::Char('h'), _) => {
                if !self.categories.is_empty() {
                    self.cat_idx = if self.cat_idx == 0 {
                        self.categories.len() - 1
                    } else {
                        self.cat_idx - 1
                    };
                    self.sel = 0;
                    self.scroll = 0;
                }
            },
            (KeyCode::Enter, _) => match current_row {
                Some(SelectableRow::Mode) => {
                    return self.toggle_mode::<H>(conf_path, keymap_path);
                },
                Some(SelectableRow::PrefixKey) => {
                    self.recording = Some(RecordTarget::PrefixKey);
                    self.captured = None;
                    self.held_modifier = None;
                    self.status =
                        "Recording Prefix Key — press keys, then Enter to save".to_owned();
                },
                Some(SelectableRow::Entry(entry_idx)) => {
                    self.recording = Some(RecordTarget::Action(entry_idx));
                    self.captured = None;
                    self.held_modifier = None;
                    let label = self.data.entries[entry_idx].label.clone();
                    self.status = format!("Recording \"{label}\" — press keys, then Enter to save");
                },
                None => {},
            },
            (KeyCode::Char('u'), _) | (KeyCode::Delete, _) | (KeyCode::Backspace, _) => {
                if let Some(SelectableRow::Entry(entry_idx)) = current_row {
                    self.data.entries[entry_idx].binding.clear();
                    let label = self.data.entries[entry_idx].label.clone();
                    self.status = format!("Unbound \"{label}\" — saving…");
                    return KeymapOutcome::Save;
                }
            },
            (KeyCode::Char('r'), _) => match current_row {
                Some(SelectableRow::PrefixKey) => {
                    self.data.prefix_key = "Ctrl KeyB".to_owned();
                    self.status = "Reset Prefix Key to Ctrl+B — saving…".to_owned();
                    return KeymapOutcome::Save;
                },
                Some(SelectableRow::Entry(entry_idx)) => {
                    let def = self.data.entries[entry_idx].default_binding.clone();
                    self.data.entries[entry_idx].binding = def;
                    let label = self.data.entries[entry_idx].label.clone();
                    self.status = format!("Reset \"{label}\" to default — saving…");
                    return KeymapOutcome::Save;
                },
                _ => {},
            },
            (KeyCode::Char('m'), _) => {
                return self.toggle_mode::<H>(conf_path, keymap_path);
            },
            (KeyCode::Char('p'), _) => {
                self.recording = Some(RecordTarget::PrefixKey);
                self.captured = None;
                self.held_modifier = None;
                self.status = "Recording Prefix Key — press keys, then Enter to save".to_owned();
            },
            (KeyCode::Char('s'), m) if m.contains(KeyModifiers::CONTROL) => {
                return KeymapOutcome::Save;
            },
            _ => {},
        }
        KeymapOutcome::Stay
    }

    fn handle_record_key(
        &mut self,
        target: RecordTarget,
        code: KeyCode,
        mods: KeyModifiers,
    ) -> KeymapOutcome {
        match (code, mods) {
            (KeyCode::Esc, KeyModifiers::NONE) => {
                self.recording = None;
                self.captured = None;
                self.held_modifier = None;
                self.status = "Cancelled key recording".to_owned();
                KeymapOutcome::Stay
            },
            (KeyCode::Enter, KeyModifiers::NONE) => {
                self.held_modifier = None;
                if let Some(new_binding) = self.captured.take() {
                    match target {
                        RecordTarget::Action(idx) => {
                            if let Some(entry) = self.data.entries.get_mut(idx) {
                                entry.binding = new_binding.clone();
                                let pretty = format_binding_plain(&new_binding);
                                self.status = format!("Saved \"{}\" → {pretty}", entry.label);
                            }
                        },
                        RecordTarget::PrefixKey => {
                            self.data.prefix_key = new_binding.clone();
                            let pretty = format_binding_plain(&new_binding);
                            self.status = format!("Saved Prefix Key → {pretty}");
                        },
                    }
                    self.recording = None;
                    return KeymapOutcome::Save;
                }
                // Enter with nothing captured yet just closes the prompt.
                self.recording = None;
                self.status = "No key captured".to_owned();
                KeymapOutcome::Stay
            },
            (KeyCode::Backspace, KeyModifiers::NONE) if self.captured.is_none() => {
                if let RecordTarget::Action(idx) = target
                    && let Some(entry) = self.data.entries.get_mut(idx)
                {
                    entry.binding.clear();
                    self.status = format!("Cleared binding for \"{}\"", entry.label);
                    self.recording = None;
                    return KeymapOutcome::Save;
                }
                KeymapOutcome::Stay
            },
            (KeyCode::Modifier(m), _) => {
                let label = match m {
                    ModifierKeyCode::LeftSuper | ModifierKeyCode::RightSuper => {
                        if cfg!(target_os = "macos") {
                            "Cmd"
                        } else {
                            "Meta"
                        }
                    },
                    ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl => "Ctrl",
                    ModifierKeyCode::LeftAlt | ModifierKeyCode::RightAlt => "Alt",
                    ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift => "Shift",
                    ModifierKeyCode::LeftMeta | ModifierKeyCode::RightMeta => "Meta",
                    _ => return KeymapOutcome::Stay,
                };
                self.held_modifier = Some(label.to_owned());
                KeymapOutcome::Stay
            },
            _ => {
                if let Some(config_str) = crossterm_key_to_config(code, mods) {
                    self.held_modifier = None;
                    self.captured = Some(config_str);
                }
                KeymapOutcome::Stay
            },
        }
    }

    /// Renders the full-screen Keymap Editor UI using the default dark palette.
    pub fn render(&mut self, f: &mut Frame) {
        self.render_with_palette(f, &Palette::from_preview(&crate::ThemePreview::default()));
    }

    /// Renders the full-screen Keymap Editor UI using the supplied palette.
    #[allow(clippy::too_many_lines)]
    pub fn render_with_palette(&mut self, f: &mut Frame, p: &Palette) {
        let area = f.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(10),
                Constraint::Length(2),
            ])
            .split(area);

        // ── Header Bar ──────────────────────────────────────────────────────
        let header_split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(34), Constraint::Length(34)])
            .split(chunks[0]);

        let custom_count = self
            .data
            .entries
            .iter()
            .filter(|e| e.binding != e.default_binding)
            .count();

        let mut header_spans = vec![
            Span::styled(
                " ⌨ KEYMAP EDITOR ",
                Style::default()
                    .fg(p.accent_fg)
                    .bg(p.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  Mode: ", Style::default().fg(p.text_muted)),
            Span::styled(
                format!(" {} ", self.data.mapping),
                Style::default()
                    .fg(p.info_fg)
                    .bg(p.info)
                    .add_modifier(Modifier::BOLD),
            ),
        ];

        if self.data.mapping == "prefix" {
            header_spans.push(Span::styled(
                "  Prefix: ",
                Style::default().fg(p.text_muted),
            ));
            header_spans.extend(keycap_spans_with_palette(&self.data.prefix_key, p));
        }

        if custom_count > 0 {
            header_spans.push(Span::raw("  "));
            header_spans.push(Span::styled(
                format!(" ● {custom_count} custom "),
                Style::default()
                    .fg(p.warn_fg)
                    .bg(p.warn)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            header_spans.push(Span::styled("  ✓ default", Style::default().fg(p.accent)));
        }

        f.render_widget(
            Paragraph::new(Line::from(header_spans)).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(p.border)),
            ),
            header_split[0],
        );

        let search_line = if self.searching {
            Line::from(vec![
                Span::styled(
                    " / ",
                    Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{}▌", self.query), Style::default().fg(p.text)),
            ])
        } else if !self.query.is_empty() {
            Line::from(vec![
                Span::styled(" / ", Style::default().fg(p.accent)),
                Span::styled(self.query.clone(), Style::default().fg(p.text)),
            ])
        } else {
            Line::from(vec![
                Span::styled(" / ", Style::default().fg(p.text_muted)),
                Span::styled("Search shortcuts…", Style::default().fg(p.text_muted)),
            ])
        };
        f.render_widget(
            Paragraph::new(search_line).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(if self.searching {
                        p.accent
                    } else {
                        p.border
                    })),
            ),
            header_split[1],
        );

        // ── Body: Left Category Sidebar + Right Shortcuts List ──────────────
        let body = chunks[1];
        let right_area = if body.width >= 76 {
            let split = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(22), Constraint::Min(44)])
                .split(body);
            self.render_category_sidebar(f, split[0], p);
            split[1]
        } else {
            body
        };

        self.render_shortcuts_pane(f, right_area, p);

        // ── Recording Modal Overlay ─────────────────────────────────────────
        if let Some(target) = self.recording {
            self.render_record_modal(f, area, target, p);
        }

        // ── Footer ──────────────────────────────────────────────────────────
        let footer = if self.recording.is_some() {
            Line::from(vec![
                footer_keycap(" Any key ", p),
                Span::styled(" capture  ", Style::default().fg(p.text_muted)),
                footer_keycap(" Enter ", p),
                Span::styled(" save  ", Style::default().fg(p.text_muted)),
                footer_keycap(" Backspace ", p),
                Span::styled(" clear  ", Style::default().fg(p.text_muted)),
                footer_keycap(" Esc ", p),
                Span::styled(" cancel", Style::default().fg(p.text_muted)),
            ])
        } else if self.searching {
            Line::from(vec![
                footer_keycap(" Type ", p),
                Span::styled(" filter  ", Style::default().fg(p.text_muted)),
                footer_keycap(" Enter ", p),
                Span::styled(" keep  ", Style::default().fg(p.text_muted)),
                footer_keycap(" Esc ", p),
                Span::styled(" clear", Style::default().fg(p.text_muted)),
            ])
        } else {
            Line::from(vec![
                footer_keycap(" ↑↓ ", p),
                Span::styled(" move ", Style::default().fg(p.text_muted)),
                footer_keycap(" Tab ", p),
                Span::styled(" category ", Style::default().fg(p.text_muted)),
                footer_keycap(" Enter ", p),
                Span::styled(" edit ", Style::default().fg(p.text_muted)),
                footer_keycap(" u ", p),
                Span::styled(" unbind ", Style::default().fg(p.text_muted)),
                footer_keycap(" r ", p),
                Span::styled(" reset ", Style::default().fg(p.text_muted)),
                footer_keycap(" m ", p),
                Span::styled(" mode ", Style::default().fg(p.text_muted)),
                footer_keycap(" p ", p),
                Span::styled(" prefix ", Style::default().fg(p.text_muted)),
                footer_keycap(" Esc ", p),
                Span::styled(" back", Style::default().fg(p.text_muted)),
            ])
        };
        let status = Line::from(Span::styled(
            format!(" {}", self.status),
            Style::default().fg(p.text_muted),
        ));
        f.render_widget(Paragraph::new(vec![footer, status]), chunks[2]);
    }

    fn render_category_sidebar(&self, f: &mut Frame, area: Rect, p: &Palette) {
        let mut items = Vec::with_capacity(self.categories.len());
        for (i, cat) in self.categories.iter().enumerate() {
            let is_active = i == self.cat_idx;
            let count = if cat == "All" {
                self.data.entries.len()
            } else {
                self.data
                    .entries
                    .iter()
                    .filter(|e| e.category == *cat)
                    .count()
            };
            let has_custom =
                self.data.entries.iter().any(|e| {
                    (cat == "All" || e.category == *cat) && e.binding != e.default_binding
                });
            let icon = shortcut_category_icon(cat);
            let bar = if is_active { "▎" } else { " " };
            let dot = if has_custom { "●" } else { " " };
            let spans = vec![
                Span::styled(
                    bar,
                    Style::default().fg(if is_active { p.accent } else { p.border }),
                ),
                Span::styled(
                    format!(" {icon} "),
                    Style::default().fg(if is_active { p.accent } else { p.text_muted }),
                ),
                Span::styled(
                    format!("{cat:<11}"),
                    Style::default()
                        .fg(if is_active { p.text } else { p.text_secondary })
                        .add_modifier(if is_active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    format!("{dot}{count:>2}"),
                    Style::default().fg(if has_custom { p.warn } else { p.text_muted }),
                ),
            ];
            let mut item = ListItem::new(Line::from(spans));
            if is_active {
                item = item.style(Style::default().bg(p.sel_bg));
            }
            items.push(item);
        }

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(p.border))
            .title(Span::styled(
                " Categories ",
                Style::default()
                    .fg(p.text_muted)
                    .add_modifier(Modifier::BOLD),
            ));
        f.render_widget(List::new(items).block(block), area);
    }

    #[allow(clippy::too_many_lines)]
    fn render_shortcuts_pane(&mut self, f: &mut Frame, area: Rect, p: &Palette) {
        let rows = self.selectable_rows();
        let entry_count = rows
            .iter()
            .filter(|r| matches!(r, SelectableRow::Entry(_)))
            .count();
        if !rows.is_empty() {
            self.sel = self.sel.min(rows.len() - 1);
        } else {
            self.sel = 0;
        }

        let title_cat = self
            .categories
            .get(self.cat_idx)
            .map(String::as_str)
            .unwrap_or("All");
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(p.border))
            .padding(Padding::horizontal(1))
            .title(Span::styled(
                format!(" Shortcuts · {title_cat} ({entry_count}) "),
                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(area);
        f.render_widget(block, area);

        if rows.is_empty() {
            let msg = Paragraph::new("No matching shortcuts — press Esc to clear search.")
                .style(Style::default().fg(p.text_muted));
            f.render_widget(msg, inner);
            return;
        }

        let mut items: Vec<ListItem<'static>> = Vec::new();
        let mut selected_visual_idx = 0usize;
        let mut last_cat: Option<&str> = None;
        let mut mode_header_shown = false;

        for (pos, &row) in rows.iter().enumerate() {
            let selected = pos == self.sel;
            match row {
                SelectableRow::Mode => {
                    if !mode_header_shown {
                        mode_header_shown = true;
                        let header = Line::from(vec![
                            Span::styled(
                                "⌨ KEYMAP MODE ",
                                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                "─".repeat(inner.width.saturating_sub(16) as usize),
                                Style::default().fg(p.divider),
                            ),
                        ]);
                        items.push(ListItem::new(header));
                    }
                    if selected {
                        selected_visual_idx = items.len();
                    }
                    let is_direct = self.data.mapping != "prefix";
                    let active_style = Style::default()
                        .fg(p.accent_fg)
                        .bg(p.accent)
                        .add_modifier(Modifier::BOLD);
                    let inactive_style = Style::default().fg(p.pill_fg).bg(p.pill_bg);
                    let spans = vec![
                        Span::styled(
                            if selected { "▸ " } else { "  " },
                            Style::default().fg(p.accent),
                        ),
                        Span::raw("  "),
                        Span::styled(
                            format!("{:<26}", "Mapping Mode"),
                            Style::default()
                                .fg(if selected { p.text } else { p.text_secondary })
                                .add_modifier(if selected {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(
                            if is_direct {
                                " ● Direct "
                            } else {
                                " ○ Direct "
                            },
                            if is_direct {
                                active_style
                            } else {
                                inactive_style
                            },
                        ),
                        Span::raw("  "),
                        Span::styled(
                            if !is_direct {
                                " ● Prefix "
                            } else {
                                " ○ Prefix "
                            },
                            if !is_direct {
                                active_style
                            } else {
                                inactive_style
                            },
                        ),
                    ];
                    let mut item = ListItem::new(Line::from(spans));
                    if selected {
                        item = item.style(Style::default().bg(p.sel_bg));
                    }
                    items.push(item);
                },
                SelectableRow::PrefixKey => {
                    if selected {
                        selected_visual_idx = items.len();
                    }
                    let is_custom_prefix = self.data.prefix_key != "Ctrl KeyB";
                    let mut spans = vec![
                        Span::styled(
                            if selected { "▸ " } else { "  " },
                            Style::default().fg(p.accent),
                        ),
                        Span::styled(
                            if is_custom_prefix { "● " } else { "  " },
                            Style::default().fg(p.warn),
                        ),
                        Span::styled(
                            format!("{:<26}", "Prefix Bind Key"),
                            Style::default()
                                .fg(if selected { p.text } else { p.text_secondary })
                                .add_modifier(if selected {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                    ];
                    spans.extend(keycap_spans_with_palette(&self.data.prefix_key, p));
                    spans.push(Span::styled(
                        "  (Enter to change)",
                        Style::default().fg(p.text_muted),
                    ));
                    let mut item = ListItem::new(Line::from(spans));
                    if selected {
                        item = item.style(Style::default().bg(p.sel_bg));
                    }
                    items.push(item);
                },
                SelectableRow::Entry(entry_idx) => {
                    let entry = &self.data.entries[entry_idx];
                    if last_cat != Some(entry.category.as_str()) {
                        last_cat = Some(entry.category.as_str());
                        let icon = shortcut_category_icon(&entry.category);
                        let header = Line::from(vec![
                            Span::styled(
                                format!("{icon} {} ", entry.category.to_uppercase()),
                                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                "─".repeat(
                                    inner.width.saturating_sub(entry.category.len() as u16 + 6)
                                        as usize,
                                ),
                                Style::default().fg(p.divider),
                            ),
                        ]);
                        items.push(ListItem::new(header));
                    }

                    if selected {
                        selected_visual_idx = items.len();
                    }
                    let is_custom = entry.binding != entry.default_binding;
                    let has_conflict = !entry.binding.is_empty()
                        && self
                            .data
                            .entries
                            .iter()
                            .enumerate()
                            .any(|(j, other)| j != entry_idx && other.binding == entry.binding);

                    let mut spans = vec![
                        Span::styled(
                            if selected { "▸ " } else { "  " },
                            Style::default().fg(p.accent),
                        ),
                        Span::styled(
                            if is_custom { "● " } else { "  " },
                            Style::default().fg(p.warn),
                        ),
                        Span::styled(
                            format!("{:<26}", entry.label),
                            Style::default()
                                .fg(if selected { p.text } else { p.text_secondary })
                                .add_modifier(if selected {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                    ];

                    if entry.binding.is_empty() {
                        spans.push(Span::styled(
                            "unbound",
                            Style::default()
                                .fg(p.text_muted)
                                .add_modifier(Modifier::ITALIC),
                        ));
                    } else {
                        spans.extend(keycap_spans_with_palette(&entry.binding, p));
                    }

                    if has_conflict {
                        spans.push(Span::styled("  ⚠ conflict", Style::default().fg(p.warn)));
                    } else if is_custom {
                        spans.push(Span::styled("  custom", Style::default().fg(p.info)));
                    }

                    let mut item = ListItem::new(Line::from(spans));
                    if selected {
                        item = item.style(Style::default().bg(p.sel_bg));
                    }
                    items.push(item);
                },
            }
        }

        let total = items.len();
        let view_h = inner.height as usize;
        if view_h > 0 && selected_visual_idx >= self.scroll + view_h {
            self.scroll = (selected_visual_idx + 1).saturating_sub(view_h);
        } else if selected_visual_idx < self.scroll {
            self.scroll = selected_visual_idx;
        }

        let mut state = ListState::default();
        state.select(Some(selected_visual_idx));
        *state.offset_mut() = self.scroll;
        f.render_stateful_widget(List::new(items), inner, &mut state);

        if total > view_h {
            let mut sb_state = ScrollbarState::new(total).position(selected_visual_idx);
            let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .thumb_style(Style::default().fg(p.accent))
                .track_style(Style::default().fg(p.track));
            f.render_stateful_widget(sb, area, &mut sb_state);
        }
    }

    fn render_record_modal(&self, f: &mut Frame, area: Rect, target: RecordTarget, p: &Palette) {
        let (title_name, current_binding, default_binding, exclude_idx) = match target {
            RecordTarget::Action(idx) => {
                let e = &self.data.entries[idx];
                (
                    e.label.as_str(),
                    e.binding.as_str(),
                    e.default_binding.as_str(),
                    Some(idx),
                )
            },
            RecordTarget::PrefixKey => (
                "Prefix Key",
                self.data.prefix_key.as_str(),
                "Ctrl KeyB",
                None,
            ),
        };

        let popup = centered(area, 58, 12);
        f.render_widget(Clear, popup);

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(p.accent))
            .style(Style::default().bg(p.modal_bg))
            .padding(Padding::new(2, 2, 1, 1))
            .title(Span::styled(
                format!(" ⌨ Record Keybinding · {title_name} "),
                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(popup);
        f.render_widget(block, popup);

        let mut lines = Vec::new();

        // Current & default info line.
        let mut info = vec![Span::styled("Current: ", Style::default().fg(p.text_muted))];
        if current_binding.is_empty() {
            info.push(Span::styled("unbound", Style::default().fg(p.text_muted)));
        } else {
            info.extend(keycap_spans_with_palette(current_binding, p));
        }
        if !default_binding.is_empty() && default_binding != current_binding {
            info.push(Span::styled(
                "   Default: ",
                Style::default().fg(p.text_muted),
            ));
            info.push(Span::styled(
                format_binding_plain(default_binding),
                Style::default().fg(p.text_muted),
            ));
        }
        lines.push(Line::from(info));
        lines.push(Line::from(""));

        // Captured keycap preview.
        if let Some(captured) = &self.captured {
            let mut cap_spans = vec![Span::styled(
                "New:     ",
                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
            )];
            cap_spans.extend(keycap_spans_with_palette(captured, p));
            lines.push(Line::from(cap_spans));

            // Check conflict.
            let conflict = exclude_idx.and_then(|ex| {
                self.data
                    .entries
                    .iter()
                    .enumerate()
                    .find(|(i, e)| *i != ex && e.binding == *captured)
                    .map(|(_, e)| e.label.as_str())
            });
            if let Some(other) = conflict {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!("⚠ Already bound to \"{other}\" — Enter to assign anyway"),
                    Style::default().fg(p.warn),
                )));
            } else {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "Press Enter to save, another key to replace, or Esc to cancel.",
                    Style::default().fg(p.accent),
                )));
            }
        } else if let Some(held) = &self.held_modifier {
            let mut spans = vec![Span::styled(
                "Held:    ",
                Style::default().fg(p.info).add_modifier(Modifier::BOLD),
            )];
            spans.extend(keycap_spans_with_palette(held, p));
            spans.push(Span::styled(
                "  +  press a key…",
                Style::default().fg(p.text_muted),
            ));
            lines.push(Line::from(spans));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "Press Backspace to unbind · Esc to cancel",
                Style::default().fg(p.text_muted),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                "  ● Listening… press any key combination",
                Style::default().fg(p.info).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "Press Backspace to unbind · Esc to cancel",
                Style::default().fg(p.text_muted),
            )));
        }

        f.render_widget(Paragraph::new(lines), inner);
    }
}

/// Converts a `crossterm` key event into `keymap.yaml` config syntax
/// (e.g. `"Ctrl Shift KeyT"`, `"Alt ArrowLeft"`, `"Cmd Comma"`).
pub fn crossterm_key_to_config(code: KeyCode, mods: KeyModifiers) -> Option<String> {
    let mut ctrl = mods.contains(KeyModifiers::CONTROL);
    let mut alt = mods.contains(KeyModifiers::ALT);
    let mut shift = mods.contains(KeyModifiers::SHIFT);
    let mut meta = mods.contains(KeyModifiers::SUPER) || mods.contains(KeyModifiers::META);

    let key_token: String = match code {
        KeyCode::Char(c) => match c {
            'a'..='z' => format!("Key{}", c.to_ascii_uppercase()),
            'A'..='Z' => {
                shift = true;
                format!("Key{c}")
            },
            '0'..='9' => format!("Digit{c}"),
            ' ' => "Space".to_owned(),
            ',' => "Comma".to_owned(),
            '.' => "Period".to_owned(),
            '/' => "Slash".to_owned(),
            '\'' => "Quote".to_owned(),
            ';' => "Semicolon".to_owned(),
            '[' => "BracketLeft".to_owned(),
            ']' => "BracketRight".to_owned(),
            '\\' => "Backslash".to_owned(),
            '`' => "Backquote".to_owned(),
            '=' => "Equal".to_owned(),
            '-' => "Minus".to_owned(),
            '<' => {
                shift = true;
                "Comma".to_owned()
            },
            '>' => {
                shift = true;
                "Period".to_owned()
            },
            '?' => {
                shift = true;
                "Slash".to_owned()
            },
            '"' => {
                shift = true;
                "Quote".to_owned()
            },
            ':' => {
                shift = true;
                "Semicolon".to_owned()
            },
            '{' => {
                shift = true;
                "BracketLeft".to_owned()
            },
            '}' => {
                shift = true;
                "BracketRight".to_owned()
            },
            '|' => {
                shift = true;
                "Backslash".to_owned()
            },
            '~' => {
                shift = true;
                "Backquote".to_owned()
            },
            '+' => {
                shift = true;
                "Equal".to_owned()
            },
            '_' => {
                shift = true;
                "Minus".to_owned()
            },
            '!' => {
                shift = true;
                "Digit1".to_owned()
            },
            '@' => {
                shift = true;
                "Digit2".to_owned()
            },
            '#' => {
                shift = true;
                "Digit3".to_owned()
            },
            '$' => {
                shift = true;
                "Digit4".to_owned()
            },
            '%' => {
                shift = true;
                "Digit5".to_owned()
            },
            '^' => {
                shift = true;
                "Digit6".to_owned()
            },
            '&' => {
                shift = true;
                "Digit7".to_owned()
            },
            '*' => {
                shift = true;
                "Digit8".to_owned()
            },
            '(' => {
                shift = true;
                "Digit9".to_owned()
            },
            ')' => {
                shift = true;
                "Digit0".to_owned()
            },
            _ => return None,
        },
        KeyCode::Left => "ArrowLeft".to_owned(),
        KeyCode::Right => "ArrowRight".to_owned(),
        KeyCode::Up => "ArrowUp".to_owned(),
        KeyCode::Down => "ArrowDown".to_owned(),
        KeyCode::Home => "Home".to_owned(),
        KeyCode::End => "End".to_owned(),
        KeyCode::PageUp => "PageUp".to_owned(),
        KeyCode::PageDown => "PageDown".to_owned(),
        KeyCode::Tab => "Tab".to_owned(),
        KeyCode::BackTab => {
            shift = true;
            "Tab".to_owned()
        },
        KeyCode::Backspace => "Backspace".to_owned(),
        KeyCode::Delete => "Delete".to_owned(),
        KeyCode::Insert => "Insert".to_owned(),
        KeyCode::Enter => "Enter".to_owned(),
        KeyCode::Esc => "Escape".to_owned(),
        KeyCode::F(n) if (1..=12).contains(&n) => format!("F{n}"),
        _ => return None,
    };

    // Suppress unused_mut when platform doesn't reassign.
    let _ = (&mut ctrl, &mut alt, &mut meta);

    let mut parts = Vec::with_capacity(5);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if meta {
        parts.push(if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Meta"
        });
    }
    parts.push(key_token.as_str());
    Some(parts.join(" "))
}

/// Formats a config-syntax binding (e.g. `"Ctrl Shift KeyT"`) into styled keycap spans
/// using the default dark palette.
pub fn keycap_spans(binding: &str) -> Vec<Span<'static>> {
    keycap_spans_with_palette(
        binding,
        &Palette::from_preview(&crate::ThemePreview::default()),
    )
}

/// Formats a config-syntax binding (e.g. `"Ctrl Shift KeyT"`) into styled keycap spans.
pub fn keycap_spans_with_palette(binding: &str, p: &Palette) -> Vec<Span<'static>> {
    let tokens: Vec<&str> = binding.split_whitespace().collect();
    if tokens.is_empty() {
        return vec![Span::styled("unbound", Style::default().fg(p.text_muted))];
    }
    let mut out = Vec::with_capacity(tokens.len() * 2);
    for (i, tok) in tokens.iter().enumerate() {
        if i > 0 {
            out.push(Span::styled(" + ", Style::default().fg(p.text_muted)));
        }
        let label = pretty_token(tok);
        out.push(Span::styled(
            format!(" {label} "),
            Style::default()
                .fg(p.keycap_fg)
                .bg(p.keycap_bg)
                .add_modifier(Modifier::BOLD),
        ));
    }
    out
}

/// Plain text formatting of a config-syntax binding (e.g. `"Ctrl+Shift+T"`).
pub fn format_binding_plain(binding: &str) -> String {
    binding
        .split_whitespace()
        .map(pretty_token)
        .collect::<Vec<_>>()
        .join("+")
}

fn pretty_token(tok: &str) -> String {
    if let Some(rest) = tok.strip_prefix("Key") {
        return rest.to_owned();
    }
    if let Some(rest) = tok.strip_prefix("Digit") {
        return rest.to_owned();
    }
    match tok {
        "ArrowLeft" => "←".to_owned(),
        "ArrowRight" => "→".to_owned(),
        "ArrowUp" => "↑".to_owned(),
        "ArrowDown" => "↓".to_owned(),
        "Backquote" => "`".to_owned(),
        "BracketLeft" => "[".to_owned(),
        "BracketRight" => "]".to_owned(),
        "Backslash" => "\\".to_owned(),
        "Minus" => "-".to_owned(),
        "Equal" => "=".to_owned(),
        "Comma" => ",".to_owned(),
        "Period" => ".".to_owned(),
        "Slash" => "/".to_owned(),
        "Semicolon" => ";".to_owned(),
        "Quote" => "'".to_owned(),
        "Escape" => "Esc".to_owned(),
        "PageUp" => "PgUp".to_owned(),
        "PageDown" => "PgDn".to_owned(),
        "Space" => "Space".to_owned(),
        other => other.to_owned(),
    }
}

fn shortcut_category_icon(cat: &str) -> &'static str {
    match cat {
        "All" => "✦",
        "Tabs" => "◫",
        "Panes" => "⊞",
        "Selection" => "▤",
        "Scrolling" => "⇅",
        "Terminal" => "❯",
        "Window" => "▢",
        "Application" => "⚙",
        _ => "·",
    }
}

fn footer_keycap(label: &'static str, p: &Palette) -> Span<'static> {
    Span::styled(
        label,
        Style::default()
            .fg(p.keycap_fg)
            .bg(p.keycap_bg)
            .add_modifier(Modifier::BOLD),
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_prefix_mode_does_not_repeat_prefix_key_on_entry_rows() {
        use ratatui::{Terminal, backend::TestBackend};

        use crate::KeymapEntry;

        let data = KeymapData {
            mapping: "prefix".to_owned(),
            inherit: true,
            prefix_key: "Ctrl KeyB".to_owned(),
            file_path: String::new(),
            entries: vec![KeymapEntry {
                action_id: "quit".to_owned(),
                label: "Quit".to_owned(),
                category: "Application".to_owned(),
                category_rank: 6,
                binding: "KeyQ".to_owned(),
                default_binding: "KeyQ".to_owned(),
            }],
        };

        let mut editor = KeymapEditor::new(data);
        let backend = TestBackend::new(100, 24);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| editor.render(f)).unwrap();

        let buf = terminal.backend().buffer();
        let quit_row = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .find(|line| line.contains("Quit"))
            .expect("Quit row should be rendered");

        assert!(
            quit_row.contains(" Q "),
            "Quit row should display its binding keycap: {quit_row:?}"
        );
        assert!(
            !quit_row.contains("Ctrl"),
            "Quit row must not repeat the prefix key: {quit_row:?}"
        );
    }

    #[test]
    fn test_crossterm_key_to_config_conversion() {
        assert_eq!(
            crossterm_key_to_config(
                KeyCode::Char('t'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT
            ),
            Some("Ctrl Shift KeyT".to_owned())
        );
        assert_eq!(
            crossterm_key_to_config(KeyCode::Left, KeyModifiers::ALT),
            Some("Alt ArrowLeft".to_owned())
        );
        assert_eq!(
            crossterm_key_to_config(KeyCode::Char('?'), KeyModifiers::NONE),
            Some("Shift Slash".to_owned())
        );
        assert_eq!(
            crossterm_key_to_config(KeyCode::F(5), KeyModifiers::CONTROL),
            Some("Ctrl F5".to_owned())
        );
    }
}
