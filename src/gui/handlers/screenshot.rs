use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use directories::UserDirs;
use tracing::error;

use crate::gui::{
    Context,
    render::{Engine, operators::MenuOperator},
    widgets::{
        CAPTURE_DIALOG_WIDTH, DialogButton, FLOATING_PANE_TOP_BAR_HEIGHT, MENU_PADDING, MENU_WIDTH,
        MenuCacheKey, MenuItem, PaneState,
    },
};

/// Which region a pending screenshot should capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureScope {
    Pane,
    Tab,
}

/// A screenshot queued for the next rendered frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingScreenshot {
    pub path: PathBuf,
    pub scope: CaptureScope,
}

/// Coordinates the screenshot scope dialog and capture requests.
pub struct ScreenshotHandler;

impl ScreenshotHandler {
    /// Starts a screenshot. Multi-pane tabs ask whether to capture the active
    /// pane or the whole tab; single-pane/zoomed tabs capture immediately.
    pub(crate) fn request_capture(ctx: &mut Context, engine: &mut Engine) -> bool {
        if active_pane_count(engine) <= 1 {
            return Self::start_capture(ctx, engine, CaptureScope::Tab);
        }
        Self::open_dialog(ctx, engine)
    }

    /// Handles a click on one of the capture dialog's buttons.
    pub(crate) fn dialog_button(
        ctx: &mut Context,
        engine: &mut Engine,
        button: DialogButton,
    ) -> bool {
        match button {
            DialogButton::CapturePane => Self::start_capture(ctx, engine, CaptureScope::Pane),
            DialogButton::CaptureTab => Self::start_capture(ctx, engine, CaptureScope::Tab),
            _ => false,
        }
    }

    fn open_dialog(ctx: &mut Context, engine: &mut Engine) -> bool {
        if engine.toast.is_some() {
            engine.hide_toast(ctx);
        }
        let max_width = (ctx.screen.logical_width() - 2.0 * MENU_PADDING).max(MENU_WIDTH);
        let width = CAPTURE_DIALOG_WIDTH.min(max_width).max(MENU_WIDTH);
        let menu = &mut engine.renderer.menu.pipeline.bindings.menu;
        menu.set_items(
            MenuCacheKey::CaptureDialog,
            MenuItem::capture_dialog_items(),
        );
        menu.set_width(width);
        let menu_h = menu.height();
        let x = ((ctx.screen.logical_width() - width) * 0.5).max(MENU_PADDING);
        let y = ((ctx.screen.logical_height() - menu_h) * 0.5).max(MENU_PADDING);
        menu.show(ctx, x, y);
        engine.menu_render(ctx);
        ctx.window.request_redraw();
        true
    }

    fn start_capture(ctx: &mut Context, engine: &mut Engine, scope: CaptureScope) -> bool {
        let Some(path) = next_screenshot_path() else {
            return false;
        };
        if engine.toast.is_some() {
            engine.hide_toast(ctx);
        }
        engine.renderer.menu.pipeline.bindings.menu.hide();
        engine.renderer.render_menu(ctx, &engine.queue);
        engine.pending_screenshot = Some(PendingScreenshot { path, scope });
        ctx.window.request_redraw();
        true
    }
}

/// Number of visible panes in the active tab, counting the floating pane as a
/// regular pane.
fn active_pane_count(engine: &Engine) -> usize {
    let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
    let tiled = tab_bar
        .panes
        .get(&tab_bar.state.selected)
        .map_or(0, |pane_state| {
            if pane_state.zoomed.is_some() {
                1
            } else {
                pane_state.total_panes()
            }
        });
    let floating = engine
        .renderer
        .floating_pane
        .pipeline
        .bindings
        .floating_pane
        .is_visible;
    visible_pane_count(tiled, floating)
}

fn visible_pane_count(tiled: usize, floating_visible: bool) -> usize {
    tiled + usize::from(floating_visible)
}

