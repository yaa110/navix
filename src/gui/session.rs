#[cfg(test)]
use std::env;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    thread::Builder,
    time::{Duration, Instant},
};

use anyhow::Result;
use directories::ProjectDirs;
use navix_bsp_tree::{BspTree, NodeId, Split};
use navix_pty::PtyId;
#[cfg(test)]
use navix_vte::parser::ParserState;
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use tracing::warn;

#[cfg(test)]
use crate::term::TerminalGrid;
#[cfg(test)]
use crate::term::scrollback;
#[cfg(test)]
use crate::term::scrollback::FLAG_BOLD;
#[cfg(test)]
use crate::term::scrollback::FLAG_ITALIC;
#[cfg(test)]
use crate::term::scrollback::FLAG_UNDERLINE;
#[cfg(test)]
use crate::term::vte::handler::TermHandler;
use crate::{
    gui::{
        AppMode, Context,
        render::{Engine, operators::TabOperator},
        widgets::PaneState,
    },
    manifest::TabPosition,
    quick_terminal::paths::{QuickPaths, quick_paths},
    term::{
        scrollback::{Cell, CellExtra, ScrollbackBuffer, WIDE_CONT},
        vte::state::{KittyFrameData, KittyImage, KittyPlacement},
    },
};

/// Maximum number of logical history lines persisted per pane.
const MAX_SAVED_HISTORY_LINES: usize = 2000;

/// Guard flag set while `restore_session` is reconstructing tabs and panes so
/// intermediate `tab_create` / `pane_split` calls do not overwrite `session.yaml`
/// with a partial layout.
static RESTORING_SESSION: AtomicBool = AtomicBool::new(false);

struct RestoreGuard;

impl RestoreGuard {
    fn new() -> Self {
        RESTORING_SESSION.store(true, Ordering::Release);
        Self
    }
}

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        RESTORING_SESSION.store(false, Ordering::Release);
    }
}

type HistorySnapshot = (String, Arc<ScrollbackBuffer>, Vec<CellExtra>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct HistoryRowPos {
    line: usize,
    row_in_line: usize,
}

struct SerializedHistory {
    lines: Vec<String>,
    row_map: Vec<HistoryRowPos>,
}

/// Splits a saved history file without dropping trailing blank lines. Blank
/// rows can be part of a saved Kitty placement and must survive restoration.
fn parse_saved_history(raw: &str) -> Vec<String> {
    if raw.is_empty() {
        return Vec::new();
    }
    raw.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect()
}

struct SaveJob {
    path: PathBuf,
    state: SessionState,
    histories: Vec<HistorySnapshot>,
    done: Option<mpsc::SyncSender<()>>,
    flush_only: bool,
}

fn session_saver() -> &'static mpsc::Sender<SaveJob> {
    static SAVER: OnceLock<mpsc::Sender<SaveJob>> = OnceLock::new();
    SAVER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<SaveJob>();
        let _ = Builder::new()
            .name("navix-session-saver".to_owned())
            .spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    // Coalesce bursty layout mutations: drain any queued jobs
                    // and persist only the latest snapshot, notifying every
                    // synchronous caller once it lands on disk. Flush markers
                    // keep the barrier semantics stricter rather than weaker.
                    let mut waiters = Vec::new();
                    if let Some(done) = job.done.take() {
                        waiters.push(done);
                    }
                    while let Ok(mut newer) = rx.try_recv() {
                        if let Some(done) = newer.done.take() {
                            waiters.push(done);
                        }
                        if !newer.flush_only {
                            job = newer;
                        }
                    }
                    if !job.flush_only {
                        persist_session_job(&job.path, &job.state, &job.histories);
                    }
                    for done in waiters {
                        let _ = done.send(());
                    }
                }
            });
        tx
    })
}

fn persist_session_job(path: &Path, state: &SessionState, histories: &[HistorySnapshot]) {
    let hdir = history_dir(path);
    if state.tabs.is_empty() {
        let _ = fs::remove_file(path);
        let _ = fs::remove_dir_all(&hdir);
        return;
    }

    let _ = fs::remove_dir_all(&hdir);
    let mut written: FxHashSet<&str> = FxHashSet::default();
    for (filename, sb, extras) in histories {
        let total = sb.len();
        if total == 0 {
            continue;
        }
        let start = total.saturating_sub(MAX_SAVED_HISTORY_LINES);
        let kitty = Arc::clone(&sb.kitty_images.read().unwrap_or_else(|e| e.into_inner()));
        let history = serialize_history(sb, extras, &kitty.placements, start);
        if history.lines.is_empty() {
            continue;
        }
        if fs::create_dir_all(&hdir).is_ok() {
            let history_path = hdir.join(filename);
            if fs::write(&history_path, history.lines.join("\n")).is_ok() {
                set_owner_only_permissions(&history_path);
                written.insert(filename.as_str());
                save_pane_kitty_images(&hdir, filename, sb, &kitty, &history, start);
            }
        }
    }

    // Clear history_files entries that produced no file (e.g. empty scrollback).
    let mut final_state = state.clone();
    for tab in &mut final_state.tabs {
        prune_empty_history_files(&mut tab.layout, &written);
    }

    if let Err(err) = save_session_to_path(path, &final_state) {
        warn!(error = %err, path = %path.display(), "failed to save session state");
    }
}

