use navix_macros::ConfigMeta;
use serde::Deserialize;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::manifest::KeyBinding;

/// Quick Terminal (Quake-style global overlay terminal) settings.
#[derive(Deserialize, Debug, ConfigMeta)]
#[serde(default)]
pub struct QuickTerminal {
    #[config(
        display_name = "Enabled",
        description = "Enable Quick Terminal and its background helper"
    )]
    pub enabled: bool,
    #[config(
        display_name = "Shortcut",
        description = "Global shortcut to show/hide Quick Terminal"
    )]
    pub shortcut: KeyBinding,
    #[config(
        display_name = "Position",
        description = "Anchor Quick Terminal to the top or bottom of the display"
    )]
    pub position: QuickTerminalPosition,
    #[config(
        display_name = "Tab bar position",
        description = "Quick Terminal tab bar placement (none, auto, inherit, top, bottom, left, right)"
    )]
    pub tab_position: QuickTerminalTabPosition,
    #[config(
        display_name = "Screen",
        description = "Display selection: pointer/mouse display (falls back to primary) or primary"
    )]
    pub screen: QuickTerminalScreen,
    #[config(
        display_name = "Animation",
        description = "Animate Quick Terminal sliding from/to its anchored edge"
    )]
    pub animation: bool,
    #[config(
        display_name = "Hide on focus loss",
        description = "Hide Quick Terminal when it loses focus (disable to keep it visible during system authentication prompts or other focus changes)"
    )]
    pub hide_on_focus_loss: bool,
}

impl Default for QuickTerminal {
    fn default() -> Self {
        Self {
            enabled: false,
            shortcut: KeyBinding {
                modifiers: ModifiersState::empty(),
                key: KeyCode::F12,
            },
            position: QuickTerminalPosition::Top,
            tab_position: QuickTerminalTabPosition::Auto,
            screen: QuickTerminalScreen::Mouse,
            animation: true,
            hide_on_focus_loss: true,
        }
    }
}

/// Which screen edge Quick Terminal attaches to.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum QuickTerminalPosition {
    #[default]
    Top,
    Bottom,
}

/// Quick Terminal tab bar placement.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum QuickTerminalTabPosition {
    None,
    #[default]
    Auto,
    Inherit,
    Top,
    Bottom,
    Left,
    Right,
}

/// Display selection for Quick Terminal.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, ConfigMeta)]
#[serde(rename_all = "lowercase")]
pub enum QuickTerminalScreen {
    #[default]
    Mouse,
    Primary,
}
