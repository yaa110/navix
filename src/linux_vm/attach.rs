use std::{
    env,
    io::{self, Stdout, Write, stdout},
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, MouseButton, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Gauge, Padding, Paragraph, Wrap},
};

use crate::{
    linux_vm::{
        client,
        paths::VmPaths,
        protocol::{
            DaemonRequest, DaemonResponse, STREAM_DATA, STREAM_EXIT, VmPhase, VmStatus,
            encode_resize_frame, read_frame, read_json, write_frame, write_json,
        },
    },
    manifest::{Config, Spec},
};

static WINCH_FLAG: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sigwinch(_: libc::c_int) {
    WINCH_FLAG.store(true, Ordering::Release);
}

/// Pane entry point for Linux Machine tabs (`navix linux-attach`).
///
/// Renders an inline progress/error/Retry UI while the Ubuntu image is
/// downloading or the VM is booting, then seamlessly attaches to a guest PTY.
/// When a VM is stopped/restarted or a shell exits, keeps the pane alive
/// (allowing reconnect or explicit close) since Linux tabs close explicitly.
pub fn run_attach(
    conf_path: &str,
    cwd: Option<String>,
    socket_override: Option<String>,
    gui_pid: Option<u32>,
) -> Result<()> {
    let conf = Config::new(conf_path).unwrap_or_else(|_| {
        let mut c = Config::default();
        c.mutate();
        c
    });
    let mut paths = client::active_paths(conf.linux_machine.resolved_storage_path());
    if let Some(sock) = socket_override {
        paths.socket_path = PathBuf::from(sock);
    }

    loop {
        if client::is_daemon_reachable(&paths)
            && let Some(pid) = gui_pid
        {
            // Clear any deferred shutdown (e.g. reopening a Linux tab during a
            // background download) and ensure the daemon tracks the main GUI.
            let _ = client::adopt_parent_if_running(&paths, pid);
        }
        let ready_now = matches!(
            client::query_status(&paths),
            Ok(VmStatus {
                state: VmPhase::Ready,
                ..
            })
        );
        if !ready_now && !wait_until_ready_with_ui(conf_path, &conf, &mut paths, gui_pid)? {
            return Ok(());
        }

        let _ = run_pty_session(&paths, cwd.clone());

        // Linux tabs never auto-close when a PTY ends; wait for user to
        // reconnect (Enter/r) or explicitly close the pane/tab.
        if !wait_for_reconnect_prompt()? {
            return Ok(());
        }
    }
}

fn wait_for_reconnect_prompt() -> Result<bool> {
    enable_raw_mode()?;
    let mut out = stdout();
    let _ = write!(
        out,
        "\r\n\x1b[2m[Linux VM session ended — press Enter or r to reconnect, or close this pane]\x1b[0m\r\n"
    );
    let _ = out.flush();

    let result = loop {
        match event::poll(Duration::from_millis(200)) {
            Ok(true) => match event::read() {
                Ok(Event::Key(k)) => match k.code {
                    KeyCode::Enter | KeyCode::Char('r') | KeyCode::Char('R') => break Ok(true),
                    _ => {},
                },
                Ok(_) => {},
                Err(err) => break Err(err.into()),
            },
            Ok(false) => {},
            Err(err) => break Err(err.into()),
        }
    };
    let _ = disable_raw_mode();
    result
}

