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
    time::Duration,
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

    let mut retry_button_rect = Rect::default();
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
                    docker_error: None,
                    boot_seq: 0,
                    mount_errors: Vec::new(),
                },
            }
        };

        if status.state == VmPhase::Ready {
            return Ok(true);
        }

        term.draw(|f| {
            retry_button_rect = render_status_screen(f, &status);
        })?;

        if event::poll(Duration::from_millis(120))? {
            match event::read()? {
                Event::Key(k) => match k.code {
                    KeyCode::Enter | KeyCode::Char('r') | KeyCode::Char('R')
                        if status.state == VmPhase::Error =>
                    {
                        last_error = trigger_retry(conf_path, conf, paths, gui_pid)
                            .err()
                            .map(|e| format!("{e:#}"));
                    },
                    _ => {},
                },
                Event::Mouse(m)
                    if status.state == VmPhase::Error
                        && matches!(m.kind, MouseEventKind::Down(MouseButton::Left))
                        && rect_contains(retry_button_rect, m.column, m.row) =>
                {
                    last_error = trigger_retry(conf_path, conf, paths, gui_pid)
                        .err()
                        .map(|e| format!("{e:#}"));
                },
                _ => {},
            }
        }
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

fn render_status_screen(f: &mut ratatui::Frame, status: &VmStatus) -> Rect {
    let area = f.area();
    let card_w = area.width.clamp(36, 76);
    let card_h = if status.state == VmPhase::Error {
        15
    } else {
        10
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

        let btn_w = 16u16.min(chunks[3].width);
        let btn_rect = Rect {
            x: chunks[3].x + chunks[3].width.saturating_sub(btn_w) / 2,
            y: chunks[3].y,
            width: btn_w,
            height: 3.min(chunks[3].height),
        };
        let btn = Paragraph::new(Line::from(Span::styled(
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
        f.render_widget(btn, btn_rect);
        return btn_rect;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(2),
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
    f.render_widget(gauge, chunks[1]);

    f.render_widget(
        Paragraph::new(Span::styled(
            "Closing this tab keeps an active download running in the background",
            Style::default().fg(Color::DarkGray),
        ))
        .alignment(Alignment::Center),
        chunks[2],
    );

    Rect::default()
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
