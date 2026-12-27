use core::str;

use crate::{
    constants::{MAX_INTERMEDIATES, MAX_PARAMS},
    handler::Handler,
    parser::state::{ParserState, StringType},
    state::State,
    transitions,
    transitions::TRANSITIONS,
    utils::{find_control_or_del, find_non_printable},
};

pub struct ParserContext {
    state: State,
    params: [u16; MAX_PARAMS],
    params_len: usize,
    subparams: u32,
    intermediates: [u8; MAX_INTERMEDIATES],
    intermediates_len: usize,
    ignore: bool,
    utf8_buffer: [u8; 4],
    utf8_len: usize,
    utf8_needed: usize,
    string_utf8_rem: u8,
    string_type: StringType,
}

impl ParserContext {
    pub fn from_state(state: &ParserState) -> Self {
        ParserContext {
            state: state.state,
            params: state.params,
            params_len: state.params_len,
            subparams: state.subparams,
            intermediates: state.intermediates,
            intermediates_len: state.intermediates_len,
            ignore: state.ignore,
            utf8_buffer: state.utf8_buffer,
            utf8_len: state.utf8_len,
            utf8_needed: state.utf8_needed,
            string_utf8_rem: state.string_utf8_rem,
            string_type: state.string_type,
        }
    }

    pub fn into_state(self) -> ParserState {
        ParserState {
            state: self.state,
            params: self.params,
            params_len: self.params_len,
            subparams: self.subparams,
            intermediates: self.intermediates,
            intermediates_len: self.intermediates_len,
            ignore: self.ignore,
            utf8_buffer: self.utf8_buffer,
            utf8_len: self.utf8_len,
            utf8_needed: self.utf8_needed,
            string_utf8_rem: self.string_utf8_rem,
            string_type: self.string_type,
        }
    }

    fn clear(&mut self) {
        let pl = self.params_len;
        if pl > 0 {
            self.params[..pl].fill(0);
        }
        if self.intermediates_len > 0 {
            self.intermediates[..self.intermediates_len].fill(0);
        }
        self.params_len = 0;
        self.subparams = 0;
        self.intermediates_len = 0;
        self.ignore = false;
        self.string_utf8_rem = 0;
    }

    #[allow(clippy::manual_range_contains)]
    pub fn process<H: Handler>(&mut self, data: &[u8], handler: &mut H) {
        let mut i = 0;

        while i < data.len() {
            let byte = data[i];

            if self.state == State::Ground {
                if self.utf8_len > 0 {
                    if (byte & 0xc0) == 0x80 {
                        self.utf8_buffer[self.utf8_len] = byte;
                        self.utf8_len += 1;
                        if self.utf8_len == self.utf8_needed {
                            if let Ok(s) = str::from_utf8(&self.utf8_buffer[..self.utf8_len])
                                && let Some(c) = s.chars().next()
                            {
                                handler.print(c);
                            } else {
                                handler.print(char::REPLACEMENT_CHARACTER);
                            }
                            self.utf8_len = 0;
                            self.utf8_needed = 0;
                        }
                        i += 1;
                        continue;
                    } else {
                        handler.print(char::REPLACEMENT_CHARACTER);
                        self.utf8_len = 0;
                        self.utf8_needed = 0;
                        continue;
                    }
                }

                if byte >= 0x20 && byte <= 0x7e {
                    let end = find_non_printable(data, i);
                    handler.print_ascii_bulk(&data[i..end]);
                    i = end;
                    continue;
                }

                // Ultra-fast Ground-state control & CSI (`ESC [`) dispatch:
                // avoids `advance()` + `TRANSITIONS` table lookups on the
                // hottest terminal bytes (\n, \r, and CSI SGR/CUP/erase).
                if byte == 0x0a {
                    let start = i;
                    i += 1;
                    while i < data.len() && data[i] == 0x0a {
                        i += 1;
                    }
                    let count = i - start;
                    if count == 1 {
                        handler.execute(0x0a);
                    } else {
                        handler.execute_newlines(count);
                    }
                    continue;
                }
                if byte == 0x0d || byte == 0x08 || byte == 0x09 {
                    handler.execute(byte);
                    i += 1;
                    continue;
                }

                if byte == 0x1b
                    && i + 2 < data.len()
                    && data[i + 1] == b'['
                    && let Some(next_i) = self.try_fast_csi(data, i + 2, handler)
                {
                    i = next_i;
                    continue;
                }

                if byte >= 0xc2 && byte < 0xf5 {
                    let end = find_control_or_del(data, i);
                    match str::from_utf8(&data[i..end]) {
                        Ok(s) => {
                            handler.print_bulk(s);
                            i = end;
                            continue;
                        },
                        Err(e) => {
                            let valid = e.valid_up_to();
                            if valid > 0 {
                                let s = unsafe { str::from_utf8_unchecked(&data[i..i + valid]) };
                                handler.print_bulk(s);
                                i += valid;
                                continue;
                            }
                        },
                    }
                    let seq_len = if byte < 0xe0 {
                        2
                    } else if byte < 0xf0 {
                        3
                    } else {
                        4
                    };

                    if i + seq_len <= data.len() {
                        let all_cont = data[i + 1..i + seq_len].iter().all(|&b| b & 0xc0 == 0x80);
                        if all_cont
                            && let Ok(s) = str::from_utf8(&data[i..i + seq_len])
                            && let Some(c) = s.chars().next()
                        {
                            handler.print(c);
                            i += seq_len;
                            continue;
                        }
                    }
                }
            }

            self.advance(byte, handler);
            i += 1;
        }
    }

