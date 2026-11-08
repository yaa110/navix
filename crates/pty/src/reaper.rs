use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::Duration,
};

use rustc_hash::FxHashMap;

use crate::{Error, Pid, PtyId, Result};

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
    /// Blocks the calling thread, reaping any tracked PTY child as it exits.
    ///
    /// Parks on the internal `Condvar` whenever the tracking map is empty,
    /// so the reaper thread is dormant until a worker forks its first child.
    pub fn wait(&self) -> Result<()> {
        loop {
            let mut status = 0i32;
            let pid = unsafe { libc::waitpid(-1, &mut status, 0) };

            if pid == -1 {
                let err = io::Error::last_os_error();
                match err.raw_os_error().unwrap_or(0) {
                    // No tracked children: block until a new one is inserted.
                    libc::ECHILD => {
                        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                        while state.is_empty() {
                            state = self.condvar.wait(state).unwrap();
                        }
                        continue;
                    },
                    libc::EINTR => continue,
                    _ => return Err(Error::Io(err)),
                }
            }

            if pid == 0 || !(libc::WIFEXITED(status) || libc::WIFSIGNALED(status)) {
                continue;
            }

            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|_, p| *p != pid);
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
    /// still tracked. Returns immediately so the worker is never blocked.
    pub fn kill(self: &Arc<Self>, id: PtyId) {
        let Some(pid) = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .copied()
        else {
            return;
        };

        let reaper = Arc::clone(self);
        let _ = thread::Builder::new()
            .name(format!("pty-kill-{}", id.0))
            .spawn(move || {
                let _ = unsafe { libc::kill(-pid, libc::SIGHUP) };
                thread::sleep(Duration::from_millis(150));
                if reaper
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(&id)
                {
                    let _ = unsafe { libc::kill(-pid, libc::SIGKILL) };
                }
            });
    }
}
