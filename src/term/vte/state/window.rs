#[derive(Clone, Debug, Default)]
pub struct WindowState {
    pub title: String,
    pub icon_name: String,
    pub title_stack: Vec<String>,
    pub manipulation_pending: Option<(u16, Vec<u16>)>,
}
