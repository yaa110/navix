use zepix_vte::parser::ParserState;

use crate::term::{
    TerminalGrid,
    vte::{handler::TermHandler, state::SemanticZone},
};

#[test]
fn test_osc_133_semantic_prompts() {
    let grid = TerminalGrid::new(80, 24, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Parse prompt start: \x1b]133;A\x07
    state = zepix_vte::parse(&state, b"\x1b]133;A\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 1);
    assert_eq!(
        handler.shell.semantic_zones[0],
        (0, SemanticZone::PromptStart)
    );

    // Parse command start: \x1b]133;B\x07
    state = zepix_vte::parse(&state, b"\x1b]133;B\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 2);
    assert_eq!(
        handler.shell.semantic_zones[1],
        (0, SemanticZone::CommandStart)
    );

    // Parse command executed: \x1b]133;C\x07
    state = zepix_vte::parse(&state, b"\x1b]133;C\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 3);
    assert_eq!(
        handler.shell.semantic_zones[2],
        (0, SemanticZone::CommandExecuted)
    );

    // Parse command finished: \x1b]133;D\x07
    let _ = zepix_vte::parse(&state, b"\x1b]133;D\x07", &mut handler);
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
    state = zepix_vte::parse(&state, b"\x1b[?25l", &mut handler);
    assert!(!handler.cursor.visible, "DECTCEM hide must be honored");
    let _ = zepix_vte::parse(&state, b"\x1b[?25h", &mut handler);
    assert!(handler.cursor.visible, "DECTCEM show must be honored");
}

#[test]
fn test_alt_screen_resize_preserves_content() {
    let grid = TerminalGrid::new(10, 4, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Enter alt screen, then write a marker in the top-left cell.
    state = zepix_vte::parse(&state, b"\x1b[?1049h", &mut handler);
    let _ = zepix_vte::parse(&state, b"\x1b[HX", &mut handler);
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
        handler
            .grid
            .scrollback()
            .is_alt
            .load(std::sync::atomic::Ordering::Acquire),
        "scrollback.is_alt must remain true after alt-screen column resize"
    );
}

#[test]
fn test_decrqm_private_mode_and_ansi_separation() {
    let grid = TerminalGrid::new(20, 5, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Private mode 4 (DECSCLM) must NOT enable ANSI insert mode (IRM).
    state = zepix_vte::parse(&state, b"\x1b[?4h", &mut handler);
    assert!(!handler.grid.insert_mode);
    // ANSI mode 4 (CSI 4 h) enables insert mode.
    state = zepix_vte::parse(&state, b"\x1b[4h", &mut handler);
    assert!(handler.grid.insert_mode);

    // Private DECRQM (CSI ? 2026 $ p) must produce a DECRPM response.
    state = zepix_vte::parse(&state, b"\x1b[?2026h\x1b[?2026$p", &mut handler);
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

    state = zepix_vte::parse(&state, b"hello", &mut handler);
    let _ = zepix_vte::parse(&state, b"\x1b[3J", &mut handler);
    assert_eq!(handler.grid.get_cell(0, 0).ch, 'h');
}

#[test]
fn test_newline_preserves_scrollback_and_column() {
    let grid = TerminalGrid::new(10, 2, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    state = zepix_vte::parse(&state, b"line1\r\nline2\r\nline3", &mut handler);
    let _ = state;
    assert!(
        handler.grid.scrollback().len() >= 3,
        "newline at bottom of full screen must push into scrollback"
    );
    let mut row0 = vec![crate::term::scrollback::Cell::BLANK; 10];
    assert!(handler.grid.scrollback().read_row(0, &mut row0).is_some());
    assert_eq!(row0[0].ch, 'l');
    assert_eq!(row0[4].ch, '1');
}
