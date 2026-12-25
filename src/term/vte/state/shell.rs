#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticZone {
    PromptStart,
    CommandStart,
    CommandExecuted,
    CommandFinished,
}

#[derive(Clone, Debug, Default)]
pub struct ShellState {
    pub markers: Vec<(usize, String)>,
    pub semantic_zones: Vec<(usize, SemanticZone)>,
    pub working_dir: Option<String>,
    pub notifications: Vec<(String, String)>,
    /// In-flight multi-chunk Kitty `OSC 99` notification `(id, title, body)`.
    pub pending_kitty_notify: Option<(String, String, String)>,
    pub progress: Option<(u8, u8)>,
}