    fn advance<H: Handler>(&mut self, byte: u8, handler: &mut H) {
        let in_string = matches!(
            self.state,
            State::OscString | State::DcsPassthrough | State::SosPmApcString
        );
        // Inside OSC/DCS/APC strings, UTF-8 multi-byte characters frequently
        // contain 0x9c as a continuation byte (e.g. `✓` = E2 9C 93,
        // `✦` = E2 9C A6, `✨` = E2 9C A8, `Ü` = C3 9C). Never let a UTF-8
        // continuation 0x9c prematurely terminate the control string as C1 ST.
        let is_utf8_cont_9c = in_string && byte == 0x9c && self.string_utf8_rem > 0;

        if byte == 0x1b || (byte == 0x9c && !is_utf8_cont_9c) {
            if self.utf8_len > 0 {
                handler.print(char::REPLACEMENT_CHARACTER);
                self.utf8_len = 0;
                self.utf8_needed = 0;
            }
            match self.state {
                State::OscString => handler.osc_end_with(false),
                State::DcsPassthrough => handler.dcs_unhook(),
                State::SosPmApcString => self.end_string(handler),
                _ => {},
            }
            self.clear();
            self.state = if byte == 0x1b {
                State::Escape
            } else {
                State::Ground
            };
            return;
        }
        if in_string {
            if self.string_utf8_rem > 0 && (byte & 0xc0) == 0x80 {
                self.string_utf8_rem -= 1;
            } else if (0xc2..=0xdf).contains(&byte) {
                self.string_utf8_rem = 1;
            } else if (0xe0..=0xef).contains(&byte) {
                self.string_utf8_rem = 2;
            } else if (0xf0..=0xf4).contains(&byte) {
                self.string_utf8_rem = 3;
            } else {
                self.string_utf8_rem = 0;
            }
        }
        if byte == 0x18 || byte == 0x1a {
            if self.utf8_len > 0 {
                handler.print(char::REPLACEMENT_CHARACTER);
                self.utf8_len = 0;
                self.utf8_needed = 0;
            }
            // CAN / SUB abort any in-progress control string without dispatching it.
            self.clear();
            handler.execute(byte);
            self.state = State::Ground;
            return;
        }

        let packed = TRANSITIONS[self.state as usize][byte as usize];
        let action = (packed >> 8) as u8;
        let next_state = (packed & 0xff) as u8;
        let next = transitions::u8_to_state(next_state);
        if matches!(next, State::CsiIgnore | State::DcsIgnore)
            && !matches!(self.state, State::CsiIgnore | State::DcsIgnore)
        {
            self.ignore = true;
        }
        self.perform_action(action, byte, handler);
        self.state = next;
    }

    /// Zero-table-lookup fast path for common complete CSI sequences
    /// (`ESC [ [?><=] [digits / ; / :]* <final 0x40..=0x7e>`). Returns
    /// `Some(next_index)` on success, or `None` to fall back to the full
    /// byte-by-byte state machine for split/unusual sequences.
    #[inline]
    fn try_fast_csi<H: Handler>(
        &mut self,
        data: &[u8],
        start: usize,
        handler: &mut H,
    ) -> Option<usize> {
        let len = data.len();
        let mut j = start;
        let mut params = [0u16; MAX_PARAMS];
        let mut params_len = 0usize;
        let mut subparams = 0u32;
        let mut interm = [0u8; MAX_INTERMEDIATES];
        let mut interm_len = 0usize;

        // Optional single private marker (? > < =).
        let first = data[j];
        if matches!(first, b'?' | b'>' | b'<' | b'=') {
            interm[0] = first;
            interm_len = 1;
            j += 1;
        }

        while j < len {
            let b = data[j];
            if b.is_ascii_digit() {
                if params_len == 0 {
                    params_len = 1;
                }
                let val = &mut params[params_len - 1];
                *val = val.saturating_mul(10).saturating_add((b - b'0') as u16);
                j += 1;
            } else if b == b';' || b == b':' {
                if params_len == 0 {
                    params_len = 1;
                }
                if params_len >= MAX_PARAMS {
                    return None;
                }
                if b == b':' {
                    subparams |= 1 << params_len;
                }
                params_len += 1;
                j += 1;
            } else if (0x40..=0x7e).contains(&b) {
                handler.csi_dispatch(
                    &params[..params_len],
                    subparams,
                    &interm[..interm_len],
                    false,
                    b as char,
                );
                return Some(j + 1);
            } else {
                // Intermediate byte (0x20..=0x2f), C0 control, or malformed:
                // defer to full VT state machine.
                return None;
            }
        }
        None
    }

