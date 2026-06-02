use rustc_hash::FxHashMap;

#[derive(Clone, Debug, Default)]
pub struct HyperlinkState {
    pub current: Option<String>,
    pub current_id: u32,
    pub map: FxHashMap<String, u32>,
    pub next_id: u32,
}
