use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, List, ListItem, ListState, Padding, Paragraph, Scrollbar,
        ScrollbarOrientation, ScrollbarState,
    },
};

use crate::{Host, format::keycap};

/// Renders the fullscreen Theme Picker sub-page with live fuzzy search and palette preview.
#[allow(clippy::too_many_lines)]
pub(crate) fn render_theme_picker<H: Host>(
    f: &mut Frame,
    target_path: &str,
    active_theme: &str,
    theme_query: &str,
    theme_sel: &mut usize,
    theme_scroll: &mut usize,
) {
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

    let matches = fuzzy_rank_themes::<H>(theme_query);
    let total = H::theme_names().len();
    if !matches.is_empty() {
        *theme_sel = (*theme_sel).min(matches.len() - 1);
    } else {
        *theme_sel = 0;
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
        if theme_query.is_empty() {
            Span::styled(
                "Type to fuzzy-search themes…▌",
                Style::default().fg(TEXT_MUTED),
            )
        } else {
            Span::styled(format!("{theme_query}▌"), Style::default().fg(Color::White))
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
            let is_active = name.eq_ignore_ascii_case(active_theme);
            let is_sel = i == *theme_sel;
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
        if *theme_sel >= *theme_scroll + view_h {
            *theme_scroll = *theme_sel + 1 - view_h;
        } else if *theme_sel < *theme_scroll {
            *theme_scroll = *theme_sel;
        }
    }
    let mut state = ListState::default();
    if !list_items.is_empty() {
        state.select(Some(*theme_sel));
        *state.offset_mut() = *theme_scroll;
    }
    f.render_stateful_widget(List::new(list_items), list_inner, &mut state);
    if matches.len() > view_h {
        let mut sb_state = ScrollbarState::new(matches.len()).position(*theme_sel);
        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .thumb_style(Style::default().fg(ACCENT))
                .track_style(Style::default().fg(Color::Rgb(45, 50, 60))),
            body_split[0],
            &mut sb_state,
        );
    }

    // Right column: Live Theme Preview ("Taste").
    let preview_name = matches.get(*theme_sel).copied();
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
