use std::{thread, time::Duration};

use crate::utils::click::DoubleClick;

#[test]
fn test_double_click_basic() {
    let mut dc = DoubleClick::new();

    assert!(!dc.check(10.0, 10.0));

    assert!(dc.check(12.0, 12.0));

    assert!(!dc.check(12.0, 12.0));
}

#[test]
fn test_double_click_timeout() {
    let mut dc = DoubleClick::new().with_duration_ms(50);

    assert!(!dc.check(10.0, 10.0));

    thread::sleep(Duration::from_millis(100));

    assert!(!dc.check(10.0, 10.0));
}

#[test]
fn test_double_click_distance() {
    let mut dc = DoubleClick::new().with_distance(5.0);

    assert!(!dc.check(10.0, 10.0));

    assert!(!dc.check(20.0, 20.0));
}

#[test]
fn test_double_click_reset() {
    let mut dc = DoubleClick::new();

    assert!(!dc.check(10.0, 10.0));
    dc.reset();

    assert!(!dc.check(10.0, 10.0));
}
