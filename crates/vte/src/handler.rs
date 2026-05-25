pub trait Handler {
    fn apc_end(&mut self);
    fn apc_put(&mut self, byte: u8);
    fn apc_start(&mut self);
    fn csi_dispatch(&mut self, params: &[u16], intermediates: &[u8], final_byte: char);
    fn dcs_hook(&mut self, params: &[u16], intermediates: &[u8], final_byte: char);
    fn dcs_put(&mut self, byte: u8);
    fn dcs_unhook(&mut self);
    fn esc_dispatch(&mut self, intermediates: &[u8], final_byte: char);
    fn execute(&mut self, byte: u8);
    fn osc_end(&mut self);
    fn osc_put(&mut self, byte: u8);
    fn osc_start(&mut self);
    fn print(&mut self, c: char);

    fn print_bulk(&mut self, s: &str) {
        for c in s.chars() {
            self.print(c);
        }
    }
}
