use crate::gui::{
    Context,
    handlers::Action,
    render::{Engine, operators::MenuOperator},
    widgets::{
        MENU_SECTION_HEADER_HEIGHT, MENU_SHORTCUT_HEIGHT, MENU_SHORTCUTS_BODY_PADDING,
        MenuCacheKey, MenuItem,
    },
};

/// Handles the searchable keyboard-shortcuts / command palette modal.
pub struct ShortcutsHandler;

impl ShortcutsHandler {
    /// Toggles the keyboard-shortcuts modal, populating it from the active keymap.
    pub(crate) fn open_or_toggle(ctx: &Context, engine: &mut Engine) -> bool {
        if !ctx.profile.allows_shortcuts_dialog() {
            return false;
        }
        let already_open = {
            let menu = &engine.renderer.menu.pipeline.bindings.menu;
            menu.is_visible && menu.cache_key == MenuCacheKey::Shortcuts
        };
        if already_open {
            engine.escape(ctx);
            return true;
        }

        let mut shortcuts = ctx.config.keymap.shortcuts();
        shortcuts
            .sort_by_key(|(action, _)| (action.category_rank(), action.label().to_lowercase()));
        let entries: Vec<(Action, String, String, String)> = shortcuts
            .into_iter()
            .filter(|(action, _)| !matches!(action, Action::KeyboardShortcuts | Action::Escape))
            .map(|(action, keys)| (action, action.category().to_string(), action.label(), keys))
            .collect();
        engine.shortcuts.entries = entries;
        engine.shortcuts.selected = 0;
        engine.shortcuts.input.clear();
        Self::refresh_menu(ctx, engine, false);
        true
    }

    /// Moves the keyboard selection by `delta` (`+1` down, `-1` up), wrapping
    /// around, and keeps the selected row scrolled into view.
    pub(crate) fn move_selection(ctx: &Context, engine: &mut Engine, delta: isize) {
        let len = engine.shortcuts.filtered_actions.len();
        if len == 0 {
            return;
        }
        let next = (engine.shortcuts.selected as isize + delta).rem_euclid(len as isize) as usize;
        engine.shortcuts.selected = next;
        Self::refresh_menu(ctx, engine, true);
    }

    /// Returns the currently highlighted action, if any.
    pub(crate) fn selected_action(engine: &Engine) -> Option<Action> {
        engine
            .shortcuts
            .filtered_actions
            .get(engine.shortcuts.selected)
            .copied()
    }

