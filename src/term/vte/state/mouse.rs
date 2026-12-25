#[derive(Clone, Debug, Default)]
pub struct MouseState {
    pub tracking_mode: u8,
    pub encoding: u8,
    pub shape: Option<String>,
    pub shape_stack: Vec<Option<String>>,
}
