use crate::{
    gui::widgets::TabId,
    manifest::{Kind, Spec},
};
use serde::{Deserialize, de::Error};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use strum::IntoEnumIterator;
use strum_macros::EnumIter;
use winit::keyboard::{KeyCode, ModifiersState};

#[derive(Debug, Clone)]
pub struct Keymap {
    spec: KeymapSpec,
    bindings: HashMap<KeyBinding, Action>,
    in_prefix_mode: bool,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct KeymapSpec {
    pub inherit: bool,
    pub mapping: KeyMapping,
    pub prefix_key: KeyBinding,
    pub bindings: HashMap<Action, KeyBinding>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum KeyMapping {
    #[default]
    Direct,
    Prefix,
    None,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, EnumIter)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    TabClose(Option<TabId>),
    TabCloseOthers(Option<TabId>),
    TabGoto1,
    TabGoto2,
    TabGoto3,
    TabGoto4,
    TabGoto5,
    TabGoto6,
    TabGoto7,
    TabGoto8,
    TabGoto9,
    TabGotoFirst,
    TabGotoLast,
    TabGotoNext,
    TabGotoPrevious,
    TabNew(Option<TabId>),
    TabPin(Option<TabId>),

    PaneBroadcast,
    PaneClose,
    PaneCloseOthers,
    PaneGotoDown,
    PaneGotoLeft,
    PaneGotoRight,
    PaneGotoUp,
    PaneNewDown,
    PaneNewFloating,
    PaneNewLeft,
    PaneNewRight,
    PaneNewStack,
    PaneNewUp,
    PaneResizeDown,
    PaneResizeEqualize,
    PaneResizeLeft,
    PaneResizeRight,
    PaneResizeUp,
    PaneSwapDown,
    PaneSwapLeft,
    PaneSwapRight,
    PaneSwapUp,
    PaneZoom,

    FontSizeDecrease,
    FontSizeIncrease,
    FontSizeReset,

    WindowFullscreen,
    WindowMaximize,
    WindowMinimize,

    ScrollTop,
    ScrollBottom,
    ScrollPageUp,
    ScrollPageDown,
    ScrollUp,
    ScrollDown,

    About,
    Clear,
    Copy,
    Paste,
    Quit,
    Reset,
    Save,
    CaptureScreenshot,
    Search,

    SelectAll,
    SelectDown,
    SelectLeft,
    SelectLineEnd,
    SelectLineStart,
    SelectPageDown,
    SelectPageUp,
    SelectRight,
    SelectUp,

    ConfigReload,
    SettingsOpen,

    PrefixMode,
    PrefixInvalidCombination,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyBinding {
    pub modifiers: ModifiersState,
    pub key: KeyCode,
}

impl Keymap {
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
            }
            KeyMapping::Direct => self.bindings.get(&binding).copied().filter(|action| {
                !matches!(
                    *action,
                    Action::PrefixInvalidCombination | Action::PrefixMode
                )
            }),
            KeyMapping::None => None,
        }
    }

    fn load<P>(path: P) -> anyhow::Result<Self>
    where
        P: AsRef<Path>,
    {
        Ok(Self {
            spec: KeymapSpec::new(path)?,
            bindings: HashMap::new(),
            in_prefix_mode: false,
        })
    }

    fn generate_bindings(&mut self) {
        if matches!(self.spec.mapping, KeyMapping::None) {
            return;
        }

        let mut custom = HashSet::with_capacity(self.spec.bindings.len());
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
                    self.bindings.insert(binding, action);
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
            bindings: HashMap::new(),
            in_prefix_mode: false,
        };
        keymap.generate_bindings();
        keymap
    }
}

