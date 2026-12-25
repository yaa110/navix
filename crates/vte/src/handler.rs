/// Callback interface for handling terminal emulator actions.
pub trait Handler {
    /// Finalizes an Application Program Command (APC) sequence.
    fn apc_end(&mut self);
    /// Processes a byte within an APC sequence.
    fn apc_put(&mut self, byte: u8);
    /// Initiates an APC sequence.
    fn apc_start(&mut self);
    /// Dispatches a Control Sequence Introducer (CSI) command.
    ///
    /// `ignore` is set when the sequence exceeded parser limits (for example too
    /// many parameters or intermediates) and should be treated as invalid.
    fn csi_dispatch(
        &mut self,
        params: &[u16],
        subparams: u32,
        intermediates: &[u8],
        ignore: bool,
        final_byte: char,
    );
    /// Initiates a Device Control String (DCS) sequence.
    ///
    /// `ignore` is set when the sequence exceeded parser limits and should be
    /// treated as invalid.
    fn dcs_hook(
        &mut self,
        params: &[u16],
        subparams: u32,
        intermediates: &[u8],
        ignore: bool,
        final_byte: char,
    );
    /// Processes a byte within a DCS sequence.
    fn dcs_put(&mut self, byte: u8);
    /// Finalizes a DCS sequence.
    fn dcs_unhook(&mut self);
    /// Dispatches an Escape (ESC) sequence.
    ///
    /// `ignore` is set when the sequence exceeded parser limits and should be
    /// treated as invalid.
    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, final_byte: char);
    /// Executes a C0 or C1 control character.
    fn execute(&mut self, byte: u8);
    /// Executes `count` consecutive LF (`0x0a`) control characters in one batch.
    fn execute_newlines(&mut self, count: usize) {
        for _ in 0..count {
            self.execute(0x0a);
        }
    }
    /// Finalizes an Operating System Command (OSC) sequence.
    fn osc_end(&mut self);
    /// Finalizes an OSC sequence, indicating whether it was terminated by BEL (0x07).
    ///
    /// Defaults to [`Handler::osc_end`] for compatibility.
    fn osc_end_with(&mut self, _bell_terminated: bool) {
        self.osc_end();
    }
    /// Processes a byte within an OSC sequence.
    fn osc_put(&mut self, byte: u8);
    /// Initiates an OSC sequence.
    fn osc_start(&mut self);
    /// Processes a single printable character.
    fn print(&mut self, c: char);
    /// Finalizes a Privacy Message (PM) sequence.
    fn pm_end(&mut self) {}
    /// Processes a byte within a PM sequence.
    fn pm_put(&mut self, _byte: u8) {}
    /// Initiates a Privacy Message (PM) sequence.
    fn pm_start(&mut self) {}
    /// Finalizes a Start of String (SOS) sequence.
    fn sos_end(&mut self) {}
    /// Processes a byte within an SOS sequence.
    fn sos_put(&mut self, _byte: u8) {}
    /// Initiates a Start of String (SOS) sequence.
    fn sos_start(&mut self) {}

    /// Processes a string of printable characters.
    fn print_bulk(&mut self, s: &str) {
        for c in s.chars() {
            self.print(c);
        }
    }

    /// Processes a slice of ASCII printable bytes (0x20-0x7E) directly,
    /// avoiding UTF-8 decode overhead on the hot path.
    fn print_ascii_bulk(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.print(b as char);
        }
    }

    /// Whether parsing should stop early (e.g. after synchronized-update markers).
    ///
    /// Checked at safe boundaries by parser implementations that support early
    /// termination. Default is `false`.
    fn terminated(&self) -> bool {
        false
    }
}

pub struct NoopHandler;

impl Handler for NoopHandler {
    fn apc_end(&mut self) {}
    fn apc_put(&mut self, _byte: u8) {}
    fn apc_start(&mut self) {}
    fn csi_dispatch(
        &mut self,
        _params: &[u16],
        _subparams: u32,
        _intermediates: &[u8],
        _ignore: bool,
        _final_byte: char,
    ) {
    }
    fn dcs_hook(
        &mut self,
        _params: &[u16],
        _subparams: u32,
        _intermediates: &[u8],
        _ignore: bool,
        _final_byte: char,
    ) {
    }
    fn dcs_put(&mut self, _byte: u8) {}
    fn dcs_unhook(&mut self) {}
    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _final_byte: char) {}
    fn execute(&mut self, _byte: u8) {}
    fn osc_end(&mut self) {}
    fn osc_put(&mut self, _byte: u8) {}
    fn osc_start(&mut self) {}
    fn print(&mut self, _c: char) {}
    fn print_ascii_bulk(&mut self, _bytes: &[u8]) {}
}
