use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use crate::{
    manifest::QuickTerminalPosition,
    quick_terminal::{
        animation::{SLIDE_DURATION, SlideAnimation, ease_out_cubic},
        geometry::{
            NormalizedSize, QuickResizeHandle, RectF64, WidthEdge, anchor_rect, hit_test_resize,
            load_geometry, resize_geometry, save_geometry,
        },
        paths::{QuickPaths, quick_paths_from_data_local},
    },
};

#[test]
fn normalized_size_defaults_and_geometry_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("geometry.yaml");
    assert_eq!(
        NormalizedSize::default(),
        NormalizedSize {
            width: 1.0,
            height: 0.45
        }
    );
    assert_eq!(load_geometry(&path), NormalizedSize::default());

    let saved = NormalizedSize {
        width: 0.72,
        height: 0.38,
    };
    save_geometry(&path, saved).unwrap();
    assert_eq!(load_geometry(&path), saved);

    fs::write(&path, "not: [valid geometry").unwrap();
    assert_eq!(load_geometry(&path), NormalizedSize::default());
}

#[test]
fn anchored_rect_centers_width_and_anchors_height() {
    let work = RectF64 {
        x: 100.0,
        y: 40.0,
        width: 1200.0,
        height: 800.0,
    };
    let size = NormalizedSize {
        width: 1.0,
        height: 0.45,
    };
    let top = anchor_rect(work, size, QuickTerminalPosition::Top, (300.0, 100.0));
    assert_eq!(top.x, 100.0);
    assert_eq!(top.y, 40.0);
    assert_eq!(top.width, 1200.0);
    assert_eq!(top.height, 360.0);

    let bottom = anchor_rect(work, size, QuickTerminalPosition::Bottom, (300.0, 100.0));
    assert_eq!(bottom.y, 40.0 + 800.0 - 360.0);

    let half = NormalizedSize {
        width: 0.5,
        height: 0.2,
    };
    let centered = anchor_rect(work, half, QuickTerminalPosition::Top, (100.0, 50.0));
    assert_eq!(centered.width, 600.0);
    assert_eq!(centered.x, 100.0 + (1200.0 - 600.0) / 2.0);
    assert_eq!(centered.x + centered.width / 2.0, work.x + work.width / 2.0);

    let clamped = anchor_rect(
        work,
        NormalizedSize {
            width: 0.01,
            height: 0.01,
        },
        QuickTerminalPosition::Top,
        (300.0, 100.0),
    );
    assert_eq!(clamped.width, 300.0);
    assert_eq!(clamped.height, 100.0);
}

#[test]
fn resize_is_symmetric_horizontally_and_anchored_vertically() {
    let work = RectF64 {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 1000.0,
    };
    let start = NormalizedSize {
        width: 0.6,
        height: 0.45,
    };
    let min = (200.0, 100.0);

    let left = QuickResizeHandle {
        width_edge: Some(WidthEdge::Left),
        height: false,
    };
    let (size_l, rect_l) = resize_geometry(
        work,
        start,
        QuickTerminalPosition::Top,
        left,
        (-50.0, 0.0),
        min,
    );
    assert!((size_l.width - 0.7).abs() < 1e-9);
    assert_eq!(rect_l.x + rect_l.width / 2.0, 500.0);
    assert_eq!(rect_l.width, 700.0);
    assert_eq!(rect_l.y, 0.0);

    let right = QuickResizeHandle {
        width_edge: Some(WidthEdge::Right),
        height: false,
    };
    let (size_r, rect_r) = resize_geometry(
        work,
        start,
        QuickTerminalPosition::Top,
        right,
        (50.0, 0.0),
        min,
    );
    assert!((size_r.width - 0.7).abs() < 1e-9);
    assert_eq!(rect_r.x + rect_r.width / 2.0, 500.0);

    let height_top = QuickResizeHandle {
        width_edge: None,
        height: true,
    };
    let (_, top) = resize_geometry(
        work,
        start,
        QuickTerminalPosition::Top,
        height_top,
        (0.0, 30.0),
        min,
    );
    assert_eq!(top.y, 0.0);
    assert_eq!(top.height, 480.0);

    let (_, bottom) = resize_geometry(
        work,
        start,
        QuickTerminalPosition::Bottom,
        height_top,
        (0.0, -30.0),
        min,
    );
    assert_eq!(bottom.y + bottom.height, 1000.0);
    assert_eq!(bottom.height, 480.0);

    let shrunk_left = QuickResizeHandle {
        width_edge: Some(WidthEdge::Left),
        height: false,
    };
    let (min_size, min_rect) = resize_geometry(
        work,
        start,
        QuickTerminalPosition::Top,
        shrunk_left,
        (500.0, 0.0),
        min,
    );
    assert_eq!(min_size.width, 0.2);
    assert_eq!(min_rect.width, 200.0);
    assert_eq!(min_rect.x + min_rect.width / 2.0, 500.0);
}