    /// Rebuilds the shortcuts command palette from `engine.shortcuts` and the
    /// current filter query using fuzzy matching and keycap badges.
    pub(crate) fn refresh_menu(ctx: &Context, engine: &mut Engine, preserve_scroll: bool) {
        let query = engine.shortcuts.input.text().trim().to_lowercase();
        let total = engine.shortcuts.entries.len();

        let matched_entries: Vec<&(Action, String, String, String)> = engine
            .shortcuts
            .entries
            .iter()
            .filter(|(_, category, label, keys)| {
                if query.is_empty() {
                    return true;
                }
                fuzzy_contains(&label.to_lowercase(), &query)
                    || fuzzy_contains(&keys.to_lowercase(), &query)
                    || fuzzy_contains(&category.to_lowercase(), &query)
            })
            .collect();

        let matched = matched_entries.len();
        engine.shortcuts.filtered_actions = matched_entries.iter().map(|e| e.0).collect();
        if matched == 0 || engine.shortcuts.selected >= matched {
            engine.shortcuts.selected = 0;
        }
        let selected_idx = engine.shortcuts.selected;

        let badge = if query.is_empty() {
            format!("{total} commands")
        } else if matched == 0 {
            "0 matches".to_owned()
        } else {
            format!("{matched} of {total}")
        };

        let mut selected_row_top = 0.0f32;
        let items: Vec<MenuItem> = {
            let mut items = Vec::with_capacity(matched + 16);
            items.push(MenuItem::SearchInput {
                query: engine.shortcuts.input.text().to_owned(),
                cursor: engine.shortcuts.input.cursor(),
                selection: engine.shortcuts.input.selection(),
                placeholder: "Search commands, categories, or shortcuts…".to_string(),
                badge,
                case_sensitive: None,
            });

            let mut current_group = String::new();
            let mut rendered = 0usize;
            let mut y_acc = MENU_SHORTCUTS_BODY_PADDING;
            for (action, category, label, keys) in matched_entries {
                if *category != current_group {
                    items.push(MenuItem::SectionHeader {
                        text: category.to_uppercase(),
                    });
                    y_acc += MENU_SECTION_HEADER_HEIGHT;
                    current_group = category.clone();
                }
                let is_selected = rendered == selected_idx;
                if is_selected {
                    selected_row_top = y_acc;
                }
                items.push(MenuItem::Shortcut {
                    action: *action,
                    label: label.clone(),
                    keys: keys.clone(),
                    selected: is_selected,
                });
                y_acc += MENU_SHORTCUT_HEIGHT;
                rendered += 1;
            }
            if rendered == 0 {
                items.push(MenuItem::SectionHeader {
                    text: "No matching commands — try another search term".to_string(),
                });
            }
            items.push(MenuItem::ShortcutsFooter {
                mode: ctx.config.keymap.mode_summary(),
            });
            items
        };

        engine.search_cursor_epoch = std::time::Instant::now();
        let width = 580.0_f32.min(ctx.screen.logical_width() - 48.0).max(340.0);
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        let was_open = menu.is_visible && menu.cache_key == MenuCacheKey::Shortcuts;
        let prev_y = menu.y;
        let prev_scroll = menu.scroll;
        menu.set_items(MenuCacheKey::Shortcuts, items)
            .set_width(width);
        let x = (ctx.screen.logical_width() - width) * 0.5;
        let y = if was_open {
            prev_y
        } else {
            let max_h = (ctx.screen.logical_height() * 0.74)
                .clamp(240.0, 620.0)
                .min((ctx.screen.logical_height() - 32.0).max(160.0));
            let vis_h = menu.height().min(max_h);
            ((ctx.screen.logical_height() - vis_h) * 0.42).max(48.0)
        };
        menu.cursor_visible = true;
        menu.show(ctx, x, y);
        if preserve_scroll {
            let viewport_h =
                (menu.visible_height - menu.pinned_top_height() - menu.pinned_bottom_height())
                    .max(MENU_SHORTCUT_HEIGHT);
            let mut scroll = prev_scroll.clamp(0.0, menu.max_scroll());
            if selected_row_top < scroll {
                scroll = selected_row_top.saturating_sub_f32(MENU_SHORTCUTS_BODY_PADDING);
            } else if selected_row_top + MENU_SHORTCUT_HEIGHT > scroll + viewport_h {
                scroll = (selected_row_top + MENU_SHORTCUT_HEIGHT - viewport_h
                    + MENU_SHORTCUTS_BODY_PADDING)
                    .min(menu.max_scroll());
            }
            menu.scroll = scroll.clamp(0.0, menu.max_scroll());
        }
        engine.menu_render(ctx);
        ctx.window.request_redraw();
    }
}

trait SaturatingSubF32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32;
}

impl SaturatingSubF32 for f32 {
    #[inline]
    fn saturating_sub_f32(self, rhs: f32) -> f32 {
        (self - rhs).max(0.0)
    }
}

/// Returns `true` when `haystack` contains `needle` either as a substring or
/// as an ordered fuzzy subsequence (case-insensitive; inputs already lowercase).
fn fuzzy_contains(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.contains(needle) {
        return true;
    }
    let mut chars = needle.chars();
    let mut target = match chars.next() {
        Some(c) => c,
        None => return true,
    };
    for h in haystack.chars() {
        if h == target {
            match chars.next() {
                Some(next) => target = next,
                None => return true,
            }
        }
    }
    false
}
