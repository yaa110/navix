use zepix_vte::{CursorShape, KittyKeyboard, ModifyOtherKeys};

#[derive(Clone, Debug)]
pub struct CursorState {
    pub shape: CursorShape,
    pub color: Option<(u8, u8, u8)>,
    pub visible: bool,
    /// `Some(true/false)` when the application explicitly set DEC blink mode
    /// (ATT610 / `CSI ?12 h/l`), `None` to use the configured/shape default.
    pub blink: Option<bool>,
}

impl Default for CursorState {
    fn default() -> Self {
        Self {
            shape: CursorShape::Default,
            color: None,
            visible: true,
            blink: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct KeyboardState {
    pub kitty_keyboard: KittyKeyboard,
    pub modify_other_keys: ModifyOtherKeys,
}

impl Default for KeyboardState {
    fn default() -> Self {
        Self {
            kitty_keyboard: KittyKeyboard::default(),
            modify_other_keys: ModifyOtherKeys::Off,
        }
    }
}
