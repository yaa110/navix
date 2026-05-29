/// Kitty keyboard protocol flag bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KittyFlags {
    pub disambiguate: bool,
    pub report_events: bool,
    pub report_alternates: bool,
    pub report_all: bool,
    pub report_associated: bool,
}

impl KittyFlags {
    pub fn from_bits(bits: u8) -> Self {
        Self {
            disambiguate: bits & 1 != 0,
            report_events: bits & 2 != 0,
            report_alternates: bits & 4 != 0,
            report_all: bits & 8 != 0,
            report_associated: bits & 16 != 0,
        }
    }

    pub fn to_bits(self) -> u8 {
        let mut bits = 0u8;
        if self.disambiguate {
            bits |= 1;
        }
        if self.report_events {
            bits |= 2;
        }
        if self.report_alternates {
            bits |= 4;
        }
        if self.report_all {
            bits |= 8;
        }
        if self.report_associated {
            bits |= 16;
        }
        bits
    }

    pub fn is_set(self) -> bool {
        self.to_bits() != 0
    }
}

pub const KITTY_FLAG_STACK_SIZE: usize = 8;

#[derive(Clone, Debug, Default)]
pub struct KittyKeyboard {
    pub flags: KittyFlags,
    flag_stack: [u8; KITTY_FLAG_STACK_SIZE],
    flag_stack_len: usize,
}

impl KittyKeyboard {
    pub fn push_flags(&mut self) -> bool {
        if self.flag_stack_len < KITTY_FLAG_STACK_SIZE {
            self.flag_stack[self.flag_stack_len] = self.flags.to_bits();
            self.flag_stack_len += 1;
            true
        } else {
            false
        }
    }

    pub fn pop_flags(&mut self) -> bool {
        if self.flag_stack_len > 0 {
            self.flag_stack_len -= 1;
            self.flags = KittyFlags::from_bits(self.flag_stack[self.flag_stack_len]);
            true
        } else {
            false
        }
    }

    pub fn set_flags(&mut self, op: u8, bits: u8) {
        match op {
            1 => self.flags = KittyFlags::from_bits(bits),
            2 => {
                let f = self.flags.to_bits() | bits;
                self.flags = KittyFlags::from_bits(f);
            },
            3 => {
                let f = self.flags.to_bits() & !bits;
                self.flags = KittyFlags::from_bits(f);
            },
            _ => {},
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ModifyOtherKeys {
    #[default]
    Off,
    CursorKeys,
    FunctionKeys,
    OtherKeysNumeric,
    OtherKeysAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum CursorShape {
    #[default]
    Default = 0,
    BlinkingBlock = 1,
    SteadyBlock = 2,
    BlinkingUnderline = 3,
    SteadyUnderline = 4,
    BlinkingBar = 5,
    SteadyBar = 6,
}

#[derive(Clone, Debug)]
pub struct KeyEncoderConfig {
    pub kitty_flags: KittyFlags,
    pub modify_other_keys: ModifyOtherKeys,
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub alt_sends_escape: bool,
    pub decbkm: bool,
}

impl Default for KeyEncoderConfig {
    fn default() -> Self {
        Self {
            kitty_flags: KittyFlags::default(),
            modify_other_keys: ModifyOtherKeys::Off,
            application_cursor: false,
            application_keypad: false,
            alt_sends_escape: true,
            decbkm: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Press,
    Repeat,
    Release,
}

pub type ModifierMask = u8;

pub const KITTY_KEY_MAP: &[(u32, &str)] = &[
    (57344, "Escape"),
    (49, "1"),
    (50, "2"),
    (51, "3"),
    (52, "4"),
    (53, "5"),
    (54, "6"),
    (55, "7"),
    (56, "8"),
    (57, "9"),
    (48, "0"),
    (45, "Minus"),
    (61, "Equal"),
    (57347, "Backspace"),
    (57346, "Tab"),
    (57345, "Enter"),
    (57418, "Control"),
    (57416, "Shift"),
    (57420, "Alt"),
    (32, "Space"),
    (57358, "CapsLock"),
    (57361, "F1"),
    (57362, "F2"),
    (57363, "F3"),
    (57364, "F4"),
    (57365, "F5"),
    (57366, "F6"),
    (57367, "F7"),
    (57368, "F8"),
    (57369, "F9"),
    (57370, "F10"),
    (57371, "F11"),
    (57372, "F12"),
    (57352, "Up"),
    (57353, "Down"),
    (57351, "Right"),
    (57350, "Left"),
    (57356, "Home"),
    (57357, "End"),
    (57348, "Insert"),
    (57349, "Delete"),
    (57354, "PageUp"),
    (57355, "PageDown"),
    (57422, "Super"),
];
