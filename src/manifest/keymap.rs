use std::{collections::HashMap, mem, path::Path};

use anyhow::Result;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Deserializer, de::Error};
use strum::IntoEnumIterator;
use tracing::warn;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::{
    gui::handlers::Action,
    manifest::{Kind, Spec},
};

/// Manages keyboard shortcut mappings and input modes.
#[derive(Debug, Clone)]
pub struct Keymap {
    spec: KeymapSpec,
    bindings: FxHashMap<KeyBinding, Action>,
    in_prefix_mode: bool,
}

/// Serialized specification of a keymap.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct KeymapSpec {
    pub inherit: bool,
    pub mapping: KeyMapping,
    pub prefix_key: KeyBinding,
    pub bindings: HashMap<Action, KeyBinding>,
}

/// Defines how key bindings are resolved.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum KeyMapping {
    /// Shortcuts trigger actions directly.
    #[default]
    Direct,
    /// Shortcuts require an initial prefix key.
    Prefix,
    /// All key bindings are disabled.
    None,
}

/// Represents a specific key and its required modifiers.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyBinding {
    pub modifiers: ModifiersState,
    pub key: KeyCode,
}

impl Keymap {
    /// Returns true when the keymap is currently waiting for a key after the prefix key.
    pub fn in_prefix_mode(&self) -> bool {
        self.in_prefix_mode
    }

    /// Human-readable summary of the active keymap mode (shown in the shortcuts modal footer).
    pub fn mode_summary(&self) -> String {
        match self.spec.mapping {
            KeyMapping::Direct => "Direct Mode".to_owned(),
            KeyMapping::Prefix => format!("Prefix Mode · {}", self.spec.prefix_key.display()),
            KeyMapping::None => "Keymap Disabled".to_owned(),
        }
    }

    /// Resolves a key binding into an action, accounting for prefix modes.
    pub fn action(&mut self, binding: KeyBinding) -> Option<Action> {
        match self.spec.mapping {
            KeyMapping::Prefix => {
                if binding == self.spec.prefix_key {
                    self.in_prefix_mode = !self.in_prefix_mode;
                    return Some(if self.in_prefix_mode {
                        Action::PrefixMode
                    } else {
                        Action::PrefixInvalidCombination
                    });
                }

                if self.in_prefix_mode {
                    self.in_prefix_mode = false;
                    return self
                        .bindings
                        .get(&binding)
                        .copied()
                        .or(Some(Action::PrefixInvalidCombination));
                }

                None
            },
            KeyMapping::Direct => self.bindings.get(&binding).copied().filter(|action| {
                !matches!(
                    *action,
                    Action::PrefixInvalidCombination | Action::PrefixMode
                )
            }),
            KeyMapping::None => None,
        }
    }

    fn load<P>(path: P) -> Result<Self>
    where
        P: AsRef<Path>,
    {
        Ok(Self {
            spec: KeymapSpec::new(path)?,
            bindings: FxHashMap::with_capacity_and_hasher(64, Default::default()),
            in_prefix_mode: false,
        })
    }

    fn generate_bindings(&mut self) {
        if matches!(self.spec.mapping, KeyMapping::None) {
            return;
        }

        let mut custom =
            FxHashSet::with_capacity_and_hasher(self.spec.bindings.len(), Default::default());
        for (action, binding) in self.spec.bindings.drain() {
            custom.insert(action);
            if !matches!(binding.key, KeyCode::Unidentified) {
                self.bindings.insert(binding, action);
            }
        }

        if self.spec.inherit {
            for action in Action::iter() {
                if custom.contains(&action) {
                    continue;
                }

                let binding = if matches!(self.spec.mapping, KeyMapping::Direct) {
                    action.default_direct_binding()
                } else {
                    action.default_prefix_binding()
                };
                if !matches!(binding.key, KeyCode::Unidentified) {
                    self.bindings.entry(binding).or_insert(action);
                }
            }
        }
    }
}

impl Default for KeymapSpec {
    fn default() -> Self {
        Self {
            inherit: true,
            mapping: KeyMapping::default(),
            prefix_key: KeyBinding {
                key: KeyCode::KeyB,
                modifiers: ModifiersState::CONTROL,
            },
            bindings: HashMap::new(),
        }
    }
}

impl Spec for KeymapSpec {
    fn kind() -> Kind {
        Kind::Keymap
    }
}

