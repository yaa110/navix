use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{Error, EventLoop, EventLoopConfig, PtyHandler, PtyId, Termination};

struct TestHandler {
    output: Arc<Mutex<Vec<u8>>>,
    exited: Arc<Mutex<bool>>,
}

impl PtyHandler for TestHandler {
    fn output(&mut self, _id: PtyId, data: &[u8]) -> bool {
        self.output.lock().unwrap().extend_from_slice(data);
        true
    }

    fn exit(&mut self, _id: PtyId, _termination: Termination) {
        *self.exited.lock().unwrap() = true;
    }
}

fn is_pty_available() -> bool {
    let config = Arc::new(EventLoopConfig::default());
    let mut event_loop = match EventLoop::new(config) {
        Ok(el) => el,
        Err(_) => return false,
    };
    match event_loop.create_pty("true", &[], &[], false, 80, 24) {
        Ok(id) => {
            let _ = event_loop.close(id, false);
            true
        },
        Err(Error::Io(e)) if e.raw_os_error() == Some(25) => false,
        Err(_) => false,
    }
}

#[test]
fn test_event_loop_basic() {
    if !is_pty_available() {
        return;
    }
    let config = Arc::new(EventLoopConfig::default());
    let mut event_loop = EventLoop::new(config).expect("failed to create event loop");

    let output = Arc::new(Mutex::new(Vec::new()));
    let exited = Arc::new(Mutex::new(false));

    let mut handler = TestHandler {
        output: output.clone(),
        exited: exited.clone(),
    };

    let pty_id = event_loop
        .create_pty("echo", &["hello"], &[], false, 80, 24)
        .expect("failed to create pty");

    for _ in 0..50 {
        event_loop.poll(&mut handler).expect("poll failed");
        if *exited.lock().unwrap() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let final_output = output.lock().unwrap();
    assert!(
        !final_output.is_empty(),
        "Expected output from echo but got nothing"
    );
    assert!(*exited.lock().unwrap(), "Process should have exited");
    let _ = event_loop.close(pty_id, false);
}

#[test]
fn test_event_loop_write() {
    if !is_pty_available() {
        return;
    }
    let config = Arc::new(EventLoopConfig::default());
    let mut event_loop = EventLoop::new(config).expect("failed to create event loop");

    let output = Arc::new(Mutex::new(Vec::new()));
    let exited = Arc::new(Mutex::new(false));

    let mut handler = TestHandler {
        output: output.clone(),
        exited: exited.clone(),
    };

    let pty_id = event_loop
        .create_pty("cat", &[], &[], false, 80, 24)
        .expect("failed to create pty");

    let data = b"ping\n";
    event_loop.write(pty_id, data).expect("failed to write");

    for _ in 0..50 {
        event_loop.poll(&mut handler).expect("poll failed");
        let out = output.lock().unwrap();
        if out.windows(4).any(|w| w == b"ping") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let final_output = output.lock().unwrap();
    assert!(
        final_output.windows(4).any(|w| w == b"ping"),
        "Expected 'ping' in output, got: {:?}",
        String::from_utf8_lossy(&final_output)
    );

    let _ = event_loop.close(pty_id, false);
}
