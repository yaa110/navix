use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Clear, List, ListItem, ListState, Padding, Paragraph,
        Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap,
    },
};

use crate::{
    format::{MountItem, centered, keycap, normalize_mount_guest},
    palette::Palette,
};

/// Active field inside the Add Folder Mount modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AddField {
    Host,
    Guest,
    Mode,
}

/// Modal state for adding a new folder mount.
#[derive(Clone, Debug)]
struct AddMountForm {
    host: String,
    guest: String,
    read_only: bool,
    focus: AddField,
    error: Option<String>,
}

impl Default for AddMountForm {
    fn default() -> Self {
        Self {
            host: String::new(),
            guest: "/mnt/".to_owned(),
            read_only: true,
            focus: AddField::Host,
            error: None,
        }
    }
}

/// Outcome returned by [`MountEditor::handle_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MountOutcome {
    /// Keep the Mounts Editor open.
    Stay,
    /// Save changes immediately to config while staying in the Mounts Editor.
    Save,
    /// Return to the main Settings screen (stages edits without saving config yet).
    Close,
}

/// Full-screen folder mounts manager sub-page (mirrors `KeymapEditor`).
///
/// Mounts are immutable once added: users delete an entry and add a new one.
/// Changes are staged back into Settings on close and only applied by the
/// terminal after the config file is saved.
pub(crate) struct MountEditor {
    initial: Vec<MountItem>,
    pub items: Vec<MountItem>,
    pub query: String,
    pub searching: bool,
    pub sel: usize,
    pub scroll: usize,
    adding: Option<AddMountForm>,
    pub status: String,
}

impl MountEditor {
    pub fn new(items: Vec<MountItem>) -> Self {
        Self {
            initial: items.clone(),
            items,
            query: String::new(),
            searching: false,
            sel: 0,
            scroll: 0,
            adding: None,
            status: "a add folder mount · d delete · / search · Ctrl+S save · Esc back".to_owned(),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.items != self.initial
    }

    pub fn mark_saved(&mut self, msg: impl Into<String>) {
        self.initial = self.items.clone();
        self.status = msg.into();
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        let q = self.query.trim().to_ascii_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                if q.is_empty() {
                    return true;
                }
                m.host.to_ascii_lowercase().contains(&q)
                    || m.guest.to_ascii_lowercase().contains(&q)
                    || m.mode.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn handle_key(&mut self, code: KeyCode, mods: KeyModifiers) -> MountOutcome {
        if self.adding.is_some() {
            self.handle_add_key(code, mods);
            return MountOutcome::Stay;
        }

        if self.searching {
            match (code, mods) {
                (KeyCode::Char('s'), m) if m.contains(KeyModifiers::CONTROL) => {
                    return MountOutcome::Save;
                },
                (KeyCode::Esc, _) => {
                    self.query.clear();
                    self.searching = false;
                    self.sel = 0;
                    self.status = "Search cleared".to_owned();
                },
                (KeyCode::Enter, _) => {
                    self.searching = false;
                },
                (KeyCode::Backspace, _) => {
                    self.query.pop();
                    self.sel = 0;
                },
                (KeyCode::Char(c), m) if !m.contains(KeyModifiers::CONTROL) => {
                    self.query.push(c);
                    self.sel = 0;
                },
                _ => {},
            }
            return MountOutcome::Stay;
        }

        let filtered = self.filtered_indices();
        let len = filtered.len();
        if len > 0 && self.sel >= len {
            self.sel = len - 1;
        }

        match (code, mods) {
            (KeyCode::Char('s'), m) if m.contains(KeyModifiers::CONTROL) => {
                return MountOutcome::Save;
            },
            (KeyCode::Esc, _) | (KeyCode::Char('q'), KeyModifiers::NONE) => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.sel = 0;
                    self.status = "Search cleared".to_owned();
                    return MountOutcome::Stay;
                }
                return MountOutcome::Close;
            },
            (KeyCode::Char('/'), _) => {
                self.searching = true;
            },
            (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::NONE) => {
                self.sel = self.sel.saturating_sub(1);
            },
            (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::NONE) => {
                if len > 0 {
                    self.sel = (self.sel + 1).min(len - 1);
                }
            },
            (KeyCode::Home, _) | (KeyCode::Char('g'), KeyModifiers::NONE) => {
                self.sel = 0;
            },
            (KeyCode::End, _) | (KeyCode::Char('G'), _) => {
                if len > 0 {
                    self.sel = len - 1;
                }
            },
            (KeyCode::Char('a'), KeyModifiers::NONE) => {
                self.adding = Some(AddMountForm::default());
                self.status = "Add a host folder mount — Tab switch field · Enter add · Esc cancel"
                    .to_owned();
            },
            (KeyCode::Char('d'), KeyModifiers::NONE)
            | (KeyCode::Delete, _)
            | (KeyCode::Backspace, _) => {
                if let Some(&idx) = filtered.get(self.sel) {
                    let removed = self.items.remove(idx);
                    let new_len = self.filtered_indices().len();
                    self.sel = self.sel.min(new_len.saturating_sub(1));
                    self.status = format!(
                        "Removed {} → {} — Ctrl+S to save",
                        removed.host, removed.guest
                    );
                }
            },
            _ => {},
        }
        MountOutcome::Stay
    }

