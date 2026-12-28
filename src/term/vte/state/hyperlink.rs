use rustc_hash::FxHashMap;

#[derive(Clone, Debug, Default)]
pub struct HyperlinkState {
    pub current: Option<String>,
    pub current_id: u32,
    pub map: FxHashMap<String, u32>,
    /// Reverse lookup (`hyperlink_id -> URL`) published to `ScrollbackBuffer`
    /// for OSC 8 link hover/click (`Cmd` on macOS, `Ctrl` elsewhere).
    pub urls: FxHashMap<u32, String>,
    pub next_id: u32,
}
