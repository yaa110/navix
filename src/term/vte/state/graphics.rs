use super::super::types::{KittyAction, SixelData};

#[derive(Clone, Debug, Default)]
pub struct GraphicsState {
    pub kitty_actions: Vec<KittyAction>,
    pub sixel_data: Option<SixelData>,
}
