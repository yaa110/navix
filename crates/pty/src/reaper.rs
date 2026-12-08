use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::Duration,
};

use rustc_hash::FxHashMap;

use crate::{Pid, PtyId, Result};

/// Tracks PTY child processes and reaps them on exit.
///
/// The reaper runs a dedicated thread that calls `waitpid(-1)` in a loop,
/// removing entries from its tracking map as each child exits. Workers
/// register a child via [`insert`] right after `forkpty`.
///
/// [`kill`] does *not* block the calling worker: it spawns a short-lived
/// helper thread that sends `SIGHUP` to the process group, sleeps briefly,
/// and escalates to `SIGKILL` only if the process is still tracked. This
/// keeps the worker thread responsive during teardown.
///
/// The reaper deliberately does **not** own the PTY primary file
/// descriptor — that lifecycle belongs to `EventLoop` to avoid races where
/// the kernel could recycle a closed fd value before the event loop has
/// scrubbed it from its internal tables.
///
/// [`insert`]: Self::insert
/// [`kill`]: Self::kill
#[derive(Debug, Default)]
pub struct Reaper {
    state: Mutex<FxHashMap<PtyId, libc::pid_t>>,
    condvar: Condvar,
}

impl Reaper {
    /// Blocks the calling thread, reaping only tracked PTY children as they exit.
    ///
    /// Uses `waitpid(pid, ..., WNOHANG)` for each registered child instead of
    /// `waitpid(-1)` so unrelated child processes spawned elsewhere in the
    /// application (e.g. `std::process::Command`) are never stolen.
    /// Parks on the internal `Condvar` whenever the tracking map is empty.
    pub fn wait(&self) -> Result<()> {
        let mut pids = Vec::new();
        loop {
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                while state.is_empty() {
                    state = self
                        .condvar
                        .wait(state)
                        .unwrap_or_else(|e| e.into_inner());
                }
                pids.clear();
                pids.extend(state.iter().map(|(&id, &pid)| (id, pid)));
            }

            let mut reaped_any = false;
            let mut exited_ids = Vec::new();

            for &(id, pid) in &pids {
                let mut status = 0i32;
                let res = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
                if res == pid {
                    if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
                        exited_ids.push(id);
                        reaped_any = true;
                    }
                } else if res == -1 {
                    let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    if errno == libc::ECHILD {
                        exited_ids.push(id);
                        reaped_any = true;
                    }
                }
            }

            if !exited_ids.is_empty() {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                for id in exited_ids {
                    state.remove(&id);
                }
            }

            if !reaped_any {
                let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !state.is_empty() {
                    let _ = self
                        .condvar
                        .wait_timeout(state, Duration::from_millis(50))
                        .unwrap_or_else(|e| e.into_inner());
                }
            }
        }
    }

    /// Begins tracking a freshly-forked child PTY.
    pub fn insert(&self, id: PtyId, pid: Pid) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.insert(id, pid as libc::pid_t);
        self.condvar.notify_one();
    }

    /// Asynchronously terminates the process group associated with `id`.
    ///
    /// Spawns a detached helper thread that sends `SIGHUP`, sleeps for a
    /// grace period, then escalates to `SIGKILL` only if the process is
    /// still tracked. Holds the tracking lock across the `kill()` syscall so
    /// a concurrent reap + PID reuse cannot target an unrelated process group.
    pub fn kill(self: &Arc<Self>, id: PtyId) {
        {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(&pid) = state.get(&id) {
                let _ = unsafe { libc::kill(-pid, libc::SIGHUP) };
            } else {
                return;
            }
        }

        let reaper = Arc::clone(self);
        let _ = thread::Builder::new()
            .name(format!("pty-kill-{}", id.0))
            .spawn(move || {
                thread::sleep(Duration::from_millis(150));
                let state = reaper.state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(&pid) = state.get(&id) {
                    let _ = unsafe { libc::kill(-pid, libc::SIGKILL) };
                }
            });
    }
}
