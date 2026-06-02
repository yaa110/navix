#[derive(Clone, Debug, Default)]
pub struct ClipboardState {
    pub data: String,
    pub dirty: bool,
    pub selection: Option<String>,
    pub selection_dirty: bool,
}
