use crate::{
    gui::handlers::Action,
    manifest::{Config, QuickTerminalPosition, QuickTerminalTabPosition, TabBarPosition},
};

/// Top-level application mode. Main preserves the existing terminal window;
/// Quick is the detached global overlay window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    Main,
    Quick,
}

/// Which overflow menu policy the current window profile uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverflowProfile {
    Main,
    Quick,
}

/// Immutable per-window policy derived from the user's configuration.
///
/// Existing renderer/action/session code consumes these values instead of
/// scattering `if quick` checks through the terminal stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowProfile {
    pub mode: AppMode,
    pub show_controls: bool,
    pub show_toolbar: bool,
    pub square_corners: bool,
    pub overflow_profile: OverflowProfile,
    pub tabs_enabled: bool,
    pub tab_bar_available: bool,
    pub tab_bar_visible: bool,
    pub tab_bar_position: TabBarPosition,
    pub auto_hide_on_focus_loss: bool,
}

impl WindowProfile {
    pub fn for_mode(mode: AppMode, config: &Config) -> Self {
        Self::for_mode_with_tab_bar_visible(mode, config, true)
    }

    /// Resolves the profile while applying the runtime-only tab-bar visibility
    /// preference. The preference never affects whether the menu action is
    /// available; that is determined solely by configuration.
    pub fn for_mode_with_tab_bar_visible(
        mode: AppMode,
        config: &Config,
        user_visible: bool,
    ) -> Self {
        let mut profile = match mode {
            AppMode::Main => Self::main(config),
            AppMode::Quick => Self::quick(config),
        };
        profile.tab_bar_visible = profile.tab_bar_available && user_visible;
        profile
    }

    pub fn main(config: &Config) -> Self {
        Self {
            mode: AppMode::Main,
            show_controls: true,
            show_toolbar: config.window.toolbar,
            square_corners: false,
            overflow_profile: OverflowProfile::Main,
            tabs_enabled: config.window.toolbar,
            tab_bar_available: config.window.toolbar,
            tab_bar_visible: config.window.toolbar,
            tab_bar_position: config.tab.position,
            auto_hide_on_focus_loss: false,
        }
    }

    pub fn quick(config: &Config) -> Self {
        let (tab_bar_position, tab_bar_available) = match config.quick_terminal.tab_position {
            QuickTerminalTabPosition::None => (config.tab.position, false),
            QuickTerminalTabPosition::Auto => (
                match config.quick_terminal.position {
                    QuickTerminalPosition::Top => TabBarPosition::Bottom,
                    QuickTerminalPosition::Bottom => TabBarPosition::Top,
                },
                true,
            ),
            QuickTerminalTabPosition::Inherit => (config.tab.position, true),
            QuickTerminalTabPosition::Top => (TabBarPosition::Top, true),
            QuickTerminalTabPosition::Bottom => (TabBarPosition::Bottom, true),
            QuickTerminalTabPosition::Left => (TabBarPosition::Left, true),
            QuickTerminalTabPosition::Right => (TabBarPosition::Right, true),
        };
        Self {
            mode: AppMode::Quick,
            show_controls: false,
            show_toolbar: false,
            square_corners: true,
            overflow_profile: OverflowProfile::Quick,
            tabs_enabled: true,
            tab_bar_available,
            tab_bar_visible: tab_bar_available,
            tab_bar_position,
            auto_hide_on_focus_loss: true,
        }
    }

    /// Flips the effective tab-bar visibility only when configuration permits
    /// the tab bar. Returns false when the action is unavailable/no-op.
    pub fn toggle_tab_bar(&mut self) -> bool {
        if !self.tab_bar_available {
            return false;
        }
        self.tab_bar_visible = !self.tab_bar_visible;
        true
    }

    pub fn allows_window_drag(&self) -> bool {
        matches!(self.mode, AppMode::Main)
    }

    pub fn allows_floating_pane(&self) -> bool {
        matches!(self.mode, AppMode::Main)
    }

    pub fn allows_shortcuts_dialog(&self) -> bool {
        matches!(self.mode, AppMode::Main)
    }

    pub fn allows_action(&self, action: Action) -> bool {
        match self.mode {
            AppMode::Main => !matches!(action, Action::TabNewLinux) || cfg!(target_os = "macos"),
            AppMode::Quick => {
                // Without a tab bar there is no way to switch between tabs, so
                // do not allow shortcut-created tabs in that configuration.
                if !self.tab_bar_available && matches!(action, Action::TabNew(_)) {
                    return false;
                }
                !matches!(
                    action,
                    Action::TabNewLinux
                        | Action::PaneOpenFloating
                        | Action::KeyboardShortcuts
                        | Action::SetDefaultTerminal
                        | Action::Quit
                        | Action::WindowFullscreen
                        | Action::WindowMaximize
                        | Action::WindowMinimize
                )
            },
        }
    }
}
