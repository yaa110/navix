use crate::gui::widgets::{Tab, TabBar};

#[test]
fn test_find_settings_returns_singleton_id() {
    let mut bar = TabBar::new();
    bar.tabs.push(Tab {
        id: 7,
        title: "Settings".to_owned(),
        pinned: false,
        custom_title: false,
        last_shell_title_key: (0, 0),
        last_panes_title_gen_sum: 0,
        last_bell_gen_sum: 0,
        has_bell: false,
        is_settings: true,
        history_loading: None,
        visual_offset_x: 0.0,
    });
    bar.tabs.push(Tab {
        id: 9,
        title: "shell".to_owned(),
        pinned: false,
        custom_title: false,
        last_shell_title_key: (0, 0),
        last_panes_title_gen_sum: 0,
        last_bell_gen_sum: 0,
        has_bell: false,
        is_settings: false,
        history_loading: None,
        visual_offset_x: 0.0,
    });
    assert_eq!(bar.find_settings(), Some(7));
}

#[test]
fn test_find_settings_none_when_absent() {
    let bar = TabBar::new();
    assert_eq!(bar.find_settings(), None);
}