impl Default for Keymap {
    fn default() -> Self {
        let mut keymap = Self {
            spec: KeymapSpec::default(),
            bindings: FxHashMap::with_capacity_and_hasher(64, Default::default()),
            in_prefix_mode: false,
        };
        keymap.generate_bindings();
        keymap
    }
}

impl KeyBinding {
    fn code(key: &str) -> Result<KeyCode> {
        if key.len() == 1 {
            let c = key.chars().next().unwrap().to_ascii_uppercase();
            return Ok(match c {
                'A'..='Z' => format!("Key{c}").as_str().parse(),
                '0'..='9' => format!("Digit{c}").as_str().parse(),
                ',' => "Comma".parse(),
                '.' => "Period".parse(),
                '/' => "Slash".parse(),
                '\'' => "Quote".parse(),
                ';' => "Semicolon".parse(),
                '[' => "BracketLeft".parse(),
                ']' => "BracketRight".parse(),
                '\\' => "Backslash".parse(),
                '`' => "Backquote".parse(),
                '=' => "Equal".parse(),
                '-' => "Minus".parse(),
                _ => key.parse(),
            }?);
        }

        Ok(key.parse()?)
    }
}

impl<'de> Deserialize<'de> for KeyBinding {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let keys = String::deserialize(deserializer)?;
        Self::parse_config(&keys).map_err(D::Error::custom)
    }
}

impl<'de> Deserialize<'de> for Keymap {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let path = String::deserialize(deserializer)?;
        if path.trim().is_empty() || path.trim().eq_ignore_ascii_case("default") {
            return Ok(Self::default());
        }
        Ok(Self::load(path.as_str())
            .map(|mut k| {
                k.generate_bindings();
                k
            })
            .map_err(|err| {
                warn!(
                    error = %err, path,
                    "failed to load keymap, falling back to the default keymap"
                );
            })
            .unwrap_or_default())
    }
}

impl KeyMapping {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Prefix => "prefix",
            Self::None => "none",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "prefix" => Self::Prefix,
            "none" => Self::None,
            _ => Self::Direct,
        }
    }
}

impl KeyBinding {
    /// Parses config-syntax shortcut text such as `F12`, `Cmd+Shift+Space`,
    /// or `None` into a [`KeyBinding`].
    pub fn parse_config(keys: &str) -> Result<Self, String> {
        let mut binding = Self::disabled();
        let keys = keys.trim();
        if keys.is_empty() || keys == "None" {
            return Ok(binding);
        }

        for key in keys
            .split(|c: char| c == '+' || c.is_whitespace())
            .filter(|token| !token.is_empty())
        {
            match key {
                "Meta" | "MetaLeft" | "MetaRight" | "Super" | "Cmd" | "Command" => {
                    binding.modifiers.insert(ModifiersState::META);
                },
                "Alt" | "AltLeft" | "AltRight" | "Option" => {
                    binding.modifiers.insert(ModifiersState::ALT);
                },
                "Ctrl" | "Control" | "ControlLeft" | "ControlRight" => {
                    binding.modifiers.insert(ModifiersState::CONTROL);
                },
                "Shift" | "ShiftLeft" | "ShiftRight" => {
                    binding.modifiers.insert(ModifiersState::SHIFT);
                },
                key => {
                    binding.key = Self::code(key).map_err(|_| format!("unknown key `{key}`"))?;
                },
            }
        }

        if matches!(binding.key, KeyCode::Unidentified) {
            return Err("no key is bound".to_owned());
        }
        Ok(binding)
    }

    pub fn disabled() -> Self {
        Self {
            key: KeyCode::Unidentified,
            modifiers: ModifiersState::empty(),
        }
    }

    /// Serializes this binding into `keymap.yaml` syntax (e.g. `"Cmd KeyT"` or `"None"`).
    pub fn to_config_string(&self) -> String {
        if matches!(self.key, KeyCode::Unidentified) {
            return String::new();
        }
        let mut parts = Vec::with_capacity(5);
        if self.modifiers.control_key() {
            parts.push("Ctrl");
        }
        if self.modifiers.alt_key() {
            parts.push("Alt");
        }
        if self.modifiers.shift_key() {
            parts.push("Shift");
        }
        if self.modifiers.meta_key() {
            // Config syntax canonicalizes the Meta modifier as "Cmd" on every
            // platform; "Meta"/"Super" remain accepted parsing aliases.
            parts.push("Cmd");
        }
        let key_str = format!("{:?}", self.key);
        parts.push(key_str.as_str());
        parts.join(" ")
    }