fn wait_until_ready_with_ui(
    conf_path: &str,
    conf: &Config,
    paths: &mut VmPaths,
    gui_pid: Option<u32>,
) -> Result<bool> {
    enable_raw_mode()?;
    let mut out = stdout();
    if let Err(err) = execute!(out, EnterAlternateScreen, EnableMouseCapture) {
        let _ = disable_raw_mode();
        return Err(err.into());
    }
    let backend = CrosstermBackend::new(out);
    let mut term = match Terminal::new(backend) {
        Ok(term) => term,
        Err(err) => {
            let _ = disable_raw_mode();
            return Err(err.into());
        },
    };

    let res = run_status_ui_loop(&mut term, conf_path, conf, paths, gui_pid);

    let _ = emit_osc_progress(term.backend_mut(), 0, 0);
    let _ = disable_raw_mode();
    let _ = execute!(
        term.backend_mut(),
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = term.show_cursor();
    res
}

fn run_status_ui_loop(
    term: &mut Terminal<CrosstermBackend<Stdout>>,
    conf_path: &str,
    conf: &Config,
    paths: &mut VmPaths,
    gui_pid: Option<u32>,
) -> Result<bool> {
    let mut last_error: Option<String> = None;
    if !client::is_daemon_reachable(paths) {
        match client::ensure_daemon_running_for_parent(conf_path, &conf.linux_machine, gui_pid) {
            Ok(active) => *paths = active,
            Err(err) => last_error = Some(format!("{err:#}")),
        }
    } else if let Some(pid) = gui_pid {
        let _ = client::adopt_parent_if_running(paths, pid);
    }

    let mut buttons = ErrorButtonRects::default();
    let mut copied_until: Option<Instant> = None;
    let mut last_osc_progress: Option<(u8, u8)> = None;
    loop {
        let status = if let Some(ref err) = last_error {
            VmStatus {
                state: VmPhase::Error,
                message: "Failed to launch Linux VM daemon".to_owned(),
                progress: None,
                error: Some(err.clone()),
                distro: "Ubuntu Server".to_owned(),
                version: None,
                docker_ready: false,
                docker_installing: false,
                docker_error: None,
                boot_seq: 0,
                mount_errors: Vec::new(),
            }
        } else {
            match client::query_status(paths) {
                Ok(s) => s,
                Err(err) => VmStatus {
                    state: VmPhase::Error,
                    message: "Lost connection to Linux VM daemon".to_owned(),
                    progress: None,
                    error: Some(format!("{err:#}")),
                    distro: "Ubuntu Server".to_owned(),
                    version: None,
                    docker_ready: false,
                    docker_installing: false,
                    docker_error: None,
                    boot_seq: 0,
                    mount_errors: Vec::new(),
                },
            }
        };

        if status.state == VmPhase::Ready {
            return Ok(true);
        }
        let osc_progress = osc_progress_for_status(&status);
        if last_osc_progress != Some(osc_progress) {
            let _ = emit_osc_progress(term.backend_mut(), osc_progress.0, osc_progress.1);
            last_osc_progress = Some(osc_progress);
        }
        if status.state != VmPhase::Error {
            copied_until = None;
        }
        let copied_active = copied_until.is_some_and(|until| Instant::now() < until);
        if !copied_active {
            copied_until = None;
        }

        term.draw(|f| {
            buttons = render_status_screen(f, &status, copied_active);
        })?;

        if event::poll(Duration::from_millis(120))? {
            match event::read()? {
                Event::Key(k) => match k.code {
                    KeyCode::Enter | KeyCode::Char('r') | KeyCode::Char('R')
                        if status.state == VmPhase::Error =>
                    {
                        copied_until = None;
                        last_error = trigger_retry(conf_path, conf, paths, gui_pid)
                            .err()
                            .map(|e| format!("{e:#}"));
                    },
                    KeyCode::Char('c') | KeyCode::Char('C')
                        if status.state == VmPhase::Error
                            && crate::utils::clipboard::write_text(
                                &format_error_for_clipboard(&status),
                            ) =>
                    {
                        copied_until = Some(Instant::now() + Duration::from_secs(2));
                    },
                    _ => {},
                },
                Event::Mouse(m)
                    if status.state == VmPhase::Error
                        && matches!(m.kind, MouseEventKind::Down(MouseButton::Left)) =>
                {
                    if rect_contains(buttons.retry, m.column, m.row) {
                        copied_until = None;
                        last_error = trigger_retry(conf_path, conf, paths, gui_pid)
                            .err()
                            .map(|e| format!("{e:#}"));
                    } else if rect_contains(buttons.copy, m.column, m.row)
                        && crate::utils::clipboard::write_text(&format_error_for_clipboard(&status))
                    {
                        copied_until = Some(Instant::now() + Duration::from_secs(2));
                    }
                },
                _ => {},
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ErrorButtonRects {
    retry: Rect,
    copy: Rect,
}

fn format_error_for_clipboard(status: &VmStatus) -> String {
    match status
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(detail) => format!("{}\n{detail}", status.message),
        None => status.message.clone(),
    }
}

fn error_button_layout(area: Rect) -> ErrorButtonRects {
    if area.width < 8 || area.height == 0 {
        return ErrorButtonRects::default();
    }
    let gap = if area.width >= 20 { 2u16 } else { 1u16 };
    let max_each = area.width.saturating_sub(gap) / 2;
    let btn_w = 14u16.min(max_each);
    let total_w = btn_w * 2 + gap;
    let start_x = area.x + area.width.saturating_sub(total_w) / 2;
    let height = 3.min(area.height);
    ErrorButtonRects {
        retry: Rect {
            x: start_x,
            y: area.y,
            width: btn_w,
            height,
        },
        copy: Rect {
            x: start_x + btn_w + gap,
            y: area.y,
            width: btn_w,
            height,
        },
    }
}

fn trigger_retry(
    conf_path: &str,
    conf: &Config,
    paths: &mut VmPaths,
    gui_pid: Option<u32>,
) -> Result<()> {
    if !client::is_daemon_reachable(paths) {
        *paths = client::ensure_daemon_running_for_parent(conf_path, &conf.linux_machine, gui_pid)?;
    }
    let mut stream = UnixStream::connect(&paths.socket_path)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    write_json(&mut stream, &DaemonRequest::Retry)?;
    let _: DaemonResponse = read_json(&mut stream)?;
    Ok(())
}

fn osc_progress_for_status(status: &VmStatus) -> (u8, u8) {
    match status.state {
        VmPhase::Ready => (0, 0),
        VmPhase::Error => (2, 100),
        VmPhase::Downloading | VmPhase::Converting => match &status.progress {
            Some(p) if p.total_bytes.is_some_and(|t| t > 0) => {
                let total = p.total_bytes.unwrap_or(1);
                let pct = ((p.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) * 100.0)
                    .round() as u8;
                (1, pct)
            },
            _ => (3, 0),
        },
        VmPhase::Preparing | VmPhase::Verifying | VmPhase::Booting | VmPhase::Stopping => (3, 0),
    }
}

fn emit_osc_progress(out: &mut impl Write, state: u8, pct: u8) -> io::Result<()> {
    match state {
        0 => write!(out, "\x1b]9;4;0\x1b\\")?,
        3 => write!(out, "\x1b]9;4;3\x1b\\")?,
        _ => write!(out, "\x1b]9;4;{state};{pct}\x1b\\")?,
    }
    out.flush()
}

fn render_status_screen(
    f: &mut ratatui::Frame,
    status: &VmStatus,
    copied_active: bool,
) -> ErrorButtonRects {
    let area = f.area();
    let card_w = area.width.clamp(36, 76);
    let card_h = if status.state == VmPhase::Error {
        15
    } else {
        9
    };
    let card = Rect {
        x: area.x + area.width.saturating_sub(card_w) / 2,
        y: area.y + area.height.saturating_sub(card_h) / 2,
        width: card_w.min(area.width),
        height: card_h.min(area.height),
    };

    let border_color = if status.state == VmPhase::Error {
        Color::Red
    } else {
        Color::Cyan
    };
    let title = match &status.version {
        Some(v) => format!(" Linux Machine · {} ({v}) ", status.distro),
        None => format!(" Linux Machine · {} ", status.distro),
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .padding(Padding::new(2, 2, 1, 1))
        .title(Span::styled(
            title,
            Style::default()
                .fg(border_color)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(card);
    f.render_widget(block, card);

    if status.state == VmPhase::Error {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(3),
                Constraint::Length(1),
                Constraint::Length(3),
            ])
            .split(inner);

        f.render_widget(
            Paragraph::new(Span::styled(
                &status.message,
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            )),
            chunks[0],
        );

        let err_text = status
            .error
            .as_deref()
            .unwrap_or("An unexpected error occurred while starting the Linux VM.");
        f.render_widget(
            Paragraph::new(err_text)
                .style(Style::default().fg(Color::Gray))
                .wrap(Wrap { trim: true }),
            chunks[1],
        );

        let buttons = error_button_layout(chunks[3]);
        let retry_btn = Paragraph::new(Line::from(Span::styled(
            "Retry",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )))
        .alignment(Alignment::Center)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(Color::Cyan)),
        );
        f.render_widget(retry_btn, buttons.retry);

        let (copy_label, copy_color) = if copied_active {
            ("Copied!", Color::Green)
        } else {
            ("Copy", Color::Gray)
        };
        let copy_btn = Paragraph::new(Line::from(Span::styled(
            copy_label,
            Style::default().fg(copy_color).add_modifier(Modifier::BOLD),
        )))
        .alignment(Alignment::Center)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(copy_color)),
        );
        f.render_widget(copy_btn, buttons.copy);
        return buttons;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);

    f.render_widget(
        Paragraph::new(Span::styled(
            &status.message,
            Style::default().add_modifier(Modifier::BOLD),
        )),
        chunks[0],
    );

    let (ratio, label) = match &status.progress {
        Some(p) => {
            let ratio = p
                .total_bytes
                .filter(|&t| t > 0)
                .map(|t| (p.downloaded_bytes as f64 / t as f64).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let done_mb = p.downloaded_bytes as f64 / (1024.0 * 1024.0);
            let detail = match p.total_bytes {
                Some(t) if t > 0 => {
                    let total_mb = t as f64 / (1024.0 * 1024.0);
                    let pct = (ratio * 100.0).round() as u32;
                    if p.bytes_per_sec > 0 {
                        let speed = p.bytes_per_sec as f64 / (1024.0 * 1024.0);
                        format!("{pct}%  ({done_mb:.1} / {total_mb:.1} MB · {speed:.1} MB/s)")
                    } else {
                        format!("{pct}%  ({done_mb:.1} / {total_mb:.1} MB)")
                    }
                },
                _ => format!("{done_mb:.1} MB"),
            };
            (ratio, detail)
        },
        None => (0.0, stage_hint(status.state).to_owned()),
    };

    let gauge = Gauge::default()
        .gauge_style(Style::default().fg(Color::Cyan).bg(Color::DarkGray))
        .ratio(ratio)
        .label(label);
    f.render_widget(gauge, chunks[2]);

    f.render_widget(
        Paragraph::new(Span::styled(
            "Closing this tab keeps an active download running in the background",
            Style::default().fg(Color::DarkGray),
        ))
        .alignment(Alignment::Center),
        chunks[4],
    );

    ErrorButtonRects::default()
}

fn stage_hint(phase: VmPhase) -> &'static str {
    match phase {
        VmPhase::Preparing => "Preparing…",
        VmPhase::Downloading => "Downloading…",
        VmPhase::Verifying => "Verifying checksum…",
        VmPhase::Converting => "Preparing disk…",
        VmPhase::Booting => "Booting Ubuntu…",
        VmPhase::Ready => "Ready",
        VmPhase::Error => "Error",
        VmPhase::Stopping => "Stopping…",
    }
}

fn rect_contains(rect: Rect, x: u16, y: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && x >= rect.x
        && x < rect.x + rect.width
        && y >= rect.y
        && y < rect.y + rect.height
}

fn run_pty_session(paths: &VmPaths, cwd: Option<String>) -> Result<()> {
    let (cols, rows) = current_winsize();
    let term = env::var("TERM").unwrap_or_else(|_| "xterm-256color".to_owned());
    let colorterm = env::var("COLORTERM").unwrap_or_else(|_| "truecolor".to_owned());

    let mut stream =
        UnixStream::connect(&paths.socket_path).context("failed to connect to Linux VM daemon")?;
    write_json(
        &mut stream,
        &DaemonRequest::OpenPty {
            cols,
            rows,
            cwd,
            term,
            colorterm,
        },
    )?;
    let resp: DaemonResponse = read_json(&mut stream)?;
    if !resp.ok {
        bail!(
            "{}",
            resp.error
                .unwrap_or_else(|| "failed to allocate guest PTY".to_owned())
        );
    }

    let _raw_guard = RawModeGuard::enter()?;
    WINCH_FLAG.store(true, Ordering::Release);

    let mut reader_stream = stream.try_clone()?;
    let done = Arc::new(AtomicBool::new(false));
    let done_rx = Arc::clone(&done);

    let rx_thread = thread::spawn(move || {
        let mut out = io::stdout().lock();
        while let Ok(Some(frame)) = read_frame(&mut reader_stream) {
            if frame.is_empty() {
                continue;
            }
            match frame[0] {
                STREAM_DATA => {
                    if out.write_all(&frame[1..]).is_err() || out.flush().is_err() {
                        break;
                    }
                },
                STREAM_EXIT => break,
                _ => {},
            }
        }
        done_rx.store(true, Ordering::Release);
    });

    let stdin_fd = io::stdin().as_raw_fd();
    let mut input_buf = [0u8; 4096];
    let mut last_size = (cols, rows);

    while !done.load(Ordering::Acquire) {
        if WINCH_FLAG.swap(false, Ordering::AcqRel) {
            let sz = current_winsize();
            if sz != last_size {
                last_size = sz;
                let frame = encode_resize_frame(sz.0, sz.1);
                if write_frame(&mut stream, &frame).is_err() {
                    break;
                }
            }
        }

        let mut pfd = libc::pollfd {
            fd: stdin_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, 50) };
        if ready > 0 && (pfd.revents & libc::POLLIN) != 0 {
            let n = unsafe { libc::read(stdin_fd, input_buf.as_mut_ptr().cast(), input_buf.len()) };
            if n < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }
            let mut frame = Vec::with_capacity(1 + n as usize);
            frame.push(STREAM_DATA);
            frame.extend_from_slice(&input_buf[..n as usize]);
            if write_frame(&mut stream, &frame).is_err() {
                break;
            }
        } else if ready > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR)) != 0 {
            break;
        }
    }

    let _ = stream.shutdown(std::net::Shutdown::Both);
    let _ = rx_thread.join();
    Ok(())
}

