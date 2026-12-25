use crate::gui::{
    Context,
    render::{Engine, operators::MenuOperator},
    widgets::{MenuCacheKey, MenuItem},
};

/// Handles the searchable keyboard-shortcuts browser modal.
pub struct ShortcutsHandler;

impl ShortcutsHandler {
    /// Toggles the keyboard-shortcuts modal, populating it from the active keymap.
    pub(crate) fn open_or_toggle(ctx: &Context, engine: &mut Engine) -> bool {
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
        let entries: Vec<(String, String, String)> = shortcuts
            .into_iter()
            .map(|(action, keys)| (action.category().to_string(), action.label(), keys))
            .collect();
        engine.shortcuts.entries = entries;
        engine.shortcuts.input.clear();
        Self::refresh_menu(ctx, engine);
        true
    }

    /// Rebuilds the shortcuts browser menu from `engine.shortcuts` and the
    /// current filter query using fuzzy matching and keycap badges.
    pub(crate) fn refresh_menu(ctx: &Context, engine: &mut Engine) {
        let query = engine.shortcuts.input.text().trim().to_lowercase();
        let total = engine.shortcuts.entries.len();

        let matched_entries: Vec<&(String, String, String)> = engine
            .shortcuts
            .entries
            .iter()
            .filter(|(category, label, keys)| {
                if query.is_empty() {
                    return true;
                }
                fuzzy_contains(&label.to_lowercase(), &query)
                    || fuzzy_contains(&keys.to_lowercase(), &query)
                    || fuzzy_contains(&category.to_lowercase(), &query)
            })
            .collect();

        let matched = matched_entries.len();
        let badge = if query.is_empty() {
            format!("{total} shortcuts")
        } else if matched == 0 {
            "0 matches".to_owned()
        } else {
            format!("{matched} of {total}")
        };

        let items: Vec<MenuItem> = {
            let mut items = Vec::with_capacity(matched + 16);
            items.push(MenuItem::SearchInput {
                query: engine.shortcuts.input.text().to_owned(),
                cursor: engine.shortcuts.input.cursor(),
                selection: engine.shortcuts.input.selection(),
                placeholder: "Search shortcuts, categories, or keys…".to_string(),
                badge,
                case_sensitive: None,
            });

            let mut current_group = String::new();
            let mut rendered = 0usize;
            for (category, label, keys) in matched_entries {
                if *category != current_group {
                    items.push(MenuItem::SectionHeader {
                        text: category.to_uppercase(),
                    });
                    current_group = category.clone();
                }
                items.push(MenuItem::Shortcut {
                    label: label.clone(),
                    keys: keys.clone(),
                });
                rendered += 1;
            }
            if rendered == 0 {
                items.push(MenuItem::SectionHeader {
                    text: "No matching shortcuts — try another search term".to_string(),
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
        engine.menu_render(ctx);
        ctx.window.request_redraw();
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