impl KeyBinding {
    fn code(key: &str) -> anyhow::Result<KeyCode> {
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
        D: serde::Deserializer<'de>,
    {
        let mut binding = KeyBinding::disabled();

        let keys = String::deserialize(deserializer)?;
        if keys.is_empty() || keys == "None" {
            return Ok(binding);
        }

        for key in keys.split_whitespace() {
            match key {
                "Meta" | "MetaLeft" | "MetaRight" | "Super" | "Cmd" | "Command" => {
                    binding.modifiers.insert(ModifiersState::META)
                }
                "Alt" | "AltLeft" | "AltRight" | "Option" => {
                    binding.modifiers.insert(ModifiersState::ALT)
                }
                "Ctrl" | "Control" | "ControlLeft" | "ControlRight" => {
                    binding.modifiers.insert(ModifiersState::CONTROL)
                }
                "Shift" | "ShiftLeft" | "ShiftRight" => {
                    binding.modifiers.insert(ModifiersState::SHIFT)
                }
                _ => {
                    binding.key = Self::code(key).map_err(D::Error::custom)?;
                }
            }
        }

        if matches!(binding.key, KeyCode::Unidentified) {
            return Err(D::Error::custom("no key is bound"));
        }

        Ok(binding)
    }
}

impl<'de> Deserialize<'de> for Keymap {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let path = String::deserialize(deserializer)?;
        Ok(Self::load(path.as_str())
            .map(|mut k| {
                k.generate_bindings();
                k
            })
            .map_err(|err| {
                tracing::warn!(
                    error = %err, path,
                    "failed to load keymap, falling back to the default keymap"
                );
            })
            .unwrap_or_default())
    }
}