#[test]
fn resize_hit_test_respects_anchor_and_corners() {
    let work = 1000.0;
    let anchor_top = QuickTerminalPosition::Top;
    assert_eq!(
        hit_test_resize(5.0, 200.0, work, 450.0, anchor_top, 8.0),
        Some(QuickResizeHandle {
            width_edge: Some(WidthEdge::Left),
            height: false
        })
    );
    assert_eq!(
        hit_test_resize(995.0, 200.0, work, 450.0, anchor_top, 8.0),
        Some(QuickResizeHandle {
            width_edge: Some(WidthEdge::Right),
            height: false
        })
    );
    assert_eq!(
        hit_test_resize(500.0, 445.0, work, 450.0, anchor_top, 8.0),
        Some(QuickResizeHandle {
            width_edge: None,
            height: true
        })
    );
    assert_eq!(
        hit_test_resize(500.0, 3.0, work, 450.0, anchor_top, 8.0),
        None
    );
    assert_eq!(
        hit_test_resize(5.0, 445.0, work, 450.0, anchor_top, 8.0),
        Some(QuickResizeHandle {
            width_edge: Some(WidthEdge::Left),
            height: true
        })
    );

    let anchor_bottom = QuickTerminalPosition::Bottom;
    assert_eq!(
        hit_test_resize(500.0, 5.0, work, 450.0, anchor_bottom, 8.0),
        Some(QuickResizeHandle {
            width_edge: None,
            height: true
        })
    );
    assert_eq!(
        hit_test_resize(500.0, 447.0, work, 450.0, anchor_bottom, 8.0),
        None
    );
    assert_eq!(
        hit_test_resize(500.0, 200.0, work, 450.0, anchor_bottom, 8.0),
        None
    );
}

#[test]
fn slide_animation_eases_reverses_and_completes() {
    assert_eq!(ease_out_cubic(0.0), 0.0);
    assert!((ease_out_cubic(0.5) - 0.875).abs() < 1e-6);
    assert_eq!(ease_out_cubic(1.0), 1.0);
    assert_eq!(ease_out_cubic(2.0), 1.0);

    let t0 = Instant::now();
    let animation = SlideAnimation::new(-450.0, 0.0, t0);
    assert_eq!(SLIDE_DURATION, Duration::from_millis(120));
    assert_eq!(animation.sample(t0), -450.0);
    assert!((animation.sample(t0 + SLIDE_DURATION / 2) - (-450.0 * 0.125)).abs() < 1e-6);
    assert_eq!(animation.sample(t0 + SLIDE_DURATION), 0.0);
    assert!(!animation.is_done(t0 + Duration::from_millis(119)));
    assert!(animation.is_done(t0 + SLIDE_DURATION));

    let reversed = animation.reversed(t0 + SLIDE_DURATION / 2, -500.0);
    assert!((reversed.start_y - (-56.25)).abs() < 1e-6);
    assert_eq!(reversed.sample(t0 + SLIDE_DURATION / 2), -56.25);
    assert_eq!(
        reversed.sample(t0 + SLIDE_DURATION / 2 + SLIDE_DURATION),
        -500.0
    );
}

#[test]
fn quick_paths_are_isolated_under_quick_terminal_dir() {
    let base = Path::new("/tmp/navix-data-test");
    let paths = quick_paths_from_data_local(base);
    assert_eq!(paths.root, base.join("quick_terminal"));
    assert_eq!(paths.session, paths.root.join("session.yaml"));
    assert_eq!(paths.history_dir, paths.root.join("session_history"));
    assert_eq!(paths.geometry, paths.root.join("geometry.yaml"));
    assert_eq!(paths.socket, paths.root.join("helper.sock"));
    assert_eq!(paths.lock, paths.root.join("helper.lock"));
    assert_eq!(paths.log, paths.root.join("quick_terminal.log"));
    assert_ne!(paths.session, base.join("session.yaml"));

    let temp = tempfile::tempdir().unwrap();
    let paths = QuickPaths::from_data_local(temp.path());
    paths.ensure_root().unwrap();
    fs::write(&paths.session, "test").unwrap();
    assert!(paths.session.exists());
    paths.remove_all().unwrap();
    assert!(!paths.root.exists());
    paths.remove_all().unwrap();
}
