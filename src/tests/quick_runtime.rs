use std::time::{Duration, Instant};

use winit::keyboard::{KeyCode, ModifiersState};

use crate::{
    manifest::{
        Config, KeyBinding, QuickTerminalPosition, QuickTerminalScreen, QuickTerminalTabPosition,
    },
    quick_terminal::{
        animation::SLIDE_DURATION,
        geometry::{NormalizedSize, QuickResizeHandle, RectF64, WidthEdge, load_geometry},
        runtime::{
            HideReason, ResizeSession, RuntimeSettings, VisibilityModel, VisibilityState,
            absolute_pointer_logical,
        },
    },
};

fn work() -> RectF64 {
    RectF64 {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 800.0,
    }
}

#[test]
fn visibility_show_tick_hide_and_toggle_reversal() {
    let t0 = Instant::now();
    let geometry = NormalizedSize {
        width: 1.0,
        height: 0.45,
    };
    let min = (100.0, 70.0);
    let mut model = VisibilityModel::new();
    model.animation_enabled = true;

    let rect = model.begin_show(t0, work(), geometry, QuickTerminalPosition::Top, min, true);
    assert_eq!(rect.y, 0.0);
    assert_eq!(rect.height, 360.0);
    assert_eq!(model.state, VisibilityState::Showing);
    assert_eq!(model.current_y(t0), -360.0);

    let mid = t0 + SLIDE_DURATION / 2;
    let y_mid = model.current_y(mid);
    assert!(y_mid < 0.0 && y_mid > -360.0);

    // Toggling during the show animation reverses from the current Y.
    let reversed_target =
        model.toggle(mid, work(), geometry, QuickTerminalPosition::Top, min, true);
    assert_eq!(reversed_target, VisibilityState::Hiding);
    let animation = model.animation.expect("reverse animation");
    assert!((animation.start_y - y_mid).abs() < 1e-6);
    assert_eq!(animation.target_y, -360.0);

    let reversed_hide_mid = mid + SLIDE_DURATION / 3;
    let y_before_reverse = model.current_y(reversed_hide_mid);
    assert_eq!(
        model.toggle(
            reversed_hide_mid,
            work(),
            geometry,
            QuickTerminalPosition::Top,
            min,
            true
        ),
        VisibilityState::Showing
    );
    let animation = model.animation.expect("reshow animation");
    assert!((animation.start_y - y_before_reverse).abs() < 1e-6);
    assert_eq!(animation.target_y, model.target_rect.y);

    let done = reversed_hide_mid + SLIDE_DURATION;
    model.tick(done);
    assert_eq!(model.state, VisibilityState::Visible);
    assert!((model.current_y(done) - 0.0).abs() < 1e-6);

    model.begin_hide(done, true);
    assert_eq!(model.state, VisibilityState::Hiding);
    assert_eq!(model.current_y(done), 0.0);
    assert_eq!(model.current_y(done + SLIDE_DURATION), -360.0);
    model.tick(done + SLIDE_DURATION);
    assert_eq!(model.state, VisibilityState::Hidden);
}

#[test]
fn visibility_instant_and_focus_loss_guard() {
    let t0 = Instant::now();
    let geometry = NormalizedSize::default();
    let min = (100.0, 70.0);
    let mut model = VisibilityModel::new();
    model.animation_enabled = true;

    model.begin_show(
        t0,
        work(),
        geometry,
        QuickTerminalPosition::Bottom,
        min,
        false,
    );
    assert_eq!(model.state, VisibilityState::Visible);
    assert_eq!(model.target_rect.y, 800.0 - 360.0);

    // Focus loss during the programmatic focus guard is ignored.
    assert!(!model.on_focus_lost(t0 + Duration::from_millis(50)));
    assert_eq!(model.state, VisibilityState::Visible);

    // After the guard expires, focus loss starts hiding and must not restore
    // focus back to the app that was active before the Quick overlay.
    assert!(model.on_focus_lost(t0 + Duration::from_millis(300)));
    assert_eq!(model.state, VisibilityState::Hiding);
    assert_eq!(model.hide_reason, Some(HideReason::FocusLoss));
    assert!(!model.should_restore_focus(model.hide_reason));
    assert_eq!(model.current_y(t0 + Duration::from_millis(300)), 440.0);
    model.tick(t0 + Duration::from_millis(300) + SLIDE_DURATION);
    assert_eq!(model.state, VisibilityState::Hidden);
    assert_eq!(model.take_hide_reason(), Some(HideReason::FocusLoss));

    // Explicit user hide restores previous focus.
    model.begin_show(
        t0 + Duration::from_secs(1),
        work(),
        geometry,
        QuickTerminalPosition::Top,
        min,
        false,
    );
    assert_eq!(model.state, VisibilityState::Visible);
    model.begin_hide(t0 + Duration::from_secs(1), false);
    assert_eq!(model.state, VisibilityState::Hidden);
    assert_eq!(model.hide_reason, Some(HideReason::User));
    assert!(model.should_restore_focus(model.hide_reason));
}

