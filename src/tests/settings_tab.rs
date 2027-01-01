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
        is_linux: false,
        restarting_linux: false,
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
        is_linux: false,
        restarting_linux: false,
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

#[test]
fn test_left_tab_bar_categories_and_vertical_layout() {
    use crate::{
        gui::widgets::{
            SIDEBAR_CATEGORY_HEIGHT, SIDEBAR_OTHER_CATEGORY_HEIGHT, SIDEBAR_TAB_HEIGHT,
            TabBarBounds,
        },
        manifest::TabBarPosition,
    };

    let make_tab = |id: u64, pinned: bool| Tab {
        id,
        title: format!("tab-{id}"),
        pinned,
        custom_title: false,
        last_shell_title_key: (0, 0),
        last_panes_title_gen_sum: 0,
        last_bell_gen_sum: 0,
        has_bell: false,
        is_settings: false,
        is_linux: false,
        restarting_linux: false,
        history_loading: None,
        visual_offset_x: 0.0,
    };

    let mut bar = TabBar::new();
    bar.position = TabBarPosition::Left;
    bar.tabs.push(make_tab(1, false));
    bar.tabs.push(make_tab(2, false));
    bar.relayout(TabBarBounds {
        x: 0.0,
        y: 40.0,
        width: 220.0,
        height: 400.0,
    });

    // No pinned tabs -> no categorization.
    assert!(!bar.has_categories());
    assert_eq!(bar.other_header_local_y(), None);
    assert_eq!(bar.tab_start_local(0), 0.0);
    assert_eq!(bar.tab_start_local(1), SIDEBAR_TAB_HEIGHT);

    // Pin tab 1 -> "PINNED" and "OTHER TABS" categories appear, equal heights.
    assert!(bar.toggle_pin(1));
    bar.relayout(TabBarBounds {
        x: 0.0,
        y: 40.0,
        width: 220.0,
        height: 400.0,
    });
    assert!(bar.has_categories());
    assert_eq!(bar.tab_extent_at(0), SIDEBAR_TAB_HEIGHT);
    assert_eq!(bar.tab_extent_at(1), SIDEBAR_TAB_HEIGHT);
    assert_eq!(bar.tab_start_local(0), SIDEBAR_CATEGORY_HEIGHT);
    assert_eq!(
        bar.other_header_local_y(),
        Some(SIDEBAR_CATEGORY_HEIGHT + SIDEBAR_TAB_HEIGHT)
    );
    assert_eq!(
        bar.tab_start_local(1),
        SIDEBAR_CATEGORY_HEIGHT + SIDEBAR_TAB_HEIGHT + SIDEBAR_OTHER_CATEGORY_HEIGHT
    );

    // Right sidebar uses the exact same vertical layout & categories.
    bar.position = TabBarPosition::Right;
    assert!(bar.is_vertical());
    assert!(bar.has_categories());

    // Bottom bar uses horizontal layout without categories.
    bar.position = TabBarPosition::Bottom;
    assert!(!bar.is_vertical());
    assert!(!bar.has_categories());
}