impl Action {
    #[rustfmt::skip]
    fn default_prefix_binding(self) -> KeyBinding {
        match self {
            Self::Clear => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::SHIFT},
            Self::ConfigReload => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::SHIFT},
            Self::Copy => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::empty()},
            Self::FontSizeDecrease => KeyBinding{key: KeyCode::Minus, modifiers: ModifiersState::empty()},
            Self::FontSizeIncrease => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::empty()},
            Self::FontSizeReset => KeyBinding{key: KeyCode::Digit0, modifiers: ModifiersState::empty()},
            Self::PaneBroadcast => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::SHIFT},
            Self::PaneClose => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::empty()},
            Self::PaneCloseOthers => KeyBinding{key: KeyCode::KeyO, modifiers: ModifiersState::empty()},
            Self::PaneGotoDown => KeyBinding{key: KeyCode::KeyJ, modifiers: ModifiersState::empty()},
            Self::PaneGotoLeft => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::empty()},
            Self::PaneGotoRight => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::empty()},
            Self::PaneGotoUp => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::empty()},
            Self::PaneNewDown => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::empty()},
            Self::PaneNewFloating => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::empty()},
            Self::PaneNewLeft => KeyBinding{key: KeyCode::KeyV, modifiers: ModifiersState::SHIFT},
            Self::PaneNewRight => KeyBinding{key: KeyCode::KeyV, modifiers: ModifiersState::empty()},
            Self::PaneNewStack => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::SHIFT},
            Self::PaneNewUp => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeDown => KeyBinding{key: KeyCode::KeyJ, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeEqualize => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeLeft => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeRight => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::SHIFT},
            Self::PaneResizeUp => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::SHIFT},
            Self::PaneSwapDown => KeyBinding{key: KeyCode::KeyJ, modifiers: ModifiersState::CONTROL},
            Self::PaneSwapLeft => KeyBinding{key: KeyCode::KeyH, modifiers: ModifiersState::CONTROL},
            Self::PaneSwapRight => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::CONTROL},
            Self::PaneSwapUp => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::CONTROL},
            Self::PaneZoom => KeyBinding{key: KeyCode::KeyZ, modifiers: ModifiersState::empty()},
            Self::Paste => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::empty()},
            Self::Save => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::empty()},
            Self::ScrollBottom => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::SHIFT},
            Self::ScrollDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::empty()},
            Self::ScrollPageDown => KeyBinding{key: KeyCode::KeyD, modifiers: ModifiersState::CONTROL},
            Self::ScrollPageUp => KeyBinding{key: KeyCode::KeyU, modifiers: ModifiersState::CONTROL},
            Self::ScrollTop => KeyBinding{key: KeyCode::KeyG, modifiers: ModifiersState::empty()},
            Self::ScrollUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::empty()},
            Self::Search => KeyBinding{key: KeyCode::Slash, modifiers: ModifiersState::empty()},
            Self::SelectAll => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::empty()},
            Self::SelectDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::SHIFT},
            Self::SelectLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::SHIFT},
            Self::SelectLineEnd => KeyBinding{key: KeyCode::Digit4, modifiers: ModifiersState::SHIFT},
            Self::SelectLineStart => KeyBinding{key: KeyCode::Digit0, modifiers: ModifiersState::SHIFT},
            Self::SelectPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::SelectPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::SelectRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::SHIFT},
            Self::SelectUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::SHIFT},
            Self::SettingsOpen => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::empty()},
            Self::TabClose(None) => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::empty()},
            Self::TabClose(Some(_)) => KeyBinding::disabled(),
            Self::TabCloseOthers(None) => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::SHIFT},
            Self::TabCloseOthers(Some(_)) => KeyBinding::disabled(),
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
            Self::TabGotoPrevious => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::SHIFT},
            Self::TabNew(None) => KeyBinding{key: KeyCode::KeyT, modifiers: ModifiersState::empty()},
            Self::TabNew(Some(_)) => KeyBinding::disabled(),
            Self::WindowFullscreen => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::SHIFT},
            Self::WindowMaximize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::empty()},
            Self::WindowMinimize => KeyBinding{key: KeyCode::Period, modifiers: ModifiersState::empty()},
            Self::PrefixMode => KeyBinding::disabled(),
            Self::PrefixInvalidCombination => KeyBinding::disabled(),
            Self::About => KeyBinding{key: KeyCode::KeyI, modifiers: ModifiersState::empty()},
            Self::Reset => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::empty()},
            Self::CaptureScreenshot => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::ALT},
            Self::Quit => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::ALT},
            Self::TabPin(None) => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::CONTROL},
            Self::TabPin(Some(_)) => KeyBinding::disabled(),
        }
    }


    #[cfg(target_os = "linux")]
    #[rustfmt::skip]
    fn default_direct_binding(self) -> KeyBinding {
        match self {
            Self::Clear => KeyBinding{key: KeyCode::KeyL, modifiers: ModifiersState::CONTROL},
            Self::ConfigReload => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Copy => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::FontSizeDecrease => KeyBinding{key: KeyCode::Minus, modifiers: ModifiersState::CONTROL},
            Self::FontSizeIncrease => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::CONTROL},
            Self::FontSizeReset => KeyBinding{key: KeyCode::Digit0, modifiers: ModifiersState::CONTROL},
            Self::PaneBroadcast => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneClose => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneCloseOthers => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneGotoDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::ALT},
            Self::PaneGotoLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::ALT},
            Self::PaneGotoRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::ALT},
            Self::PaneGotoUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::ALT},
            Self::PaneNewDown => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneNewFloating => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneNewLeft => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneNewRight => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::CONTROL},
            Self::PaneNewStack => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneNewUp => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeEqualize => KeyBinding{key: KeyCode::KeyE, modifiers: ModifiersState::CONTROL},
            Self::PaneResizeLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneSwapDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneSwapLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneSwapRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneSwapUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::PaneZoom => KeyBinding{key: KeyCode::Enter, modifiers: ModifiersState::ALT},
            Self::Paste => KeyBinding{key: KeyCode::KeyV, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Save => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::ScrollBottom => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::CONTROL},
            Self::ScrollDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::ALT},
            Self::ScrollPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::ScrollPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::ScrollTop => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::CONTROL},
            Self::ScrollUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::ALT},
            Self::Search => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::SelectAll => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::SelectDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::SHIFT},
            Self::SelectLineEnd => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::SHIFT},
            Self::SelectLineStart => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::SHIFT},
            Self::SelectPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::SelectPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::SelectRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::SHIFT},
            Self::SelectUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SettingsOpen => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::TabClose(None) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabClose(Some(_)) => KeyBinding::disabled(),
            Self::TabCloseOthers(None) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::TabCloseOthers(Some(_)) => KeyBinding::disabled(),
            Self::TabGoto1 => KeyBinding{key: KeyCode::Digit1, modifiers: ModifiersState::CONTROL},
            Self::TabGoto2 => KeyBinding{key: KeyCode::Digit2, modifiers: ModifiersState::CONTROL},
            Self::TabGoto3 => KeyBinding{key: KeyCode::Digit3, modifiers: ModifiersState::CONTROL},
            Self::TabGoto4 => KeyBinding{key: KeyCode::Digit4, modifiers: ModifiersState::CONTROL},
            Self::TabGoto5 => KeyBinding{key: KeyCode::Digit5, modifiers: ModifiersState::CONTROL},
            Self::TabGoto6 => KeyBinding{key: KeyCode::Digit6, modifiers: ModifiersState::CONTROL},
            Self::TabGoto7 => KeyBinding{key: KeyCode::Digit7, modifiers: ModifiersState::CONTROL},
            Self::TabGoto8 => KeyBinding{key: KeyCode::Digit8, modifiers: ModifiersState::CONTROL},
            Self::TabGoto9 => KeyBinding{key: KeyCode::Digit9, modifiers: ModifiersState::CONTROL},
            Self::TabGotoFirst => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabGotoLast => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabGotoNext => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL},
            Self::TabGotoPrevious => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabNew(None) => KeyBinding{key: KeyCode::KeyT, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabNew(Some(_)) => KeyBinding::disabled(),
            Self::WindowFullscreen => KeyBinding{key: KeyCode::F11, modifiers: ModifiersState::empty()},
            Self::WindowMaximize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::WindowMinimize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PrefixMode => KeyBinding::disabled(),
            Self::PrefixInvalidCombination => KeyBinding::disabled(),
            Self::About => KeyBinding{key: KeyCode::F1, modifiers: ModifiersState::ALT},
            Self::Reset => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::CaptureScreenshot => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::Quit => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabPin(None) => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabPin(Some(_)) => KeyBinding::disabled(),
        }
    }

    #[cfg(target_os = "macos")]
    #[rustfmt::skip]
    fn default_direct_binding(self) -> KeyBinding {
        match self {
            Self::Clear => KeyBinding{key: KeyCode::KeyK, modifiers: ModifiersState::META},
            Self::ConfigReload => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::Copy => KeyBinding{key: KeyCode::KeyC, modifiers: ModifiersState::META},
            Self::FontSizeDecrease => KeyBinding{key: KeyCode::Minus, modifiers: ModifiersState::META},
            Self::FontSizeIncrease => KeyBinding{key: KeyCode::Equal, modifiers: ModifiersState::META},
            Self::FontSizeReset => KeyBinding{key: KeyCode::Digit0, modifiers: ModifiersState::META},
            Self::PaneBroadcast => KeyBinding{key: KeyCode::KeyB, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneClose => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::PaneCloseOthers => KeyBinding{key: KeyCode::KeyX, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneGotoDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::ALT},
            Self::PaneGotoLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::ALT},
            Self::PaneGotoRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::ALT},
            Self::PaneGotoUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::ALT},
            Self::PaneNewDown => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::PaneNewFloating => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneNewLeft => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneNewRight => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::META},
            Self::PaneNewStack => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::PaneNewUp => KeyBinding{key: KeyCode::Backslash, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::PaneResizeDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeEqualize => KeyBinding{key: KeyCode::KeyE, modifiers: ModifiersState::META},
            Self::PaneResizeLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneResizeUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::CONTROL | ModifiersState::ALT},
            Self::PaneSwapDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneSwapLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneSwapRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneSwapUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::PaneZoom => KeyBinding{key: KeyCode::Enter, modifiers: ModifiersState::META},
            Self::Paste => KeyBinding{key: KeyCode::KeyV, modifiers: ModifiersState::META},
            Self::Save => KeyBinding{key: KeyCode::KeyS, modifiers: ModifiersState::META},
            Self::ScrollBottom => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::CONTROL},
            Self::ScrollDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::ALT},
            Self::ScrollPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::ScrollPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::ScrollTop => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::CONTROL},
            Self::ScrollUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::ALT},
            Self::Search => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::META},
            Self::SelectAll => KeyBinding{key: KeyCode::KeyA, modifiers: ModifiersState::META},
            Self::SelectDown => KeyBinding{key: KeyCode::ArrowDown, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SelectLeft => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::SHIFT},
            Self::SelectLineEnd => KeyBinding{key: KeyCode::End, modifiers: ModifiersState::SHIFT},
            Self::SelectLineStart => KeyBinding{key: KeyCode::Home, modifiers: ModifiersState::SHIFT},
            Self::SelectPageDown => KeyBinding{key: KeyCode::PageDown, modifiers: ModifiersState::SHIFT},
            Self::SelectPageUp => KeyBinding{key: KeyCode::PageUp, modifiers: ModifiersState::SHIFT},
            Self::SelectRight => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::SHIFT},
            Self::SelectUp => KeyBinding{key: KeyCode::ArrowUp, modifiers: ModifiersState::ALT | ModifiersState::SHIFT},
            Self::SettingsOpen => KeyBinding{key: KeyCode::Comma, modifiers: ModifiersState::META},
            Self::TabClose(None) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::META},
            Self::TabClose(Some(_)) => KeyBinding::disabled(),
            Self::TabCloseOthers(None) => KeyBinding{key: KeyCode::KeyW, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::TabCloseOthers(Some(_)) => KeyBinding::disabled(),
            Self::TabGoto1 => KeyBinding{key: KeyCode::Digit1, modifiers: ModifiersState::META},
            Self::TabGoto2 => KeyBinding{key: KeyCode::Digit2, modifiers: ModifiersState::META},
            Self::TabGoto3 => KeyBinding{key: KeyCode::Digit3, modifiers: ModifiersState::META},
            Self::TabGoto4 => KeyBinding{key: KeyCode::Digit4, modifiers: ModifiersState::META},
            Self::TabGoto5 => KeyBinding{key: KeyCode::Digit5, modifiers: ModifiersState::META},
            Self::TabGoto6 => KeyBinding{key: KeyCode::Digit6, modifiers: ModifiersState::META},
            Self::TabGoto7 => KeyBinding{key: KeyCode::Digit7, modifiers: ModifiersState::META},
            Self::TabGoto8 => KeyBinding{key: KeyCode::Digit8, modifiers: ModifiersState::META},
            Self::TabGoto9 => KeyBinding{key: KeyCode::Digit9, modifiers: ModifiersState::META},
            Self::TabGotoFirst => KeyBinding{key: KeyCode::ArrowLeft, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::TabGotoLast => KeyBinding{key: KeyCode::ArrowRight, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::TabGotoNext => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL},
            Self::TabGotoPrevious => KeyBinding{key: KeyCode::Tab, modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT},
            Self::TabNew(None) => KeyBinding{key: KeyCode::KeyT, modifiers: ModifiersState::META},
            Self::TabNew(Some(_)) => KeyBinding::disabled(),
            Self::WindowFullscreen => KeyBinding{key: KeyCode::KeyF, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::WindowMaximize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::META | ModifiersState::CONTROL},
            Self::WindowMinimize => KeyBinding{key: KeyCode::KeyM, modifiers: ModifiersState::META},
            Self::PrefixMode => KeyBinding::disabled(),
            Self::PrefixInvalidCombination => KeyBinding::disabled(),
            Self::About => KeyBinding{key: KeyCode::F1, modifiers: ModifiersState::ALT},
            Self::Reset => KeyBinding{key: KeyCode::KeyR, modifiers: ModifiersState::META | ModifiersState::ALT},
            Self::CaptureScreenshot => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::Quit => KeyBinding{key: KeyCode::KeyQ, modifiers: ModifiersState::META},
            Self::TabPin(None) => KeyBinding{key: KeyCode::KeyP, modifiers: ModifiersState::META | ModifiersState::SHIFT},
            Self::TabPin(Some(_)) => KeyBinding::disabled(),
        }
    }
}

impl KeyBinding {
    fn disabled() -> Self {
        Self {
            key: KeyCode::Unidentified,
            modifiers: ModifiersState::empty(),
        }
    }
}
