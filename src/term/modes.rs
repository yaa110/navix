use std::sync::{Arc, Mutex};

use crate::term::KeyboardEncoder;

/// Terminal mode state shared between the PTY worker and GUI thread
/// for keyboard and mouse encoding.
#[derive(Default)]
pub struct TerminalModes(pub Arc<Mutex<KeyboardEncoder>>);

impl TerminalModes {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(KeyboardEncoder::default())))
    }
}

impl Clone for TerminalModes {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}