fn prune_empty_history_files(layout: &mut SavedLayout, written: &FxHashSet<&str>) {
    match layout {
        SavedLayout::Leaf { history_files, .. } => {
            for entry in history_files.iter_mut() {
                if let Some(name) = entry.as_deref()
                    && !written.contains(name)
                {
                    *entry = None;
                }
            }
            if history_files.iter().all(Option::is_none) {
                history_files.clear();
            }
        },
        SavedLayout::Split { first, second, .. } => {
            prune_empty_history_files(first, written);
            prune_empty_history_files(second, written);
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionState {
    pub selected_tab: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedTab {
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub custom_title: bool,
    #[serde(default)]
    pub linux: bool,
    pub layout: SavedLayout,
    #[serde(default)]
    pub focused_leaf: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SavedSplit {
    Horizontal,
    Vertical,
}

impl From<Split> for SavedSplit {
    fn from(s: Split) -> Self {
        match s {
            Split::Horizontal => Self::Horizontal,
            Split::Vertical => Self::Vertical,
        }
    }
}

impl From<SavedSplit> for Split {
    fn from(s: SavedSplit) -> Self {
        match s {
            SavedSplit::Horizontal => Self::Horizontal,
            SavedSplit::Vertical => Self::Vertical,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SavedLayout {
    Leaf {
        #[serde(default = "default_one")]
        stack_count: usize,
        #[serde(default)]
        active_stack: usize,
        /// Per-stacked-pane history filenames (relative to `session_history/`),
        /// populated according to `tab.restore_history`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        history_files: Vec<Option<String>>,
        /// Per-stacked-pane saved working directories (from OSC 7).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cwds: Vec<Option<String>>,
    },
    Split {
        orientation: SavedSplit,
        ratio: f32,
        first: Box<SavedLayout>,
        second: Box<SavedLayout>,
    },
}

fn default_one() -> usize {
    1
}

/// Returns the default OS-specific session persistence path for the main app.
pub fn session_path() -> Option<PathBuf> {
    session_path_for_mode(AppMode::Main)
}

/// Returns the session persistence path for the requested window mode.
///
/// Main uses the historical data-local `session.yaml`; Quick Terminal keeps
/// its layout strictly under the isolated `quick_terminal/` root.
pub fn session_path_for_mode(mode: AppMode) -> Option<PathBuf> {
    match mode {
        AppMode::Main => ProjectDirs::from("", "", "run.navix")
            .map(|dirs| dirs.data_local_dir().join("session.yaml")),
        AppMode::Quick => quick_paths().map(|paths| paths.session),
    }
}

fn history_dir(session_file: &Path) -> PathBuf {
    session_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("session_history")
}

/// Captures the current tab bar, per-tab BSP pane layouts (excluding transient
/// Settings tabs), and for tabs selected by `tab.restore_history` collects
/// `Arc<ScrollbackBuffer>` handles so history serialization and disk I/O can
/// run on the background saver thread.
fn capture_session_snapshot(engine: &Engine) -> (SessionState, Vec<HistorySnapshot>) {
    let restore_history = engine.tab_restore_history;
    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    let selected_id = tab_bar.state.selected;
    let mut tabs = Vec::new();
    let mut selected_tab = 0usize;
    let mut histories = Vec::new();

    for tab in &tab_bar.tabs {
        if tab.is_settings {
            continue;
        }
        let Some(pane_state) = tab_bar.panes.get(&tab.id) else {
            continue;
        };
        let tab_idx = tabs.len();
        if tab.id == selected_id {
            selected_tab = tab_idx;
        }
        let title = if let Some(rename) = engine.tab_rename.as_ref().filter(|r| r.tab_id == tab.id)
        {
            rename.original_title.clone()
        } else {
            tab.history_loading
                .as_ref()
                .map(|(orig, _)| orig.clone())
                .unwrap_or_else(|| tab.title.clone())
        };
        let mut leaf_order = Vec::new();
        let layout = capture_layout_snapshot(
            pane_state,
            pane_state.bsp.root_id(),
            tab_idx,
            restore_history.includes(tab.pinned),
            &mut leaf_order,
            &mut histories,
        );
        let focused_leaf = leaf_order
            .iter()
            .position(|&id| id == pane_state.focused)
            .unwrap_or(0);
        tabs.push(SavedTab {
            title,
            pinned: tab.pinned,
            custom_title: tab.custom_title,
            linux: tab.is_linux,
            layout,
            focused_leaf,
        });
    }

    (SessionState { selected_tab, tabs }, histories)
}

fn capture_layout_snapshot(
    pane_state: &PaneState,
    node_id: NodeId,
    tab_idx: usize,
    save_history: bool,
    leaf_order: &mut Vec<NodeId>,
    histories: &mut Vec<HistorySnapshot>,
) -> SavedLayout {
    if let Some((split, ratio, first, second)) = pane_state.bsp.node_split_info(node_id) {
        SavedLayout::Split {
            orientation: split.into(),
            ratio,
            first: Box::new(capture_layout_snapshot(
                pane_state,
                first,
                tab_idx,
                save_history,
                leaf_order,
                histories,
            )),
            second: Box::new(capture_layout_snapshot(
                pane_state,
                second,
                tab_idx,
                save_history,
                leaf_order,
                histories,
            )),
        }
    } else {
        let leaf_idx = leaf_order.len();
        leaf_order.push(node_id);
        let mut history_files = Vec::new();
        let mut cwds = Vec::new();
        let (stack_count, active_stack) = if let Some(stack) = pane_state.stacks.get(&node_id) {
            for (stack_idx, pane) in stack.panes.iter().enumerate() {
                if let Some(pty) = pane.pty.as_ref() {
                    let sb = Arc::clone(&pty.scrollback.read().unwrap_or_else(|e| e.into_inner()));
                    cwds.push(sb.working_dir());
                    if save_history {
                        let filename = format!("t{tab_idx}_l{leaf_idx}_s{stack_idx}.txt");
                        let extras = pty
                            .extra_table
                            .read()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        histories.push((filename.clone(), sb, extras));
                        history_files.push(Some(filename));
                    }
                } else {
                    cwds.push(None);
                    if save_history {
                        history_files.push(None);
                    }
                }
            }
            if history_files.iter().all(Option::is_none) {
                history_files.clear();
            }
            if cwds.iter().all(Option::is_none) {
                cwds.clear();
            }
            (stack.panes.len().max(1), stack.active)
        } else {
            (1, 0)
        };
        SavedLayout::Leaf {
            stack_count,
            active_stack,
            history_files,
            cwds,
        }
    }
}

/// Returns the exclusive end row of restorable scrollback. The live shell
/// prompt/input is regenerated by the new shell on restore, so persisting it
/// would duplicate the prompt line. OSC 133 gives the exact active prompt
/// start; without shell integration, fall back to excluding a non-blank live
/// cursor row.
fn history_end_row(sb: &ScrollbackBuffer) -> usize {
    let len = sb.len();
    if len == 0 {
        return 0;
    }
    let active_prompt_start = sb.active_prompt_start.load(Ordering::Acquire);
    if active_prompt_start >= 0 {
        return (active_prompt_start as usize).min(len);
    }
    if active_prompt_start == -2 {
        // Shell integration is active but no prompt is on screen yet (for
        // example a command is still producing output). Do not apply the
        // legacy cursor-row fallback below: it would drop the newest output
        // line whenever a layout save races with command output.
        return len;
    }
    let is_alt = sb.is_alt.load(Ordering::Acquire);
    let cursor_row = if is_alt {
        sb.main_cursor_row.load(Ordering::Acquire)
    } else {
        (sb.cursor_state.load(Ordering::Acquire) & 0xffff_ffff) as usize
    };
    if cursor_row < len {
        let mut row_buf = vec![Cell::BLANK; sb.cols()];
        let row = if is_alt {
            sb.read_main_row(cursor_row, &mut row_buf)
        } else {
            sb.read_row(cursor_row, &mut row_buf)
        };
        if row.is_some_and(|_| row_buf.iter().any(|cell| !cell.is_blank())) {
            return cursor_row;
        }
    }
    len
}

/// Serializes scrollback rows `start..` as SGR-annotated text so colors and
/// attributes survive a save/restore round trip. Wrapped continuation rows are
/// merged into their logical line, matching the re-wrapping done on restore.
#[cfg(test)]
fn history_lines(sb: &ScrollbackBuffer, start: usize) -> Vec<String> {
    history_lines_with_extras(sb, &[], start)
}

#[cfg(test)]
fn history_lines_with_extras(
    sb: &ScrollbackBuffer,
    extras: &[CellExtra],
    start: usize,
) -> Vec<String> {
    serialize_history(sb, extras, &[], start).lines
}

fn serialize_history(
    sb: &ScrollbackBuffer,
    extras: &[CellExtra],
    placements: &[KittyPlacement],
    start: usize,
) -> SerializedHistory {
    let cols = sb.cols();
    let mut row_buf = vec![Cell::BLANK; cols];
    let end = history_end_row(sb);
    let read_main = sb.is_alt.load(Ordering::Acquire);
    let row_count = end.saturating_sub(start);
    let mut lines: Vec<String> = Vec::with_capacity(row_count);
    let mut line_rows: Vec<usize> = Vec::with_capacity(row_count);
    let mut row_map: Vec<HistoryRowPos> = Vec::with_capacity(row_count);

    for r in start..end {
        row_buf.fill(Cell::BLANK);
        let row = if read_main {
            sb.read_main_row(r, &mut row_buf)
        } else {
            sb.read_row(r, &mut row_buf)
        };
        let Some((wrapped, _)) = row else {
            row_map.push(HistoryRowPos::default());
            continue;
        };
        let mut last_content = 0usize;
        for (i, cell) in row_buf.iter().enumerate() {
            if !cell.is_blank() {
                last_content = i + 1;
            }
        }

        let mut row_text = String::with_capacity(cols);
        let mut style = (u32::MAX, u32::MAX, u32::MAX, u16::MAX);
        for cell in &row_buf[..last_content] {
            if cell.ch == WIDE_CONT || cell.ch == '\0' {
                continue;
            }
            let underline_color =
                Cell::extra(extras, cell).map_or(0, |extra| extra.underline_color);
            push_sgr(
                &mut row_text,
                cell.fg,
                cell.bg,
                underline_color,
                cell.flags,
                &mut style,
            );
            row_text.push(cell.ch);
        }
        if wrapped && !lines.is_empty() {
            let line = lines.len() - 1;
            lines[line].push_str(&row_text);
            let row_in_line = line_rows[line];
            line_rows[line] += 1;
            row_map.push(HistoryRowPos { line, row_in_line });
        } else {
            lines.push(row_text);
            line_rows.push(1);
            row_map.push(HistoryRowPos {
                line: lines.len() - 1,
                row_in_line: 0,
            });
        }
    }

    // Trim trailing blank padding, but keep blank rows that lie inside a
    // saved Kitty placement's extent so restoring it does not collapse the
    // image onto the regenerated shell prompt.
    let first_row = sb.first_row();
    let mut min_keep_lines = 0usize;
    for p in placements {
        if p.is_alt {
            continue;
        }
        let Some(logical_row) = p.anchor_row.checked_sub(first_row) else {
            continue;
        };
        if logical_row < start || logical_row >= end {
            continue;
        }
        let Some(pos) = row_map.get(logical_row - start).copied() else {
            continue;
        };
        if pos.line >= lines.len() {
            continue;
        }
        let rows_after_anchor_in_line =
            line_rows[pos.line].saturating_sub(pos.row_in_line.saturating_add(1));
        let remaining_rows = p.rows.max(1) as usize;
        let rows_after_line = remaining_rows
            .saturating_sub(1)
            .saturating_sub(rows_after_anchor_in_line);
        let required = pos
            .line
            .saturating_add(1)
            .saturating_add(rows_after_line)
            .min(lines.len());
        min_keep_lines = min_keep_lines.max(required);
    }
    while lines.len() > min_keep_lines && lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
        line_rows.pop();
    }
    SerializedHistory { lines, row_map }
}

/// Appends an SGR sequence when `(fg, bg, underline_color, flags)` differs
/// from `style`.
fn push_sgr(
    out: &mut String,
    fg: u32,
    bg: u32,
    underline_color: u32,
    flags: u16,
    style: &mut (u32, u32, u32, u16),
) {
    use crate::term::scrollback as sb;

    if *style == (fg, bg, underline_color, flags) {
        return;
    }
    let prev_ul = style.2;
    let prev_flags = style.3;
    *style = (fg, bg, underline_color, flags);

    let mut params: Vec<String> = Vec::with_capacity(10);
    // SGR attributes persist until explicitly reset. When any attribute or a
    // colored underline from the previous style is removed, start with SGR 0
    // before re-applying the new colors/attributes so restored history does
    // not keep stale underlines, bold, italic, etc. across later cells.
    if prev_flags != u16::MAX
        && (prev_flags & !flags != 0 || (prev_ul != 0 && underline_color == 0))
    {
        params.push("0".to_owned());
    }
    for (flag, code) in [
        (sb::FLAG_BOLD, "1"),
        (sb::FLAG_DIM, "2"),
        (sb::FLAG_ITALIC, "3"),
        (sb::FLAG_UNDERLINE, "4"),
        (sb::FLAG_BLINK, "5"),
        (sb::FLAG_RAPID_BLINK, "6"),
        (sb::FLAG_INVERSE, "7"),
        (sb::FLAG_HIDDEN, "8"),
        (sb::FLAG_STRIKETHROUGH, "9"),
        (sb::FLAG_DOUBLE_UNDERLINE, "21"),
        (sb::FLAG_CURLY_UNDERLINE, "4:3"),
        (sb::FLAG_DOTTED_UNDERLINE, "4:4"),
        (sb::FLAG_DASHED_UNDERLINE, "4:5"),
        (sb::FLAG_FRAMED, "51"),
        (sb::FLAG_ENCIRCLED, "52"),
        (sb::FLAG_OVERLINED, "53"),
    ] {
        if flags & flag != 0 {
            params.push(code.to_owned());
        }
    }
    push_color_param(&mut params, fg, true);
    push_color_param(&mut params, bg, false);
    if underline_color != 0 {
        push_underline_color_param(&mut params, underline_color);
    }
    out.push_str("\x1b[");
    out.push_str(&params.join(";"));
    out.push('m');
}

fn push_color_param(params: &mut Vec<String>, code: u32, is_fg: bool) {
    use crate::term::scrollback as sb;

    let base = if is_fg { 0 } else { 10 };
    if sb::color_is_default(code) {
        params.push((if is_fg { 39 } else { 49 }).to_string());
    } else if sb::color_is_palette(code) {
        let idx = sb::color_palette_index(code);
        if idx < 8 {
            params.push((30 + base + idx as u32).to_string());
        } else {
            params.push((90 + base + (idx - 8) as u32).to_string());
        }
    } else {
        params.push((38 + base).to_string());
        params.push("2".to_owned());
        params.push(((code >> 24) & 0xff).to_string());
        params.push(((code >> 16) & 0xff).to_string());
        params.push(((code >> 8) & 0xff).to_string());
    }
}

fn push_underline_color_param(params: &mut Vec<String>, code: u32) {
    use crate::term::scrollback as sb;

    params.push("58".to_owned());
    if sb::color_is_palette(code) {
        params.push("5".to_owned());
        params.push(sb::color_palette_index(code).to_string());
    } else {
        params.push("2".to_owned());
        params.push(((code >> 24) & 0xff).to_string());
        params.push(((code >> 16) & 0xff).to_string());
        params.push(((code >> 8) & 0xff).to_string());
    }
}

/// Enqueues a non-blocking session save on the dedicated background saver
/// thread. Safe to call on every pane/tab layout mutation; ignored while
/// `restore_session` is running.
pub fn save_session_async(engine: &Engine) {
    if RESTORING_SESSION.load(Ordering::Acquire) {
        return;
    }
    let Some(path) = session_path_for_mode(engine.mode) else {
        return;
    };
    let (state, histories) = capture_session_snapshot(engine);
    let _ = session_saver().send(SaveJob {
        path,
        state,
        histories,
        done: None,
        flush_only: false,
    });
}

/// Saves the current session (and configured tab histories) atomically to disk,
/// waiting for the background saver thread to flush so process exit never
/// loses or races with pending layout saves.
pub fn save_session(engine: &Engine) {
    if RESTORING_SESSION.load(Ordering::Acquire) {
        return;
    }
    let Some(path) = session_path_for_mode(engine.mode) else {
        return;
    };
    let (state, histories) = capture_session_snapshot(engine);
    let (tx, rx) = mpsc::sync_channel(1);
    if session_saver()
        .send(SaveJob {
            path,
            state,
            histories,
            done: Some(tx),
            flush_only: false,
        })
        .is_ok()
    {
        let _ = rx.recv();
    }
}

/// Waits for every session-save job queued before this call to finish.
/// Returns false if the saver thread does not acknowledge within `timeout`.
pub fn flush_session_saver(timeout: Duration) -> bool {
    let (tx, rx) = mpsc::sync_channel(1);
    if session_saver()
        .send(SaveJob {
            path: PathBuf::new(),
            state: SessionState {
                selected_tab: 0,
                tabs: Vec::new(),
            },
            histories: Vec::new(),
            done: Some(tx),
            flush_only: true,
        })
        .is_err()
    {
        return false;
    }
    rx.recv_timeout(timeout).is_ok()
}

/// Removes Quick Terminal layout, scrollback history, and Kitty state while
/// retaining geometry and runtime metadata.
pub fn clear_quick_session_data(paths: &QuickPaths) -> io::Result<()> {
    match fs::remove_file(&paths.session) {
        Ok(()) => {},
        Err(err) if err.kind() == io::ErrorKind::NotFound => {},
        Err(err) => return Err(err),
    }
    match fs::remove_dir_all(&paths.history_dir) {
        Ok(()) => {},
        Err(err) if err.kind() == io::ErrorKind::NotFound => {},
        Err(err) => return Err(err),
    }
    Ok(())
}

#[cfg(test)]
pub fn queue_session_save_for_test(path: PathBuf, state: SessionState) {
    let _ = session_saver().send(SaveJob {
        path,
        state,
        histories: Vec::new(),
        done: None,
        flush_only: false,
    });
}

pub fn save_session_to_path(path: &Path, state: &SessionState) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let yaml = serde_saphyr::to_string(state)?;
    let tmp = path.with_extension(format!("yaml.tmp.{}", process::id()));
    fs::write(&tmp, yaml)?;
    set_owner_only_permissions(&tmp);
    fs::rename(&tmp, path)?;
    Ok(())
}

fn set_owner_only_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
}

pub fn load_session_from_path(path: &Path) -> Option<SessionState> {
    let raw = fs::read_to_string(path).ok()?;
    let state: SessionState = serde_saphyr::from_str(&raw).ok()?;
    if state.tabs.is_empty() {
        return None;
    }
    Some(state)
}

struct HistoryLoadJob {
    tab_done: Arc<AtomicBool>,
    /// `(thread_index, pty_id, history_file_path)`
    panes: Vec<(usize, PtyId, PathBuf)>,
}

/// Restores saved tabs and their BSP pane layouts immediately without blocking
/// startup. Tabs selected by `tab.restore_history` with saved scrollback
/// history are restored on a background thread while displaying a loading
/// indicator on the tab.
pub fn restore_session(ctx: &Context, engine: &mut Engine, conf_path: &str) -> bool {
    let _guard = RestoreGuard::new();
    let Some(path) = session_path_for_mode(ctx.mode) else {
        return false;
    };
    let Some(state) = load_session_from_path(&path) else {
        return false;
    };
    let hdir = history_dir(&path);
    let restore_history = ctx.config.tab.restore_history;

    let mut created_ids = Vec::with_capacity(state.tabs.len());
    let mut created_by_saved_index: Vec<Option<crate::gui::widgets::TabId>> =
        Vec::with_capacity(state.tabs.len());
    let mut history_jobs: Vec<HistoryLoadJob> = Vec::new();

    for saved_tab in &state.tabs {
        let initial_cwd = first_leaf_cwd(&saved_tab.layout, saved_tab.linux);
        if saved_tab.linux {
            if !engine.tab_create_linux_in_dir(
                ctx,
                conf_path,
                Some(&saved_tab.title),
                TabPosition::Last,
                initial_cwd,
            ) {
                created_by_saved_index.push(None);
                continue;
            }
        } else {
            engine.tab_create_in_dir(ctx, None, &saved_tab.title, TabPosition::Last, initial_cwd);
        }
        let tab_id = engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .state
            .selected;
        created_by_saved_index.push(Some(tab_id));
        created_ids.push((tab_id, saved_tab.pinned));
        if saved_tab.custom_title
            && let Some(tab) = engine
                .renderer
                .chrome
                .pipeline
                .bindings
                .tab_bar
                .tabs
                .iter_mut()
                .find(|t| t.id == tab_id)
        {
            tab.custom_title = true;
        }

        let mut leaf_history: Vec<(NodeId, Vec<Option<String>>)> = Vec::new();
        if let Some(pane_state) = engine
            .renderer
            .chrome
            .pipeline
            .bindings
            .tab_bar
            .panes
            .get_mut(&tab_id)
        {
            apply_layout(
                pane_state,
                &saved_tab.layout,
                saved_tab.focused_leaf,
                &mut leaf_history,
            );
            if restore_history.includes(saved_tab.pinned) {
                let mut job_panes = Vec::new();
                for (leaf_id, files) in leaf_history {
                    if let Some(stack) = pane_state.stacks.get(&leaf_id) {
                        for (stack_idx, file_opt) in files.into_iter().enumerate() {
                            if let Some(filename) = file_opt
                                && let Some(pane) = stack.panes.get(stack_idx)
                                && let Some(pty) = pane.pty.as_ref()
                            {
                                job_panes.push((pty.thread_index, pty.pty_id, hdir.join(filename)));
                            }
                        }
                    }
                }
                if !job_panes.is_empty() {
                    let done = Arc::new(AtomicBool::new(false));
                    engine
                        .renderer
                        .chrome
                        .pipeline
                        .bindings
                        .tab_bar
                        .set_tab_history_loading(tab_id, Arc::clone(&done));
                    history_jobs.push(HistoryLoadJob {
                        tab_done: done,
                        panes: job_panes,
                    });
                }
            }
        }
    }

    // Apply pinned flags (pinned tabs are ordered first in TabBar).
    for (tab_id, pinned) in &created_ids {
        if *pinned {
            engine.tab_toggle_pin(ctx, *tab_id);
        }
    }

    let target_id = created_by_saved_index
        .get(state.selected_tab)
        .and_then(|id| *id)
        .or_else(|| created_by_saved_index.iter().rev().find_map(|id| *id));
    if let Some(target_id) = target_id {
        engine.tab_select(ctx, target_id);
    }

    // Kick off a single background thread to load configured tab history files
    // and push them to each PTY worker without blocking startup.
    if !history_jobs.is_empty() {
        let pool = Arc::clone(&ctx.pty_pool);
        let event_loop_proxy = ctx.event_loop_proxy.clone();
        let done_flags: Vec<Arc<AtomicBool>> = history_jobs
            .iter()
            .map(|job| Arc::clone(&job.tab_done))
            .collect();
        let spawn_result = Builder::new()
            .name("navix-history-restore".into())
            .spawn(move || {
                for job in history_jobs {
                    let mut pane_flags = Vec::with_capacity(job.panes.len());
                    for (thread_idx, pty_id, file_path) in job.panes {
                        let Ok(raw) = fs::read_to_string(&file_path) else {
                            warn!(
                                path = %file_path.display(),
                                "failed to read saved tab history; skipping pane"
                            );
                            continue;
                        };
                        let lines = parse_saved_history(&raw);
                        let kitty_images = load_pane_kitty_images(&file_path);
                        if lines.is_empty() && kitty_images.is_none() {
                            continue;
                        }
                        let pane_done = Arc::new(AtomicBool::new(false));
                        match pool.preload_history(
                            thread_idx,
                            pty_id,
                            lines,
                            kitty_images,
                            Arc::clone(&pane_done),
                        ) {
                            Ok(()) => pane_flags.push(pane_done),
                            Err(err) => warn!(
                                error = %err,
                                "failed to schedule saved tab history preload"
                            ),
                        }
                    }
                    // Wait briefly for the PTY worker(s) to finish prepending
                    // before clearing the tab's loading spinner.
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while pane_flags.iter().any(|f| !f.load(Ordering::Acquire))
                        && Instant::now() < deadline
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                    job.tab_done.store(true, Ordering::Release);
                    event_loop_proxy.wake_up();
                }
            });
        if let Err(err) = spawn_result {
            warn!(error = %err, "failed to spawn tab history restore thread");
            for done in done_flags {
                done.store(true, Ordering::Release);
            }
            ctx.event_loop_proxy.wake_up();
        }
    }

    engine
        .renderer
        .render_pane_chrome(ctx, &engine.device, &engine.queue);
    engine.renderer.render_tabs(ctx, &engine.queue);
    !created_ids.is_empty()
}

fn apply_layout(
    pane_state: &mut PaneState,
    layout: &SavedLayout,
    focused_leaf: usize,
    leaf_history: &mut Vec<(NodeId, Vec<Option<String>>)>,
) {
    let root = pane_state.bsp.root_id();
    let mut leaves = Vec::new();
    pane_state.bsp.begin_batch();
    build_bsp_nodes(&mut pane_state.bsp, root, layout, &mut leaves, leaf_history);
    pane_state.bsp.end_batch();
    pane_state.sync_restored_layout(&leaves, focused_leaf);
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedKittyImageMeta {
    id: u32,
    number: u32,
    width: u32,
    height: u32,
    file: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedKittyPlacement {
    image_id: u32,
    placement_id: u32,
    rel_row: usize,
    #[serde(default)]
    rel_line: Option<usize>,
    #[serde(default)]
    row_in_line: usize,
    anchor_col: usize,
    src_x: u32,
    src_y: u32,
    src_w: u32,
    src_h: u32,
    cell_x_offset: u32,
    cell_y_offset: u32,
    cols: u32,
    rows: u32,
    explicit_cols: u32,
    explicit_rows: u32,
    z_index: i32,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedKittyManifest {
    images: Vec<SavedKittyImageMeta>,
    placements: Vec<SavedKittyPlacement>,
}

fn kitty_manifest_path(history_file: &Path) -> PathBuf {
    history_file.with_extension("images.json")
}

/// Persists main-screen Kitty graphics images & placements for a pinned pane
/// onto the background saver thread (no-op when the pane has no images).
fn save_pane_kitty_images(
    hdir: &Path,
    history_filename: &str,
    sb: &ScrollbackBuffer,
    data: &KittyFrameData,
    history: &SerializedHistory,
    start_row: usize,
) {
    let first_row = sb.first_row();
    let placements: Vec<SavedKittyPlacement> = data
        .placements
        .iter()
        .filter_map(|p| {
            if p.is_alt {
                return None;
            }
            let logical_row = p.anchor_row.checked_sub(first_row)?;
            if logical_row < start_row {
                return None;
            }
            let rel_row = logical_row - start_row;
            let pos = *history.row_map.get(rel_row)?;
            if pos.line >= history.lines.len() {
                return None;
            }
            Some(SavedKittyPlacement {
                image_id: p.image_id,
                placement_id: p.placement_id,
                rel_row,
                rel_line: Some(pos.line),
                row_in_line: pos.row_in_line,
                anchor_col: p.anchor_col,
                src_x: p.src_x,
                src_y: p.src_y,
                src_w: p.src_w,
                src_h: p.src_h,
                cell_x_offset: p.cell_x_offset,
                cell_y_offset: p.cell_y_offset,
                cols: p.cols,
                rows: p.rows,
                explicit_cols: p.explicit_cols,
                explicit_rows: p.explicit_rows,
                z_index: p.z_index,
            })
        })
        .collect();
    if placements.is_empty() {
        return;
    }

    let used_ids: FxHashSet<u32> = placements.iter().map(|p| p.image_id).collect();
    let stem = history_filename
        .strip_suffix(".txt")
        .unwrap_or(history_filename);
    let mut saved_images = Vec::new();
    for img in &data.images {
        if !used_ids.contains(&img.id) || img.width == 0 || img.height == 0 {
            continue;
        }
        let png_name = format!("{stem}_img{}.png", img.id);
        let png_path = hdir.join(&png_name);
        if image::save_buffer_with_format(
            &png_path,
            &img.rgba,
            img.width,
            img.height,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .is_ok()
        {
            set_owner_only_permissions(&png_path);
            saved_images.push(SavedKittyImageMeta {
                id: img.id,
                number: img.number,
                width: img.width,
                height: img.height,
                file: png_name,
            });
        }
    }
    if saved_images.is_empty() {
        return;
    }

    let manifest = SavedKittyManifest {
        images: saved_images,
        placements,
    };
    if let Ok(json) = serde_json::to_string(&manifest) {
        let manifest_path = kitty_manifest_path(&hdir.join(history_filename));
        if fs::write(&manifest_path, json).is_ok() {
            set_owner_only_permissions(&manifest_path);
        }
    }
}

/// Loads saved Kitty graphics images & placements for a pinned pane on the
/// background restore thread.
fn load_pane_kitty_images(history_file: &Path) -> Option<KittyFrameData> {
    let manifest_path = kitty_manifest_path(history_file);
    let raw = fs::read_to_string(&manifest_path).ok()?;
    let manifest: SavedKittyManifest = serde_json::from_str(&raw).ok()?;
    let hdir = history_file.parent()?;

    let mut images = Vec::with_capacity(manifest.images.len());
    let mut loaded_ids = FxHashSet::default();
    for meta in manifest.images {
        let Ok(bytes) = fs::read(hdir.join(&meta.file)) else {
            continue;
        };
        let Ok(img) = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) else {
            continue;
        };
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        loaded_ids.insert(meta.id);
        images.push(KittyImage {
            id: meta.id,
            number: meta.number,
            width: w,
            height: h,
            rgba: Arc::new(rgba.into_raw()),
            last_used: 0,
        });
    }
    if images.is_empty() {
        return None;
    }

    let placements = manifest
        .placements
        .into_iter()
        .filter(|p| loaded_ids.contains(&p.image_id))
        .map(|p| KittyPlacement {
            image_id: p.image_id,
            placement_id: p.placement_id,
            anchor_row: p.rel_row,
            anchor_col: p.anchor_col,
            is_alt: false,
            src_x: p.src_x,
            src_y: p.src_y,
            src_w: p.src_w,
            src_h: p.src_h,
            cell_x_offset: p.cell_x_offset,
            cell_y_offset: p.cell_y_offset,
            cols: p.cols,
            rows: p.rows,
            explicit_cols: p.explicit_cols,
            explicit_rows: p.explicit_rows,
            z_index: p.z_index,
            saved_line: p.rel_line,
            saved_row_in_line: p.row_in_line,
        })
        .collect();

    Some(KittyFrameData { images, placements })
}

fn first_leaf_cwd(layout: &SavedLayout, is_linux: bool) -> Option<&str> {
    match layout {
        SavedLayout::Leaf { cwds, .. } => cwds
            .first()
            .and_then(|c| c.as_deref())
            .filter(|p| is_linux || Path::new(p).is_dir()),
        SavedLayout::Split { first, .. } => first_leaf_cwd(first, is_linux),
    }
}

fn build_bsp_nodes(
    bsp: &mut BspTree,
    node_id: NodeId,
    layout: &SavedLayout,
    leaves: &mut Vec<(NodeId, usize, usize, Vec<Option<String>>)>,
    leaf_history: &mut Vec<(NodeId, Vec<Option<String>>)>,
) {
    match layout {
        SavedLayout::Leaf {
            stack_count,
            active_stack,
            history_files,
            cwds,
        } => {
            leaves.push((node_id, (*stack_count).max(1), *active_stack, cwds.clone()));
            if !history_files.is_empty() {
                leaf_history.push((node_id, history_files.clone()));
            }
        },
        SavedLayout::Split {
            orientation,
            ratio,
            first,
            second,
        } => {
            if let Some((first_id, second_id)) =
                bsp.split_with_ratio(node_id, (*orientation).into(), *ratio)
            {
                build_bsp_nodes(bsp, first_id, first, leaves, leaf_history);
                build_bsp_nodes(bsp, second_id, second, leaves, leaf_history);
            } else {
                leaves.push((node_id, 1, 0, Vec::new()));
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_yaml_round_trip() {
        let dir = env::temp_dir().join(format!("navix_session_test_{}", process::id()));
        let path = dir.join("session.yaml");
        let state = SessionState {
            selected_tab: 1,
            tabs: vec![
                SavedTab {
                    title: "main".into(),
                    pinned: true,
                    custom_title: true,
                    linux: false,
                    layout: SavedLayout::Split {
                        orientation: SavedSplit::Vertical,
                        ratio: 0.35,
                        first: Box::new(SavedLayout::Leaf {
                            stack_count: 1,
                            active_stack: 0,
                            history_files: vec![Some("t0_l0_s0.txt".into())],
                            cwds: vec![Some("/tmp".into())],
                        }),
                        second: Box::new(SavedLayout::Split {
                            orientation: SavedSplit::Horizontal,
                            ratio: 0.6,
                            first: Box::new(SavedLayout::Leaf {
                                stack_count: 2,
                                active_stack: 1,
                                history_files: vec![],
                                cwds: vec![Some("/var".into()), None],
                            }),
                            second: Box::new(SavedLayout::Leaf {
                                stack_count: 1,
                                active_stack: 0,
                                history_files: vec![],
                                cwds: vec![],
                            }),
                        }),
                    },
                    focused_leaf: 1,
                },
                SavedTab {
                    title: "logs".into(),
                    pinned: false,
                    custom_title: false,
                    linux: true,
                    layout: SavedLayout::Leaf {
                        stack_count: 1,
                        active_stack: 0,
                        history_files: vec![],
                        cwds: vec![],
                    },
                    focused_leaf: 0,
                },
            ],
        };
        save_session_to_path(&path, &state).unwrap();
        let loaded = load_session_from_path(&path).unwrap();
        assert_eq!(loaded, state);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_leaf_cwd_keeps_virtual_guest_paths_for_linux_tabs() {
        let layout = SavedLayout::Leaf {
            stack_count: 1,
            active_stack: 0,
            history_files: vec![],
            cwds: vec![Some("/home/navix".to_owned())],
        };
        assert_eq!(first_leaf_cwd(&layout, true), Some("/home/navix"));
        assert_eq!(first_leaf_cwd(&layout, false), None);
    }

    #[test]
    fn restored_horizontal_split_preserves_all_leaves() {
        let mut bsp = BspTree::new(0.0, 0.0, 400.0, 300.0);
        let leaf = || SavedLayout::Leaf {
            stack_count: 1,
            active_stack: 0,
            history_files: vec![],
            cwds: vec![],
        };
        let layout = SavedLayout::Split {
            orientation: SavedSplit::Horizontal,
            ratio: 0.4,
            first: Box::new(leaf()),
            second: Box::new(SavedLayout::Split {
                orientation: SavedSplit::Vertical,
                ratio: 0.5,
                first: Box::new(leaf()),
                second: Box::new(leaf()),
            }),
        };
        let mut leaves = Vec::new();
        let mut history = Vec::new();
        bsp.begin_batch();
        let root = bsp.root_id();
        build_bsp_nodes(&mut bsp, root, &layout, &mut leaves, &mut history);
        bsp.end_batch();
        assert_eq!(leaves.len(), 3);
        assert_eq!(bsp.leaf_count(), 3);
        let rects: rustc_hash::FxHashMap<_, _> = bsp.iter().collect();
        let top = rects[&leaves[0].0];
        let bottom_left = rects[&leaves[1].0];
        let bottom_right = rects[&leaves[2].0];
        assert_eq!(top.y, 0.0);
        assert!((top.h - 120.0).abs() < 0.01);
        assert_eq!(top.w, 400.0);
        assert!((bottom_left.y - 120.0).abs() < 0.01);
        assert!((bottom_left.h - 180.0).abs() < 0.01);
        assert_eq!(bottom_left.x, 0.0);
        assert!((bottom_left.w - 200.0).abs() < 0.01);
        assert_eq!(bottom_right.y, bottom_left.y);
        assert_eq!(bottom_right.h, bottom_left.h);
        assert!((bottom_right.x - 200.0).abs() < 0.01);
        assert!((bottom_right.w - 200.0).abs() < 0.01);
    }

    #[test]
    fn test_saved_history_round_trips_colors_and_flags() {
        let sb = ScrollbackBuffer::new(10, 4, 100);
        let red = scrollback::encode_rgb(255, 64, 32);
        let blue = scrollback::encode_palette(4);
        let mut row = [Cell::BLANK; 10];
        row[0] = Cell {
            ch: 'h',
            fg: red,
            ..Cell::BLANK
        };
        row[1] = Cell {
            ch: 'i',
            fg: blue,
            bg: red,
            flags: FLAG_BOLD | FLAG_ITALIC,
            ..Cell::BLANK
        };
        sb.push_row(&row, false);
        sb.cursor_state.store(1, Ordering::Release);

        let lines = history_lines(&sb, 0);
        assert_eq!(lines.len(), 1);

        let mut grid = TerminalGrid::new(10, 4, 8.0, 16.0, 100);
        grid.prepend_history(&lines);
        assert_eq!(grid.get_cell(0, 0).fg, red);
        assert_eq!(grid.get_cell(1, 0).fg, blue);
        assert_eq!(grid.get_cell(1, 0).bg, red);
        assert!(grid.get_cell(1, 0).flags & (FLAG_BOLD | FLAG_ITALIC) == FLAG_BOLD | FLAG_ITALIC);
    }

    #[test]
    fn test_saved_history_round_trips_cleared_underline_and_text_styles() {
        use crate::term::scrollback::{
            FLAG_BOLD, FLAG_CURLY_UNDERLINE, FLAG_DASHED_UNDERLINE, FLAG_DIM,
            FLAG_DOTTED_UNDERLINE, FLAG_DOUBLE_UNDERLINE, FLAG_ITALIC, FLAG_STRIKETHROUGH,
            FLAG_UNDERLINE,
        };

        let cols = 80;
        let sb = ScrollbackBuffer::new(cols, 4, 100);
        let segments = [
            ("plain ", 0),
            ("single", FLAG_UNDERLINE),
            (" ", 0),
            ("double", FLAG_DOUBLE_UNDERLINE),
            (" ", 0),
            ("curly", FLAG_CURLY_UNDERLINE),
            (" ", 0),
            ("dotted", FLAG_DOTTED_UNDERLINE),
            (" ", 0),
            ("dashed", FLAG_DASHED_UNDERLINE),
            (" ", 0),
            ("bold", FLAG_BOLD),
            (" ", 0),
            ("italic", FLAG_ITALIC),
            (" ", 0),
            ("strike", FLAG_STRIKETHROUGH),
            (" ", 0),
            ("dim", FLAG_DIM),
            (" ", 0),
            ("end", 0),
        ];
        let mut row = [Cell::BLANK; 80];
        let mut expected = Vec::new();
        let mut col = 0;
        for (text, flags) in segments {
            for ch in text.chars() {
                row[col] = Cell {
                    ch,
                    flags,
                    ..Cell::BLANK
                };
                expected.push(flags);
                col += 1;
            }
        }
        sb.push_row(&row, false);
        sb.cursor_state.store(1, Ordering::Release);

        let lines = history_lines(&sb, 0);
        let mut grid = TerminalGrid::new(cols, 4, 8.0, 16.0, 100);
        grid.prepend_history(&lines);

        for (col, expected_flags) in expected.iter().enumerate() {
            assert_eq!(
                grid.get_cell(col, 0).flags,
                *expected_flags,
                "restored flags at column {col}"
            );
        }
    }

    #[test]
    fn test_history_keeps_blank_rows_occupied_by_kitty_placements() {
        use std::sync::atomic::Ordering;

        let cols = 20;
        let sb = ScrollbackBuffer::new(cols, 4, 100);
        let mut cmd = [Cell::BLANK; 20];
        cmd[0].ch = 'r';
        sb.push_row(&cmd, false);
        sb.push_blanks(3, Cell::BLANK);
        let mut prompt = [Cell::BLANK; 20];
        prompt[0].ch = '$';
        sb.push_row(&prompt, false);
        sb.active_prompt_start.store(4, Ordering::Release);

        let placement = KittyPlacement {
            image_id: 1,
            placement_id: 0,
            anchor_row: 1,
            anchor_col: 0,
            is_alt: false,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            cell_x_offset: 0,
            cell_y_offset: 0,
            cols: 1,
            rows: 3,
            explicit_cols: 1,
            explicit_rows: 3,
            z_index: 0,
            saved_line: None,
            saved_row_in_line: 0,
        };
        let history = serialize_history(&sb, &[], &[placement], 0);
        // Command row + three image rows must survive even though the rows are
        // blank and the active prompt row is excluded.
        assert_eq!(history.lines.len(), 4);
        assert_eq!(history.lines[3], "");
        assert_eq!(
            history.row_map[1],
            HistoryRowPos {
                line: 1,
                row_in_line: 0,
            }
        );
        // The trailing placeholders must also survive the text file encoding.
        let encoded = history.lines.join("\n");
        assert_eq!(parse_saved_history(&encoded), history.lines);
    }

    #[test]
    fn test_saved_kitty_manifest_preserves_line_anchor() {
        use std::sync::atomic::Ordering;

        use crate::term::vte::state::{KittyFrameData, KittyImage};

        let dir = env::temp_dir().join(format!("navix_kitty_manifest_test_{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cols = 20;
        let sb = ScrollbackBuffer::new(cols, 4, 100);
        let mut cmd = [Cell::BLANK; 20];
        cmd[0].ch = 'r';
        sb.push_row(&cmd, false);
        sb.push_blanks(3, Cell::BLANK);
        let mut prompt = [Cell::BLANK; 20];
        prompt[0].ch = '$';
        sb.push_row(&prompt, false);
        sb.active_prompt_start.store(4, Ordering::Release);

        let placement = KittyPlacement {
            image_id: 1,
            placement_id: 0,
            anchor_row: 1,
            anchor_col: 0,
            is_alt: false,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            cell_x_offset: 0,
            cell_y_offset: 0,
            cols: 1,
            rows: 3,
            explicit_cols: 1,
            explicit_rows: 3,
            z_index: 0,
            saved_line: None,
            saved_row_in_line: 0,
        };
        let data = KittyFrameData {
            images: vec![KittyImage {
                id: 1,
                number: 0,
                width: 1,
                height: 1,
                rgba: Arc::new(vec![255, 0, 0, 255]),
                last_used: 0,
            }],
            placements: vec![placement.clone()],
        };
        let history = serialize_history(&sb, &[], &[placement], 0);
        let history_path = dir.join("t0.txt");
        save_pane_kitty_images(&dir, "t0.txt", &sb, &data, &history, 0);

        let loaded = load_pane_kitty_images(&history_path).expect("loaded kitty images");
        assert_eq!(loaded.placements.len(), 1);
        assert_eq!(loaded.placements[0].saved_line, Some(1));
        assert_eq!(loaded.placements[0].saved_row_in_line, 0);
        assert_eq!(loaded.placements[0].anchor_col, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_saved_history_round_trips_underline_color() {
        use crate::term::scrollback::{CellExtra, FLAG_UNDERLINE};

        let cols = 8;
        let red = scrollback::encode_rgb(255, 0, 0);
        let sb = ScrollbackBuffer::new(cols, 4, 100);
        let mut row = [Cell::BLANK; 8];
        row[0] = Cell {
            ch: 'u',
            flags: FLAG_UNDERLINE,
            extra_index: 1,
            ..Cell::BLANK
        };
        row[1] = Cell {
            ch: 'x',
            ..Cell::BLANK
        };
        sb.push_row(&row, false);
        sb.cursor_state.store(1, Ordering::Release);
        let extras = vec![CellExtra {
            underline_color: red,
            ..CellExtra::default()
        }];

        let lines = history_lines_with_extras(&sb, &extras, 0);
        let mut grid = TerminalGrid::new(cols, 4, 8.0, 16.0, 100);
        grid.prepend_history(&lines);

        let first = grid.get_cell(0, 0);
        assert_eq!(first.flags, FLAG_UNDERLINE);
        assert_eq!(
            Cell::extra(&grid.extra_table, &first).map(|extra| extra.underline_color),
            Some(red)
        );
        let second = grid.get_cell(1, 0);
        assert_eq!(second.flags, 0);
        assert!(Cell::extra(&grid.extra_table, &second).is_none());
    }

    #[test]
    fn package_data_directory_uses_exact_run_navix_identifier() {
        let dirs = ProjectDirs::from("", "", "run.navix").expect("project dirs");
        assert_eq!(dirs.project_path().to_str(), Some("run.navix"));
    }

    #[test]
    fn test_saved_history_keeps_output_before_prompt_mark_and_leading_newline() {
        use std::sync::atomic::Ordering;

        let grid = TerminalGrid::new(40, 4, 8.0, 16.0, 100);
        let mut handler = TermHandler::new(grid);
        let parser = ParserState::new();
        let _ = navix_vte::parse(
            &parser,
            b"  App: X\r\n  CLI: /opt/homebrew/bin/navix\x1b]133;A;redraw=0\x07\r\nPROMPT> \x1b]133;B\x07",
            &mut handler,
        );
        let sb = handler.grid.scrollback();
        sb.active_prompt_start.store(
            handler.grid.prompt_start_row.expect("prompt row") as i64,
            Ordering::Release,
        );
        let lines = history_lines(&sb, 0);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("CLI: /opt/homebrew/bin/navix")),
            "CLI output line must be persisted: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.contains("PROMPT>")),
            "live prompt must stay out of saved history: {lines:?}"
        );
    }

    #[test]
    fn test_saved_history_full_buffer_eviction_keeps_output_and_excludes_prompt() {
        use std::sync::atomic::Ordering;

        let mut grid = TerminalGrid::new(20, 4, 8.0, 16.0, 4);
        let mut handler = TermHandler::new(grid);
        let parser = ParserState::new();
        let _ = navix_vte::parse(
            &parser,
            b"old\r\n  App: X\r\n  CLI: Y\r\n\x1b]133;A;redraw=0\x07PROMPT>\r\n> \x1b]133;B\x07",
            &mut handler,
        );
        // Writing the second prompt row evicts the oldest scrollback row. The
        // prompt's absolute start must keep pointing at the first prompt row,
        // not drift onto the command-started row or include prompt text.
        grid = handler.grid;
        let active_prompt = grid.active_prompt_start_row().expect("active prompt");
        assert_eq!(active_prompt, 2);
        let sb = grid.scrollback();
        sb.active_prompt_start
            .store(active_prompt as i64, Ordering::Release);
        let lines = history_lines(&sb, 0);
        assert!(
            lines.iter().any(|line| line.contains("CLI: Y")),
            "last output line must survive eviction: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.contains("PROMPT>")),
            "active prompt must be excluded: {lines:?}"
        );
    }

    #[test]
    fn test_saved_history_excludes_active_prompt_rows() {
        use std::sync::atomic::Ordering;

        let cols = 20;
        let sb = ScrollbackBuffer::new(cols, 4, 100);
        let row = |text: &str| {
            let mut cells = vec![Cell::BLANK; cols];
            for (i, ch) in text.chars().enumerate() {
                cells[i] = Cell { ch, ..Cell::BLANK };
            }
            cells
        };
        sb.push_row(&row("cmd"), false);
        sb.push_row(&row("out"), false);
        sb.push_row(&row("prompt>"), false);
        sb.push_row(&row("cont"), false);

        let sgr = |text: &str| format!("\x1b[39;49m{text}");

        // OSC 133 marks the active prompt start; both prompt rows must be
        // excluded while completed history above them is preserved.
        sb.active_prompt_start.store(2, Ordering::Release);
        sb.cursor_state.store(3, Ordering::Release);
        assert_eq!(history_lines(&sb, 0), vec![sgr("cmd"), sgr("out")]);

        // With OSC 133 integration active but no prompt currently shown (e.g.
        // a command is still writing output), keep every row including the
        // newest non-blank cursor row.
        sb.active_prompt_start.store(-2, Ordering::Release);
        assert_eq!(
            history_lines(&sb, 0),
            vec![sgr("cmd"), sgr("out"), sgr("prompt>"), sgr("cont")]
        );

        // Without shell-integration markers, exclude the live non-blank
        // cursor row (the prompt/input line) as a fallback.
        sb.active_prompt_start.store(-1, Ordering::Release);
        assert_eq!(
            history_lines(&sb, 0),
            vec![sgr("cmd"), sgr("out"), sgr("prompt>")]
        );

        // A blank cursor row below output is harmless and keeps history.
        sb.push_row(&row(""), false);
        sb.cursor_state.store(4, Ordering::Release);
        assert_eq!(
            history_lines(&sb, 0),
            vec![sgr("cmd"), sgr("out"), sgr("prompt>"), sgr("cont")]
        );
    }

    #[test]
    fn test_saved_history_uses_main_scrollback_while_in_alt_screen() {
        use std::sync::atomic::Ordering;

        let cols = 20;
        let sb = ScrollbackBuffer::new(cols, 4, 100);
        let row = |text: &str| {
            let mut cells = vec![Cell::BLANK; cols];
            for (i, ch) in text.chars().enumerate() {
                cells[i] = Cell { ch, ..Cell::BLANK };
            }
            cells
        };
        sb.push_row(&row("main-history"), false);
        sb.push_row(&row("main-prompt>"), false);
        sb.is_alt.store(true, Ordering::Release);
        sb.active_prompt_start.store(1, Ordering::Release);
        sb.main_cursor_row.store(1, Ordering::Release);

        // Alt screen rows hidden the main viewport from read_row; history must
        // still read the main rows and exclude the saved main prompt.
        assert_eq!(
            history_lines(&sb, 0),
            vec!["\x1b[39;49mmain-history".to_owned()]
        );

        // Fallback without OSC 133 uses the saved main cursor row.
        sb.active_prompt_start.store(-1, Ordering::Release);
        assert_eq!(
            history_lines(&sb, 0),
            vec!["\x1b[39;49mmain-history".to_owned()]
        );
    }

    #[test]
    fn test_prepend_history_parses_sgr_colors() {
        let mut grid = TerminalGrid::new(10, 4, 8.0, 16.0, 100);
        grid.prepend_history(&["\x1b[31mred\x1b[0m plain".into()]);
        assert_eq!(grid.get_cell(0, 0).fg, scrollback::encode_palette(1));
        assert_eq!(grid.get_cell(0, 4).fg, 0);
    }

    #[test]
    fn test_prepend_history_parses_colored_underline() {
        let red = scrollback::encode_rgb(255, 0, 0);
        let mut grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
        grid.prepend_history(&["\x1b[4;58;2;255;0;0;39;49mred\x1b[0m plain".into()]);
        let cell = grid.get_cell(0, 0);
        assert_eq!(cell.flags, FLAG_UNDERLINE);
        assert_eq!(
            Cell::extra(&grid.extra_table, &cell).map(|extra| extra.underline_color),
            Some(red)
        );
        assert!(Cell::extra(&grid.extra_table, &grid.get_cell(3, 0)).is_none());
    }

    #[test]
    fn test_prepend_history_clears_attributes_omitted_by_legacy_saved_styles() {
        let mut grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
        // Older saves emitted complete style snapshots but omitted SGR reset
        // codes when an attribute ended.
        grid.prepend_history(&["\x1b[4;39;49munder\x1b[39;49m plain".into()]);
        assert_eq!(grid.get_cell(0, 0).flags, FLAG_UNDERLINE);
        assert_eq!(grid.get_cell(5, 0).flags, 0);
        assert_eq!(grid.get_cell(6, 0).flags, 0);
    }

    #[test]
    fn test_prepend_history_into_empty_grid_leaves_row_for_live_prompt() {
        let mut grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
        assert_eq!(grid.scrollback().len(), 0);

        grid.prepend_history(&[
            "old line 1".into(),
            "old line 2".into(),
            "last output".into(),
        ]);

        // Restored history must not put the cursor on the last history row:
        // the restored shell prompt writes at the cursor and would overwrite it.
        assert_eq!(grid.scrollback().len(), 4);
        assert_eq!(grid.cursor.row, 3);
        grid.write_ascii_slice(b"live> ", 0, 0, 0);
        assert_eq!(grid.get_cell(0, 2).ch, 'l');
        assert_eq!(
            grid.scrollback().selected_text(2, 0, 2, 19).trim_end(),
            "last output"
        );
        assert_eq!(
            grid.scrollback().selected_text(3, 0, 3, 19).trim_end(),
            "live>"
        );
    }

    #[test]
    fn test_prepend_history_preserves_live_prompt_and_cursor() {
        let mut grid = TerminalGrid::new(20, 6, 8.0, 16.0, 100);
        grid.write_ascii_slice(b"live> ", 0, 0, 0);
        assert_eq!(grid.cursor.row, 0);
        assert_eq!(grid.cursor.col, 6);

        grid.prepend_history(&["old line 1".into(), "old line 2".into()]);
        assert_eq!(grid.scrollback().len(), 3);
        assert_eq!(grid.cursor.row, 2);
        assert_eq!(grid.cursor.col, 6);
        assert_eq!(grid.get_cell(0, 0).ch, 'o');
        assert_eq!(grid.get_cell(0, 1).ch, 'o');
        assert_eq!(grid.get_cell(0, 2).ch, 'l');
    }

    #[test]
    fn test_prepend_history_trims_trailing_blank_padding_below_prompt() {
        let mut grid = TerminalGrid::new(20, 4, 8.0, 16.0, 100);
        // Simulate a real startup pane where scrollback has full-viewport blank padding.
        grid.scrollback().push_blanks(4, Cell::BLANK);
        grid.write_ascii_slice(b"live> ", 0, 0, 0);
        assert_eq!(grid.cursor.row, 0);

        let history: Vec<String> = (1..=10).map(|i| format!("hist {i}")).collect();
        grid.prepend_history(&history);

        // 10 history rows + 1 live prompt row = 11 rows (no trailing blank rows).
        assert_eq!(grid.scrollback().len(), 11);
        assert_eq!(grid.cursor.row, 10);
        // Viewport (height 4) starts at row 7, so history sits right above the prompt.
        assert_eq!(grid.state.viewport_top, 7);
        assert_eq!(grid.get_cell(0, 10).ch, 'l');
    }
}
