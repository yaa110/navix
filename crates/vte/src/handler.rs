/// Callback interface for handling terminal emulator actions.
pub trait Handler {
    /// Finalizes an Application Program Command (APC) sequence.
    fn apc_end(&mut self);
    /// Processes a byte within an APC sequence.
    fn apc_put(&mut self, byte: u8);
    /// Initiates an APC sequence.
    fn apc_start(&mut self);
    /// Dispatches a Control Sequence Introducer (CSI) command.
    fn csi_dispatch(
        &mut self,
        params: &[u16],
        subparams: u32,
        intermediates: &[u8],
        final_byte: char,
    );
    /// Initiates a Device Control String (DCS) sequence.
    fn dcs_hook(&mut self, params: &[u16], subparams: u32, intermediates: &[u8], final_byte: char);
    /// Processes a byte within a DCS sequence.
    fn dcs_put(&mut self, byte: u8);
    /// Finalizes a DCS sequence.
    fn dcs_unhook(&mut self);
    /// Dispatches an Escape (ESC) sequence.
    fn esc_dispatch(&mut self, intermediates: &[u8], final_byte: char);
    /// Executes a C0 or C1 control character.
    fn execute(&mut self, byte: u8);
    /// Finalizes an Operating System Command (OSC) sequence.
    fn osc_end(&mut self);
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
        _final_byte: char,
    ) {
    }
    fn dcs_hook(
        &mut self,
        _params: &[u16],
        _subparams: u32,
        _intermediates: &[u8],
        _final_byte: char,
    ) {
    }
    fn dcs_put(&mut self, _byte: u8) {}
    fn dcs_unhook(&mut self) {}
    fn esc_dispatch(&mut self, _intermediates: &[u8], _final_byte: char) {}
    fn execute(&mut self, _byte: u8) {}
    fn osc_end(&mut self) {}
    fn osc_put(&mut self, _byte: u8) {}
    fn osc_start(&mut self) {}
    fn print(&mut self, _c: char) {}
    fn print_ascii_bulk(&mut self, _bytes: &[u8]) {}
}