    /// Human-readable representation, e.g. `Ctrl+Shift+ArrowLeft`.
    pub fn display(&self) -> String {
        let mut out = String::new();
        if self.modifiers.control_key() {
            out.push_str("Ctrl+");
        }
        if self.modifiers.alt_key() {
            out.push_str("Alt+");
        }
        if self.modifiers.shift_key() {
            out.push_str("Shift+");
        }
        if self.modifiers.meta_key() {
            out.push_str(if cfg!(target_os = "macos") {
                "Cmd+"
            } else {
                "Meta+"
            });
        }
        out.push_str(&Self::key_name(self.key));
        out
    }

    fn key_name(key: KeyCode) -> String {
        let debug = format!("{key:?}");
        if let Some(rest) = debug.strip_prefix("Key") {
            return rest.to_owned();
        }
        if let Some(rest) = debug.strip_prefix("Digit") {
            return rest.to_owned();
        }
        match debug.as_str() {
            "ArrowLeft" => "←".to_owned(),
            "ArrowRight" => "→".to_owned(),
            "ArrowUp" => "↑".to_owned(),
            "ArrowDown" => "↓".to_owned(),
            "Backquote" => "`".to_owned(),
            "BracketLeft" => "[".to_owned(),
            "BracketRight" => "]".to_owned(),
            "Backslash" => "\\".to_owned(),
            "Minus" => "-".to_owned(),
            "Equal" => "=".to_owned(),
            "Comma" => ",".to_owned(),
            "Period" => ".".to_owned(),
            "Slash" => "/".to_owned(),
            "Semicolon" => ";".to_owned(),
            "Quote" => "'".to_owned(),
            "Escape" => "Esc".to_owned(),
            "PageUp" => "PgUp".to_owned(),
            "PageDown" => "PgDn".to_owned(),
            "Space" => "Space".to_owned(),
            "NumpadEnter" => "Enter".to_owned(),
            other => other.to_owned(),
        }
    }
}

impl Keymap {
    /// Returns the active direct single-chord [`KeyBinding`] for `target`, or
    /// `None` when keymap mode is `Prefix`/`None` or the action is unbound.
    pub fn direct_binding_for(&self, target: Action) -> Option<KeyBinding> {
        if !matches!(self.spec.mapping, KeyMapping::Direct) {
            return None;
        }
        self.bindings
            .iter()
            .find(|(binding, action)| {
                mem::discriminant(*action) == mem::discriminant(&target)
                    && !matches!(binding.key, KeyCode::Unidentified)
            })
            .map(|(binding, _)| binding.clone())
    }

    /// Returns `true` when `binding` is actively bound in `Direct` mode.
    pub fn has_direct_binding(&self, binding: &KeyBinding) -> bool {
        matches!(self.spec.mapping, KeyMapping::Direct) && self.bindings.contains_key(binding)
    }

    /// Returns the human-readable shortcut for `target` from the active keymap,
    /// including the prefix key when in `Prefix` mode.
    pub fn shortcut_for(&self, target: Action) -> Option<String> {
        let prefix =
            matches!(self.spec.mapping, KeyMapping::Prefix).then(|| self.spec.prefix_key.display());
        let (binding, _) = self.bindings.iter().find(|(binding, action)| {
            mem::discriminant(*action) == mem::discriminant(&target)
                && !matches!(binding.key, KeyCode::Unidentified)
        })?;
        Some(match prefix {
            Some(p) => format!("{p} {}", binding.display()),
            None => binding.display(),
        })
    }

    /// Returns `(action, shortcut)` pairs for the shortcuts UI.
    pub fn shortcuts(&self) -> Vec<(Action, String)> {
        let prefix =
            matches!(self.spec.mapping, KeyMapping::Prefix).then(|| self.spec.prefix_key.display());
        self.bindings
            .iter()
            .filter_map(|(binding, action)| {
                if matches!(
                    action,
                    Action::PrefixMode | Action::PrefixInvalidCombination
                ) || matches!(binding.key, KeyCode::Unidentified)
                {
                    return None;
                }
                let display = match &prefix {
                    Some(p) => format!("{p} {}", binding.display()),
                    None => binding.display(),
                };
                Some((*action, display))
            })
            .collect()
    }