    fn end_string<H: Handler>(&self, handler: &mut H) {
        match self.string_type {
            StringType::Apc => handler.apc_end(),
            StringType::Pm => handler.pm_end(),
            StringType::Sos => handler.sos_end(),
        }
    }

    fn put_string<H: Handler>(&self, byte: u8, handler: &mut H) {
        match self.string_type {
            StringType::Apc => handler.apc_put(byte),
            StringType::Pm => handler.pm_put(byte),
            StringType::Sos => handler.sos_put(byte),
        }
    }

    fn start_string<H: Handler>(&mut self, byte: u8, handler: &mut H) {
        self.string_type = match byte {
            0x98 | b'X' => StringType::Sos,
            0x9e | b'Y' => StringType::Pm,
            _ => StringType::Apc,
        };
        match self.string_type {
            StringType::Apc => handler.apc_start(),
            StringType::Pm => handler.pm_start(),
            StringType::Sos => handler.sos_start(),
        }
    }

    fn perform_action<H: Handler>(&mut self, action: u8, byte: u8, handler: &mut H) {
        match action {
            1 => self.handle_print(byte, handler),
            2 => {
                handler.execute(byte);
            },
            3 => self.clear(),
            4 => {
                if self.intermediates_len < MAX_INTERMEDIATES {
                    self.intermediates[self.intermediates_len] = byte;
                    self.intermediates_len += 1;
                } else {
                    self.ignore = true;
                }
            },
            5 => {
                if self.ignore {
                    // ignore further bytes
                } else if byte == b';' || byte == b':' {
                    if self.params_len == 0 {
                        self.params_len = 1;
                    }
                    if self.params_len < MAX_PARAMS {
                        if byte == b':' {
                            self.subparams |= 1 << self.params_len;
                        }
                        self.params_len += 1;
                    } else {
                        self.ignore = true;
                    }
                } else if byte.is_ascii_digit() {
                    if self.params_len == 0 {
                        self.params_len = 1;
                    }
                    if self.params_len <= MAX_PARAMS {
                        let idx = self.params_len - 1;
                        let val = &mut self.params[idx];
                        *val = val.saturating_mul(10).saturating_add((byte - b'0') as u16);
                    } else {
                        self.ignore = true;
                    }
                } else {
                    self.ignore = true;
                }
            },
            6 => {
                let ignore = self.ignore;
                handler.esc_dispatch(
                    &self.intermediates[..self.intermediates_len],
                    ignore,
                    byte as char,
                );
            },
            7 => {
                let ignore = self.ignore;
                handler.csi_dispatch(
                    &self.params[..self.params_len],
                    self.subparams,
                    &self.intermediates[..self.intermediates_len],
                    ignore,
                    byte as char,
                );
            },
            8 => {
                let ignore = self.ignore;
                handler.dcs_hook(
                    &self.params[..self.params_len],
                    self.subparams,
                    &self.intermediates[..self.intermediates_len],
                    ignore,
                    byte as char,
                );
            },
            9 => handler.dcs_put(byte),
            10 => handler.osc_start(),
            11 => handler.osc_put(byte),
            12 => handler.osc_end_with(true),
            13 => self.start_string(byte, handler),
            14 => self.put_string(byte, handler),
            _ => {
                self.utf8_len = 0;
                self.utf8_needed = 0;
            },
        }
    }

    fn handle_print<H: Handler>(&mut self, byte: u8, handler: &mut H) {
        if self.utf8_len == 0 {
            if byte <= 0x7f {
                handler.print(byte as char);
            } else if (0xc2..=0xdf).contains(&byte) {
                self.utf8_needed = 2;
                self.utf8_buffer[0] = byte;
                self.utf8_len = 1;
            } else if (0xe0..=0xef).contains(&byte) {
                self.utf8_needed = 3;
                self.utf8_buffer[0] = byte;
                self.utf8_len = 1;
            } else if (0xf0..=0xf4).contains(&byte) {
                self.utf8_needed = 4;
                self.utf8_buffer[0] = byte;
                self.utf8_len = 1;
            } else {
                handler.print(char::REPLACEMENT_CHARACTER);
            }
        } else if (byte & 0xc0) == 0x80 {
            self.utf8_buffer[self.utf8_len] = byte;
            self.utf8_len += 1;
            if self.utf8_len == self.utf8_needed {
                if let Ok(s) = str::from_utf8(&self.utf8_buffer[..self.utf8_len]) {
                    if let Some(c) = s.chars().next() {
                        handler.print(c);
                    }
                } else {
                    handler.print(char::REPLACEMENT_CHARACTER);
                }
                self.utf8_len = 0;
                self.utf8_needed = 0;
            }
        } else {
            handler.print(char::REPLACEMENT_CHARACTER);
            self.utf8_len = 0;
            self.utf8_needed = 0;
            self.handle_print(byte, handler);
        }
    }
}