    fn handle_add_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        let Some(form) = self.adding.as_mut() else {
            return;
        };
        match (code, mods) {
            (KeyCode::Esc, _) => {
                self.adding = None;
                self.status = "Cancelled adding mount".to_owned();
            },
            (KeyCode::Tab, _) | (KeyCode::Down, _) => {
                form.focus = match form.focus {
                    AddField::Host => AddField::Guest,
                    AddField::Guest => AddField::Mode,
                    AddField::Mode => AddField::Host,
                };
            },
            (KeyCode::BackTab, _) | (KeyCode::Up, _) => {
                form.focus = match form.focus {
                    AddField::Host => AddField::Mode,
                    AddField::Guest => AddField::Host,
                    AddField::Mode => AddField::Guest,
                };
            },
            (KeyCode::Left, _) | (KeyCode::Right, _) | (KeyCode::Char(' '), _)
                if form.focus == AddField::Mode =>
            {
                form.read_only = !form.read_only;
                form.error = None;
            },
            (KeyCode::Enter, _) => match form.focus {
                AddField::Host => {
                    form.focus = AddField::Guest;
                    form.error = None;
                },
                AddField::Guest => {
                    form.focus = AddField::Mode;
                    form.error = None;
                },
                AddField::Mode => {
                    let host = form.host.trim().to_owned();
                    let guest = form.guest.trim().to_owned();
                    let mode = if form.read_only { "ro" } else { "rw" }.to_owned();
                    match validate_new_mount(&host, &guest, &self.items) {
                        Err(msg) => form.error = Some(msg),
                        Ok(guest) => {
                            self.items.push(MountItem {
                                host: host.clone(),
                                guest: guest.clone(),
                                mode: mode.clone(),
                            });
                            self.adding = None;
                            self.query.clear();
                            self.sel = self.items.len().saturating_sub(1);
                            self.status =
                                format!("Added {host} → {guest} ({mode}) — Ctrl+S to save");
                        },
                    }
                },
            },
            (KeyCode::Backspace, _) => {
                form.error = None;
                match form.focus {
                    AddField::Host => {
                        form.host.pop();
                    },
                    AddField::Guest => {
                        form.guest.pop();
                    },
                    AddField::Mode => {},
                }
            },
            (KeyCode::Char(c), m) if !m.contains(KeyModifiers::CONTROL) => {
                form.error = None;
                match form.focus {
                    AddField::Host => form.host.push(c),
                    AddField::Guest => form.guest.push(c),
                    AddField::Mode if c == 'r' => {
                        form.read_only = true;
                    },
                    AddField::Mode if c == 'w' => {
                        form.read_only = false;
                    },
                    AddField::Mode => {},
                }
            },
            _ => {},
        }
    }

    pub fn render_with_palette(&mut self, f: &mut Frame, p: &Palette) {
        let area = f.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(10),
                Constraint::Length(3),
                Constraint::Length(2),
            ])
            .split(area);

        // ── Header Bar ──────────────────────────────────────────────────────
        let header_split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(36), Constraint::Length(32)])
            .split(chunks[0]);

        let count_label = match self.items.len() {
            0 => " 0 mounts ".to_owned(),
            1 => " 1 mount ".to_owned(),
            n => format!(" {n} mounts "),
        };
        let mut header_spans = vec![
            Span::styled(
                " ⬡ MOUNTS EDITOR ",
                Style::default()
                    .fg(p.accent_fg)
                    .bg(p.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                count_label,
                Style::default()
                    .fg(p.info_fg)
                    .bg(p.info)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if self.is_dirty() {
            header_spans.push(Span::raw("  "));
            header_spans.push(Span::styled(
                " ● modified — save config to apply ",
                Style::default()
                    .fg(p.warn_fg)
                    .bg(p.warn)
                    .add_modifier(Modifier::BOLD),
            ));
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
                Span::styled("Search mounts…", Style::default().fg(p.text_muted)),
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

        // ── Mounts List ─────────────────────────────────────────────────────
        self.render_mounts_list(f, chunks[1], p);

        // ── Info Bar ────────────────────────────────────────────────────────
        let note = Paragraph::new(Line::from(vec![
            Span::styled(
                " Note: ",
                Style::default().fg(p.info).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "Only folders can be mounted. To change a mount, delete it (d) and add a new one (a). Mounts are applied by Navix only when config is saved.",
                Style::default().fg(p.text_muted),
            ),
        ]))
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(p.border)),
        );
        f.render_widget(note, chunks[2]);

        // ── Add Mount Modal ─────────────────────────────────────────────────
        if let Some(form) = self.adding.as_ref() {
            render_add_modal(f, area, form, p);
        }

        // ── Footer ──────────────────────────────────────────────────────────
        let footer = if self.adding.is_some() {
            Line::from(vec![
                keycap(" Tab ", p),
                Span::styled(" next field  ", Style::default().fg(p.text_muted)),
                keycap(" Space ", p),
                Span::styled(" toggle ro/rw  ", Style::default().fg(p.text_muted)),
                keycap(" Enter ", p),
                Span::styled(" next / add  ", Style::default().fg(p.text_muted)),
                keycap(" Esc ", p),
                Span::styled(" cancel", Style::default().fg(p.text_muted)),
            ])
        } else if self.searching {
            Line::from(vec![
                keycap(" Type ", p),
                Span::styled(" filter  ", Style::default().fg(p.text_muted)),
                keycap(" Enter ", p),
                Span::styled(" keep  ", Style::default().fg(p.text_muted)),
                keycap(" Esc ", p),
                Span::styled(" clear", Style::default().fg(p.text_muted)),
            ])
        } else {
            Line::from(vec![
                keycap(" ↑↓ ", p),
                Span::styled(" move  ", Style::default().fg(p.text_muted)),
                keycap(" a ", p),
                Span::styled(" add mount  ", Style::default().fg(p.text_muted)),
                keycap(" d ", p),
                Span::styled(" delete  ", Style::default().fg(p.text_muted)),
                keycap(" / ", p),
                Span::styled(" search  ", Style::default().fg(p.text_muted)),
                keycap(" Ctrl+S ", p),
                Span::styled(" save  ", Style::default().fg(p.text_muted)),
                keycap(" Esc ", p),
                Span::styled(" back to settings", Style::default().fg(p.text_muted)),
            ])
        };
        let status = Line::from(Span::styled(
            format!(" {}", self.status),
            Style::default().fg(p.text_muted),
        ));
        f.render_widget(Paragraph::new(vec![footer, status]), chunks[3]);
    }

    fn render_mounts_list(&mut self, f: &mut Frame, area: Rect, p: &Palette) {
        let filtered = self.filtered_indices();
        let len = filtered.len();
        if len > 0 && self.sel >= len {
            self.sel = len - 1;
        }

        let block = Block::default()
            .title(Span::styled(
                " Host Folder → Linux VM Mounts ",
                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(p.border))
            .padding(Padding::horizontal(1));

        let inner = block.inner(area);
        f.render_widget(block, area);

        if filtered.is_empty() {
            let empty_msg = if self.items.is_empty() {
                "No folder mounts configured yet.\n\nPress 'a' to add a host folder mount (read-only by default)."
            } else {
                "No mounts match the current search filter."
            };
            f.render_widget(
                Paragraph::new(empty_msg)
                    .style(Style::default().fg(p.text_muted))
                    .wrap(Wrap { trim: false }),
                inner,
            );
            return;
        }

        let visible_rows = inner.height as usize;
        if visible_rows > 0 {
            if self.sel < self.scroll {
                self.scroll = self.sel;
            } else if self.sel >= self.scroll + visible_rows {
                self.scroll = self.sel + 1 - visible_rows;
            }
        }

        let list_items: Vec<ListItem> = filtered
            .iter()
            .enumerate()
            .map(|(row_idx, &item_idx)| {
                let m = &self.items[item_idx];
                let selected = row_idx == self.sel;
                let marker = if selected { "▶ " } else { "  " };
                let is_rw = m.mode.eq_ignore_ascii_case("rw");
                let badge = if is_rw {
                    Span::styled(
                        " RW ",
                        Style::default()
                            .fg(p.warn_fg)
                            .bg(p.warn)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::styled(
                        " RO ",
                        Style::default()
                            .fg(p.info_fg)
                            .bg(p.info)
                            .add_modifier(Modifier::BOLD),
                    )
                };
                let row_style = if selected {
                    Style::default()
                        .bg(p.sel_bg)
                        .fg(p.text)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(p.text)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(
                        marker,
                        Style::default().fg(if selected { p.accent } else { p.text_muted }),
                    ),
                    badge,
                    Span::raw("  "),
                    Span::styled(m.host.clone(), row_style),
                    Span::styled("  →  ", Style::default().fg(p.text_muted)),
                    Span::styled(
                        m.guest.clone(),
                        if selected {
                            row_style
                        } else {
                            Style::default().fg(p.info)
                        },
                    ),
                ]))
            })
            .collect();

        let mut state = ListState::default();
        state.select(Some(self.sel));
        *state.offset_mut() = self.scroll;
        f.render_stateful_widget(List::new(list_items), inner, &mut state);

        if filtered.len() > visible_rows {
            let mut sb = ScrollbarState::new(filtered.len()).position(self.sel);
            f.render_stateful_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight),
                inner,
                &mut sb,
            );
        }
    }
}