#[test]
fn instant_focus_loss_without_animation_transitions_to_hidden() {
    let t0 = Instant::now();
    let geometry = NormalizedSize::default();
    let min = (100.0, 70.0);
    let mut model = VisibilityModel::new();
    model.animation_enabled = false;

    model.begin_show(t0, work(), geometry, QuickTerminalPosition::Top, min, false);
    model.on_focus_gained();
    assert_eq!(model.state, VisibilityState::Visible);

    assert!(model.on_focus_lost(t0 + Duration::from_millis(100)));
    assert_eq!(model.state, VisibilityState::Hidden);
    assert_eq!(model.hide_reason, Some(HideReason::FocusLoss));
    assert!(!model.should_restore_focus(model.hide_reason));
    assert!(!model.tick(t0 + Duration::from_millis(100)));
}

#[test]
fn focus_loss_is_deferred_during_showing_and_guard_then_applied() {
    let t0 = Instant::now();
    let geometry = NormalizedSize::default();
    let min = (100.0, 70.0);
    let mut model = VisibilityModel::new();
    model.animation_enabled = true;

    model.begin_show(t0, work(), geometry, QuickTerminalPosition::Top, min, true);
    assert_eq!(model.state, VisibilityState::Showing);
    assert!(!model.on_focus_lost(t0 + Duration::from_millis(20)));
    assert!(model.pending_focus_loss);
    model.tick(t0 + SLIDE_DURATION);
    assert_eq!(model.state, VisibilityState::Visible);
    assert!(model.pending_focus_loss);
    model.tick(t0 + Duration::from_millis(300));
    assert_eq!(model.state, VisibilityState::Hiding);
    assert_eq!(model.hide_reason, Some(HideReason::FocusLoss));
    model.tick(t0 + Duration::from_millis(500));
    assert_eq!(model.state, VisibilityState::Hidden);

    // Focus loss during the post-show guard is remembered until expiry.
    let t1 = t0 + Duration::from_secs(2);
    model.animation_enabled = true;
    model.begin_show(t1, work(), geometry, QuickTerminalPosition::Top, min, false);
    assert_eq!(model.state, VisibilityState::Visible);
    assert!(!model.on_focus_lost(t1 + Duration::from_millis(50)));
    assert!(model.pending_focus_loss);
    model.tick(t1 + Duration::from_millis(100));
    assert_eq!(model.state, VisibilityState::Visible);
    model.tick(t1 + Duration::from_millis(300));
    assert_eq!(model.state, VisibilityState::Hiding);
    assert_eq!(model.hide_reason, Some(HideReason::FocusLoss));

    // Regaining focus before the guard expires cancels the deferred hide.
    let t2 = t1 + Duration::from_secs(2);
    model.begin_show(t2, work(), geometry, QuickTerminalPosition::Top, min, false);
    assert!(!model.on_focus_lost(t2 + Duration::from_millis(50)));
    model.on_focus_gained();
    model.tick(t2 + Duration::from_millis(500));
    assert_eq!(model.state, VisibilityState::Visible);
    assert!(!model.pending_focus_loss);
}

#[test]
fn show_is_idempotent_while_visible_or_showing() {
    let t0 = Instant::now();
    let geometry = NormalizedSize::default();
    let min = (100.0, 70.0);
    let mut model = VisibilityModel::new();
    model.animation_enabled = true;
    let first = model.begin_show(t0, work(), geometry, QuickTerminalPosition::Top, min, true);
    let second = model.begin_show(
        t0 + Duration::from_millis(20),
        work(),
        geometry,
        QuickTerminalPosition::Bottom,
        min,
        true,
    );
    assert_eq!(first, second);
    assert_eq!(first.y, 0.0);
    assert_eq!(model.state, VisibilityState::Showing);
}

