use crate::collections::{Queue, RingBuffer};
use crate::manifest::ShellIntegrationName;
use crate::pty::Shell;
use crate::pty::ThreadPool;
use navix_pty::EventLoopConfig;
use std::collections::HashMap;

#[test]
fn test_shell_default_creation() {
    let shell = Shell::default();
    assert!(
        !shell.command.is_empty(),
        "Shell command should not be empty"
    );
    assert!(shell.login, "Default login should be true");
    assert!(
        !shell.integration.is_empty(),
        "Integration should not be empty"
    );
}

#[test]
fn test_shell_new_with_valid_command() {
    let envs = HashMap::new();
    let result = Shell::new(
        "/bin/sh",
        &["-l".to_string()],
        &envs,
        true,
        ShellIntegrationName::None,
    );

    if result.is_ok() {
        let shell = result.unwrap();
        assert_eq!(shell.command, "/bin/sh");
        assert_eq!(shell.args, vec!["-l"]);
        assert!(shell.login);
    }
}

#[test]
fn test_shell_new_with_invalid_command() {
    let envs = HashMap::new();
    let result = Shell::new(
        "/nonexistent/path/to/shell",
        &[],
        &envs,
        false,
        ShellIntegrationName::None,
    );

    assert!(result.is_err(), "Should fail with non-existent command");
}

#[test]
fn test_ring_buffer_basic_write_read() {
    let (reader, writer) = RingBuffer::new(1024).into_split();

    // Write some data
    let data = b"Hello, World!";
    let written = writer.write(data).expect("Failed to write");
    assert_eq!(written, data.len());

    // Read the data back
    let mut buf = vec![0u8; 64];
    let read = reader.read(&mut buf);
    assert_eq!(read, data.len());
    assert_eq!(&buf[..read], data);
}

#[test]
fn test_ring_buffer_wrap_around() {
    let (reader, writer) = RingBuffer::new(16).into_split();

    let data1 = b"Hello";
    let data2 = b"World!";

    writer.write(data1).unwrap();

    let mut buf = vec![0u8; 64];
    let read = reader.read(&mut buf);
    assert_eq!(read, data1.len());

    writer.write(data2).unwrap();

    let read = reader.read(&mut buf);
    assert_eq!(read, data2.len());
    assert_eq!(&buf[..read], data2);
}

#[test]
fn test_ring_buffer_empty_read() {
    let (reader, _writer) = RingBuffer::new(1024).into_split();

    let mut buf = vec![0u8; 64];
    let read = reader.read(&mut buf);
    assert_eq!(read, 0, "Reading from empty buffer should return 0");
}

#[test]
fn test_queue_basic_push_pop() {
    let queue = Queue::new(64);

    assert!(queue.push(10), "Push should succeed");
    assert!(queue.push(20), "Push should succeed");
    assert!(queue.push(30), "Push should succeed");

    assert_eq!(queue.pop(), Some(10));
    assert_eq!(queue.pop(), Some(20));
    assert_eq!(queue.pop(), Some(30));
    assert_eq!(queue.pop(), None, "Queue should be empty");
}

#[test]
fn test_queue_capacity_full() {
    let queue = Queue::new(4);

    for i in 0..70 {
        if !queue.push(i) {
            assert!(i >= 64, "Queue should hold at least 64 items");

            assert_eq!(queue.pop(), Some(0));
            assert!(queue.push(i), "Should be able to push after pop");
            return;
        }
    }

    panic!("Queue should have filled before 70 items");
}

#[test]
fn test_queue_wrap_around() {
    let queue = Queue::new(4);

    for i in 0..4 {
        assert!(queue.push(i));
    }
    for i in 0..4 {
        assert_eq!(queue.pop(), Some(i));
    }
    for i in 4..8 {
        assert!(queue.push(i));
    }
    for i in 4..8 {
        assert_eq!(queue.pop(), Some(i));
    }
}

#[test]
fn test_thread_pool_creation() {
    let pool = ThreadPool::new(2, EventLoopConfig::default());
    assert!(pool.is_ok(), "ThreadPool creation should succeed");
}

#[test]
fn test_thread_pool_default_workers() {
    let pool = ThreadPool::new(0, EventLoopConfig::default());
    assert!(pool.is_ok(), "ThreadPool with auto-detect should succeed");
}