fn render_add_modal(f: &mut Frame, area: Rect, form: &AddMountForm, p: &Palette) {
    let popup = centered(area, 74, 14);
    f.render_widget(Clear, popup);

    let block = Block::default()
        .title(Span::styled(
            " Add Folder Mount ",
            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(p.accent))
        .padding(Padding::uniform(1));

    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let field_style = |active: bool| {
        if active {
            Style::default().fg(p.info).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(p.text)
        }
    };
    let label_style = |active: bool| {
        if active {
            Style::default().fg(p.accent).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(p.text_muted)
        }
    };

    let host_active = form.focus == AddField::Host;
    let guest_active = form.focus == AddField::Guest;
    let mode_active = form.focus == AddField::Mode;

    let host_val = if host_active {
        format!("{}▌", form.host)
    } else if form.host.is_empty() {
        "(e.g. ~/projects)".to_owned()
    } else {
        form.host.clone()
    };
    let guest_val = if guest_active {
        format!("{}▌", form.guest)
    } else if form.guest.is_empty() {
        "(e.g. /mnt/projects)".to_owned()
    } else {
        form.guest.clone()
    };

    let ro_pill = if form.read_only {
        Span::styled(
            " ● Read-Only (ro) ",
            Style::default()
                .fg(p.info_fg)
                .bg(p.info)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(" ○ Read-Only (ro) ", Style::default().fg(p.text_muted))
    };
    let rw_pill = if !form.read_only {
        Span::styled(
            " ● Read-Write (rw) ",
            Style::default()
                .fg(p.warn_fg)
                .bg(p.warn)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(" ○ Read-Write (rw) ", Style::default().fg(p.text_muted))
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled("Host folder path: ", label_style(host_active)),
            Span::styled(host_val, field_style(host_active)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("VM mount path:    ", label_style(guest_active)),
            Span::styled(guest_val, field_style(guest_active)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("Access mode:      ", label_style(mode_active)),
            ro_pill,
            Span::raw("  "),
            rw_pill,
        ]),
        Line::from(""),
    ];

    if let Some(err) = form.error.as_ref() {
        lines.push(Line::from(Span::styled(
            format!("Error: {err}"),
            Style::default().fg(p.error).add_modifier(Modifier::BOLD),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            "Tab / ↑↓ switch fields · Space toggles ro/rw · Enter confirms",
            Style::default().fg(p.text_muted),
        )));
    }

    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn validate_new_mount(host: &str, guest: &str, existing: &[MountItem]) -> Result<String, String> {
    if host.is_empty() {
        return Err("Host folder path cannot be empty.".to_owned());
    }
    if guest.is_empty() || !guest.starts_with('/') {
        return Err("VM mount path must be an absolute path (e.g. /mnt/code).".to_owned());
    }
    let Some(normalized) = normalize_mount_guest(guest) else {
        return Err(
            "VM mount path must be an absolute non-root path without '.' or '..' segments."
                .to_owned(),
        );
    };
    if existing
        .iter()
        .filter_map(|m| normalize_mount_guest(&m.guest))
        .any(|g| g == normalized)
    {
        return Err(format!(
            "VM path '{normalized}' is already mounted; delete it first before adding a new one."
        ));
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_editor_adds_deletes_validates_and_does_not_edit_inline() {
        let mut editor = MountEditor::new(Vec::new());
        assert!(!editor.is_dirty());

        // Press 'a' to open Add modal.
        assert_eq!(
            editor.handle_key(KeyCode::Char('a'), KeyModifiers::NONE),
            MountOutcome::Stay
        );
        for c in "~/code".chars() {
            editor.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        // Enter moves from Host -> Guest (prefilled with "/mnt/").
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        for c in "code".chars() {
            editor.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        // Enter moves from Guest -> Mode (default ro).
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        // Enter confirms add.
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);

        assert_eq!(editor.items.len(), 1);
        assert_eq!(editor.items[0].host, "~/code");
        assert_eq!(editor.items[0].guest, "/mnt/code");
        assert_eq!(editor.items[0].mode, "ro");
        assert!(editor.is_dirty());

        // Pressing Enter on existing mount does NOT open inline edit.
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert!(editor.adding.is_none());

        // Duplicate guest path is rejected until deleted.
        editor.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
        for c in "~/other".chars() {
            editor.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        for c in "code".chars() {
            editor.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        editor.handle_key(KeyCode::Char(' '), KeyModifiers::NONE); // toggle rw
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert!(editor.adding.is_some());
        assert!(editor.adding.as_ref().unwrap().error.is_some());
        editor.handle_key(KeyCode::Esc, KeyModifiers::NONE);

        // Delete with 'd', then Esc closes back to Settings.
        editor.handle_key(KeyCode::Char('d'), KeyModifiers::NONE);
        assert!(editor.items.is_empty());
        assert_eq!(
            editor.handle_key(KeyCode::Esc, KeyModifiers::NONE),
            MountOutcome::Close
        );
    }

    #[test]
    fn mount_editor_normalizes_guests_and_mode_shortcuts() {
        let existing = vec![MountItem {
            host: "~/code".to_owned(),
            guest: "/mnt/code".to_owned(),
            mode: "ro".to_owned(),
        }];
        assert!(validate_new_mount("~/other", "/mnt/code/", &existing).is_err());
        assert_eq!(
            validate_new_mount("~/other", "/mnt/new/", &existing).unwrap(),
            "/mnt/new"
        );
        assert!(validate_new_mount("~/other", "/mnt/../etc", &existing).is_err());
        assert!(validate_new_mount("~/other", "/", &existing).is_err());

        let mut editor = MountEditor::new(Vec::new());
        editor.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
        for c in "~/work".chars() {
            editor.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        for c in "work".chars() {
            editor.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        editor.handle_key(KeyCode::Char('r'), KeyModifiers::NONE);
        editor.handle_key(KeyCode::Char('w'), KeyModifiers::NONE);
        editor.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(editor.items.len(), 1);
        assert_eq!(editor.items[0].guest, "/mnt/work");
        assert_eq!(editor.items[0].mode, "rw");
    }
}
