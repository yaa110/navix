use crate::{
    gui::{AppMode, OverflowProfile, WindowProfile, handlers::Action, widgets::MenuItem},
    manifest::{Config, QuickTerminalPosition, QuickTerminalTabPosition, TabBarPosition},
};

#[test]
fn quick_profile_disables_chrome_floating_and_shortcuts_dialog() {
    let config = Config::default();
    let main = WindowProfile::for_mode(AppMode::Main, &config);
    assert!(main.show_decorations);
    assert!(main.show_controls);
    assert!(main.show_toolbar);
    assert!(main.allows_window_drag());
    assert!(main.allows_floating_pane());
    assert!(main.allows_shortcuts_dialog());
    assert!(main.allows_action(Action::PaneOpenFloating));
    assert!(main.allows_action(Action::KeyboardShortcuts));
    assert!(!main.square_corners);
    assert_eq!(main.overflow_profile, OverflowProfile::Main);
    assert!(!main.auto_hide_on_focus_loss);

    let quick = WindowProfile::for_mode(AppMode::Quick, &config);
    assert!(!quick.show_decorations);
    assert!(!quick.show_controls);
    assert!(!quick.show_toolbar);
    assert!(!quick.allows_window_drag());
    assert!(!quick.allows_floating_pane());
    assert!(!quick.allows_shortcuts_dialog());
    assert!(!quick.allows_action(Action::PaneOpenFloating));
    assert!(!quick.allows_action(Action::KeyboardShortcuts));
    assert!(quick.allows_action(Action::TabNew(None)));
    assert!(quick.allows_action(Action::PaneSplitHorizontal(None)));
    assert!(quick.allows_action(Action::SettingsOpen));
    assert!(quick.allows_action(Action::CaptureScreenshot));
    assert!(!quick.allows_action(Action::Quit));
    assert!(!quick.allows_action(Action::WindowFullscreen));
    assert!(!quick.allows_action(Action::WindowMaximize));
    assert!(!quick.allows_action(Action::WindowMinimize));
    assert!(quick.tabs_enabled);
    assert!(main.tabs_enabled);
    assert!(quick.square_corners);
    assert_eq!(quick.overflow_profile, OverflowProfile::Quick);
    assert!(quick.auto_hide_on_focus_loss);
}

#[test]
fn set_default_terminal_is_normal_mode_only() {
    let config = Config::default();
    let main = WindowProfile::for_mode(AppMode::Main, &config);
    let quick = WindowProfile::for_mode(AppMode::Quick, &config);

    assert!(main.allows_action(Action::SetDefaultTerminal));
    assert!(!quick.allows_action(Action::SetDefaultTerminal));
}

#[test]
fn quick_profile_resolves_all_tab_bar_positions() {
    let mut config = Config::default();
    config.tab.position = TabBarPosition::Left;

    let cases = [
        (
            QuickTerminalPosition::Top,
            QuickTerminalTabPosition::Auto,
            TabBarPosition::Bottom,
            true,
        ),
        (
            QuickTerminalPosition::Bottom,
            QuickTerminalTabPosition::Auto,
            TabBarPosition::Top,
            true,
        ),
        (
            QuickTerminalPosition::Top,
            QuickTerminalTabPosition::Inherit,
            TabBarPosition::Left,
            true,
        ),
        (
            QuickTerminalPosition::Top,
            QuickTerminalTabPosition::Top,
            TabBarPosition::Top,
            true,
        ),
        (
            QuickTerminalPosition::Top,
            QuickTerminalTabPosition::Bottom,
            TabBarPosition::Bottom,
            true,
        ),
        (
            QuickTerminalPosition::Top,
            QuickTerminalTabPosition::Left,
            TabBarPosition::Left,
            true,
        ),
        (
            QuickTerminalPosition::Top,
            QuickTerminalTabPosition::Right,
            TabBarPosition::Right,
            true,
        ),
        (
            QuickTerminalPosition::Top,
            QuickTerminalTabPosition::None,
            TabBarPosition::Left,
            false,
        ),
    ];
    for (anchor, requested, expected_position, expected_visible) in cases {
        config.quick_terminal.position = anchor;
        config.quick_terminal.tab_position = requested;
        let quick = WindowProfile::for_mode(AppMode::Quick, &config);
        assert_eq!(
            quick.tab_bar_position, expected_position,
            "{anchor:?}/{requested:?}"
        );
        assert_eq!(
            quick.tab_bar_visible, expected_visible,
            "{anchor:?}/{requested:?}"
        );
        assert!(quick.tabs_enabled, "{anchor:?}/{requested:?}");
    }
}

#[test]
fn quick_overflow_menu_contains_only_three_items() {
    let items = MenuItem::quick_overflow_items();
    let actions: Vec<_> = items
        .iter()
        .map(|item| match item {
            MenuItem::Action { action, label, .. } => (*action, *label),
            other => panic!("unexpected quick overflow item: {other:?}"),
        })
        .collect();
    assert_eq!(
        actions,
        vec![
            (Action::CaptureScreenshot, "Capture Screen"),
            (Action::ConfigReload, "Reload Config"),
            (Action::SettingsOpen, "Settings"),
        ]
    );
}
