use core::str;

use crate::{
    constants::{MAX_INTERMEDIATES, MAX_PARAMS},
    handler::Handler,
    parser::state::{ParserState, StringType},
    state::State,
    utils::find_non_printable,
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
            string_type: self.string_type,
        }
    }

    fn try_fast_path<H: Handler>(&mut self, data: &[u8], handler: &mut H) -> Option<(usize, ())> {
        if data.len() < 3 {
            return None;
        }

        if data[0] == 0x1b && data[1] == b'[' {
            match data[2] {
                b'H' => {
                    handler.csi_dispatch(&[], 0, &[], false, 'H');
                    return Some((3, ()));
                },
                b'J' => {
                    handler.csi_dispatch(&[], 0, &[], false, 'J');
                    return Some((3, ()));
                },
                b'm' => {
                    handler.csi_dispatch(&[], 0, &[], false, 'm');
                    return Some((3, ()));
                },
                b'K' => {
                    handler.csi_dispatch(&[], 0, &[], false, 'K');
                    return Some((3, ()));
                },
                _ => {},
            }

            if data.len() >= 4 && data[3] == b'm' && data[2] == b'0' {
                handler.csi_dispatch(&[0], 0, &[], false, 'm');
                return Some((4, ()));
            }
        }

        None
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
    }

    #[allow(clippy::manual_range_contains)]
    pub fn process<H: Handler>(&mut self, data: &[u8], handler: &mut H) {
        let mut i = 0;

        while i < data.len() {
            let opt_consumed = if self.state == State::Ground && self.utf8_len == 0 {
                self.try_fast_path(&data[i..], handler)
            } else {
                None
            };
            if let Some((consumed, _action)) = opt_consumed {
                i += consumed;
                continue;
            }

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
                            }
                            self.utf8_len = 0;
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

                if byte >= 0xc2 && byte < 0xf5 {
                    let mut end = i;
                    while end < data.len() {
                        let b = data[end];
                        if b < 0x20 || b == 0x7f {
                            break;
                        }
                        end += 1;
                    }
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
        if byte == 0x1b || byte == 0x9c {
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
        if byte == 0x18 || byte == 0x1a {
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
            handler.execute(byte);
            self.state = State::Ground;
            return;
        }

        let packed = crate::transitions::TRANSITIONS
            .get(self.state as usize)
            .and_then(|row| row.get(byte as usize))
            .copied()
            .unwrap_or(0u16);
        let action = (packed >> 8) as u8;
        let next_state = (packed & 0xff) as u8;
        let next = crate::transitions::u8_to_state(next_state);
        if matches!(next, State::CsiIgnore | State::DcsIgnore)
            && !matches!(self.state, State::CsiIgnore | State::DcsIgnore)
        {
            self.ignore = true;
        }
        self.perform_action(action, byte, handler);
        self.state = next;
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
                if self.params_len == 0 {
                    self.params_len = 1;
                }
                if byte == b';' || byte == b':' {
                    if self.params_len < MAX_PARAMS {
                        if byte == b':' {
                            self.subparams |= 1 << self.params_len;
                        }
                        self.params_len += 1;
                    } else {
                        self.ignore = true;
                    }
                } else if self.params_len > 0 && self.params_len <= MAX_PARAMS {
                    let idx = self.params_len - 1;
                    let val = &mut self.params[idx];
                    *val = val.saturating_mul(10).saturating_add((byte - b'0') as u16);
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
