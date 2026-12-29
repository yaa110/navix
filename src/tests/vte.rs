use std::sync::atomic::Ordering;

use navix_vte::parser::ParserState;

use crate::term::{
    Charset, TerminalGrid, scrollback,
    scrollback::{Cell, FLAG_INVERSE, ScrollbackBuffer, WIDE_CONT},
    vte::{
        handler::TermHandler,
        state,
        state::{KittyPlacement, SemanticZone},
        types::MODE_ORIGIN,
    },
};

#[test]
fn test_osc_133_semantic_prompts() {
    let grid = TerminalGrid::new(80, 24, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Parse prompt start: \x1b]133;A\x07
    state = navix_vte::parse(&state, b"\x1b]133;A\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 1);
    assert_eq!(
        handler.shell.semantic_zones[0],
        (0, SemanticZone::PromptStart)
    );

    // Parse command start: \x1b]133;B\x07
    state = navix_vte::parse(&state, b"\x1b]133;B\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 2);
    assert_eq!(
        handler.shell.semantic_zones[1],
        (0, SemanticZone::CommandStart)
    );

    // Parse command executed: \x1b]133;C\x07
    state = navix_vte::parse(&state, b"\x1b]133;C\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 3);
    assert_eq!(
        handler.shell.semantic_zones[2],
        (0, SemanticZone::CommandExecuted)
    );

    // Parse command finished: \x1b]133;D\x07
    let _ = navix_vte::parse(&state, b"\x1b]133;D\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 4);
    assert_eq!(
        handler.shell.semantic_zones[3],
        (0, SemanticZone::CommandFinished)
    );
}

#[test]
fn test_erase_display_3_preserves_visible_screen() {
    use std::sync::atomic::Ordering;

    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(10, 3, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let sb = handler.grid.scrollback();

    // Simulate history + visible rows (total > visible).
    let ec = Cell::BLANK;
    while sb.len() < 8 {
        sb.push_blank(ec);
    }
    // Mark a cell in the last (visible) row so we can confirm preservation.
    let last = sb.len() - 1;
    sb.with_row_mut(last, |row| {
        row[0].ch = 'Z';
    });
    // Pretend scrolled up a bit.
    sb.reader.store(2, Ordering::Release);
    let visible_before = sb.alt_rows.load(Ordering::Acquire);
    let cursor_row_before = handler.grid.cursor.row;

    handler.grid.erase_display(3);

    let sb = handler.grid.scrollback();
    assert_eq!(sb.reader.load(Ordering::Acquire), 0, "reader reset");
    assert!(sb.len() >= visible_before.max(1), "visible rows preserved");
    assert!(
        sb.len() <= visible_before.max(1) + 1,
        "history cleared above viewport"
    );
    let mut row = vec![Cell::BLANK; sb.cols()];
    let visible_last = sb.len().saturating_sub(1);
    sb.read_row(visible_last, &mut row);
    assert_eq!(row[0].ch, 'Z', "visible screen content preserved");
    assert!(
        handler.grid.cursor.row <= sb.len().saturating_sub(1),
        "cursor within buffer"
    );
    let _ = cursor_row_before;
}

#[test]
fn test_scrollback_viewport_reader_bounds() {
    use std::sync::atomic::Ordering;

    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(10, 3, 10.0, 20.0, 100);
    let handler = TermHandler::new(grid);
    let sb = handler.grid.scrollback();
    let ec = Cell::BLANK;
    while sb.len() < 10 {
        sb.push_blank(ec);
    }
    let total = sb.len() as i64;
    let visible = sb.alt_rows.load(Ordering::Acquire) as i64;
    let max_reader = (total - visible).max(0);
    sb.reader.store(max_reader, Ordering::Release);
    // viewport_start = total - visible - reader should be 0 at max scrollback
    let reader = sb.reader.load(Ordering::Acquire);
    let viewport_start = (total - visible - reader).max(0);
    assert_eq!(viewport_start, 0);
    sb.reader.store(0, Ordering::Release);
}

#[test]
fn test_scrollback_stays_anchored_when_output_arrives_while_scrolled_back() {
    use std::sync::atomic::Ordering;

    use crate::term::scrollback::{Cell, ScrollbackBuffer};

    let sb = ScrollbackBuffer::new(4, 2, 100);
    for _ in 0..10 {
        sb.push_blank(Cell::BLANK);
    }
    sb.reader.store(3, Ordering::Release);
    let before_start = sb.len() - 2 - 3;

    for _ in 0..2 {
        sb.push_blank(Cell::BLANK);
    }

    assert_eq!(sb.reader.load(Ordering::Acquire), 5);
    let after_start = sb.len() - 2 - 5;
    assert_eq!(
        before_start, after_start,
        "viewport content must stay fixed"
    );
}

#[test]
fn test_read_page_rows_start_is_logical_after_eviction() {
    use crate::term::scrollback::{Cell, ScrollbackBuffer};

    // Capacity of 10 rows, then push 25 -> partial eviction inside the page.
    let sb = ScrollbackBuffer::new(4, 2, 10);
    for i in 0..25usize {
        let mut row = vec![Cell::BLANK; 4];
        row[0].ch = char::from(b'a' + (i % 26) as u8);
        sb.push_row(&row, false);
    }

    let page = sb.read_page_rows(0).expect("page");
    assert_eq!(page.start, 0, "page start must be a logical index");
    assert_eq!(page.row_count(), sb.len());
    // Oldest surviving row is row 15 ('p').
    assert_eq!(page.cells[0].ch, 'p');
}

#[test]
fn test_read_rows_after_full_page_eviction() {
    use crate::term::scrollback::{Cell, ScrollbackBuffer};

    // Capacity < several pages so whole pages get dropped.
    let sb = ScrollbackBuffer::new(4, 2, 80);
    for i in 0..200usize {
        let mut row = vec![Cell::BLANK; 4];
        row[0].ch = char::from(b'a' + (i % 26) as u8);
        sb.push_row(&row, false);
    }

    assert_eq!(sb.len(), 80);
    let mut row = vec![Cell::BLANK; 4];
    sb.read_row(0, &mut row).expect("oldest valid row");
    assert_eq!(row[0].ch, char::from(b'a' + (120 % 26) as u8));
    sb.read_row(79, &mut row).expect("newest row");
    assert_eq!(row[0].ch, char::from(b'a' + (199 % 26) as u8));
}

#[test]
fn test_reflow_ascii_wraps_correctly() {
    use crate::term::scrollback::{Cell, ReflowContext, ScrollbackBuffer, reflow};

    let sb = ScrollbackBuffer::new(10, 2, 100);
    let text: Vec<char> = "abcdefghijklmnopqrstuvwxyz".chars().collect();
    for (index, chunk) in text.chunks(10).enumerate() {
        let mut row = vec![Cell::BLANK; 10];
        for (i, ch) in chunk.iter().enumerate() {
            row[i].ch = *ch;
        }
        // A row is marked wrapped when it continues the previous logical line.
        sb.push_row(&row, index > 0);
    }

    let mut ctx = ReflowContext::new(256);
    let (new, _, _, _) = reflow(&sb, 5, 2, 0, 0, 0, &mut ctx);

    assert_eq!(new.len(), 6, "26 ASCII cells at 5 columns = 6 rows");
    assert!(
        !new.is_wrapped(0),
        "first row of a logical line is not wrapped"
    );
    for i in 1..6 {
        assert!(new.is_wrapped(i), "continuation row {i} must be wrapped");
    }

    let mut collected = String::new();
    let mut row = vec![Cell::BLANK; 5];
    for i in 0..new.len() {
        new.read_row(i, &mut row).unwrap();
        for cell in &row {
            if cell.ch != ' ' {
                collected.push(cell.ch);
            }
        }
    }
    assert_eq!(collected, "abcdefghijklmnopqrstuvwxyz");
}

#[test]
fn test_dectcem_toggles_published_cursor_visibility() {
    let grid = TerminalGrid::new(10, 3, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    assert!(handler.cursor.visible);
    state = navix_vte::parse(&state, b"\x1b[?25l", &mut handler);
    assert!(!handler.cursor.visible, "DECTCEM hide must be honored");
    let _ = navix_vte::parse(&state, b"\x1b[?25h", &mut handler);
    assert!(handler.cursor.visible, "DECTCEM show must be honored");
}

#[test]
fn test_alt_screen_resize_preserves_content() {
    let grid = TerminalGrid::new(10, 4, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Enter alt screen, then write a marker in the top-left cell.
    state = navix_vte::parse(&state, b"\x1b[?1049h", &mut handler);
    let _ = navix_vte::parse(&state, b"\x1b[HX", &mut handler);
    assert_eq!(handler.grid.get_cell(0, 0).ch, 'X');

    handler.grid.resize(10, 6);
    assert_eq!(
        handler.grid.get_cell(0, 0).ch,
        'X',
        "alt-screen content must survive a resize"
    );

    // Column changes take the alt-screen reflow path; content must still survive.
    handler.grid.resize(8, 5);
    assert_eq!(
        handler.grid.get_cell(0, 0).ch,
        'X',
        "alt-screen content must survive a column resize"
    );
    assert!(
        handler.grid.scrollback().is_alt.load(Ordering::Acquire),
        "scrollback.is_alt must remain true after alt-screen column resize"
    );
}

#[test]
fn test_decrqm_private_mode_and_ansi_separation() {
    let grid = TerminalGrid::new(20, 5, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Private mode 4 (DECSCLM) must NOT enable ANSI insert mode (IRM).
    state = navix_vte::parse(&state, b"\x1b[?4h", &mut handler);
    assert!(!handler.grid.insert_mode);
    // ANSI mode 4 (CSI 4 h) enables insert mode.
    state = navix_vte::parse(&state, b"\x1b[4h", &mut handler);
    assert!(handler.grid.insert_mode);

    // Private DECRQM (CSI ? 2026 $ p) must produce a DECRPM response.
    state = navix_vte::parse(&state, b"\x1b[?2026h\x1b[?2026$p", &mut handler);
    let _ = state;
    let resps = handler.flush_responses();
    assert!(
        resps.iter().any(|r| r == b"\x1b[?2026;1$y"),
        "expected DECRPM response for private mode 2026, got {:?}",
        resps
    );
}

#[test]
fn test_base64_decode_no_trailing_nul_on_padding() {
    assert_eq!(TermHandler::decode_base64("YQ=="), "a");
    assert_eq!(TermHandler::decode_base64("YWI="), "ab");
    assert_eq!(TermHandler::decode_base64("YWJj"), "abc");
}

#[test]
fn test_csi_3j_preserves_cursor_line() {
    let grid = TerminalGrid::new(10, 3, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    state = navix_vte::parse(&state, b"hello", &mut handler);
    let _ = navix_vte::parse(&state, b"\x1b[3J", &mut handler);
    assert_eq!(handler.grid.get_cell(0, 0).ch, 'h');
}

#[test]
fn test_bce_erase_line_fills_current_sgr_background() {
    let grid = TerminalGrid::new(10, 3, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Enter alt screen (like htop), set green bg (SGR 42), write "PID", then EL (CSI K).
    state = navix_vte::parse(&state, b"\x1b[?1049h\x1b[42mPID\x1b[K", &mut handler);
    let green_bg = scrollback::encode_palette(2);
    for col in 0..10 {
        assert_eq!(
            handler.grid.get_cell(col, 0).bg,
            green_bg,
            "alt-screen BCE must fill col {col} with current SGR background"
        );
    }

    // Reset SGR (CSI 0 m) and erase next line — background must return to default (0).
    let _ = navix_vte::parse(&state, b"\r\n\x1b[0m\x1b[K", &mut handler);
    assert_eq!(handler.grid.get_cell(5, 1).bg, 0);
}

#[test]
fn test_decstbm_validation_and_origin_mode_home() {
    let grid = TerminalGrid::new(20, 10, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Enter alt screen, set valid scroll region 3..=8 (0-based 2..=7), enable DECOM.
    state = navix_vte::parse(&state, b"\x1b[?1049h\x1b[?6h\x1b[3;8r", &mut handler);
    assert_eq!(handler.grid.alt.state.scroll_region_top, 2);
    assert_eq!(handler.grid.alt.state.scroll_region_bottom, 7);
    assert_eq!(
        handler.grid.cursor.row, 2,
        "DECSTBM under DECOM must home cursor to scroll_region_top"
    );

    // Invalid DECSTBM (top >= bottom) must be ignored without altering region or cursor.
    state = navix_vte::parse(&state, b"\x1b[5;5H\x1b[8;3r", &mut handler);
    let _ = state;
    assert_eq!(handler.grid.alt.state.scroll_region_top, 2);
    assert_eq!(handler.grid.alt.state.scroll_region_bottom, 7);
}

#[test]
fn test_mouse_mode_reset_only_clears_matching_mode() {
    let grid = TerminalGrid::new(20, 5, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Enable button-event tracking (?1002h), then reset normal tracking (?1000l).
    state = navix_vte::parse(&state, b"\x1b[?1002h\x1b[?1000l", &mut handler);
    assert_eq!(
        handler.mouse.tracking_mode, 3,
        "resetting ?1000l must not disable active ?1002h tracking"
    );
    // Resetting ?1002l clears tracking.
    let _ = navix_vte::parse(&state, b"\x1b[?1002l", &mut handler);
    assert_eq!(handler.mouse.tracking_mode, 0);
}

#[test]
fn test_rep_preserves_pending_wrap() {
    let grid = TerminalGrid::new(4, 3, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Fill 4 columns ("abcd" puts cursor at pending_wrap), then REP 2 ("dd" wraps to row 1).
    state = navix_vte::parse(&state, b"abcd\x1b[2b", &mut handler);
    let _ = state;
    assert_eq!(handler.grid.get_cell(3, 0).ch, 'd');
    assert_eq!(handler.grid.get_cell(0, 1).ch, 'd');
    assert_eq!(handler.grid.get_cell(1, 1).ch, 'd');
}

#[test]
fn test_desktop_notifications_osc9_osc99_and_osc777() {
    let grid = TerminalGrid::new(20, 5, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // ConEmu OSC 9;4 progress bar must NOT emit a desktop notification.
    state = navix_vte::parse(&state, b"\x1b]9;4;1;50\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((1, 50)));
    assert!(handler.shell.notifications.is_empty());

    // iTerm2 OSC 9 notification.
    state = navix_vte::parse(&state, b"\x1b]9;Build finished\x07", &mut handler);
    assert_eq!(
        handler.shell.notifications.pop(),
        Some(("Navix".to_owned(), "Build finished".to_owned()))
    );

    // Kitty OSC 99 multi-chunk (title + base64 body).
    state = navix_vte::parse(
        &state,
        b"\x1b]99;i=job1:d=0:p=title;Cargo\x1b\\\x1b]99;i=job1:d=1:p=body:e=1;YWxsIHBhc3NlZA==\x1b\\",
        &mut handler,
    );
    assert_eq!(
        handler.shell.notifications.pop(),
        Some(("Cargo".to_owned(), "all passed".to_owned()))
    );

    // OSC 777;notify;Title;Body.
    let _ = navix_vte::parse(&state, b"\x1b]777;notify;Deploy;Live!\x07", &mut handler);
    assert_eq!(
        handler.shell.notifications.pop(),
        Some(("Deploy".to_owned(), "Live!".to_owned()))
    );
}

#[test]
fn test_newline_preserves_scrollback_and_column() {
    let grid = TerminalGrid::new(10, 2, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    state = navix_vte::parse(&state, b"line1\r\nline2\r\nline3", &mut handler);
    let _ = state;
    assert!(
        handler.grid.scrollback().len() >= 3,
        "newline at bottom of full screen must push into scrollback"
    );
    let mut row0 = vec![Cell::BLANK; 10];
    assert!(handler.grid.scrollback().read_row(0, &mut row0).is_some());
    assert_eq!(row0[0].ch, 'l');
    assert_eq!(row0[4].ch, '1');
}

#[test]
fn test_decrqss_and_xtgettcap_and_osc4_query() {
    let grid = TerminalGrid::new(20, 5, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // DECRQSS for cursor style (" q") after setting steady bar (6).
    state = navix_vte::parse(&state, b"\x1b[6 q\x1bP$q q\x1b\\", &mut handler);
    let resps = handler.flush_responses();
    assert!(
        resps.iter().any(|r| r == b"\x1bP1$r6 q\x1b\\"),
        "expected DECRQSS cursor style response, got {:?}",
        resps
    );

    // XTGETTCAP for "TN" (hex 544E).
    state = navix_vte::parse(&state, b"\x1bP+q544E\x1b\\", &mut handler);
    let resps = handler.flush_responses();
    assert!(
        resps.iter().any(|r| r.starts_with(b"\x1bP1+r544E=")),
        "expected XTGETTCAP TN response, got {:?}",
        resps
    );

    // OSC 4 palette query for index 0.
    state = navix_vte::parse(&state, b"\x1b]4;0;?\x07", &mut handler);
    let _ = state;
    let resps = handler.flush_responses();
    assert!(
        resps
            .iter()
            .any(|r| r == b"\x1b]4;0;rgb:0000/0000/0000\x07"),
        "expected OSC 4 query response, got {:?}",
        resps
    );
}

#[test]
fn test_alt_screen_sync_only_dirties_changed_rows() {
    let grid = TerminalGrid::new(10, 4, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    state = navix_vte::parse(&state, b"\x1b[?1049h\x1b[Hrow0", &mut handler);
    handler.grid.sync_alt_to_scrollback();
    let sb = handler.grid.scrollback();
    let _ = sb.flush_dirty_range(0, sb.len());

    // Modify only row 2 on alt screen.
    let _ = navix_vte::parse(&state, b"\x1b[3;1Hchanged", &mut handler);
    handler.grid.sync_alt_to_scrollback();
    let dirty = sb.flush_dirty_range(0, sb.len());
    assert_eq!(
        dirty.len(),
        1,
        "only the single modified alt-screen row should be dirtied, got {:?}",
        dirty
    );
}

#[test]
fn test_ghostty_reflow_shrink_expand_and_cursor_tracking() {
    let grid = TerminalGrid::new(20, 6, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Write a 12-char line and leave cursor at col 12 (with trailing blanks on row 0,
    // and empty screen-padding rows below).
    state = navix_vte::parse(&state, b"abcdefghijkl", &mut handler);
    let _ = state;
    assert_eq!(handler.grid.cursor.row, 0);
    assert_eq!(handler.grid.cursor.col, 12);

    // Shrink to 5 cols x 3 rows: "abcdefghijkl" wraps into 3 rows ("abcde", "fghij", "kl").
    // Cursor must track to row 2, col 2, and trailing blank screen-padding rows must be trimmed.
    handler.grid.resize(5, 3);
    assert_eq!(handler.grid.cursor.row, 2);
    assert_eq!(handler.grid.cursor.col, 2);
    assert_eq!(handler.grid.scrollback().len(), 3);

    // Expand back to 20 cols x 6 rows: logical line unwraps back to 1 row, cursor at (0, 12).
    handler.grid.resize(20, 6);
    assert_eq!(handler.grid.cursor.row, 0);
    assert_eq!(handler.grid.cursor.col, 12);
    let mut row = vec![Cell::BLANK; 20];
    assert!(handler.grid.scrollback().read_row(0, &mut row).is_some());
    let text: String = row.iter().take(12).map(|c| c.ch).collect();
    assert_eq!(text, "abcdefghijkl");
}

#[test]
fn test_wrap_on_top_row_advances_in_place_not_bottom() {
    let grid = TerminalGrid::new(5, 10, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let state = ParserState::default();

    // Writing 7 chars on row 0 of a 10-row terminal must wrap to row 1 (not row 10!).
    let _ = navix_vte::parse(&state, b"abcdefg", &mut handler);
    assert_eq!(handler.grid.cursor.row, 1);
    assert_eq!(handler.grid.cursor.col, 2);
    assert!(handler.grid.scrollback().is_wrapped(1));
    assert_eq!(handler.grid.get_cell(0, 1).ch, 'f');
    assert_eq!(handler.grid.get_cell(1, 1).ch, 'g');
}

#[test]
fn test_reflow_after_partial_page_eviction() {
    // Use a small max_rows (10) so pushing > 10 rows triggers partial eviction
    // inside the first 64-row page (first_row > 0, first_page_abs_start == 0).
    let grid = TerminalGrid::new(10, 4, 10.0, 20.0, 10);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    for i in 0..15 {
        let line = format!("line{:02}_abc\r\n", i);
        state = navix_vte::parse(&state, line.as_bytes(), &mut handler);
    }
    let _ = state;

    let sb_before = handler.grid.scrollback();
    assert_eq!(sb_before.len(), 10);

    // Reflow to 5 cols: each 10-char line wraps into 2 rows, and max_rows = 10
    // keeps the newest 10 rows cleanly without reading evicted rows.
    handler.grid.resize(5, 4);
    let sb_after = handler.grid.scrollback();
    assert!(sb_after.len() <= 10);

    // Check the last non-empty line is "line14_abc" wrapped across two 5-col rows.
    let mut r1 = vec![Cell::BLANK; 5];
    let mut r2 = vec![Cell::BLANK; 5];
    let last_non_empty = sb_after.len() - 2; // last row is the blank prompt line after \r\n
    assert!(sb_after.read_row(last_non_empty - 1, &mut r1).is_some());
    assert!(sb_after.read_row(last_non_empty, &mut r2).is_some());
    let s1: String = r1.iter().map(|c| c.ch).collect();
    let s2: String = r2.iter().map(|c| c.ch).collect();
    assert_eq!(format!("{s1}{s2}"), "line14_abc");
}

#[test]
fn test_scrollback_reader_anchor_with_and_without_eviction() {
    let sb = ScrollbackBuffer::new(8, 4, 10);
    for i in 0..8 {
        let mut row = vec![Cell::BLANK; 8];
        row[0].ch = (b'0' + i as u8) as char;
        sb.push_row(&row, false);
    }
    // User scrolls back 2 rows from bottom: viewport_start = 8 - 4 - 2 = 2 (row '2').
    sb.reader.store(2, Ordering::Release);

    // Push 2 more rows (no eviction yet, len goes 8 -> 10): reader should become 4,
    // keeping viewport_start = 10 - 4 - 4 = 2 (still row '2').
    for ch in ['8', '9'] {
        let mut row = vec![Cell::BLANK; 8];
        row[0].ch = ch;
        sb.push_row(&row, false);
    }
    assert_eq!(sb.reader.load(Ordering::Acquire), 4);
    let mut check = vec![Cell::BLANK; 8];
    let vp_start = sb.len() - 4 - sb.reader.load(Ordering::Acquire) as usize;
    sb.read_row(vp_start, &mut check);
    assert_eq!(check[0].ch, '2');

    // Push 1 more row (triggers eviction of row '0'): reader should become 5,
    // keeping viewport on row '2' (now at logical index 1).
    let mut row = vec![Cell::BLANK; 8];
    row[0].ch = 'A';
    sb.push_row(&row, false);
    assert_eq!(sb.reader.load(Ordering::Acquire), 5);
    let vp_start2 = sb.len() - 4 - sb.reader.load(Ordering::Acquire) as usize;
    sb.read_row(vp_start2, &mut check);
    assert_eq!(check[0].ch, '2');
}

#[test]
fn test_wrapped_selection_preserves_trailing_space() {
    let grid = TerminalGrid::new(6, 4, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let state = ParserState::default();

    // "hello " fills all 6 cols on row 0, then "world" wraps onto row 1.
    let _ = navix_vte::parse(&state, b"hello world", &mut handler);
    let sb = handler.grid.scrollback();
    assert!(sb.is_wrapped(1));
    assert_eq!(sb.selected_text(0, 0, 1, 5), "hello world");
}

#[test]
fn test_prompt_mark_before_leading_newline_preserves_previous_output_row() {
    let grid = TerminalGrid::new(80, 24, 10.0, 20.0, 200);
    let mut handler = TermHandler::new(grid);
    let state = ParserState::default();

    // A prompt marker emitted just before a leading prompt newline must not
    // make the previous CLI output row look like part of the prompt.
    let _ = navix_vte::parse(
        &state,
        b"  App: /Applications/Navix.app\r\n  CLI: /opt/homebrew/bin/navix\x1b]133;A;redraw=0\x07\r\nPROMPT> \x1b]133;B\x07",
        &mut handler,
    );
    assert_eq!(handler.grid.prompt_start_row, Some(2));
    let sb = handler.grid.scrollback();
    assert_eq!(
        sb.selected_text(1, 0, 1, 80).trim_end(),
        "  CLI: /opt/homebrew/bin/navix"
    );
    assert_eq!(sb.selected_text(2, 0, 2, 80).trim_end(), "PROMPT>");
}

#[test]
fn test_zsh_prompt_resize_does_not_duplicate_or_erase_history() {
    let grid = TerminalGrid::new(80, 24, 10.0, 20.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    let prompt = "navid.fathollahzadehmasoule@DWV2G9Y2L0 navix % ";
    let cmd = "echo hello";
    let init = format!("previous output\r\n\x1b]133;A;cl=line\x07{prompt}\x1b]133;B\x07{cmd}");
    state = navix_vte::parse(&state, init.as_bytes(), &mut handler);
    assert_eq!(handler.grid.cursor.row, 1);
    assert_eq!(handler.grid.prompt_start_row, Some(1));

    // Shrink 80 -> 30: zsh sends 0 CUUs (\r\r\x1b[J + prompt + cmd).
    handler.grid.resize(30, 24);
    let redraw1 = format!("\r\r\x1b[J\x1b]133;A;cl=line\x07{prompt}\x1b]133;B\x07{cmd}");
    state = navix_vte::parse(&state, redraw1.as_bytes(), &mut handler);
    assert_eq!(handler.grid.prompt_start_row, Some(1));
    assert_eq!(handler.grid.cursor.row, 2); // 57 chars wraps across rows 1..=2
    let sb = handler.grid.scrollback();
    assert_eq!(sb.selected_text(0, 0, 0, 30), "previous output");
    assert_eq!(sb.selected_text(1, 0, 2, 30), format!("{prompt}{cmd}"));

    // Shrink 30 -> 20: zsh remembers prompt was 2 rows tall (ovln=1), sends 1 CUU (\x1b[A).
    handler.grid.resize(20, 24);
    let redraw2 = format!("\r\r\x1b[A\x1b[J\x1b]133;A;cl=line\x07{prompt}\x1b]133;B\x07{cmd}");
    state = navix_vte::parse(&state, redraw2.as_bytes(), &mut handler);
    assert_eq!(handler.grid.prompt_start_row, Some(1));
    assert_eq!(handler.grid.cursor.row, 3); // 57 chars wraps across rows 1..=3
    let sb = handler.grid.scrollback();
    assert_eq!(sb.selected_text(0, 0, 0, 20), "previous output");
    assert_eq!(sb.selected_text(1, 0, 3, 20), format!("{prompt}{cmd}"));

    // Expand 20 -> 80: zsh remembers prompt was 3 rows tall (ovln=2), sends 2 CUUs (\x1b[2A).
    handler.grid.resize(80, 24);
    let redraw3 = format!("\r\r\x1b[2A\x1b[J\x1b]133;A;cl=line\x07{prompt}\x1b]133;B\x07{cmd}");
    let _ = navix_vte::parse(&state, redraw3.as_bytes(), &mut handler);
    assert_eq!(handler.grid.prompt_start_row, Some(1));
    assert_eq!(handler.grid.cursor.row, 1);
    let sb = handler.grid.scrollback();
    assert_eq!(sb.selected_text(0, 0, 0, 80), "previous output");
    assert_eq!(sb.selected_text(1, 0, 1, 80), format!("{prompt}{cmd}"));
    // Rows 2.. below cursor must be blank (no leftover duplicate lines).
    for r in 2..sb.len() {
        assert_eq!(sb.selected_text(r, 0, r, 80), "");
    }
}

#[test]
fn test_keyboard_encoder_and_keymap_shell_editing_shortcuts() {
    use winit::keyboard::{KeyCode, ModifiersState};

    use crate::manifest::{KeyBinding, Keymap};
    #[cfg(target_os = "macos")]
    use crate::term::KeyboardEncoder;

    // Default keymap must NOT hijack Alt+Arrow, Shift+Arrow, or Cmd+Backspace.
    let mut keymap = Keymap::default();
    for key in [
        KeyCode::ArrowLeft,
        KeyCode::ArrowRight,
        KeyCode::ArrowUp,
        KeyCode::ArrowDown,
    ] {
        assert_eq!(
            keymap.action(KeyBinding {
                key,
                modifiers: ModifiersState::ALT,
            }),
            None,
            "Alt+{key:?} must not be hijacked by default keymap"
        );
        assert_eq!(
            keymap.action(KeyBinding {
                key,
                modifiers: ModifiersState::SHIFT,
            }),
            None,
            "Shift+{key:?} must not be hijacked by default keymap"
        );
    }
    assert_eq!(
        keymap.action(KeyBinding {
            key: KeyCode::Backspace,
            modifiers: ModifiersState::META,
        }),
        None
    );

    #[cfg(target_os = "macos")]
    {
        let mut enc = KeyboardEncoder::default();
        assert_eq!(
            enc.encode_press(KeyCode::Backspace, None, ModifiersState::META, false),
            "\x15"
        );
        assert_eq!(
            enc.encode_press(KeyCode::Delete, None, ModifiersState::META, false),
            "\x0b"
        );
        assert_eq!(
            enc.encode_press(KeyCode::ArrowLeft, None, ModifiersState::META, false),
            "\x01"
        );
        assert_eq!(
            enc.encode_press(KeyCode::ArrowRight, None, ModifiersState::META, false),
            "\x05"
        );
        assert_eq!(
            enc.encode_press(KeyCode::ArrowLeft, None, ModifiersState::ALT, false),
            "\x1bb"
        );
        assert_eq!(
            enc.encode_press(KeyCode::ArrowRight, None, ModifiersState::ALT, false),
            "\x1bf"
        );
        assert_eq!(
            enc.encode_press(KeyCode::Backspace, None, ModifiersState::ALT, false),
            "\x1b\x7f"
        );
        assert_eq!(
            enc.encode_press(KeyCode::Delete, None, ModifiersState::ALT, false),
            "\x1bd"
        );
        // Unbound Cmd+<letter> should not leak bogus ESC sequences.
        assert_eq!(
            enc.encode_press(KeyCode::KeyZ, Some("z"), ModifiersState::META, false),
            ""
        );

        // When Kitty keyboard protocol is active (e.g. Helix), Alt+Arrow uses CSI 1;3D.
        enc.kitty.flags.disambiguate = true;
        assert_eq!(
            enc.encode_press(KeyCode::ArrowLeft, None, ModifiersState::ALT, false),
            "\x1b[1;3D"
        );
    }
}

#[test]
fn test_scrollback_epoch_ignores_page_append_detects_eviction_and_clear() {
    use crate::term::scrollback::{Cell, PAGE_ROWS, ScrollbackBuffer};

    let sb = ScrollbackBuffer::new(10, 5, PAGE_ROWS * 2);
    sb.push_blanks(10, Cell::BLANK);
    let initial_epoch = sb.epoch();

    // Appending across a page boundary without eviction must NOT change epoch
    // (existing logical indices did not shift).
    sb.push_blanks(PAGE_ROWS, Cell::BLANK);
    assert_eq!(sb.epoch(), initial_epoch);

    // Pushing past max_rows triggers eviction (first_row advances), which MUST change epoch.
    sb.push_blanks(PAGE_ROWS, Cell::BLANK);
    let after_evict = sb.epoch();
    assert_ne!(after_evict, initial_epoch);

    // Clearing history resets first_row to 0; clear_gen must still make epoch distinct.
    sb.clear_history();
    let after_clear = sb.epoch();
    assert_ne!(after_clear, after_evict);
    assert_ne!(after_clear, initial_epoch);
}

#[test]
fn test_page_metadata_noop_does_not_dirty_row() {
    use crate::term::scrollback::{Cell, LINE_DWL, LINE_NORMAL, ScrollbackBuffer};

    let sb = ScrollbackBuffer::new(10, 5, 64);
    sb.push_blanks(3, Cell::BLANK);
    let _ = sb.flush_dirty_range(0, 3);

    // No-op metadata writes must not mark a clean row dirty.
    sb.set_wrapped(0, false);
    sb.set_line_type(0, LINE_NORMAL);
    assert!(sb.flush_dirty_range(0, 3).is_empty());

    // Actual changes must mark the row dirty.
    sb.set_wrapped(1, true);
    assert_eq!(sb.flush_dirty_range(0, 3), vec![1]);

    sb.set_line_type(2, LINE_DWL);
    assert_eq!(sb.flush_dirty_range(0, 3), vec![2]);
}

#[test]
fn test_exit_alt_screen_1049_preserves_main_cursor_and_content() {
    use crate::term::scrollback::{Cell, ScrollbackBuffer};

    let row_str = |sb: &ScrollbackBuffer, row: usize| -> String {
        let mut buf = vec![Cell::BLANK; sb.cols()];
        sb.read_row(row, &mut buf);
        buf.iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    };

    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Print 4 lines of shell history on main screen.
    parser = navix_vte::parse(
        &parser,
        b"line1\r\nline2\r\nline3\r\nprompt$ ",
        &mut handler,
    );
    assert_eq!(handler.grid.cursor.row, 3);
    assert_eq!(handler.grid.cursor.col, 8);

    // Enter alt screen like htop (CSI ?1049h), save cursor inside alt screen,
    // draw something, then exit alt screen (CSI ?1049l).
    parser = navix_vte::parse(
        &parser,
        b"\x1b[?1049h\x1b[1;1Hhtop\x1b7\x1b[5;5Hcpu\x1b8\x1b[?1049l",
        &mut handler,
    );

    assert!(!handler.grid.is_alt);
    // Main screen cursor must be restored to row 3, col 8 (NOT 0, 0!).
    assert_eq!(handler.grid.cursor.row, 3);
    assert_eq!(handler.grid.cursor.col, 8);

    // Even if the shell immediately emits CSI J (erase to end of screen) to
    // redraw its prompt, previous lines 0..3 must remain intact!
    let _ = navix_vte::parse(&parser, b"\x1b[J", &mut handler);
    let sb = handler.grid.scrollback();
    assert_eq!(row_str(&sb, 0), "line1");
    assert_eq!(row_str(&sb, 1), "line2");
    assert_eq!(row_str(&sb, 2), "line3");
    assert_eq!(row_str(&sb, 3), "prompt$");
}

#[cfg(target_os = "macos")]
#[test]
fn test_macos_cmd_delete_works_with_application_cursor_smkx() {
    use winit::keyboard::{KeyCode, ModifiersState};

    use crate::term::KeyboardEncoder;

    let mut enc = KeyboardEncoder {
        application_cursor: true, // zsh/fish with smkx active
        ..Default::default()
    };
    assert_eq!(
        enc.encode_press(KeyCode::Backspace, None, ModifiersState::META, false),
        "\x15"
    );
    assert_eq!(
        enc.encode_press(KeyCode::Delete, None, ModifiersState::META, false),
        "\x0b"
    );
    assert_eq!(
        enc.encode_press(KeyCode::ArrowLeft, None, ModifiersState::META, false),
        "\x01"
    );
    assert_eq!(
        enc.encode_press(KeyCode::ArrowRight, None, ModifiersState::META, false),
        "\x05"
    );

    // Fish 4 enables Kitty keyboard protocol (CSI > 1 u) by default:
    // Cmd+Backspace must still emit Ctrl+U (\x15), while Alt+Arrow uses Kitty encoding.
    enc.kitty.flags.disambiguate = true;
    assert_eq!(
        enc.encode_press(KeyCode::Backspace, None, ModifiersState::META, false),
        "\x15"
    );
    assert_eq!(
        enc.encode_press(KeyCode::ArrowLeft, None, ModifiersState::ALT, false),
        "\x1b[1;3D"
    );
}

#[test]
fn test_dirty_cell_column_range_tracking() {
    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    parser = navix_vte::parse(&parser, b"hello world", &mut handler);
    let sb = handler.grid.scrollback();
    let _ = sb.flush_dirty_range_with_cols(0, sb.len());

    // Typing a single char at col 11 should dirty ONLY [11, 12).
    parser = navix_vte::parse(&parser, b"!", &mut handler);
    let dirty = sb.flush_dirty_range_with_cols(0, sb.len());
    assert_eq!(dirty, vec![(0, 11, 12)]);

    // Typing 3 chars at cols 12..15 widens the span to [12, 15).
    let _ = navix_vte::parse(&parser, b"abc", &mut handler);
    let dirty = sb.flush_dirty_range_with_cols(0, sb.len());
    assert_eq!(dirty, vec![(0, 12, 15)]);

    // Next flush is clean.
    assert!(sb.flush_dirty_range_with_cols(0, sb.len()).is_empty());
}

#[test]
fn test_fe0f_emoji_cluster_widens_to_two_cells() {
    use crate::term::scrollback::{Cell, WIDE_CONT};

    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // U+1F6E1 (shield) + U+FE0F (VS16) followed by "\n" literal text.
    parser = navix_vte::parse(&parser, "A\u{1F6E1}\u{FE0F}\\n".as_bytes(), &mut handler);

    // Col 0: 'A', Col 1: shield, Col 2: WIDE_CONT, Col 3: '\', Col 4: 'n' -> cursor at col 5.
    assert_eq!(handler.grid.cursor.col, 5);
    let sb = handler.grid.scrollback();
    let mut row = vec![Cell::BLANK; 40];
    sb.read_row(0, &mut row);
    assert_eq!(row[0].ch, 'A');
    assert_eq!(row[1].ch, '\u{1F6E1}');
    assert_eq!(row[2].ch, WIDE_CONT);
    assert_eq!(row[3].ch, '\\');
    assert_eq!(row[4].ch, 'n');
    let extra = Cell::extra(&handler.grid.extra_table, &row[1]).expect("VS16 suffix present");
    assert_eq!(extra.suffix_len, 1);
    assert_eq!(extra.suffix[0], '\u{FE0F}');

    // Also verify alt-screen path widens U+1F6E1 + U+FE0F to 2 cells.
    let _ = navix_vte::parse(
        &parser,
        "\x1b[?1049h\u{1F6E1}\u{FE0F}X".as_bytes(),
        &mut handler,
    );
    assert!(handler.grid.is_alt);
    assert_eq!(handler.grid.cursor.col, 3);
    let alt_row = handler.grid.alt.row(0);
    assert_eq!(alt_row[0].ch, '\u{1F6E1}');
    assert_eq!(alt_row[1].ch, WIDE_CONT);
    assert_eq!(alt_row[2].ch, 'X');
}

#[test]
fn test_resize_in_alt_screen_then_exit_swaps_and_continues_scrolling() {
    use std::sync::Arc;

    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Write initial main screen lines, enter alt screen, resize while in alt screen.
    parser = navix_vte::parse(
        &parser,
        b"before1\r\nbefore2\r\n\x1b[?1049h\x1b[Halt-row",
        &mut handler,
    );
    assert!(handler.grid.is_alt);
    let sb_before = handler.grid.scrollback();

    handler.grid.resize(60, 12);
    assert!(handler.grid.is_alt);

    // Exit alt screen: triggers deferred reflow and replaces grid.scrollback().
    parser = navix_vte::parse(&parser, b"\x1b[?1049l", &mut handler);
    assert!(!handler.grid.is_alt);
    let sb_after = handler.grid.scrollback();
    assert!(!Arc::ptr_eq(&sb_before, &sb_after));
    assert!(!sb_after.is_alt.load(Ordering::Acquire));
    assert_eq!(sb_after.cols(), 60);

    // Subsequent output must land in the new scrollback buffer and scroll normally.
    let len_before = sb_after.len();
    let _ = navix_vte::parse(&parser, b"after-exit\r\nnext-line", &mut handler);
    assert!(sb_after.len() >= len_before);
    let mut buf = vec![Cell::BLANK; 60];
    let last_row = handler.grid.cursor.row;
    assert!(sb_after.read_row(last_row, &mut buf).is_some());
    let text: String = buf.iter().map(|c| c.ch).collect();
    assert!(text.trim_end().contains("next-line"));
}

#[test]
fn test_vttest_cursor_scroll_region_pending_wrap_decsc_and_cpr() {
    let grid = TerminalGrid::new(10, 8, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // 1. Backspace & CUB from right margin with pending_wrap must move left to col 8 (0-indexed).
    parser = navix_vte::parse(&parser, b"0123456789\x08", &mut handler);
    assert_eq!(handler.grid.cursor.col, 8);
    assert!(!handler.grid.cursor.pending_wrap);

    // 2. Scroll region rows 3..=6 (1-indexed -> 2..=5 0-indexed).
    // Cursor placed ABOVE region (row 1 = index 0): CUU must stay at 0 (not jump down to 2!),
    // RI must stay at 0 without scrolling.
    parser = navix_vte::parse(&parser, b"\x1b[3;6r\x1b[1;1H\x1b[A\x1bM", &mut handler);
    assert_eq!(handler.grid.cursor.row, 0);

    // Cursor placed BELOW region (row 8 = index 7): CUD must stay at 7 (not jump up to 5!),
    // LF must stay at 7 without scrolling.
    parser = navix_vte::parse(&parser, b"\x1b[8;1H\x1b[B\n", &mut handler);
    assert_eq!(handler.grid.cursor.row, 7);

    // 3. DECSC / DECRC must save & restore DEC Special Graphics charset and DECOM.
    parser = navix_vte::parse(
        &parser,
        b"\x1b[?6h\x1b(0\x1b7\x1b[?6l\x1b(B\x1b8",
        &mut handler,
    );
    assert_eq!(handler.charset.current_gl(), Charset::DecSpecialGraphics);
    assert_ne!(handler.modes & MODE_ORIGIN, 0);

    // 4. DSR 6 (CPR) under DECOM reports row relative to scroll_region_top (row 1).
    parser = navix_vte::parse(&parser, b"\x1b[1;3H\x1b[6n", &mut handler);
    let responses = handler.flush_responses();
    assert_eq!(responses, vec![b"\x1b[1;3R".to_vec()]);

    // 5. DECALN (ESC # 8) resets margins, clears DECOM, and homes cursor to (0, 0).
    let _ = navix_vte::parse(&parser, b"\x1b#8", &mut handler);
    assert_eq!(handler.modes & MODE_ORIGIN, 0);
    assert_eq!(handler.grid.scroll_region_top, 0);
    assert_eq!(handler.grid.scroll_region_bottom, 7);
    assert_eq!(handler.grid.cursor.col, 0);
}

#[test]
fn test_sgr_mouse_motion_encoding_for_helix() {
    use crate::term::KeyboardEncoder;

    let enc = KeyboardEncoder {
        mouse_tracking_mode: 4, // CSI ?1003h (Any-Event, used by Helix)
        mouse_encoding: 2,      // CSI ?1006h (SGR)
        ..Default::default()
    };

    // Hover motion (no button held) must encode as button 35 (32 | 3), NOT 0 (left click)!
    assert_eq!(
        enc.encode_mouse(5, 3, 35, true, 0, (8, 16)).as_deref(),
        Some("\x1b[<35;6;4M")
    );
    // Left-button drag motion must encode as button 32 (32 | 0).
    assert_eq!(
        enc.encode_mouse(5, 3, 32, true, 0, (8, 16)).as_deref(),
        Some("\x1b[<32;6;4M")
    );
}

#[test]
fn test_csi_2j_preserves_history_in_scrollback_and_allows_scrolling() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Prior history before clear.
    parser = navix_vte::parse(
        &parser,
        b"history-line-1\r\nhistory-line-2\r\n",
        &mut handler,
    );

    // Run ESC[H ESC[2J followed by new output.
    parser = navix_vte::parse(
        &parser,
        b"\x1b[H\x1b[2J0123456789ABCDEF\r\nTab:\tA\tB\tC\r\n\x1b[4;5H[Row4Col5] \x1b[4;18HOverwriteTest\r\n",
        &mut handler,
    );
    let _ = parser;

    let sb = handler.grid.scrollback();
    // Scrollback must have grown past visible_rows (10) so scrolling up works!
    assert!(
        sb.len() > 10,
        "scrollback len {} should allow scrolling",
        sb.len()
    );

    let row_str = |r: usize| -> String {
        let mut buf = vec![Cell::BLANK; 40];
        sb.read_row(r, &mut buf);
        buf.iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    };

    // Original history is preserved at rows 0..2.
    assert_eq!(row_str(0), "history-line-1");
    assert_eq!(row_str(1), "history-line-2");

    // New output starts at the new viewport top (row 2).
    assert_eq!(row_str(2), "0123456789ABCDEF");
    assert!(row_str(3).starts_with("Tab:"));
    assert!(row_str(5).contains("[Row4Col5]"));
    assert!(row_str(5).contains("OverwriteTest"));
}

#[test]
fn test_zwj_emoji_sequence_occupies_two_columns_without_trailing_gap() {
    use crate::term::scrollback::{Cell, WIDE_CONT};

    let grid = TerminalGrid::new(40, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();

    let input = "|🚀|✨|🧪|🛡\u{FE0F}|👨\u{200D}👩\u{200D}👧\u{200D}👦|";
    let _ = navix_vte::parse(&parser, input.as_bytes(), &mut handler);

    // 6 pipes (6 cols) + 5 emojis (10 cols) = 16 columns total, zero trailing gap!
    assert_eq!(handler.grid.cursor.col, 16);

    let sb = handler.grid.scrollback();
    let mut row = vec![Cell::BLANK; 40];
    sb.read_row(0, &mut row);
    assert_eq!(row[0].ch, '|');
    assert_eq!(row[12].ch, '|');
    assert_eq!(row[13].ch, '👨');
    assert_eq!(row[14].ch, WIDE_CONT);
    assert_eq!(row[15].ch, '|');

    let extra = Cell::extra(&handler.grid.extra_table, &row[13]).expect("ZWJ suffix present");
    assert_eq!(extra.suffix_len, 6);
    assert_eq!(
        &extra.suffix[..6],
        &['\u{200D}', '👩', '\u{200D}', '👧', '\u{200D}', '👦']
    );

    // Verify alt-screen path handles ZWJ clusters identically.
    let _ = navix_vte::parse(
        &parser,
        "\x1b[?1049h|👨\u{200D}👩\u{200D}👧\u{200D}👦|".as_bytes(),
        &mut handler,
    );
    assert!(handler.grid.is_alt);
    assert_eq!(handler.grid.cursor.col, 4);
    let alt_row = handler.grid.alt.row(0);
    assert_eq!(alt_row[0].ch, '|');
    assert_eq!(alt_row[1].ch, '👨');
    assert_eq!(alt_row[2].ch, WIDE_CONT);
    assert_eq!(alt_row[3].ch, '|');
}

#[test]
fn test_sgr_strikethrough_and_curly_underline_color() {
    use crate::term::scrollback::{Cell, FLAG_CURLY_UNDERLINE, FLAG_STRIKETHROUGH, encode_rgb};

    let grid = TerminalGrid::new(60, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();

    let input = b"\x1b[4:3m\x1b[58;2;255;90;90mCurlyRed\x1b[0m \x1b[9mStrike\x1b[0m | AfterReset";
    let _ = navix_vte::parse(&parser, input, &mut handler);

    let sb = handler.grid.scrollback();
    let mut row = vec![Cell::BLANK; 60];
    sb.read_row(0, &mut row);

    // "CurlyRed" at cols 0..8
    for cell in &row[0..8] {
        assert_ne!(cell.flags & FLAG_CURLY_UNDERLINE, 0);
        let extra = Cell::extra(&handler.grid.extra_table, cell).expect("underline color present");
        assert_eq!(extra.underline_color, encode_rgb(255, 90, 90));
    }

    // "Strike" at cols 9..15
    for cell in &row[9..15] {
        assert_ne!(cell.flags & FLAG_STRIKETHROUGH, 0);
    }

    // "AfterReset" at cols 18..28 has all flags cleared
    for cell in &row[18..28] {
        assert_eq!(cell.flags, 0);
    }
}

#[test]
fn test_ucs_detect_flag_keycap_skintone_and_combining_marks() {
    use crate::term::scrollback::{Cell, WIDE_CONT};

    let grid = TerminalGrid::new(40, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();

    // Flag (🇺🇸 = U+1F1FA U+1F1F8), keycap (1️⃣ = '1' U+FE0F U+20E3),
    // narrow base + skin tone (☝🏽 = U+261D U+1F3FD), and Hebrew combining mark.
    let input = "|🇺🇸|1\u{FE0F}\u{20E3}|\u{261D}\u{1F3FD}|e\u{0301}|";
    let _ = navix_vte::parse(&parser, input.as_bytes(), &mut handler);

    // 5 pipes (5) + 3 wide emojis (6) + 1 narrow 'e' with combining accent (1) = 12 cols
    assert_eq!(handler.grid.cursor.col, 12);

    let sb = handler.grid.scrollback();
    let mut row = vec![Cell::BLANK; 40];
    sb.read_row(0, &mut row);
    assert_eq!(row[0].ch, '|');
    assert_eq!(row[1].ch, '\u{1F1FA}');
    assert_eq!(row[2].ch, WIDE_CONT);
    assert_eq!(row[3].ch, '|');
    assert_eq!(row[4].ch, '1');
    assert_eq!(row[5].ch, WIDE_CONT);
    assert_eq!(row[6].ch, '|');
    assert_eq!(row[7].ch, '\u{261D}');
    assert_eq!(row[8].ch, WIDE_CONT);
    assert_eq!(row[9].ch, '|');
    assert_eq!(row[10].ch, 'e');
    assert_eq!(row[11].ch, '|');
}

#[test]
fn test_alt_screen_shrink_blanks_split_wide_char_at_margin() {
    use crate::term::scrollback::WIDE_CONT;

    let grid = TerminalGrid::new(6, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();

    // Enter alt screen and write "AB日本" -> cols 0='A', 1='B', 2='日', 3=WIDE_CONT, 4='本',
    // 5=WIDE_CONT.
    let _ = navix_vte::parse(&parser, "\x1b[?1049hAB日本".as_bytes(), &mut handler);
    assert!(handler.grid.is_alt);
    assert_eq!(handler.grid.alt.row(0)[2].ch, '日');
    assert_eq!(handler.grid.alt.row(0)[3].ch, WIDE_CONT);

    // Shrink to 3 columns: splits '日' (col 2) from its WIDE_CONT (col 3).
    // Col 2 must be blanked so no orphaned half-wide glyph remains.
    handler.grid.resize(3, 4);
    let row = handler.grid.alt.row(0);
    assert_eq!(row[0].ch, 'A');
    assert_eq!(row[1].ch, 'B');
    assert_eq!(row[2].ch, ' ');
}

#[test]
fn test_mode_2027_grapheme_cluster_enabled_by_default_and_dec_box() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(40, 8, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // DECRQM for ?2027 must report 1 (set) by default so Fish 4 / modern shells
    // agree with Navix on 2-cell ZWJ/VS16 grapheme cluster widths.
    parser = navix_vte::parse(&parser, b"\x1b[?2027$p", &mut handler);
    assert_eq!(handler.flush_responses(), vec![b"\x1b[?2027;1$y".to_vec()]);

    // Verify DEC Special Graphics (\e(0 ... \e(B) translates multi-line boxes accurately.
    let _ = navix_vte::parse(
        &parser,
        b"\x1b(0lqqwqqk\r\nx  x  x\r\ntqqnqqu\r\nmqqvqqj\x1b(B",
        &mut handler,
    );
    let sb = handler.grid.scrollback();
    let row_str = |r: usize| -> String {
        let mut buf = vec![Cell::BLANK; 40];
        sb.read_row(r, &mut buf);
        buf.iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    assert_eq!(row_str(0), "┌──┬──┐");
    assert_eq!(row_str(1), "│  │  │");
    assert_eq!(row_str(2), "├──┼──┤");
    assert_eq!(row_str(3), "└──┴──┘");
}

#[test]
fn test_csi_2j_marks_new_viewport_dirty_and_decstbm_su_sd_respect_margins() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(60, 20, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Seed partial history (< visible_rows), then run CSI H CSI 2 J + DECSTBM + wrap.
    parser = navix_vte::parse(&parser, b"old-1\r\nold-2\r\n", &mut handler);
    let seq = b"\x1b[H\x1b[2J0123456789ABCDEF\r\nTab:\tA\tB\tC\r\n\x1b[5;8H[R5C8]\x1b[5;20HOverwrite\r\n\x1b[7;10r\x1b[7;1HScrollTop\x1b[10;1HScrollBot\x1b[r\x1b[12;1HWrapTest: 1234567890ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789\r\n";
    parser = navix_vte::parse(&parser, seq, &mut handler);

    let sb = handler.grid.scrollback();
    let len = sb.len();
    let vp_start = len.saturating_sub(20);
    // Every row in the newly cleared viewport must be marked dirty so ScrollBlit
    // cannot leave stale pixels from prior frames.
    let dirty = sb.flush_dirty_range(vp_start, len);
    assert_eq!(dirty.len(), 20);

    let row_str = |screen_r: usize| -> String {
        let mut buf = vec![Cell::BLANK; 60];
        sb.read_row(vp_start + screen_r, &mut buf);
        buf.iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    assert_eq!(row_str(0), "0123456789ABCDEF");
    assert_eq!(row_str(6), "ScrollTop");
    assert_eq!(row_str(9), "ScrollBot");
    assert!(row_str(11).starts_with("WrapTest: 1234567890"));
    assert!(!row_str(12).is_empty());
    // Rows 13..20 must be blank (no duplicate block).
    for r in 13..20 {
        assert_eq!(row_str(r), "", "row {r} should be blank");
    }

    // Verify CSI S (SU) and CSI T (SD) respect both top and bottom DECSTBM margins.
    let _ = navix_vte::parse(&parser, b"\x1b[7;10r\x1b[1S", &mut handler);
    assert_eq!(row_str(0), "0123456789ABCDEF"); // outside region: untouched
    assert_eq!(row_str(6), ""); // ScrollTop scrolled off top of 7..10
    assert_eq!(row_str(8), "ScrollBot"); // moved up from row 9 to row 8
    assert_eq!(row_str(9), "");
    assert!(row_str(11).starts_with("WrapTest:")); // below region: untouched
}

#[test]
fn test_ghostty_decstbm_il_irm_dch_sequence_no_duplicates_or_stray_quote() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(80, 24, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Simulate a prior wrapped command line ending with a lone wrapped '"'
    // plus prior TopLeft/InsertedLine content on screen before CSI H CSI 2 J.
    parser = navix_vte::parse(
        &parser,
        b"TopLeft\r\nInsertedLine\r\nprintf \"...InsertedLine\\n\"\r\n\"\r\n",
        &mut handler,
    );
    let epoch_before = handler.grid.scrollback().epoch();

    let seq = b"\x1b[H\x1b[2J\x1b[7;10r\x1b[7;1HScrollTop\r\n\x1b[10;1HScrollBot\r\n\x1b[10;1HScrollUp1\r\n\x1b[r\r\n\x1b[12;1HInsert/Delete: \x1b[4hINS\x1b[4l \x1b[2Pdel\x1b[1;1HTopLeft\x1b[2;1H\x1b[LInsertedLine\r\n";
    let _ = navix_vte::parse(&parser, seq, &mut handler);

    let sb = handler.grid.scrollback();
    // CSI 2 J must bump structural epoch so DirtyTracker does a full rebuild.
    assert_ne!(sb.epoch(), epoch_before);

    let vp_start = sb.len().saturating_sub(24);
    let row_str = |screen_r: usize| -> String {
        let mut buf = vec![Cell::BLANK; 80];
        sb.read_row(vp_start + screen_r, &mut buf);
        buf.iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    };

    assert_eq!(row_str(0), "TopLeft");
    assert_eq!(row_str(1), "InsertedLine");
    assert_eq!(row_str(2), "");
    assert_eq!(row_str(8), "ScrollBot");
    assert_eq!(row_str(9), "ScrollUp1");
    assert_eq!(row_str(12), "Insert/Delete: INS del");

    // Verify TopLeft and InsertedLine each appear exactly once in the viewport,
    // and no stray '"' exists anywhere in the viewport.
    let mut topleft_count = 0;
    let mut inserted_count = 0;
    for r in 0..24 {
        let s = row_str(r);
        if s.contains("TopLeft") {
            topleft_count += 1;
        }
        if s.contains("InsertedLine") {
            inserted_count += 1;
        }
        assert!(
            !s.contains('"'),
            "unexpected stray quote on screen row {r}: {s:?}"
        );
    }
    assert_eq!(topleft_count, 1);
    assert_eq!(inserted_count, 1);
    assert_eq!(handler.grid.cursor.row, vp_start + 2);
    assert_eq!(handler.grid.cursor.col, 0);
}

#[test]
fn test_ech_vpa_and_truecolor_sequence_conformance() {
    use crate::term::scrollback::{Cell, FLAG_BOLD, FLAG_ITALIC, encode_rgb};

    let grid = TerminalGrid::new(80, 24, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();

    let seq = b"\x1b[H\x1b[2J\x1b[1;5HLine1Col5\x1b[2;1H\tTabCol9\x1b[3;1H\x1b[5XErase5: ABCDEFGHIJ\x1b[4;1H\x1b[3dRow4Col1\x1b[5;1H\x1b[1;3mBoldItalic\x1b[0m \x1b[38;2;255;165;0mOrangeFG\x1b[48;2;40;40;60mDarkBG\x1b[0m\r\n";
    let _ = navix_vte::parse(&parser, seq, &mut handler);

    let sb = handler.grid.scrollback();
    let vp_start = sb.len().saturating_sub(24);
    let read = |screen_r: usize| -> Vec<Cell> {
        let mut buf = vec![Cell::BLANK; 80];
        sb.read_row(vp_start + screen_r, &mut buf);
        buf
    };
    let row_str = |screen_r: usize| -> String {
        read(screen_r)
            .iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    };

    assert_eq!(row_str(0), "    Line1Col5");
    assert_eq!(row_str(1), "        TabCol9");
    // \e[3d (VPA 3) moves vertically back to row 3, so "Row4Col1" (8 chars)
    // overwrites "Erase5: " (8 chars), leaving "Row4Col1ABCDEFGHIJ".
    assert_eq!(row_str(2), "Row4Col1ABCDEFGHIJ");
    assert_eq!(row_str(3), "");
    assert_eq!(row_str(4), "BoldItalic OrangeFGDarkBG");

    // Verify SGR attributes on row 5 (0-indexed row 4).
    let r4 = read(4);
    assert_eq!(r4[0].flags, FLAG_BOLD | FLAG_ITALIC);
    assert_eq!(r4[11].fg, encode_rgb(255, 165, 0));
    assert_eq!(r4[19].bg, encode_rgb(40, 40, 60));

    // Verify no duplicate block or stray '"' on remaining rows.
    for r in 5..24 {
        assert_eq!(row_str(r), "", "row {r} should be blank");
    }
}

#[test]
fn test_adversarial_vte_edge_cases() {
    use crate::term::scrollback::{Cell, WIDE_CONT};

    // 1. Alt-screen attach_extender works even when main scrollback is empty (len == 0).
    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();
    assert_eq!(handler.grid.scrollback().len(), 0);
    parser = navix_vte::parse(
        &parser,
        "\x1b[?1049h|👨\u{200D}👩\u{200D}👧\u{200D}👦|".as_bytes(),
        &mut handler,
    );
    assert_eq!(handler.grid.cursor.col, 4);
    assert_eq!(handler.grid.alt.row(0)[1].ch, '👨');
    assert_eq!(handler.grid.alt.row(0)[2].ch, WIDE_CONT);
    assert_eq!(handler.grid.alt.row(0)[3].ch, '|');

    // 2. Disabling Mode 2027 (?2027l) disables ZWJ joining & VS16 widening.
    parser = navix_vte::parse(&parser, b"\x1b[?1049l\x1b[?2027l", &mut handler);
    parser = navix_vte::parse(&parser, "\u{1F6E1}\u{FE0F}X".as_bytes(), &mut handler);
    assert_eq!(handler.grid.cursor.col, 2); // narrow U+1F6E1 (1) + 'X' (1)

    // 3. Re-enabling Mode 2027 (?2027h) + suffix saturation ending in ZWJ
    // must NOT swallow subsequent non-ASCII characters.
    parser = navix_vte::parse(&parser, b"\x1b[?2027h\r\n", &mut handler);
    let mut saturated = String::from("👨");
    for _ in 0..15 {
        saturated.push('\u{200D}');
    }
    saturated.push('日');
    parser = navix_vte::parse(&parser, saturated.as_bytes(), &mut handler);
    // '👨' (2 cols) + '日' (2 cols) = 4 cols (not swallowed!)
    assert_eq!(handler.grid.cursor.col, 4);

    // 4. DECSTBM scroll_up / delete_lines must NOT corrupt rows outside [top..=bottom]
    // when sb_len < rows.
    let sb = handler.grid.scrollback();
    let row0_before = {
        let mut buf = vec![Cell::BLANK; 40];
        sb.read_row(0, &mut buf);
        buf[0].ch
    };
    parser = navix_vte::parse(&parser, b"\x1b[8;10r\x1b[1S\x1b[1;1H\x1b[1M", &mut handler);
    let row0_after = {
        let mut buf = vec![Cell::BLANK; 40];
        sb.read_row(0, &mut buf);
        buf[0].ch
    };
    assert_eq!(row0_before, row0_after);

    // 5. Hard reset (ESC c) sets extra_dirty so worker republishes cleared extra_table.
    handler.grid.extra_dirty = false;
    let _ = navix_vte::parse(&parser, b"\x1bc", &mut handler);
    assert!(handler.grid.extra_dirty);
}

#[test]
fn test_osc_9_4_progress_all_states_terminators_clamping_and_reset() {
    let grid = TerminalGrid::new(80, 24, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // State 3 (indeterminate) with omitted progress and 7-bit ST (`ESC \`).
    parser = navix_vte::parse(&parser, b"\x1b]9;4;3\x1b\\", &mut handler);
    assert_eq!(handler.shell.progress, Some((3, 0)));

    // State 3 with explicit optional progress and BEL (`\x07`).
    parser = navix_vte::parse(&parser, b"\x1b]9;4;3;0\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((3, 0)));

    // State 1 (normal) with BEL terminator.
    parser = navix_vte::parse(&parser, b"\x1b]9;4;1;42\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((1, 42)));

    // State 2 (error) with 7-bit ST and clamping > 100 (including > 255).
    parser = navix_vte::parse(&parser, b"\x1b]9;4;2;150\x1b\\", &mut handler);
    assert_eq!(handler.shell.progress, Some((2, 100)));
    parser = navix_vte::parse(&parser, b"\x1b]9;4;2;999\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((2, 100)));

    // State 4 (paused/warning) with 8-bit C1 OSC (0x9d) and C1 ST (0x9c).
    parser = navix_vte::parse(&parser, b"\x9d9;4;4;65\x9c", &mut handler);
    assert_eq!(handler.shell.progress, Some((4, 65)));

    // Malformed / unknown states must NOT corrupt or clear active progress.
    parser = navix_vte::parse(&parser, b"\x1b]9;4;99;50\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((4, 65)));
    parser = navix_vte::parse(&parser, b"\x1b]9;4;abc;10\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((4, 65)));
    parser = navix_vte::parse(&parser, b"\x1b]9;4;1;notanumber\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((4, 65)));

    // State 0 clears progress (both `9;4;0` and `9;4;0;0`).
    parser = navix_vte::parse(&parser, b"\x1b]9;4;0\x1b\\", &mut handler);
    assert_eq!(handler.shell.progress, None);

    // DECSTR (`CSI ! p`) and RIS (`ESC c`) both clear active progress.
    parser = navix_vte::parse(&parser, b"\x1b]9;4;1;80\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((1, 80)));
    parser = navix_vte::parse(&parser, b"\x1b[!p", &mut handler);
    assert_eq!(handler.shell.progress, None);

    parser = navix_vte::parse(&parser, b"\x1b]9;4;3\x07", &mut handler);
    assert_eq!(handler.shell.progress, Some((3, 0)));
    let _ = navix_vte::parse(&parser, b"\x1bc", &mut handler);
    assert_eq!(handler.shell.progress, None);
}

#[test]
fn test_sync_output_mode_2026_decrqm_dectcem_and_el_wide_chars() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // 1. Synchronized Output Mode 2026 + DECRQM (`CSI ? 2026 $ p`).
    parser = navix_vte::parse(&parser, b"\x1b[?2026$p", &mut handler);
    assert_eq!(handler.flush_responses(), vec![b"\x1b[?2026;2$y".to_vec()]);
    assert!(!handler.grid.sync_output);
    assert!(handler.grid.sync_output_since.is_none());

    parser = navix_vte::parse(&parser, b"\x1b[?2026h\x1b[?2026$p", &mut handler);
    assert!(handler.grid.sync_output);
    assert!(handler.grid.sync_output_since.is_some());
    assert_eq!(handler.flush_responses(), vec![b"\x1b[?2026;1$y".to_vec()]);

    parser = navix_vte::parse(&parser, b"\x1b[?2026l\x1b[?2026$p", &mut handler);
    assert!(!handler.grid.sync_output);
    assert!(handler.grid.sync_output_since.is_none());
    assert_eq!(handler.flush_responses(), vec![b"\x1b[?2026;2$y".to_vec()]);

    // 2. DECTCEM (`CSI ? 25 l` / `CSI ? 25 h`) + reset restoration.
    assert!(handler.cursor.visible);
    parser = navix_vte::parse(&parser, b"\x1b[?25l", &mut handler);
    assert!(!handler.cursor.visible);
    parser = navix_vte::parse(&parser, b"\x1b[?25h", &mut handler);
    assert!(handler.cursor.visible);
    // Hiding cursor and issuing DECSTR restores visibility to true.
    parser = navix_vte::parse(&parser, b"\x1b[?25l\x1b[!p", &mut handler);
    assert!(handler.cursor.visible);

    // 3. CR + EL (`\r\x1b[K`) overwriting wide UTF-8 spinner status line.
    parser = navix_vte::parse(&parser, "🚀 Loading 日本語...".as_bytes(), &mut handler);
    parser = navix_vte::parse(&parser, b"\r\x1b[KDone!", &mut handler);
    let mut row0 = vec![Cell::BLANK; 40];
    handler.grid.scrollback().read_row(0, &mut row0);
    let text: String = row0.iter().map(|c| c.ch).collect();
    assert_eq!(text.trim_end(), "Done!");

    // 4. EL mode 0 starting on the trailing half of a wide char blanks its
    // orphaned leading half too.
    parser = navix_vte::parse(&parser, "\r\n日本語".as_bytes(), &mut handler);
    // Move to col 1 (second half of '日') and erase to end of line.
    let _ = navix_vte::parse(&parser, b"\x1b[2;2H\x1b[0K", &mut handler);
    let mut row1 = vec![Cell::BLANK; 40];
    handler.grid.scrollback().read_row(1, &mut row1);
    assert!(
        row1[0].is_blank(),
        "leading half of split wide char must be blanked"
    );
    assert!(
        row1[1].is_blank(),
        "trailing half of split wide char must be blanked"
    );
}

#[test]
fn test_wrapped_command_followed_by_256_color_blocks_no_overlap() {
    use crate::term::scrollback::{Cell, color_is_default, color_is_palette};

    let cols = 80;
    let rows = 12;
    let grid = TerminalGrid::new(cols, rows, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Fill the viewport near the bottom so the 256-color blocks trigger scrolling.
    for i in 0..10 {
        let line = format!("history line {i:02}\r\n");
        parser = navix_vte::parse(&parser, line.as_bytes(), &mut handler);
    }

    // Emit a wrapped command (> 80 columns) followed by CR+LF and 4 rows of 64
    // 256-color background blocks inside a synchronized-output (`?2026`) block.
    let wrapped_cmd = "prompt> for i in (seq 0 255); printf \"\\e[48;5;%sm \\e[0m\" $i; if test (math \"($i + 1) % 64\") -eq 0; echo; end; end";
    assert!(wrapped_cmd.len() > cols);
    parser = navix_vte::parse(&parser, wrapped_cmd.as_bytes(), &mut handler);
    parser = navix_vte::parse(&parser, b"\r\n\x1b[?2026h", &mut handler);

    for i in 0..256u16 {
        let seq = format!("\x1b[48;5;{i}m \x1b[0m");
        parser = navix_vte::parse(&parser, seq.as_bytes(), &mut handler);
        if (i + 1) % 64 == 0 {
            parser = navix_vte::parse(&parser, b"\r\n", &mut handler);
        }
    }
    let _ = navix_vte::parse(&parser, b"\x1b[?2026l", &mut handler);

    let sb = handler.grid.scrollback();
    let len = sb.len();
    // Locate the first row of the wrapped command.
    let mut row_buf = vec![Cell::BLANK; cols];
    let cmd_start = (0..len)
        .find(|&r| {
            sb.read_row(r, &mut row_buf);
            let text: String = row_buf.iter().map(|c| c.ch).collect();
            text.starts_with("prompt> for i in")
        })
        .expect("wrapped command row must exist in scrollback");

    // Verify both wrapped rows of the command have intact text and default bg.
    sb.read_row(cmd_start, &mut row_buf);
    let line0: String = row_buf.iter().map(|c| c.ch).collect();
    assert_eq!(line0, &wrapped_cmd[..cols]);
    assert!(
        row_buf.iter().all(|c| color_is_default(c.bg)),
        "wrapped command line 0 must not be overwritten with colored backgrounds"
    );

    sb.read_row(cmd_start + 1, &mut row_buf);
    let line1: String = row_buf.iter().map(|c| c.ch).collect();
    assert_eq!(line1.trim_end(), &wrapped_cmd[cols..]);
    assert!(
        sb.is_wrapped(cmd_start + 1),
        "second line of wrapped command must be marked wrapped"
    );
    assert!(
        row_buf.iter().all(|c| color_is_default(c.bg)),
        "wrapped command line 1 must not be overwritten with colored backgrounds"
    );

    // Verify all 4 rows of 64 256-color blocks sit cleanly below the wrapped text.
    for block_row in 0..4usize {
        sb.read_row(cmd_start + 2 + block_row, &mut row_buf);
        for (c, cell) in row_buf.iter().enumerate().take(64) {
            let expected_idx = (block_row * 64 + c) as u32;
            assert_eq!(cell.ch, ' ');
            if expected_idx < 16 {
                assert!(
                    color_is_palette(cell.bg) && cell.bg - 1 == expected_idx,
                    "row {block_row} col {c} should have palette bg {expected_idx}"
                );
            } else {
                assert!(
                    !color_is_default(cell.bg) && !color_is_palette(cell.bg),
                    "row {block_row} col {c} (index {expected_idx}) should have RGB-encoded 256-color bg"
                );
            }
        }
        for cell in row_buf.iter().take(cols).skip(64) {
            assert!(
                color_is_default(cell.bg) && cell.ch == ' ',
                "trailing cells after 64-col block must remain blank with default bg"
            );
        }
    }
}

#[test]
fn test_alt_screen_colored_background_with_text_preserves_glyphs() {
    use crate::term::scrollback::{Cell, color_is_default};

    let grid = TerminalGrid::new(40, 6, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();

    // Enter alt screen, write colored background + text on consecutive rows.
    let _ = navix_vte::parse(
        &parser,
        b"\x1b[?1049h\x1b[1;1H\x1b[48;5;24m\x1b[38;5;231mHeaderText\x1b[0m\x1b[2;1H\x1b[48;5;196m    \x1b[0mPlain",
        &mut handler,
    );
    handler.grid.sync_alt_to_scrollback();

    let sb = handler.grid.scrollback();
    let len = sb.len();
    let base = len.saturating_sub(6);
    let mut row0 = vec![Cell::BLANK; 40];
    let mut row1 = vec![Cell::BLANK; 40];
    sb.read_row(base, &mut row0);
    sb.read_row(base + 1, &mut row1);

    let text0: String = row0[..10].iter().map(|c| c.ch).collect();
    assert_eq!(text0, "HeaderText");
    assert!(row0[..10].iter().all(|c| !color_is_default(c.bg)));

    assert!(
        row1[..4]
            .iter()
            .all(|c| c.ch == ' ' && !color_is_default(c.bg))
    );
    let text1: String = row1[4..9].iter().map(|c| c.ch).collect();
    assert_eq!(text1, "Plain");
    assert!(row1[4..9].iter().all(|c| color_is_default(c.bg)));
}

#[test]
fn test_color_flood_does_not_yank_scrolled_viewport() {
    use std::sync::atomic::Ordering;

    use crate::term::scrollback::Cell;
    let cols = 80;
    let rows = 12;
    let grid = TerminalGrid::new(cols, rows, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Fill scrollback, then scroll up 5 rows (reader = distance from bottom).
    for i in 0..20 {
        let line = format!("history line {i:02}\r\n");
        parser = navix_vte::parse(&parser, line.as_bytes(), &mut handler);
    }
    let sb = handler.grid.scrollback();
    sb.reader.store(5, Ordering::Release);
    let pinned = {
        let sb = handler.grid.scrollback();
        sb.len()
            .saturating_sub(rows)
            .saturating_sub(sb.reader.load(Ordering::Acquire).max(0) as usize)
    };

    // The reported 256-color + truecolor flood.
    for i in 0u16..256 {
        let seq = format!("\x1b[48;5;{i}m \x1b[0m");
        parser = navix_vte::parse(&parser, seq.as_bytes(), &mut handler);
    }
    parser = navix_vte::parse(&parser, b"\r\n", &mut handler);
    for x in 0..40usize {
        let seq = format!("\x1b[48;2;{r};{g};0m ", r = x * 6, g = 255 - x * 6);
        parser = navix_vte::parse(&parser, seq.as_bytes(), &mut handler);
    }
    let _ = navix_vte::parse(&parser, b"\r\necho-done\r\n", &mut handler);

    // Viewport must not jump to the end: `reader` counts rows from the
    // bottom, so it grows with appended rows to keep `viewport_start` fixed.
    let sb = handler.grid.scrollback();
    let viewport_start = sb
        .len()
        .saturating_sub(rows)
        .saturating_sub(sb.reader.load(Ordering::Acquire).max(0) as usize);
    assert_eq!(viewport_start, pinned);

    // Pre-flood content still intact at its logical rows.
    let mut row_buf = vec![Cell::BLANK; cols];
    let len = sb.len();
    let mut found = false;
    for r in 0..len {
        sb.read_row(r, &mut row_buf);
        let text: String = row_buf.iter().map(|c| c.ch).collect();
        if text.starts_with("history line 00") {
            found = true;
            break;
        }
    }
    assert!(found, "pre-flood history must survive the flood");
}

#[test]
fn test_output_preserves_scrolled_viewport() {
    use std::sync::atomic::Ordering;
    let cols = 80;
    let rows = 12;
    let grid = TerminalGrid::new(cols, rows, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();
    for i in 0..20 {
        let line = format!("history line {i:02}\r\n");
        parser = navix_vte::parse(&parser, line.as_bytes(), &mut handler);
    }
    let vp = |handler: &TermHandler| {
        let sb = handler.grid.scrollback();
        sb.len()
            .saturating_sub(rows)
            .saturating_sub(sb.reader.load(Ordering::Acquire).max(0) as usize)
    };
    // Scroll up 5 rows from the bottom, then flood.
    handler.grid.scrollback().reader.store(5, Ordering::Release);
    let pinned = vp(&handler);
    // Plain output, colored output, and wrapped output must not move it.
    parser = navix_vte::parse(&parser, b"hello\r\n", &mut handler);
    assert_eq!(vp(&handler), pinned);
    parser = navix_vte::parse(&parser, b"\x1b[48;5;200m \x1b[0m\r\n", &mut handler);
    assert_eq!(vp(&handler), pinned);
    let long_cmd = "prompt> ".to_owned() + &"x".repeat(cols + 10) + "\r\n";
    let _ = navix_vte::parse(&parser, long_cmd.as_bytes(), &mut handler);
    assert_eq!(
        vp(&handler),
        pinned,
        "wrapped output must not yank the viewport"
    );
}

#[test]
fn test_osc_10_11_and_dsr_996_report_dark_theme_and_ignore_sgr_state() {
    use crate::term::scrollback::{color_is_default, color_is_palette, encode_rgb};

    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Active SGR fg/bg must NEVER pollute OSC 10/11 default color queries.
    parser = navix_vte::parse(
        &parser,
        b"\x1b[38;2;255;0;0m\x1b[48;2;255;255;255m\x1b[?996n\x1b]10;?\x07\x1b]11;?\x07",
        &mut handler,
    );
    let responses = handler.flush_responses();
    assert_eq!(responses.len(), 3);
    assert_eq!(
        responses[0], b"\x1b[?997;1n",
        "default scheme must report dark mode (1)"
    );
    assert_eq!(responses[1], b"\x1b]10;rgb:e5e5/e5e5/e5e5\x07");
    assert_eq!(responses[2], b"\x1b]11;rgb:1a1a/1a1a/1a1a\x07");

    // TrueColor black RGB(0, 0, 0) must NOT collide with palette indices.
    let black = encode_rgb(0, 0, 0);
    assert!(!color_is_default(black));
    assert!(!color_is_palette(black));

    // SGR 7 / 27 / 39 / 49 / 0 must not leak across resets.
    let _ = navix_vte::parse(
        &parser,
        b"\x1b[7mA\x1b[27mB\x1b[39;49mC\x1b[0mD",
        &mut handler,
    );
    let mut row0 = vec![Cell::BLANK; 40];
    handler.grid.scrollback().read_row(0, &mut row0);
    assert_ne!(row0[0].flags & FLAG_INVERSE, 0);
    assert_eq!(row0[1].flags & FLAG_INVERSE, 0);
    assert!(color_is_default(row0[2].fg) && color_is_default(row0[2].bg));
    assert_eq!(row0[3].flags, 0);

    // Publishing the active theme's 16-color ANSI palette must propagate to
    // OSC 4;idx;? queries (e.g. OpenCode's system theme reading purple/green/red).
    let mut pal = [(0u8, 0u8, 0u8); 16];
    pal[1] = (0xfc, 0x61, 0x8d); // theme red
    pal[2] = (0x7b, 0xd8, 0x8f); // theme green
    pal[5] = (0x94, 0x8a, 0xe3); // theme purple/magenta
    state::publish_theme_colors(true, (0xf7, 0xf1, 0xff), (0x22, 0x22, 0x22), pal);
    let _ = navix_vte::parse(
        &parser,
        b"\x1b]4;1;?\x07\x1b]4;2;?\x07\x1b]4;5;?\x07\x1b]11;?\x07",
        &mut handler,
    );
    let pal_resp = handler.flush_responses();
    assert_eq!(pal_resp[0], b"\x1b]4;1;rgb:fcfc/6161/8d8d\x07");
    assert_eq!(pal_resp[1], b"\x1b]4;2;rgb:7b7b/d8d8/8f8f\x07");
    assert_eq!(pal_resp[2], b"\x1b]4;5;rgb:9494/8a8a/e3e3\x07");
    assert_eq!(pal_resp[3], b"\x1b]11;rgb:2222/2222/2222\x07");
}

#[test]
fn test_colored_wrap_does_not_bleed_bg_to_right_margin_and_resize_preserves_title() {
    use crate::term::scrollback::{Cell, color_is_default};

    let cols = 10;
    let grid = TerminalGrid::new(cols, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Set an OSC 2 title, then write 12 colored spaces (wrapping onto row 1 cols 0..2).
    parser = navix_vte::parse(&parser, b"\x1b]2;my-shell\x07", &mut handler);
    {
        let sb = handler.grid.scrollback();
        *sb.title.lock().unwrap() = handler.window.title.clone();
        sb.title_gen.fetch_add(1, Ordering::Release);
    }
    for _ in 0..12 {
        parser = navix_vte::parse(&parser, b"\x1b[48;2;200;50;50m \x1b[0m", &mut handler);
    }

    // Row 1 cols 0..2 have the red bg, while cols 2..10 must stay default bg!
    let mut row1 = vec![Cell::BLANK; cols];
    handler.grid.scrollback().read_row(1, &mut row1);
    assert!(!color_is_default(row1[0].bg));
    assert!(!color_is_default(row1[1].bg));
    for (c, cell) in row1.iter().enumerate().skip(2) {
        assert!(
            color_is_default(cell.bg),
            "unprinted col {c} on wrapped row must keep default background"
        );
    }

    // Resizing (e.g. splitting the first pane) must preserve the pane title!
    handler.grid.resize(8, 5);
    let sb = handler.grid.scrollback();
    assert_eq!(sb.title.lock().unwrap().as_str(), "my-shell");
    assert_ne!(sb.title_gen.load(Ordering::Acquire), 0);
}

#[test]
fn test_kitty_graphics_query_responds_ok_without_storing() {
    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();

    // 1x1 RGB pixel (3 bytes = "AAAA" in base64).
    let _ = navix_vte::parse(
        &parser,
        b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\",
        &mut handler,
    );
    assert!(handler.graphics.images.is_empty());
    assert!(handler.graphics.placements.is_empty());
    let responses = handler.flush_responses();
    assert_eq!(responses, vec![b"\x1b_Gi=31;OK\x1b\\".to_vec()]);
}

#[test]
fn test_kitty_graphics_transmit_display_chunked_and_delete() {
    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // 2x1 RGBA (8 bytes) split across two base64 chunks:
    // [255, 0, 0, 255] = "/wAA/w==" -> chunk 1: "/wAA/w==", chunk 2: "AP8A/w==" ([0, 255, 0, 255]).
    parser = navix_vte::parse(
        &parser,
        b"\x1b_Ga=T,f=32,s=2,v=1,i=7,c=4,r=2,m=1;/wAA/w==\x1b\\",
        &mut handler,
    );
    assert!(handler.graphics.images.is_empty());
    assert!(handler.graphics.chunk.is_some());

    parser = navix_vte::parse(&parser, b"\x1b_Gm=0;AP8A/w==\x1b\\", &mut handler);
    assert!(handler.graphics.chunk.is_none());
    let img = handler.graphics.images.get(&7).expect("image 7 stored");
    assert_eq!((img.width, img.height), (2, 1));
    assert_eq!(img.rgba.as_slice(), &[255, 0, 0, 255, 0, 255, 0, 255]);
    assert_eq!(handler.graphics.placements.len(), 1);
    let p = &handler.graphics.placements[0];
    assert_eq!((p.image_id, p.cols, p.rows), (7, 4, 2));
    assert_eq!(
        handler.flush_responses(),
        vec![b"\x1b_Gi=7;OK\x1b\\".to_vec()]
    );

    // Delete with uppercase `I` frees both placement and image data.
    let _ = navix_vte::parse(&parser, b"\x1b_Ga=d,d=I,i=7\x1b\\", &mut handler);
    assert!(handler.graphics.placements.is_empty());
    assert!(handler.graphics.images.is_empty());
}

#[test]
fn test_kitty_placement_anchor_stays_stable_across_scrollback_eviction() {
    // Capacity is intentionally tiny so printing the image's reserved rows
    // evicts old scrollback rows while the placement is live.
    let grid = TerminalGrid::new(20, 3, 8.0, 16.0, 5);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    parser = navix_vte::parse(&parser, b"0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n", &mut handler);
    let sb_before = handler.grid.scrollback();
    let first_row_before = sb_before.first_row();
    assert!(first_row_before > 0, "test setup must have evicted rows");
    let cursor_logical = handler.grid.cursor.row;
    let expected_anchor = first_row_before + cursor_logical;

    // Place a 1x1 image at the cursor without moving it.
    parser = navix_vte::parse(
        &parser,
        b"\x1b_Ga=T,f=32,s=1,v=1,i=7,C=1;/wAA/w==\x1b\\",
        &mut handler,
    );
    assert_eq!(handler.graphics.placements.len(), 1);
    assert_eq!(handler.graphics.placements[0].anchor_row, expected_anchor);

    // Advance through the scrollback capacity; `first_row` grows but the
    // placement must remain anchored to the same scrollback row.
    let _ = navix_vte::parse(&parser, b"\r\n6\r\n7\r\n8\r\n9\r\n10\r\n", &mut handler);
    let sb_after = handler.grid.scrollback();
    assert!(
        sb_after.first_row() > first_row_before,
        "test setup must evict additional rows"
    );
    assert_eq!(
        handler.graphics.placements[0].anchor_row, expected_anchor,
        "placement anchor must stay at its absolute scrollback row across eviction"
    );
}

#[test]
fn test_prepend_history_line_spans_map_restored_kitty_placement() {
    let mut grid = TerminalGrid::new(3, 4, 8.0, 16.0, 100);
    let prepend = grid.prepend_history(&["abcdef".into(), "".into(), "z".into()]);
    assert_eq!(prepend.added_rows, 4);
    assert_eq!(prepend.line_spans, vec![(0, 2), (2, 1), (3, 1)]);

    let mut placement = KittyPlacement {
        image_id: 1,
        placement_id: 0,
        anchor_row: 0,
        anchor_col: 0,
        is_alt: false,
        src_x: 0,
        src_y: 0,
        src_w: 0,
        src_h: 0,
        cell_x_offset: 0,
        cell_y_offset: 0,
        cols: 1,
        rows: 1,
        explicit_cols: 1,
        explicit_rows: 1,
        z_index: 0,
        saved_line: Some(1),
        saved_row_in_line: 0,
    };
    assert!(placement.resolve_restored_line(&prepend.line_spans));
    assert_eq!(placement.anchor_row, 2);
    assert_eq!(placement.saved_line, None);

    placement.saved_line = Some(0);
    placement.saved_row_in_line = 1;
    assert!(placement.resolve_restored_line(&prepend.line_spans));
    assert_eq!(placement.anchor_row, 1);

    placement.saved_line = Some(99);
    assert!(!placement.resolve_restored_line(&prepend.line_spans));
}

#[test]
fn test_kitty_graphics_erase_display_clears_active_screen_only() {
    let grid = TerminalGrid::new(40, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Place image 1 on main screen (quiet=2).
    parser = navix_vte::parse(
        &parser,
        b"\x1b_Ga=T,f=32,s=1,v=1,i=1,q=2,C=1;/wAA/w==\x1b\\",
        &mut handler,
    );
    // Enter alt screen and place image 2.
    parser = navix_vte::parse(
        &parser,
        b"\x1b[?1049h\x1b_Ga=T,f=32,s=1,v=1,i=2,q=2,C=1;AP8A/w==\x1b\\",
        &mut handler,
    );
    assert_eq!(handler.graphics.placements.len(), 2);

    // CSI 2 J on alt screen clears alt placement only, keeping main placement.
    let _ = navix_vte::parse(&parser, b"\x1b[2J", &mut handler);
    assert_eq!(handler.graphics.placements.len(), 1);
    assert_eq!(handler.graphics.placements[0].image_id, 1);
    assert!(!handler.graphics.placements[0].is_alt);
}

#[test]
fn test_horizontal_split_preserves_scrolled_up_viewport_top() {
    use std::sync::atomic::Ordering;

    let grid = TerminalGrid::new(40, 20, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    for i in 0..80 {
        let line = format!("line-{i:03}\r\n");
        parser = navix_vte::parse(&parser, line.as_bytes(), &mut handler);
    }

    // Scroll up 30 rows from bottom (viewport_top = len - 20 - 30).
    let sb_before = handler.grid.scrollback();
    let len_before = sb_before.len();
    sb_before.reader.store(30, Ordering::Release);
    let expected_top = len_before - 20 - 30;

    // Horizontal split: same cols (40), half rows (10).
    handler.grid.resize(40, 10);

    let sb_after = handler.grid.scrollback();
    let reader_after = sb_after.reader.load(Ordering::Acquire).max(0) as usize;
    let actual_top = sb_after
        .len()
        .saturating_sub(10)
        .saturating_sub(reader_after);
    assert_eq!(
        actual_top, expected_top,
        "horizontal split must keep the scrolled-up viewport pinned to the same top line"
    );
}

#[test]
fn test_split_after_clear_keeps_prompt_at_top_instead_of_jumping_to_bottom() {
    let grid = TerminalGrid::new(40, 20, 8.0, 16.0, 200);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Generate scrollback history.
    for i in 0..50 {
        let line = format!("hist-{i:03}\r\n");
        parser = navix_vte::parse(&parser, line.as_bytes(), &mut handler);
    }
    // Simulate `clear` (`CSI 2 J` + `CSI H`) and draw a prompt at the top of the viewport.
    parser = navix_vte::parse(&parser, b"\x1b[2J\x1b[Hprompt> ", &mut handler);
    let _ = parser;

    let sb_before = handler.grid.scrollback();
    let vp_before = sb_before.len().saturating_sub(20);
    assert_eq!(
        handler.grid.cursor.row, vp_before,
        "cursor should sit at row 0 of the cleared viewport before split"
    );

    // Vertical split (cols halved, rows slightly reduced for pane frame).
    handler.grid.resize(20, 18);

    let sb_after = handler.grid.scrollback();
    let vp_after = sb_after.len().saturating_sub(18);
    assert_eq!(
        handler.grid.cursor.row, vp_after,
        "vertical split after clear must keep prompt at top of viewport instead of jumping to bottom"
    );
}

#[test]
fn test_pending_wrap_preserved_across_modes_and_private_csi_s_ignored() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(10, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Fill row 0 completely (10 chars -> pending_wrap = true), then toggle
    // DEC 2026 / DECTCEM / BEL before printing the next character.
    parser = navix_vte::parse(
        &parser,
        b"0123456789\x1b[?2026l\x1b[?25h\x07A",
        &mut handler,
    );
    assert_eq!(handler.grid.cursor.row, 1);
    assert_eq!(handler.grid.cursor.col, 1);

    let mut row0 = vec![Cell::BLANK; 10];
    let mut row1 = vec![Cell::BLANK; 10];
    handler.grid.scrollback().read_row(0, &mut row0);
    handler.grid.scrollback().read_row(1, &mut row1);
    assert_eq!(row0.iter().map(|c| c.ch).collect::<String>(), "0123456789");
    assert_eq!(row1[0].ch, 'A');

    // Private `CSI ? 1 ; 2 ; 0 S` (XTSMGRAPHICS) must not scroll the screen.
    let len_before = handler.grid.scrollback().len();
    let _ = navix_vte::parse(&parser, b"\x1b[?1;2;0S", &mut handler);
    assert_eq!(handler.grid.scrollback().len(), len_before);
    handler.grid.scrollback().read_row(0, &mut row0);
    assert_eq!(row0.iter().map(|c| c.ch).collect::<String>(), "0123456789");
}

#[test]
fn test_insert_lines_and_scroll_down_grow_partial_viewport() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(20, 10, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Only 3 lines written in a 10-row viewport (sb_len = 3 < rows = 10).
    parser = navix_vte::parse(&parser, b"line0\r\nline1\r\nline2", &mut handler);
    // Move to row 1 (line1) and insert 1 line (`CSI 1 L`).
    let _ = navix_vte::parse(&parser, b"\x1b[2;1H\x1b[1L", &mut handler);

    let sb = handler.grid.scrollback();
    assert_eq!(sb.len(), 4);
    let mut buf = vec![Cell::BLANK; 20];
    let row_text = |r: usize, buf: &mut [Cell]| {
        sb.read_row(r, buf);
        buf.iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_owned()
    };
    assert_eq!(row_text(0, &mut buf), "line0");
    assert_eq!(row_text(1, &mut buf), "");
    assert_eq!(row_text(2, &mut buf), "line1");
    assert_eq!(row_text(3, &mut buf), "line2");
}

#[test]
fn test_pending_wrap_preserved_across_osc8_st_and_decsc() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(10, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Fill 10 columns with an OSC 8 hyperlink terminated by ST (`ESC \`),
    // then print 'X'. `ESC \` must NOT clear pending_wrap, so 'X' wraps to row 1 col 0.
    parser = navix_vte::parse(
        &parser,
        b"\x1b]8;;https://example.com\x1b\\0123456789\x1b]8;;\x1b\\X",
        &mut handler,
    );
    let mut row0 = vec![Cell::BLANK; 10];
    let mut row1 = vec![Cell::BLANK; 10];
    handler.grid.scrollback().read_row(0, &mut row0);
    handler.grid.scrollback().read_row(1, &mut row1);
    assert_eq!(row0.iter().map(|c| c.ch).collect::<String>(), "0123456789");
    assert_eq!(row1[0].ch, 'X');

    // DECSC (`ESC 7`) / DECRC (`ESC 8`) and SCOSC (`CSI s`) / SCORC (`CSI u`)
    // must preserve pending_wrap at the right margin.
    parser = navix_vte::parse(&parser, b"\x1b[3;1Habcdefghij\x1b7\x1b8Y", &mut handler);
    let mut row2 = vec![Cell::BLANK; 10];
    let mut row3 = vec![Cell::BLANK; 10];
    handler.grid.scrollback().read_row(2, &mut row2);
    handler.grid.scrollback().read_row(3, &mut row3);
    assert_eq!(row2.iter().map(|c| c.ch).collect::<String>(), "abcdefghij");
    assert_eq!(row3[0].ch, 'Y');

    let _ = navix_vte::parse(&parser, b"\x1b[4;1H0123456789\x1b[s\x1b[uZ", &mut handler);
    let mut row4 = vec![Cell::BLANK; 10];
    handler.grid.scrollback().read_row(3, &mut row3);
    handler.grid.scrollback().read_row(4, &mut row4);
    assert_eq!(row3.iter().map(|c| c.ch).collect::<String>(), "0123456789");
    assert_eq!(row4[0].ch, 'Z');
}

#[test]
fn test_alt_screen_insert_and_delete_lines_reset_alt_cursor_col() {
    let grid = TerminalGrid::new(20, 6, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // Enter alt screen, move cursor to the rightmost column of row 2,
    // then insert a line (`CSI 1 L`) and print "hello".
    // `alt.state.cursor_col` must be reset to 0 so 'h' does NOT land at col 19
    // and wrap "ello" onto the next row.
    parser = navix_vte::parse(&parser, b"\x1b[?1049h\x1b[2;20H\x1b[1Lhello", &mut handler);
    let row1: String = handler.grid.alt.row(1).iter().map(|c| c.ch).collect();
    let row2: String = handler.grid.alt.row(2).iter().map(|c| c.ch).collect();
    assert_eq!(row1.trim_end(), "hello");
    assert_eq!(row2.trim_end(), "");
    assert_eq!(handler.grid.alt.state.cursor_col, 5);
    assert_eq!(handler.grid.cursor.col, 5);

    // Same for delete_lines (`CSI 1 M`) from the rightmost column.
    let _ = navix_vte::parse(&parser, b"\x1b[3;20H\x1b[1Mworld", &mut handler);
    let row2: String = handler.grid.alt.row(2).iter().map(|c| c.ch).collect();
    let row3: String = handler.grid.alt.row(3).iter().map(|c| c.ch).collect();
    assert_eq!(row2.trim_end(), "world");
    assert_eq!(row3.trim_end(), "");
    assert_eq!(handler.grid.alt.state.cursor_col, 5);
    assert_eq!(handler.grid.cursor.col, 5);
}

#[test]
fn fuzz_main_screen_matches_alt_screen() {
    use crate::term::scrollback::Cell;

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }
    let (cols, rows) = (30usize, 10usize);
    let words = [
        "hello",
        "world",
        "release.yml",
        "grid.rs:1-2",
        "x",
        "Generating...",
        "é✓",
        "日本",
        "😀",
        "☀️",
    ];
    for seed in 1..2000u64 {
        let mut main = TermHandler::new(TerminalGrid::new(cols, rows, 8.0, 16.0, 1000));
        let mut alt = TermHandler::new(TerminalGrid::new(cols, rows, 8.0, 16.0, 1000));
        let mut mp = ParserState::default();
        let mut ap = ParserState::default();
        mp = navix_vte::parse(&mp, "\r\n".repeat(rows - 1).as_bytes(), &mut main);
        mp = navix_vte::parse(&mp, b"\x1b[H", &mut main);
        ap = navix_vte::parse(&ap, b"\x1b[?1049h", &mut alt);
        let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
        let mut log: Vec<String> = Vec::new();
        for step in 0..60 {
            let mut chunk = String::new();
            for _ in 0..(1 + rng.below(5)) {
                match rng.below(21) {
                    0 => chunk.push('\r'),
                    1 => chunk.push_str(&format!("\x1b[{}A", rng.below(5))),
                    2 => chunk.push_str(&format!("\x1b[{}B", rng.below(5))),
                    3 => chunk.push_str(&format!("\x1b[{}C", rng.below(8))),
                    4 => chunk.push_str(&format!("\x1b[{}D", rng.below(8))),
                    5 => chunk.push_str(&format!("\x1b[{}G", rng.below(31))),
                    6 => chunk.push_str(&format!("\x1b[{};{}H", rng.below(11), rng.below(31))),
                    7 => chunk.push_str(&format!("\x1b[{}K", rng.below(3))),
                    8 => chunk.push_str(&format!("\x1b[{}L", rng.below(4))),
                    9 => chunk.push_str(&format!("\x1b[{}M", rng.below(4))),
                    10 => chunk.push_str(&format!("\x1b[{}P", rng.below(6))),
                    11 => chunk.push_str(&format!("\x1b[{}@", rng.below(6))),
                    12 => chunk.push_str(&format!("\x1b[{}X", rng.below(6))),
                    13 => chunk.push_str(&format!("\x1b[{}S", rng.below(3))),
                    14 => chunk.push_str(&format!("\x1b[{}T", rng.below(3))),
                    15 => chunk.push_str("\x1b]8;;http://a.b/c\x1b\\"),
                    16 => chunk.push_str("\x1b]8;;\x1b\\"),
                    17 => chunk.push_str(&format!("\x1b[{}J", [0, 0, 2][rng.below(3) as usize])),
                    18 => chunk.push_str("\x1b7"),
                    19 => chunk.push_str("\x1b8"),
                    _ => chunk.push_str(words[rng.below(words.len() as u64) as usize]),
                }
            }
            log.push(format!("{chunk:?}"));
            mp = navix_vte::parse(&mp, chunk.as_bytes(), &mut main);
            ap = navix_vte::parse(&ap, chunk.as_bytes(), &mut alt);
            alt.grid.sync_alt_to_scrollback();
            let msb = main.grid.scrollback();
            let asb = alt.grid.scrollback();
            let mvs = msb.len().saturating_sub(rows);
            let avs = asb.len().saturating_sub(rows);
            for r in 0..rows {
                let mut a = vec![Cell::BLANK; cols];
                let mut b = vec![Cell::BLANK; cols];
                msb.read_row(mvs + r, &mut a);
                asb.read_row(avs + r, &mut b);
                let k = |c: &Cell| (c.ch, c.fg, c.bg, c.flags, c.extra_index != 0);
                for c in 0..cols {
                    if k(&a[c]) != k(&b[c]) {
                        panic!(
                            "seed {seed} step {step}: row {r} col {c} main {:?} alt {:?}\nmain row: {:?}\nalt  row: {:?}\nchunks:\n{}",
                            a[c],
                            b[c],
                            a.iter().map(|c| c.ch).collect::<String>(),
                            b.iter().map(|c| c.ch).collect::<String>(),
                            log.join("\n")
                        );
                    }
                }
            }
            let mc = (
                main.grid.cursor.row.saturating_sub(mvs),
                main.grid.cursor.col,
                main.grid.cursor.pending_wrap,
            );
            let ac = (
                alt.grid.cursor.row,
                alt.grid.cursor.col,
                alt.grid.cursor.pending_wrap,
            );
            if mc != ac {
                panic!(
                    "seed {seed} step {step}: cursor main {mc:?} alt {ac:?}\nchunks:\n{}",
                    log.join("\n")
                );
            }
        }
    }
}

#[test]
fn fuzz_chunk_split_parsing_matches_whole_stream() {
    use crate::term::scrollback::Cell;

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }
    let (cols, rows) = (30usize, 10usize);
    let words = [
        "hello",
        "wörld",
        "release.yml",
        "✓✦",
        "日本",
        "Generating...",
        "😀",
    ];
    for seed in 1..3000u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
        let mut stream: Vec<u8> = Vec::new();
        stream.extend_from_slice(b"\x1b[?1049h\x1b[?2026h");
        for _ in 0..80 {
            let s: String = match rng.below(22) {
                0 => "\r\n".into(),
                1 => "\r".into(),
                2 => format!("\x1b[{}A", rng.below(5)),
                3 => format!("\x1b[{}B", rng.below(5)),
                4 => format!("\x1b[{}C", rng.below(8)),
                5 => format!("\x1b[{}D", rng.below(8)),
                6 => format!("\x1b[{}G", rng.below(31)),
                7 => format!("\x1b[{};{}H", rng.below(11), rng.below(31)),
                8 => format!("\x1b[{}K", rng.below(3)),
                9 => format!("\x1b[{}L", rng.below(4)),
                10 => format!("\x1b[{}M", rng.below(4)),
                11 => format!("\x1b[{}P", rng.below(6)),
                12 => format!("\x1b[{}X", rng.below(6)),
                13 => "\x1b]8;;http://a.b/c\x07".into(),
                14 => "\x1b]8;;http://a.b/c\x1b\\".into(),
                15 => "\x1b]8;;\x1b\\".into(),
                16 => "\x1b[38;2;10;20;30;4:3m".into(),
                17 => "\x1b[0m".into(),
                18 => "\x1b[?2026l\x1b[?2026h".into(),
                19 => format!("\x1b[{}b", rng.below(5)),
                20 => "\x1b[?25l\x1b[?25h".into(),
                _ => words[rng.below(words.len() as u64) as usize].into(),
            };
            stream.extend_from_slice(s.as_bytes());
        }
        let mut whole = TermHandler::new(TerminalGrid::new(cols, rows, 8.0, 16.0, 1000));
        let _ = navix_vte::parse(&ParserState::default(), &stream, &mut whole);
        let mut split = TermHandler::new(TerminalGrid::new(cols, rows, 8.0, 16.0, 1000));
        let mut st = ParserState::default();
        let mut i = 0;
        let mut cuts = Vec::new();
        while i < stream.len() {
            let n = (1 + rng.below(9) as usize).min(stream.len() - i);
            st = navix_vte::parse(&st, &stream[i..i + n], &mut split);
            i += n;
            cuts.push(n);
        }
        whole.grid.sync_alt_to_scrollback();
        split.grid.sync_alt_to_scrollback();
        for r in 0..rows {
            let a: Vec<Cell> = whole.grid.alt.row(r).to_vec();
            let b: Vec<Cell> = split.grid.alt.row(r).to_vec();
            let k = |v: &Vec<Cell>| {
                v.iter()
                    .map(|c| (c.ch, c.fg, c.bg, c.flags, c.extra_index != 0))
                    .collect::<Vec<_>>()
            };
            if k(&a) != k(&b) {
                panic!(
                    "seed {seed}: row {r} differs\nwhole: {:?}\nsplit: {:?}\nstream: {:?}",
                    a.iter().map(|c| c.ch).collect::<String>(),
                    b.iter().map(|c| c.ch).collect::<String>(),
                    String::from_utf8_lossy(&stream)
                );
            }
        }
        let wc = (
            whole.grid.alt.state.cursor_row,
            whole.grid.alt.state.cursor_col,
            whole.grid.alt.state.pending_wrap,
        );
        let sc = (
            split.grid.alt.state.cursor_row,
            split.grid.alt.state.cursor_col,
            split.grid.alt.state.pending_wrap,
        );
        assert_eq!(
            wc,
            sc,
            "seed {seed}: cursor differs\nstream: {:?}",
            String::from_utf8_lossy(&stream)
        );
    }
}

#[test]
fn test_el_and_ed_clear_glyphs_and_sgr_attributes_inclusively() {
    use crate::term::scrollback::{Cell, FLAG_BOLD, FLAG_ITALIC};

    for use_alt in [false, true] {
        let grid = TerminalGrid::new(10, 4, 8.0, 16.0, 100);
        let mut handler = TermHandler::new(grid);
        let mut p = ParserState::default();

        if use_alt {
            p = navix_vte::parse(&p, b"\x1b[?1049h", &mut handler);
        }

        // Write styled text on row 0 ("0123456789") with bold+italic yellow fg,
        // then reset SGR and test EL 0 (`\x1b[0K`), EL 1 (`\x1b[1K`), EL 2 (`\x1b[2K`).
        p = navix_vte::parse(
            &p,
            b"\x1b[1;1H\x1b[1;3;33m0123456789\x1b[0m\x1b[1;6H\x1b[0K",
            &mut handler,
        );
        let read = |h: &TermHandler, r: usize| -> Vec<Cell> {
            if use_alt {
                h.grid.alt.row(r).to_vec()
            } else {
                let mut buf = vec![Cell::BLANK; 10];
                h.grid.scrollback().read_row(r, &mut buf);
                buf
            }
        };
        let r0 = read(&handler, 0);
        for (c, cell) in r0.iter().enumerate() {
            if c < 5 {
                assert_eq!(cell.ch, (b'0' + c as u8) as char);
                assert_ne!(cell.fg, 0);
                assert_ne!(cell.flags & (FLAG_BOLD | FLAG_ITALIC), 0);
            } else {
                assert_eq!(
                    *cell,
                    Cell::BLANK,
                    "EL 0 left styling at col {c} alt={use_alt}"
                );
            }
        }

        // EL 1 from col 2 (1-based 3) must clear cols 0..=2 inclusively.
        p = navix_vte::parse(&p, b"\x1b[1;3H\x1b[1K", &mut handler);
        let r0 = read(&handler, 0);
        for (c, cell) in r0.iter().enumerate().take(3) {
            assert_eq!(
                *cell,
                Cell::BLANK,
                "EL 1 left styling at col {c} alt={use_alt}"
            );
        }
        assert_eq!(r0[3].ch, '3');
        assert_ne!(r0[3].fg, 0);

        // EL 2 clears the entire row including remaining styled cells.
        p = navix_vte::parse(&p, b"\x1b[2K", &mut handler);
        assert!(read(&handler, 0).iter().all(|c| *c == Cell::BLANK));

        // ED 0 from row 1 col 3 clears col 3..10 of row 1 and all of rows 2..4.
        p = navix_vte::parse(
            &p,
            b"\x1b[2;1H\x1b[1;31mAAAAAAAAAA\x1b[3;1HBBBBBBBBBB\x1b[0m\x1b[2;4H\x1b[0J",
            &mut handler,
        );
        let r1 = read(&handler, 1);
        assert_eq!(r1[2].ch, 'A');
        assert_ne!(r1[2].fg, 0);
        for (c, cell) in r1.iter().enumerate().skip(3) {
            assert_eq!(*cell, Cell::BLANK, "ED 0 left styling on row 1 col {c}");
        }
        assert!(read(&handler, 2).iter().all(|c| *c == Cell::BLANK));
    }
}

#[test]
fn test_decsc_decrc_isolated_per_screen_with_sgr_and_pending_wrap() {
    use crate::term::scrollback::{Cell, FLAG_BOLD};

    let grid = TerminalGrid::new(10, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut p = ParserState::default();

    // Main screen: write 10 chars with bold green fg -> pending_wrap = true, then save via ESC 7.
    p = navix_vte::parse(&p, b"\x1b[1;32m0123456789\x1b7", &mut handler);
    assert!(handler.grid.cursor.pending_wrap);

    // Enter alt screen via ?1049h (which saves main cursor via DECSC),
    // save a different cursor/style on alt via ESC 7, mutate, restore on alt.
    p = navix_vte::parse(
        &p,
        b"\x1b[?1049h\x1b[3;4H\x1b[0;31m\x1b7\x1b[1;1H\x1b[0m\x1b8A",
        &mut handler,
    );
    assert_eq!(handler.grid.alt.row(2)[3].ch, 'A');
    assert_ne!(handler.grid.alt.row(2)[3].fg, 0);

    // Exit alt via ?1049l: must restore main screen's cursor, bold green SGR, AND pending_wrap!
    let _ = navix_vte::parse(&p, b"\x1b[?1049lX", &mut handler);
    assert!(!handler.grid.is_alt);
    let mut row1 = vec![Cell::BLANK; 10];
    handler.grid.scrollback().read_row(1, &mut row1);
    assert_eq!(row1[0].ch, 'X');
    assert_ne!(row1[0].flags & FLAG_BOLD, 0);
    assert_ne!(row1[0].fg, 0);
}

#[test]
fn test_agy_slider_and_arrow_glyph_widths_advance_by_one_cell() {
    let symbols = ['▸', '◂', '○', '●', '◉', '─', '━', '·', '•', '⠋', '—', '✓'];
    for &ch in &symbols {
        assert_eq!(
            scrollback::char_col_width(ch),
            1,
            "symbol {:?} (U+{:04X}) must occupy 1 display column",
            ch,
            ch as u32
        );
    }

    // Print an agy slider line containing multi-byte UTF-8 symbols on both main
    // and alt screens and verify exact column count with no spurious wrap.
    let slider = "  Effort  ◂       ●───────────◉─────────○      ▸";
    let expected_cols = slider.chars().count();
    for use_alt in [false, true] {
        let grid = TerminalGrid::new(expected_cols, 4, 8.0, 16.0, 100);
        let mut handler = TermHandler::new(grid);
        let mut p = ParserState::default();
        if use_alt {
            p = navix_vte::parse(&p, b"\x1b[?1049h", &mut handler);
        }
        let _ = navix_vte::parse(&p, slider.as_bytes(), &mut handler);
        assert_eq!(
            handler.grid.cursor.row, 0,
            "slider wrapped unexpectedly (alt={use_alt})"
        );
        assert_eq!(handler.grid.cursor.col, expected_cols);
        assert!(handler.grid.cursor.pending_wrap);
    }
}

#[test]
fn test_main_screen_autowrap_respects_decstbm_scroll_region() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(5, 5, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut p = ParserState::default();

    // Fill 5 rows, set scroll region to rows 2..=4 (1-based), move to row 4 col 1,
    // and write 6 chars ("12345X") so auto-wrap scrolls rows 2..=4 instead of
    // spilling onto row 5 (outside the scroll region).
    p = navix_vte::parse(
        &p,
        b"ROW00\r\nROW01\r\nROW02\r\nROW03\r\nROW04\x1b[2;4r\x1b[4;1H12345X",
        &mut handler,
    );
    let _ = p;
    let sb = handler.grid.scrollback();
    let row_text = |r: usize| {
        let mut buf = vec![Cell::BLANK; 5];
        sb.read_row(r, &mut buf);
        buf.iter().map(|c| c.ch).collect::<String>()
    };
    assert_eq!(row_text(0), "ROW00");
    assert_eq!(row_text(1), "ROW02");
    assert_eq!(row_text(2), "12345");
    assert_eq!(row_text(3), "X    ");
    assert_eq!(row_text(4), "ROW04");
}

#[test]
fn test_decst8c_csi_question_5_w_resets_tab_stops_and_replays_agy_model_switcher() {
    use crate::term::scrollback::Cell;

    // 1. Plain `CSI 5 W` (CTC 5) clears all tab stops, while `CSI ? 5 W` (DECST8C) resets tab stops
    //    to every 8 columns (8, 16, 24, ...) on both screens.
    for use_alt in [false, true] {
        let grid = TerminalGrid::new(40, 6, 8.0, 16.0, 100);
        let mut handler = TermHandler::new(grid);
        let mut p = ParserState::default();
        if use_alt {
            p = navix_vte::parse(&p, b"\x1b[?1049h", &mut handler);
        }

        // Clear all tab stops via CTC 5 (`CSI 5 W`): tab jumps to right margin (39).
        p = navix_vte::parse(&p, b"\x1b[5W\t", &mut handler);
        assert_eq!(handler.grid.cursor.col, 39, "CTC 5 should clear tab stops");

        // Reset tab stops via DECST8C (`CSI ? 5 W`): tabs land at 8 and 16.
        p = navix_vte::parse(&p, b"\r\x1b[?5W\t", &mut handler);
        assert_eq!(
            handler.grid.cursor.col, 8,
            "DECST8C must restore 8-col tabs"
        );
        let _ = navix_vte::parse(&p, b"\t", &mut handler);
        assert_eq!(handler.grid.cursor.col, 16);
    }

    // 2. Replay the exact `agy` Switch Model sequence captured from PTY: `CSI ? 5 W` followed by
    //    Switch Model frames using `\r\n\t\t` + `\x1b[45D` + `\x1b[9A`. Previously `CSI ? 5 W`
    //    executed `tab_clear(3)`, causing `\t\t` to jump to `cols - 1`, wrap the effort labels onto
    //    the next row, and shift all subsequent relative `CSI <n> A` updates onto the wrong rows.
    let (cols, rows) = (100usize, 24usize);
    let mut handler = TermHandler::new(TerminalGrid::new(cols, rows, 8.0, 16.0, 1000));
    let mut p = ParserState::default();

    let agy_stream: &[u8] = concat!(
        "\x1b[?5W\x1b[?2026h",
        "\x1b[1mSwitch Model\x1b[m\x1b[K\r\n",
        "\x1b[K\n",
        "  Search: \x1b[7m \x1b[m\n",
        "\x08\x08\x1b[1K \x1b[90m─\x1b[19C\x1b[m\x1b[K\r\n",
        "\x1b[K\n",
        "\x1b[94m> Gemini Neon      \x1b[39;2m (current)\x1b[m\r\n",
        "  Gemini Carbon\r\n",
        "  Gemini Helium\r\n",
        "  Gemini Hydrogen\r\n",
        "  Orchestrator\r\n",
        "  Claude Opus 5.5\r\n",
        "  Claude Sonnet 5.5\r\n",
        "\n",
        "  Effort  \x1b[94m◂\x1b[m \x1b[31m     ●━━━━━━━━━━●━━━━━━━━━━◉\x1b[39;2m──────────○     \x1b[m \x1b[94m▸\x1b[m\n",
        "\x1b[46D\x1b[2m    low      medium   \x1b[31;22;1m   high    \x1b[39;22;2m   xhigh   \x1b[m\n",
        "\x1b[44D\x1b[2;3mDeeper reasoning for complex problems — slower but stronger\x1b[m\r\n",
        "\n",
        "\x1b[1mKeyboard: \x1b[94;22m↑/↓\x1b[m \x1b[90mNavigate\x1b[m\n\n",
        "\x1b[34C\x1b[33mauto\x1b[39;2m · Gemini Neon · high\r\x1b[m\x1b[?2026l",
        // Frame 2: Down arrow -> Gemini Carbon (uses `\r\n\t\t` + `\x1b[45D`!)
        "\x1b[?2026h\x1b[14A  Gemini Neon      \r\n",
        "\x1b[94m> Gemini Carbon    \x1b[m\n\n\n\n\n\n\n",
        "\x1b[7D\x1b[33m       ●━━━━━━━━━━━━━━◉\x1b[39;2m──────────────○       \x1b[m \x1b[94m▸\x1b[m\r\n",
        "\t\t\x1b[2m  low      \x1b[33;22;1m    medium     \x1b[39;22;2m     high      \x1b[m\n",
        "\x1b[45D\x1b[2;3mBalanced speed and reasoning quality for most tasks\x1b[m\x1b[K\x1b[?2026l",
        // Frame 3: Down arrow -> Gemini Helium (uses `\r\x1b[9A` + `\r\n\t\t` + `\x1b[P`)
        "\x1b[?2026h\r\x1b[9A  Gemini Carbon\x1b[K\r\n",
        "\x1b[94m> Gemini Helium    \x1b[m\n\n\n\n\n\n\x08\x08",
        "\x1b[33m●━━━━━━━━━━◉\x1b[39;2m──────────○──────────○ \x1b[m\x1b[P\r\n",
        "\t\t\x1b[2mlow    \x1b[33;22;1m  medium   \x1b[39;22;2m   high       xhigh \x1b[m\x1b[P\x1b[?2026l",
    )
    .as_bytes();

    p = navix_vte::parse(&p, agy_stream, &mut handler);
    let _ = p;

    let sb = handler.grid.scrollback();
    let row_text = |r: usize| {
        let mut buf = vec![Cell::BLANK; cols];
        sb.read_row(r, &mut buf);
        buf.iter()
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_owned()
    };

    assert_eq!(row_text(0), "Switch Model");
    assert_eq!(row_text(2), "  Search:");
    assert_eq!(row_text(5), "  Gemini Neon       (current)");
    assert_eq!(row_text(6), "  Gemini Carbon");
    assert_eq!(row_text(7), "> Gemini Helium");
    assert_eq!(row_text(8), "  Gemini Hydrogen");
    assert_eq!(row_text(9), "  Orchestrator");
    assert_eq!(row_text(10), "  Claude Opus 5.5");
    assert_eq!(row_text(11), "  Claude Sonnet 5.5");
    assert_eq!(
        row_text(13),
        "  Effort  ◂      ●━━━━━━━━━━◉──────────○──────────○      ▸"
    );
    assert_eq!(
        row_text(14),
        "                low      medium      high       xhigh"
    );
    assert_eq!(
        row_text(15),
        "            Balanced speed and reasoning quality for most tasks"
    );
}

#[test]
fn test_mouse_sgr_mode_transitions_pager_exit_and_shift_bypass() {
    use crate::gui::handlers::MouseForwardState;

    let grid = TerminalGrid::new(80, 24, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();
    let mut forward = MouseForwardState::new();

    // Simulate `git log` / `less -R --mouse` startup: enters alt screen and enables ?1000h +
    // ?1006h.
    parser = navix_vte::parse(
        &parser,
        b"\x1b[?1049h\x1b[24;1H\x1b[?1h\x1b=\x1b[?1000h\x1b[?1006hcommit b6d23f4f\r\n:",
        &mut handler,
    );
    let enc = handler.build_keyboard_encoder();
    assert_eq!(enc.mouse_tracking_mode, 2);
    assert_eq!(enc.mouse_encoding, 2);

    // Shift + double-click bypass inside `less` must leak zero `\x1b[<` bytes.
    for _ in 0..2 {
        assert_eq!(
            forward.handle_button(&enc, 1, 10, 0, 0, true, 4, true, (16, 32)),
            None
        );
        assert_eq!(
            forward.handle_button(&enc, 1, 10, 0, 0, false, 4, true, (16, 32)),
            None
        );
    }

    // Normal click inside `less` sends complete SGR press + release.
    let press = forward
        .handle_button(&enc, 1, 10, 0, 0, true, 0, false, (16, 32))
        .expect("normal click press in mode 1000+1006");
    assert_eq!(press, "\x1b[<0;11;1M");

    // Abrupt pager exit (`?1049l` WITHOUT `?1000l`/`?1006l`) must reset mouse modes
    // so neither the pending release nor subsequent clicks leak `ESC[<`.
    parser = navix_vte::parse(&parser, b"\x1b[?1049l", &mut handler);
    let enc_after_exit = handler.build_keyboard_encoder();
    assert_eq!(enc_after_exit.mouse_tracking_mode, 0);
    assert_eq!(enc_after_exit.mouse_encoding, 0);
    assert_eq!(
        forward.handle_button(&enc_after_exit, 1, 10, 0, 0, false, 0, false, (16, 32)),
        None
    );
    assert_eq!(
        forward.handle_button(&enc_after_exit, 1, 10, 0, 0, true, 0, false, (16, 32)),
        None
    );

    // Child enables ?1002h + ?1006h on main screen and exits without disabling:
    // OSC 133;D (CommandFinished) resets mouse modes before the shell prompt runs.
    parser = navix_vte::parse(&parser, b"\x1b[?1002h\x1b[?1006h", &mut handler);
    assert_eq!(handler.mouse.tracking_mode, 3);
    assert_eq!(handler.mouse.encoding, 2);
    parser = navix_vte::parse(&parser, b"\x1b]133;D;0\x07", &mut handler);
    let enc_prompt = handler.build_keyboard_encoder();
    assert_eq!(enc_prompt.mouse_tracking_mode, 0);
    assert_eq!(enc_prompt.mouse_encoding, 0);
    assert_eq!(
        forward.handle_button(&enc_prompt, 1, 4, 2, 0, true, 0, false, (16, 32)),
        None
    );

    // CSI ? 1006 h alone (no tracking mode) and CSI > 1 s must never emit SGR clicks.
    parser = navix_vte::parse(&parser, b"\x1b[?1006h\x1b[>1s", &mut handler);
    let enc_1006_only = handler.build_keyboard_encoder();
    assert_eq!(enc_1006_only.mouse_tracking_mode, 0);
    assert_eq!(
        forward.handle_button(&enc_1006_only, 1, 4, 2, 0, true, 0, false, (16, 32)),
        None
    );

    // SGR pixel mode (?1000h + ?1016h) encodes pixel coords and cleans up on ?1016l / ?1000l.
    parser = navix_vte::parse(&parser, b"\x1b[?1000h\x1b[?1016h", &mut handler);
    let enc_px = handler.build_keyboard_encoder();
    assert!(enc_px.sgr_pixels_mode);
    assert_eq!(
        enc_px.encode_mouse(2, 3, 0, true, 0, (16, 32)).as_deref(),
        Some("\x1b[<0;32;96M")
    );
    let _ = navix_vte::parse(&parser, b"\x1b[?1016l\x1b[?1000l", &mut handler);
    let enc_clean = handler.build_keyboard_encoder();
    assert!(!enc_clean.sgr_pixels_mode);
    assert_eq!(enc_clean.mouse_tracking_mode, 0);
    assert_eq!(enc_clean.encode_mouse(2, 3, 0, true, 0, (16, 32)), None);
}

#[test]
fn test_less_mouse_two_chunk_esc_echo_clears_back_to_colon_prompt() {
    use crate::term::scrollback::Cell;

    let cols = 80;
    let rows = 24;
    let grid = TerminalGrid::new(cols, rows, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();

    // `less --mouse -R` startup in alt screen with bottom-row `:` prompt.
    parser = navix_vte::parse(
        &parser,
        b"\x1b[?1049h\x1b[24;1H\x1b[?1h\x1b=\x1b[?1000h\x1b[?1006h\rcommit b6d23f4f\r\n:\x1b[K",
        &mut handler,
    );
    handler.grid.sync_alt_to_scrollback();

    // Exact 2-write burst emitted by macOS `less 668 --mouse` on an SGR click:
    // chunk 1 echoes ` ESC[<`, chunk 2 restores `:\x1b[K` ~0.1ms later.
    parser = navix_vte::parse(
        &parser,
        b"\r\x1b[K \x1b[KESC\x08\x08\x08ESC\x1b[K[\x08[\x1b[K<\x08<",
        &mut handler,
    );
    let _ = navix_vte::parse(&parser, b"\r\x1b[K:\x1b[K", &mut handler);
    handler.grid.sync_alt_to_scrollback();

    let sb = handler.grid.scrollback();
    let bottom_logical = sb.len().saturating_sub(1);
    let mut row_buf = vec![Cell::BLANK; cols];
    sb.read_row(bottom_logical, &mut row_buf).unwrap();
    let text: String = row_buf.iter().map(|c| c.ch).collect();
    assert_eq!(text.trim_end(), ":");
    assert!(
        !text.contains("ESC"),
        "transient ESC[< echo must be fully erased back to colon prompt, got {:?}",
        text.trim_end()
    );
}

#[test]
fn test_grapheme_spacing_marks_and_conjunct_cluster_widths() {
    let cases: &[(&str, usize)] = &[
        ("क\u{093E}", 2),                // Devanagari KA + AA spacing mark
        ("क\u{094D}ष", 2),               // Devanagari virama conjunct
        ("क\u{094D}ष\u{093E}", 2),       // conjunct + spacing mark stays 2
        ("ក\u{17D2}ដៅ", 2),              // Khmer coeng + vowel
        ("𑄇\u{11133}𑄠𑄬", 2),             // Chakma conjunct + spacing mark
        ("\u{1A63}\u{1A60}\u{1A20}", 2), // Khün leading spacing mark + join
        ("\u{1A63}\u{1A60}\u{1A32}\u{1A71}", 2),
        ("ก\u{0E33}", 2), // Thai base + SARA AM
        ("ำ", 1),         // standalone SARA AM
    ];
    for &(input, expected) in cases {
        let grid = TerminalGrid::new(40, 4, 8.0, 16.0, 100);
        let mut handler = TermHandler::new(grid);
        let parser = ParserState::default();
        let _ = navix_vte::parse(&parser, input.as_bytes(), &mut handler);
        assert_eq!(
            handler.grid.cursor.col, expected,
            "width mismatch for {input:?}"
        );
    }
    // A leading spacing mark after prompt whitespace must start its own cluster.
    let grid = TerminalGrid::new(40, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let _ = navix_vte::parse(
        &parser,
        " \u{1A63}\u{1A60}\u{1A20}".as_bytes(),
        &mut handler,
    );
    assert_eq!(handler.grid.cursor.col, 3);
}

#[test]
fn test_vs15_narrows_and_standalone_emoji_widths() {
    use crate::term::scrollback::Cell;

    let grid = TerminalGrid::new(40, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let _ = navix_vte::parse(&parser, "⌚\u{FE0E}X".as_bytes(), &mut handler);
    assert_eq!(handler.grid.cursor.col, 2);
    let mut row = vec![Cell::BLANK; 40];
    handler.grid.scrollback().read_row(0, &mut row);
    assert_eq!(row[0].ch, '⌚');
    assert_eq!(row[1].ch, 'X');

    for (input, expected_first) in [("\u{1F1E6}", '\u{1F1E6}'), ("\u{1F3FB}", '\u{1F3FB}')] {
        let grid = TerminalGrid::new(10, 4, 8.0, 16.0, 100);
        let mut handler = TermHandler::new(grid);
        let parser = ParserState::default();
        let _ = navix_vte::parse(&parser, input.as_bytes(), &mut handler);
        assert_eq!(handler.grid.cursor.col, 2, "standalone width for {input:?}");
        let mut row = vec![Cell::BLANK; 10];
        handler.grid.scrollback().read_row(0, &mut row);
        assert_eq!(row[0].ch, expected_first);
        assert_eq!(row[1].ch, WIDE_CONT);
    }

    // A standalone skin tone modifier after prompt whitespace stays 2 cells.
    let grid = TerminalGrid::new(10, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let _ = navix_vte::parse(&parser, " \u{1F3FB}".as_bytes(), &mut handler);
    assert_eq!(handler.grid.cursor.col, 3);

    assert_eq!(scrollback::char_col_width('\u{00AD}'), 1);
    assert_eq!(scrollback::char_col_width('\u{093D}'), 1);
    assert_eq!(scrollback::char_col_width('\u{309B}'), 2);
}

#[test]
fn test_sixel_removed_from_da1_and_dcs_ignored() {
    let grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let parser = navix_vte::parse(&parser, b"\x1b[c", &mut handler);
    let resps = handler.flush_responses();
    assert_eq!(resps, vec![b"\x1b[?62;22;52c".to_vec()]);

    // Unsupported Sixel DCS payloads are ignored without affecting the grid.
    let _ = navix_vte::parse(&parser, b"\x1bPq#0;2;0;0;0#1~-\x1b\\", &mut handler);
    assert_eq!(handler.grid.cursor.col, 0);
    assert!(handler.flush_responses().is_empty());
}

#[test]
fn test_xtversion_includes_version() {
    let grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let _ = navix_vte::parse(&parser, b"\x1b[>q", &mut handler);
    assert_eq!(
        handler.flush_responses(),
        vec![format!("\x1bP>|navix {}\x1b\\", env!("CARGO_PKG_VERSION")).into_bytes()]
    );
}

#[test]
fn test_xtgettcap_reports_ms_and_terminfo_capabilities() {
    let grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    // Query `Ms` (OSC 52 write capability) and `kcuu1` (up arrow), plus unknown `ZZ`.
    let _ = navix_vte::parse(
        &parser,
        b"\x1bP+q4d73\x1b\\\x1bP+q6b63757531\x1b\\\x1bP+q5a5a\x1b\\",
        &mut handler,
    );
    let resps = handler.flush_responses();
    assert_eq!(resps.len(), 3, "responses: {resps:?}");
    assert!(
        resps[0].starts_with(b"\x1bP1+r4d73=") && resps[0].ends_with(b"\x1b\\"),
        "Ms response: {:?}",
        resps[0]
    );
    assert_eq!(
        resps[1],
        b"\x1bP1+r6b63757531=1B4F41\x1b\\".to_vec(),
        "kcuu1 response: {:?}",
        resps[1]
    );
    assert_eq!(resps[2], b"\x1bP0+r5a5a\x1b\\".to_vec());

    // Query RGB and Sync too, confirming the table is broad and values are valid.
    let _ = navix_vte::parse(
        &parser,
        b"\x1bP+q524742\x1b\\\x1bP+q53796e63\x1b\\",
        &mut handler,
    );
    let resps = handler.flush_responses();
    assert_eq!(resps[0], b"\x1bP1+r524742=38\x1b\\".to_vec());
    assert!(
        resps[1].starts_with(b"\x1bP1+r53796e63=") && resps[1].ends_with(b"\x1b\\"),
        "Sync response: {:?}",
        resps[1]
    );
}

#[test]
fn test_decrqss_sgr_reports_truecolor_in_sgr_format() {
    let grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let parser = navix_vte::parse(&parser, b"\x1b[48:2:1:2:3m", &mut handler);
    let _ = navix_vte::parse(&parser, b"\x1bP$qm\x1b\\", &mut handler);
    let resps = handler.flush_responses();
    assert_eq!(resps, vec![b"\x1bP1$r0;48:2::1:2:3m\x1b\\".to_vec()]);

    // Bold + foreground + background truecolor should round-trip as SGR params.
    let parser = navix_vte::parse(&parser, b"\x1b[0;1;38:2:1:2:3;48:2:4:5:6m", &mut handler);
    let _ = navix_vte::parse(&parser, b"\x1bP$qm\x1b\\", &mut handler);
    assert_eq!(
        handler.flush_responses(),
        vec![b"\x1bP1$r0;1;38:2::1:2:3;48:2::4:5:6m\x1b\\".to_vec()]
    );
}

#[test]
fn test_bracketed_paste_mime_mode_5522_decrqm() {
    let grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let parser = navix_vte::parse(&parser, b"\x1b[?5522$p", &mut handler);
    assert_eq!(handler.flush_responses(), vec![b"\x1b[?5522;2$y".to_vec()]);
    let _ = navix_vte::parse(&parser, b"\x1b[?5522h\x1b[?5522$p", &mut handler);
    assert_eq!(handler.flush_responses(), vec![b"\x1b[?5522;1$y".to_vec()]);
}

#[test]
fn test_utf8_c1_controls_do_not_advance_cursor() {
    let grid = TerminalGrid::new(10, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let _ = navix_vte::parse(&parser, b"\xc2\x80\xc2\x9fA", &mut handler);
    assert_eq!(handler.grid.cursor.col, 1);
    assert_eq!(handler.grid.get_cell(0, 0).ch, 'A');
}

#[test]
fn test_xtgettcap_batch_does_not_drop_responses() {
    let grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    // ucs-detect probes all capabilities in a single batch.
    let mut query = Vec::new();
    for _ in 0..256 {
        query.extend_from_slice(b"\x1bP+q544E\x1b\\");
    }
    let _ = navix_vte::parse(&parser, &query, &mut handler);
    assert_eq!(handler.flush_responses().len(), 256);
}

#[test]
fn test_javanese_ha_tali_cluster_advances_exactly_two_cells() {
    let grid = TerminalGrid::new(20, 2, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let parser = ParserState::default();
    let _ = navix_vte::parse(
        &parser,
        "\u{a9b2}\u{a9ba}\", 31% used".as_bytes(),
        &mut handler,
    );

    let row = handler
        .grid
        .scrollback()
        .with_row(0, |cells| cells.to_vec())
        .expect("row 0");
    assert_eq!(row[0].ch, '\u{a9b2}');
    assert_eq!(row[1].ch, WIDE_CONT, "cluster must consume two grid cells");
    assert_eq!(row[2].ch, '"', "following quote must start on cell 2");
    assert_eq!(row[3].ch, ',');
    assert_eq!(
        handler.grid.cursor.col, 13,
        "cursor must advance by grid width (2 + 11 ASCII), ignoring fallback font advance"
    );
    let extra = Cell::extra(&handler.grid.extra_table, &row[0]).expect("vowel suffix");
    assert_eq!(&extra.suffix[..extra.suffix_len as usize], &['\u{a9ba}']);
}

#[test]
fn test_javanese_wide_clusters_keep_ucs_detect_frame_borders_aligned() {
    // Width-2 Javanese graphemes exercising one spacing mark, stacked
    // spacing marks, and virama conjuncts (including the final entries of
    // ucs-detect's width-2 Javanese table).
    let graphemes = [
        "ꦏꦾ",
        "ꦏꦾꦴ",
        "ꦏ꧀ꦠ",
        "ꦏ꧀ꦠꦶ",
        "ꦲꦺ",
        "ꦲꦺꦴ",
        "ꦢꦿ",
        "ꦢꦿꦺ",
        "ꦥꦿ",
        "ꦥꦿꦺ",
        "ꦱꦿ",
        "ꦱꦿꦺ",
        "ꦠꦿ",
        "ꦠꦿꦺ",
        "ꦲꦺꦴ",
        "ꦏꦾ",
        "ꦏꦾꦴ",
        "ꦏ꧀ꦠ",
        "ꦏ꧀ꦠꦶ",
        "ꦲꦺ",
        "ꦲꦺꦴ",
        "ꦢꦿ",
        "ꦢꦿꦺ",
        "ꦥꦿ",
        "ꦥꦿꦺ",
        "ꦱꦿ",
        "ꦱꦿꦺ",
        "ꦠꦿ",
        "\u{a9b2}\u{a9ba}",
        "\u{a9b2}\u{a9ba}\u{a9b4}",
    ];
    let width = 80usize;
    let cols = (width - 1) / 5;
    assert_eq!(cols, 15);
    assert_eq!(graphemes.len(), cols * 2);

    let grid = TerminalGrid::new(width, 4, 10.0, 20.0, 1000);
    let mut handler = TermHandler::new(grid);
    let mut parser = ParserState::default();
    for row in graphemes.chunks(cols) {
        let mut line = String::from("║ ");
        for (index, grapheme) in row.iter().enumerate() {
            if index > 0 {
                line.push_str(" · ");
            }
            line.push_str(grapheme);
        }
        line.push_str(" ║\r\n");
        parser = navix_vte::parse(&parser, line.as_bytes(), &mut handler);
    }

    assert_eq!(handler.grid.cursor.col, 0);
    let sb = handler.grid.scrollback();
    let mut row = vec![Cell::BLANK; width];
    for row_index in 0..2 {
        sb.read_row(row_index, &mut row).expect("frame row");
        assert_eq!(
            row[cols * 5].ch,
            '║',
            "right frame border drifted on row {row_index}"
        );
        assert!(
            row[cols * 5 + 1..].iter().all(|cell| cell.ch == ' '),
            "unexpected wrapping past the right frame border on row {row_index}"
        );
    }
}

#[test]
fn fish_title_hook_does_not_inject_command_escapes_into_output() {
    use std::process::{Command, Stdio};

    let fish = ["fish", "/opt/homebrew/bin/fish", "/usr/bin/fish"]
        .into_iter()
        .find(|program| {
            Command::new(program)
                .arg("--version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok()
        });
    let Some(fish) = fish else {
        return;
    };

    let script_path =
        std::env::temp_dir().join(format!("navix_fish_title_test_{}.fish", std::process::id()));
    std::fs::write(
        &script_path,
        navix_pty::ShellIntegration::fish_integration_script(),
    )
    .unwrap();
    let command = format!(
        r#"source '{}'; emit fish_prompt; emit fish_preexec "printf '\\e[3mfay\\e[0m\\n'""#,
        script_path.display()
    );
    let output = Command::new(fish)
        .args(["--no-config", "-i", "-c", &command])
        .env("NAVIX_SHELL_FEATURES", "title")
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&script_path);
    assert!(output.status.success(), "fish failed: {:?}", output);

    let grid = TerminalGrid::new(80, 24, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let state = ParserState::default();
    let _ = navix_vte::parse(&state, &output.stdout, &mut handler);
    let sb = handler.grid.scrollback();
    let mut buf = vec![Cell::BLANK; 80];
    for row in 0..sb.len() {
        if sb.read_row(row, &mut buf).is_none() {
            continue;
        }
        let text: String = buf.iter().map(|cell| cell.ch).collect();
        assert!(
            !text.contains("fay"),
            "title hook emitted printable command bytes into the terminal grid: {text:?}\nraw stdout: {:?}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    assert!(
        handler.window.title.contains(r"\e[3mfay\e[0m\n"),
        "expected literal command text in the window title, got {:?}",
        handler.window.title
    );
}

#[test]
fn sgr_italic_output_renders_exactly_one_row() {
    struct Case {
        bytes: &'static [u8],
        expected: &'static str,
        styled: &'static [(usize, u16)],
    }
    let cases = [
        Case {
            bytes: b"\x1b[3mfay\x1b[0m\r\n",
            expected: "fay",
            styled: &[(0, scrollback::FLAG_ITALIC)],
        },
        Case {
            bytes: b"plain\r\n",
            expected: "plain",
            styled: &[],
        },
        Case {
            bytes: b"\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m\r\n",
            expected: "bold italic",
            styled: &[(0, scrollback::FLAG_BOLD), (5, scrollback::FLAG_ITALIC)],
        },
        Case {
            bytes: b"1\r\n",
            expected: "1",
            styled: &[],
        },
    ];
    for Case {
        bytes,
        expected,
        styled,
    } in cases
    {
        let grid = TerminalGrid::new(80, 24, 10.0, 20.0, 100);
        let mut handler = TermHandler::new(grid);
        let state = ParserState::default();
        let _ = navix_vte::parse(&state, bytes, &mut handler);
        let sb = handler.grid.scrollback();
        let mut rows = Vec::new();
        let mut row = vec![Cell::BLANK; 80];
        for r in 0..sb.len() {
            if sb.read_row(r, &mut row).is_none() {
                continue;
            }
            let text: String = row
                .iter()
                .map(|cell| cell.ch)
                .collect::<String>()
                .trim_end()
                .to_string();
            if !text.is_empty() {
                rows.push((text, row.clone()));
            }
        }
        assert_eq!(
            rows.len(),
            1,
            "expected one rendered row for {expected:?}: {rows:?}"
        );
        assert_eq!(rows[0].0, expected);
        for &(col, flag) in styled {
            assert_eq!(
                rows[0].1[col].flags & (scrollback::FLAG_BOLD | scrollback::FLAG_ITALIC),
                flag,
                "col {col} style mismatch in {rows:?}"
            );
        }
    }
}