fn current_winsize() -> (u16, u16) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let fd = io::stdout().as_raw_fd();
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 && ws.ws_row > 0
    {
        (ws.ws_col, ws.ws_row)
    } else {
        (80, 24)
    }
}

struct RawModeGuard {
    prev_sigwinch: libc::sighandler_t,
}

impl RawModeGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode()?;
        let prev_sigwinch =
            unsafe { libc::signal(libc::SIGWINCH, handle_sigwinch as *const () as usize) };
        Ok(Self { prev_sigwinch })
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        unsafe {
            libc::signal(libc::SIGWINCH, self.prev_sigwinch);
        }
        let _ = disable_raw_mode();
    }
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::{
        emit_osc_progress, error_button_layout, format_error_for_clipboard, osc_progress_for_status,
    };
    use crate::linux_vm::protocol::{DownloadProgress, VmPhase, VmStatus};

    #[test]
    fn error_buttons_sit_side_by_side_without_overlapping() {
        let area = Rect::new(4, 10, 60, 3);
        let buttons = error_button_layout(area);
        assert_eq!(buttons.retry.height, 3);
        assert_eq!(buttons.copy.height, 3);
        assert!(buttons.retry.x >= area.x);
        assert!(buttons.retry.x + buttons.retry.width < buttons.copy.x);
        assert!(buttons.copy.x + buttons.copy.width <= area.x + area.width);
    }

    #[test]
    fn clipboard_error_format_includes_headline_and_detail() {
        let status = VmStatus {
            state: VmPhase::Error,
            message: "Ubuntu Server VM failed to start".to_owned(),
            progress: None,
            error: Some("network unreachable".to_owned()),
            distro: "Ubuntu Server".to_owned(),
            version: None,
            docker_ready: false,
            docker_installing: false,
            docker_error: None,
            boot_seq: 0,
            mount_errors: Vec::new(),
        };
        assert_eq!(
            format_error_for_clipboard(&status),
            "Ubuntu Server VM failed to start\nnetwork unreachable"
        );
    }

    #[test]
    fn osc_9_4_progress_maps_phases_and_formats_sequences() {
        let mut status = VmStatus {
            state: VmPhase::Preparing,
            message: String::new(),
            progress: None,
            error: None,
            distro: "Ubuntu Server".to_owned(),
            version: None,
            docker_ready: false,
            docker_installing: false,
            docker_error: None,
            boot_seq: 0,
            mount_errors: Vec::new(),
        };
        assert_eq!(osc_progress_for_status(&status), (3, 0));

        status.state = VmPhase::Downloading;
        status.progress = Some(DownloadProgress {
            downloaded_bytes: 50,
            total_bytes: Some(200),
            bytes_per_sec: 10,
        });
        assert_eq!(osc_progress_for_status(&status), (1, 25));

        status.state = VmPhase::Error;
        assert_eq!(osc_progress_for_status(&status), (2, 100));

        status.state = VmPhase::Ready;
        assert_eq!(osc_progress_for_status(&status), (0, 0));

        let mut buf = Vec::new();
        emit_osc_progress(&mut buf, 1, 25).unwrap();
        assert_eq!(buf, b"\x1b]9;4;1;25\x1b\\");
        buf.clear();
        emit_osc_progress(&mut buf, 3, 0).unwrap();
        assert_eq!(buf, b"\x1b]9;4;3\x1b\\");
        buf.clear();
        emit_osc_progress(&mut buf, 0, 0).unwrap();
        assert_eq!(buf, b"\x1b]9;4;0\x1b\\");
    }
}
