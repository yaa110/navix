/// Callback interface for handling terminal emulator actions.
pub trait Handler {
    /// Finalizes an Application Program Command (APC) sequence.
    fn apc_end(&mut self);
    /// Processes a byte within an APC sequence.
    fn apc_put(&mut self, byte: u8);
    /// Initiates an APC sequence.
    fn apc_start(&mut self);
    /// Dispatches a Control Sequence Introducer (CSI) command.
    fn csi_dispatch(&mut self, params: &[u16], intermediates: &[u8], final_byte: char);
    /// Initiates a Device Control String (DCS) sequence.
    fn dcs_hook(&mut self, params: &[u16], intermediates: &[u8], final_byte: char);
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

    /// Processes a string of printable characters.
    fn print_bulk(&mut self, s: &str) {
        for c in s.chars() {
            self.print(c);
        }
    }
}
