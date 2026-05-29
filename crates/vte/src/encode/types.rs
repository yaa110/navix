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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModifyOtherKeys {
    Off,
    CursorKeys,
    FunctionKeys,
    OtherKeysNumeric,
    OtherKeysAll,
}

impl Default for ModifyOtherKeys {
    fn default() -> Self {
        Self::Off
    }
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
    (1, "Escape"),
    (2, "1"),
    (3, "2"),
    (4, "3"),
    (5, "4"),
    (6, "5"),
    (7, "6"),
    (8, "7"),
    (9, "8"),
    (10, "9"),
    (11, "0"),
    (12, "Minus"),
    (13, "Equal"),
    (14, "Backspace"),
    (15, "Tab"),
    (28, "Enter"),
    (29, "Control"),
    (42, "Shift"),
    (56, "Alt"),
    (57, "Space"),
    (58, "CapsLock"),
    (59, "F1"),
    (60, "F2"),
    (61, "F3"),
    (62, "F4"),
    (63, "F5"),
    (64, "F6"),
    (65, "F7"),
    (66, "F8"),
    (67, "F9"),
    (68, "F10"),
    (87, "F11"),
    (88, "F12"),
    (294, "Up"),
    (295, "Down"),
    (296, "Right"),
    (297, "Left"),
    (300, "Home"),
    (301, "End"),
    (302, "Insert"),
    (303, "Delete"),
    (304, "PageUp"),
    (305, "PageDown"),
    (311, "Super"),
];