    /// Creates a keymap with default bindings for the specified mapping mode.
    #[cfg(test)]
    pub(crate) fn with_mapping(mapping: KeyMapping) -> Self {
        let mut keymap = Self {
            spec: KeymapSpec {
                mapping,
                ..KeymapSpec::default()
            },
            bindings: FxHashMap::with_capacity_and_hasher(64, Default::default()),
            in_prefix_mode: false,
        };
        keymap.generate_bindings();
        keymap
    }
}

impl Action {
    /// Returns the built-in default binding for this action under `mapping`.
    pub fn default_binding_for_mapping(self, mapping: &KeyMapping) -> KeyBinding {
        match mapping {
            KeyMapping::Direct => self.default_direct_binding(),
            KeyMapping::Prefix => self.default_prefix_binding(),
            KeyMapping::None => KeyBinding::disabled(),
        }
    }

    #[rustfmt::skip]
    pub(crate) fn default_prefix_binding(self) -> KeyBinding {
        match self {
            Self::About => KeyBinding{key: KeyCode::KeyI, modifiers: ModifiersState::empty()},
            Self::CaptureScreenshot => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::ALT},
            Self::Clear => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::SHIFT},
            Self::ConfigReload => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::SHIFT},
            Self::Copy => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::empty()},
            Self::Escape => KeyBinding{key: KeyCode::Escape, modifiers: ModifiersState::empty()},
            Self::FontSizeDecrease => KeyBinding{key: KeyCode::Minus, modifiers: ModifiersState::empty()},
            Self::FontSizeIncrease => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::SHIFT},
            Self::FontSizeReset => KeyBinding{key: KeyCode::Digit0, modifiers: ModifiersState::empty()},
            Self::KeyboardShortcuts => KeyBinding{key: KeyCode::Slash, modifiers: ModifiersState::SHIFT},
            Self::PaneBroadcast => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::SHIFT},
            Self::PaneClose(_) => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::empty()},
            Self::PaneCloseOthers(_) => KeyBinding{key: KeyCode::KeyO, modifiers: ModifiersState::empty()},
            Self::PaneCloseStack(_) => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::SHIFT},
            Self::PaneStackGotoNext => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::ALT},
            Self::PaneStackGotoPrevious => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::ALT},
            Self::PaneGotoDown => KeyBinding{key: KeyCode::KeyJ, modifiers: ModifiersState::empty()},
            Self::PaneGotoLeft => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::empty()},
            Self::PaneGotoRight => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::empty()},
            Self::PaneGotoUp => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::empty()},
            Self::PaneOpenFloating => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::empty()},
            Self::PaneSplitHorizontal(_) => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::empty()},
            Self::PaneStackAdd(_) => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::SHIFT},
            Self::PaneSplitVertical(_) => KeyBinding{key: KeyCode::KeyV, modifiers: ModifiersState::empty()},
            Self::PaneResizeDown => KeyBinding{key: KeyCode::KeyJ, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeEqualize => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::empty()},
            Self::PaneResizeLeft => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeRight => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeUp => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::SHIFT},
            Self::PaneSwapDown => KeyBinding{key: KeyCode::KeyJ, modifiers: ModifiersState::CONTROL},
            Self::PaneSwapLeft => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::CONTROL},
            Self::PaneSwapRight => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::CONTROL},
            Self::PaneSwapUp => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::CONTROL},
            Self::PaneZoom(_) => KeyBinding{key: KeyCode::KeyZ, modifiers: ModifiersState::empty()},
            Self::Paste => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::SHIFT},
            Self::PrefixInvalidCombination => KeyBinding::disabled(),
            Self::PrefixMode => KeyBinding::disabled(),
            Self::Quit => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::ALT},
            Self::Reset => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::empty()},
            Self::Save => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::empty()},
            Self::ScrollBottom => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::SHIFT},
            Self::ScrollDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::empty()},
            Self::ScrollPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::empty()},
            Self::ScrollPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::empty()},
            Self::ScrollPromptNext => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::CONTROL},
            Self::ToggleHelixMode => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::ALT},
            Self::ScrollPromptPrevious => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::CONTROL},
            Self::ScrollTop => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::empty()},
            Self::ScrollUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::empty()},
            Self::Search => KeyBinding{key: KeyCode::Slash, modifiers: ModifiersState::empty()},
            Self::SearchClear => KeyBinding{key: KeyCode::Slash, modifiers: ModifiersState::CONTROL},
            Self::SearchNext => KeyBinding{key: KeyCode::KeyN, modifiers: ModifiersState::CONTROL},
            Self::SearchPrevious => KeyBinding{key: KeyCode::KeyN, modifiers: ModifiersState::SHIFT},
            Self::SelectAll => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::empty()},
            Self::SelectDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::SHIFT},
            Self::SelectLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::SHIFT},
            Self::SelectLineEnd => KeyBinding{key: KeyCode::Digit4, modifiers: ModifiersState::SHIFT},
            Self::SelectLineStart => KeyBinding{key: KeyCode::Digit6, modifiers: ModifiersState::SHIFT},
            Self::SelectPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::SelectPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::SelectRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::SHIFT},
            Self::SelectUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::SHIFT},
            Self::SetDefaultTerminal => KeyBinding::disabled(),
            Self::SettingsOpen => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::empty()},
            Self::TabClose(_) => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::empty()},
            Self::TabCloseOthers(_) => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::SHIFT},
            Self::TabGoto1 => KeyBinding{key: KeyCode::Digit1, modifiers: ModifiersState::empty()},
            Self::TabGoto2 => KeyBinding{key: KeyCode::Digit2, modifiers: ModifiersState::empty()},
            Self::TabGoto3 => KeyBinding{key: KeyCode::Digit3, modifiers: ModifiersState::empty()},
            Self::TabGoto4 => KeyBinding{key: KeyCode::Digit4, modifiers: ModifiersState::empty()},
            Self::TabGoto5 => KeyBinding{key: KeyCode::Digit5, modifiers: ModifiersState::empty()},
            Self::TabGoto6 => KeyBinding{key: KeyCode::Digit6, modifiers: ModifiersState::empty()},
            Self::TabGoto7 => KeyBinding{key: KeyCode::Digit7, modifiers: ModifiersState::empty()},
            Self::TabGoto8 => KeyBinding{key: KeyCode::Digit8, modifiers: ModifiersState::empty()},
            Self::TabGoto9 => KeyBinding{key: KeyCode::Digit9, modifiers: ModifiersState::empty()},
            Self::TabGotoFirst => KeyBinding{key: KeyCode::BracketLeft, modifiers: ModifiersState::empty()},
            Self::TabGotoLast => KeyBinding{key: KeyCode::BracketRight, modifiers: ModifiersState::empty()},
            Self::TabGotoNext => KeyBinding{key: KeyCode::KeyN, modifiers: ModifiersState::empty()},
            Self::TabGotoPrevious => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::empty()},
            Self::TabNew(_) => KeyBinding{key: KeyCode::KeyT, modifiers: ModifiersState::empty()},
            Self::TabNewLinux => {
                #[cfg(target_os = "macos")]
                { KeyBinding{key: KeyCode::KeyT, modifiers: ModifiersState::SHIFT} }
                #[cfg(not(target_os = "macos"))]
                { KeyBinding::disabled() }
            },
            Self::TabPin(_) => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::CONTROL},
            Self::ToggleTabBar => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::ALT},
            Self::MoveTabBarTop
            | Self::MoveTabBarLeft
            | Self::MoveTabBarRight
            | Self::MoveTabBarBottom => KeyBinding::disabled(),
            Self::WindowFullscreen => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::SHIFT},
            Self::WindowMaximize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::SHIFT},
            Self::WindowMinimize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::empty()},
        }
    }

    fn default_direct_binding(self) -> KeyBinding {
        #[cfg(target_os = "macos")]
        {
            self.default_direct_binding_macos()
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.default_direct_binding_linux()
        }
    }

    #[cfg(any(test, not(target_os = "macos")))]
    #[rustfmt::skip]
    pub(crate) fn default_direct_binding_linux(self) -> KeyBinding {
        match self {
            Self::About => KeyBinding{key: KeyCode::F1, modifiers: ModifiersState::ALT},
            Self::CaptureScreenshot => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::Clear => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::ConfigReload => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Copy => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Escape => KeyBinding{key: KeyCode::Escape, modifiers: ModifiersState::empty()},
            Self::FontSizeDecrease => KeyBinding{key: KeyCode::Minus, modifiers: ModifiersState::CONTROL},
            Self::FontSizeIncrease => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::CONTROL},
            Self::FontSizeReset => KeyBinding{key: KeyCode::Digit0, modifiers: ModifiersState::CONTROL},
            Self::KeyboardShortcuts => KeyBinding{key: KeyCode::F1, modifiers: ModifiersState::empty()},
            Self::PaneBroadcast => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneClose(_) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneCloseOthers(_) => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneCloseStack(_) => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneStackGotoNext => KeyBinding{key: KeyCode::BracketRight, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneStackGotoPrevious => KeyBinding{key: KeyCode::BracketLeft, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneGotoDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneGotoLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneGotoRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneGotoUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneOpenFloating => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneSplitHorizontal(_) => KeyBinding{key: KeyCode::KeyD, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneStackAdd(_) => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneSplitVertical(_) => KeyBinding{key: KeyCode::KeyD, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneResizeDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneResizeEqualize => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneResizeRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneResizeUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneSwapDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneSwapLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneSwapRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneSwapUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneZoom(_) => KeyBinding{key: KeyCode::Enter, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Paste => KeyBinding{key: KeyCode::KeyV, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PrefixInvalidCombination => KeyBinding::disabled(),
            Self::PrefixMode => KeyBinding::disabled(),
            Self::Quit => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Reset => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::Save => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::ScrollBottom => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::SHIFT},
            Self::ScrollDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::ALT},
            Self::ScrollPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::ScrollPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::ScrollPromptNext => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::ToggleHelixMode => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::ALT},
            Self::ScrollPromptPrevious => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::ScrollTop => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::SHIFT},
            Self::ScrollUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::ALT},
            Self::Search => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::SearchClear => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SearchNext => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::SearchPrevious => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::SelectAll => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::SelectDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLineEnd => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLineStart => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SetDefaultTerminal => KeyBinding::disabled(),
            Self::SettingsOpen => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::CONTROL},
            Self::TabClose(_) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::TabCloseOthers(_) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::TabGoto1 => KeyBinding{key: KeyCode::Digit1, modifiers: ModifiersState::ALT},
            Self::TabGoto2 => KeyBinding{key: KeyCode::Digit2, modifiers: ModifiersState::ALT},
            Self::TabGoto3 => KeyBinding{key: KeyCode::Digit3, modifiers: ModifiersState::ALT},
            Self::TabGoto4 => KeyBinding{key: KeyCode::Digit4, modifiers: ModifiersState::ALT},
            Self::TabGoto5 => KeyBinding{key: KeyCode::Digit5, modifiers: ModifiersState::ALT},
            Self::TabGoto6 => KeyBinding{key: KeyCode::Digit6, modifiers: ModifiersState::ALT},
            Self::TabGoto7 => KeyBinding{key: KeyCode::Digit7, modifiers: ModifiersState::ALT},
            Self::TabGoto8 => KeyBinding{key: KeyCode::Digit8, modifiers: ModifiersState::ALT},
            Self::TabGoto9 => KeyBinding{key: KeyCode::Digit9, modifiers: ModifiersState::ALT},
            Self::TabGotoFirst => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabGotoLast => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabGotoNext => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL},
            Self::TabGotoPrevious => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabNew(_) => KeyBinding{key: KeyCode::KeyT, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabNewLinux => KeyBinding::disabled(),
            Self::TabPin(_) => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::ToggleTabBar => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::MoveTabBarTop
            | Self::MoveTabBarLeft
            | Self::MoveTabBarRight
            | Self::MoveTabBarBottom => KeyBinding::disabled(),
            Self::WindowFullscreen => KeyBinding{key: KeyCode::F11, modifiers: ModifiersState::empty()},
            Self::WindowMaximize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::WindowMinimize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
        }
    }

    #[cfg(any(test, target_os = "macos"))]
    #[rustfmt::skip]
    pub(crate) fn default_direct_binding_macos(self) -> KeyBinding {
        match self {
            Self::About => KeyBinding{key: KeyCode::F1, modifiers: ModifiersState::ALT},
            Self::CaptureScreenshot => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::Clear => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::META},
            Self::ConfigReload => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::Copy => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::META},
            Self::Escape => KeyBinding{key: KeyCode::Escape, modifiers: ModifiersState::empty()},
            Self::FontSizeDecrease => KeyBinding{key: KeyCode::Minus, modifiers: ModifiersState::META},
            Self::FontSizeIncrease => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::META},
            Self::FontSizeReset => KeyBinding{key: KeyCode::Digit0, modifiers: ModifiersState::META},
            Self::KeyboardShortcuts => KeyBinding{key: KeyCode::F1, modifiers: ModifiersState::empty()},
            Self::PaneBroadcast => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::PaneClose(_) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::META},
            Self::PaneCloseOthers(_) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::META | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneCloseStack(_) => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneStackGotoNext => KeyBinding{key: KeyCode::BracketRight, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::PaneStackGotoPrevious => KeyBinding{key: KeyCode::BracketLeft, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::PaneZoom(_) => KeyBinding{key: KeyCode::Enter, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::PaneGotoDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneGotoLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneGotoRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneGotoUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneOpenFloating => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneSplitHorizontal(_) => KeyBinding{key: KeyCode::KeyD, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::PaneStackAdd(_) => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneSplitVertical(_) => KeyBinding{key: KeyCode::KeyD, modifiers: ModifiersState::META},
            Self::PaneResizeDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneResizeEqualize => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneResizeLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneResizeRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneResizeUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneSwapDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::META | ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneSwapLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::META | ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneSwapRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::META | ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneSwapUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::META | ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Paste => KeyBinding{key: KeyCode::KeyV, modifiers: ModifiersState::META},
            Self::PrefixInvalidCombination => KeyBinding::disabled(),
            Self::PrefixMode => KeyBinding::disabled(),
            Self::Quit => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::META},
            Self::Reset => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::Save => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::META},
            Self::ScrollBottom => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::META},
            Self::ScrollDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::ALT},
            Self::ScrollPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::ScrollPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::ScrollPromptNext => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::META},
            Self::ScrollPromptPrevious => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::META},
            Self::ToggleHelixMode => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::ALT},
            Self::ScrollTop => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::META},
            Self::ScrollUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::ALT},
            Self::Search => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::META},
            Self::SearchClear => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::SearchNext => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::META},
            Self::SearchPrevious => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::SelectAll => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::META},
            Self::SelectDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLineEnd => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLineStart => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SetDefaultTerminal => KeyBinding::disabled(),
            Self::SettingsOpen => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::META},
            Self::TabClose(_) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::TabCloseOthers(_) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::TabGoto1 => KeyBinding{key: KeyCode::Digit1, modifiers: ModifiersState::META},
            Self::TabGoto2 => KeyBinding{key: KeyCode::Digit2, modifiers: ModifiersState::META},
            Self::TabGoto3 => KeyBinding{key: KeyCode::Digit3, modifiers: ModifiersState::META},
            Self::TabGoto4 => KeyBinding{key: KeyCode::Digit4, modifiers: ModifiersState::META},
            Self::TabGoto5 => KeyBinding{key: KeyCode::Digit5, modifiers: ModifiersState::META},
            Self::TabGoto6 => KeyBinding{key: KeyCode::Digit6, modifiers: ModifiersState::META},
            Self::TabGoto7 => KeyBinding{key: KeyCode::Digit7, modifiers: ModifiersState::META},
            Self::TabGoto8 => KeyBinding{key: KeyCode::Digit8, modifiers: ModifiersState::META},
            Self::TabGoto9 => KeyBinding{key: KeyCode::Digit9, modifiers: ModifiersState::META},
            Self::TabGotoFirst => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::TabGotoLast => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::TabGotoNext => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL},
            Self::TabGotoPrevious => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabNew(_) => KeyBinding{key: KeyCode::KeyT, modifiers: ModifiersState::META},
            Self::TabNewLinux => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::TabPin(_) => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::ToggleTabBar => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::MoveTabBarTop
            | Self::MoveTabBarLeft
            | Self::MoveTabBarRight
            | Self::MoveTabBarBottom => KeyBinding::disabled(),
            Self::WindowFullscreen => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::WindowMaximize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::WindowMinimize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::META},
        }
    }
}
