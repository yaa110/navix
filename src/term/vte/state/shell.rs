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
    pub progress: Option<(u8, u8)>,
}