/// Logical crop rectangle `(x, y, w, h)` for the requested capture scope.
pub(crate) fn capture_rect(
    ctx: &Context,
    engine: &Engine,
    scope: CaptureScope,
) -> Option<[f32; 4]> {
    let rect = match scope {
        CaptureScope::Tab => {
            let decorations = ctx.config.window.decorations_state();
            let tab_position = ctx.config.tab.position;
            let left = PaneState::left(decorations.toolbar, tab_position);
            let right = PaneState::right_inset(decorations.toolbar, tab_position);
            let top = PaneState::top(
                decorations.toolbar,
                decorations.custom_buttons,
                tab_position,
            );
            let bottom = PaneState::bottom_inset(decorations.toolbar, tab_position);
            [
                left,
                top,
                (ctx.screen.logical_width() - left - right).max(0.0),
                (ctx.screen.logical_height() - top - bottom).max(0.0),
            ]
        },
        CaptureScope::Pane => {
            let floating = &engine
                .renderer
                .floating_pane
                .pipeline
                .bindings
                .floating_pane;
            if floating.is_visible {
                let padding = ctx.config.pane.padding;
                let body_h = (floating.height - FLOATING_PANE_TOP_BAR_HEIGHT).max(0.0);
                inner_content_rect(
                    [
                        floating.x,
                        floating.y + FLOATING_PANE_TOP_BAR_HEIGHT,
                        floating.width,
                        body_h,
                    ],
                    padding,
                )?
            } else {
                let tab_bar = &engine.renderer.chrome.pipeline.bindings.tab_bar;
                let pane_state = tab_bar.panes.get(&tab_bar.state.selected)?;
                let stack = pane_state.stacks.get(&pane_state.focused)?;
                let content = pane_state
                    .stack_content_rect(pane_state.focused)
                    .unwrap_or(stack.bounds);
                inner_content_rect(
                    [content.x, content.y, content.w, content.h],
                    pane_state.padding(),
                )?
            }
        },
    };
    (rect[2] > 0.0 && rect[3] > 0.0).then_some(rect)
}

fn inner_content_rect(bounds: [f32; 4], padding: f32) -> Option<[f32; 4]> {
    let width = bounds[2] - padding * 2.0;
    let height = bounds[3] - padding * 2.0;
    (width > 0.0 && height > 0.0).then_some([
        bounds[0] + padding,
        bounds[1] + padding,
        width,
        height,
    ])
}

fn next_screenshot_path() -> Option<PathBuf> {
    let dir = UserDirs::new()
        .and_then(|dirs| dirs.desktop_dir().map(Path::to_path_buf))
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join("Desktop"))
        })
        .unwrap_or_else(env::temp_dir);
    if let Err(err) = fs::create_dir_all(&dir) {
        error!(error = %err, path = %dir.display(), "failed to create screenshot directory");
        return None;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let stem = format!("navix-screenshot-{}-{}", ts.as_secs(), ts.subsec_nanos());
    Some(unique_screenshot_path_in(&dir, &stem))
}

fn unique_screenshot_path_in(dir: &Path, stem: &str) -> PathBuf {
    let base = dir.join(format!("{stem}.png"));
    if !base.exists() {
        return base;
    }
    for counter in 1u32..=u32::MAX {
        let candidate = dir.join(format!("{stem}-{counter}.png"));
        if !candidate.exists() {
            return candidate;
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_pane_count_counts_floating_pane_as_regular_pane() {
        assert_eq!(visible_pane_count(1, false), 1);
        assert_eq!(visible_pane_count(1, true), 2);
        assert_eq!(visible_pane_count(2, true), 3);
        assert_eq!(visible_pane_count(0, false), 0);
    }

    #[test]
    fn screenshot_paths_add_counter_instead_of_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let first = unique_screenshot_path_in(dir.path(), "navix-screenshot-test");
        assert!(first.ends_with("navix-screenshot-test.png"));
        fs::write(&first, b"existing").unwrap();
        let second = unique_screenshot_path_in(dir.path(), "navix-screenshot-test");
        assert!(second.ends_with("navix-screenshot-test-1.png"));
        fs::write(&second, b"existing").unwrap();
        let third = unique_screenshot_path_in(dir.path(), "navix-screenshot-test");
        assert!(third.ends_with("navix-screenshot-test-2.png"));
    }

    #[test]
    fn inner_content_rect_removes_padding_and_rejects_empty() {
        let rect = inner_content_rect([10.0, 20.0, 100.0, 80.0], 8.0).unwrap();
        assert_eq!(rect, [18.0, 28.0, 84.0, 64.0]);
        assert_eq!(inner_content_rect([0.0, 0.0, 10.0, 10.0], 5.0), None);
    }
}