#[test]
fn resize_session_updates_symmetric_geometry_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quick_terminal").join("geometry.yaml");
    let start = NormalizedSize {
        width: 0.6,
        height: 0.45,
    };
    let mut session = ResizeSession::new(
        path.clone(),
        QuickResizeHandle {
            width_edge: Some(WidthEdge::Left),
            height: true,
        },
        start,
        work(),
        QuickTerminalPosition::Top,
        (100.0, 70.0),
        (200.0, 360.0),
    );
    // Dragging the left edge left by 50 logical px moves that edge to the
    // pointer (x=150) while the right edge symmetrically mirrors the change.
    let (size, rect) = session.update((150.0, 380.0));
    assert!((size.width - 0.7).abs() < 1e-9);
    assert!((size.height - 0.475).abs() < 1e-9);
    assert_eq!(rect.x, 150.0);
    assert_eq!(rect.x + rect.width / 2.0, 500.0);
    assert_eq!(rect.y, 0.0);
    session.finish(size).unwrap();
    assert_eq!(load_geometry(&path), size);
    assert_eq!(NormalizedSize::default().width, 1.0);
    assert_eq!(
        absolute_pointer_logical((100.0, 50.0), (20.0, 30.0), 2.0),
        (60.0, 40.0)
    );
}

#[test]
fn runtime_settings_reflect_config_and_disable() {
    let mut config = Config::default();
    config.quick_terminal.enabled = true;
    config.quick_terminal.position = QuickTerminalPosition::Bottom;
    config.quick_terminal.tab_position = QuickTerminalTabPosition::Left;
    config.quick_terminal.screen = QuickTerminalScreen::Primary;
    config.quick_terminal.animation = false;
    config.quick_terminal.hide_on_focus_loss = false;
    config.quick_terminal.shortcut = KeyBinding {
        key: KeyCode::F12,
        modifiers: ModifiersState::META | ModifiersState::SHIFT,
    };
    let expected = RuntimeSettings {
        enabled: true,
        shortcut: KeyBinding {
            key: KeyCode::F12,
            modifiers: ModifiersState::META | ModifiersState::SHIFT,
        },
        position: QuickTerminalPosition::Bottom,
        tab_position: QuickTerminalTabPosition::Left,
        screen: QuickTerminalScreen::Primary,
        animation: false,
        hide_on_focus_loss: false,
    };
    assert_eq!(RuntimeSettings::from_config(&config), expected);

    let mut model = VisibilityModel::new();
    assert!(!model.apply_config(&config));
    assert_eq!(model.settings, expected);
    assert!(!model.animation_enabled);

    config.quick_terminal.enabled = false;
    assert!(model.apply_config(&config));
    assert!(!model.settings.enabled);
}

#[test]
fn disabling_focus_loss_hide_keeps_visible_and_cancels_pending_hide() {
    let t0 = Instant::now();
    let geometry = NormalizedSize::default();
    let min = (100.0, 70.0);
    let mut config = Config::default();
    config.quick_terminal.enabled = true;
    config.quick_terminal.animation = false;
    config.quick_terminal.hide_on_focus_loss = false;

    let mut model = VisibilityModel::new();
    let _ = model.apply_config(&config);
    model.begin_show(t0, work(), geometry, QuickTerminalPosition::Top, min, false);
    model.on_focus_gained();
    assert!(!model.on_focus_lost(t0 + Duration::from_secs(1)));
    assert_eq!(model.state, VisibilityState::Visible);
    assert!(!model.pending_focus_loss);
    // Manual toggle still hides when requested.
    assert_eq!(
        model.toggle(
            t0 + Duration::from_secs(2),
            work(),
            geometry,
            QuickTerminalPosition::Top,
            min,
            false
        ),
        VisibilityState::Hidden
    );

    // Reloading from hide-on-focus-loss=true to false cancels a pending hide.
    let mut config = Config::default();
    config.quick_terminal.enabled = true;
    config.quick_terminal.animation = true;
    let mut model = VisibilityModel::new();
    let _ = model.apply_config(&config);
    model.begin_show(t0, work(), geometry, QuickTerminalPosition::Top, min, true);
    model.on_focus_lost(t0 + Duration::from_millis(20));
    assert!(model.pending_focus_loss);
    config.quick_terminal.hide_on_focus_loss = false;
    let _ = model.apply_config(&config);
    model.tick(t0 + Duration::from_secs(1));
    assert_eq!(model.state, VisibilityState::Visible);
    assert!(!model.pending_focus_loss);
}
