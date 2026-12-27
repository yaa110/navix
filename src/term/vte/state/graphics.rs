use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::super::types::SixelData;

/// Maximum total RGBA bytes stored per PTY (64 MiB).
pub const KITTY_MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Maximum number of active placements per PTY.
pub const KITTY_MAX_PLACEMENTS: usize = 1024;
/// Maximum raw decoded payload size for a single transmission (32 MiB).
pub const KITTY_MAX_PAYLOAD_BYTES: usize = 32 * 1024 * 1024;

/// Decoded RGBA8 image stored in a PTY's Kitty graphics cache.
#[derive(Clone, Debug)]
pub struct KittyImage {
    pub id: u32,
    pub number: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
    pub last_used: u64,
}

/// An inline image placement anchored to a terminal grid coordinate.
#[derive(Clone, Debug)]
pub struct KittyPlacement {
    pub image_id: u32,
    pub placement_id: u32,
    /// Absolute scrollback row (main screen, including already-evicted rows) or
    /// 0-based screen row (alt screen). Absolute main rows stay aligned with
    /// their content when scrollback evicts old rows; subtract
    /// `ScrollbackBuffer::first_row()` to get the current logical row.
    pub anchor_row: usize,
    pub anchor_col: usize,
    /// Whether this placement belongs to the alternate screen buffer.
    pub is_alt: bool,
    /// Source crop rectangle in pixels (`0` width/height = full image).
    pub src_x: u32,
    pub src_y: u32,
    pub src_w: u32,
    pub src_h: u32,
    /// Sub-cell offset in logical pixels inside the anchor cell.
    pub cell_x_offset: u32,
    pub cell_y_offset: u32,
    /// Target display size in terminal cells (derived from image pixels when
    /// `explicit_cols`/`explicit_rows` are 0; used for cursor and delete bounds).
    pub cols: u32,
    pub rows: u32,
    /// Explicit cell dimensions requested via `c=` / `r=` (`0` = native 1:1 pixels).
    pub explicit_cols: u32,
    pub explicit_rows: u32,
    /// Z-index (`< 0` renders behind text, `>= 0` renders above text).
    pub z_index: i32,
    /// Saved-history logical line index awaiting resolution after history
    /// preload. `None` for live placements.
    #[doc(hidden)]
    pub saved_line: Option<usize>,
    /// Wrapped row offset within `saved_line` awaiting resolution.
    #[doc(hidden)]
    pub saved_row_in_line: usize,
}

impl KittyPlacement {
    /// Maps a placement loaded from saved history from its logical history
    /// line descriptor onto an absolute scrollback row after the history lines
    /// have been prepended (and possibly rewrapped). Returns `false` when the
    /// referenced line no longer exists.
    pub fn resolve_restored_line(&mut self, line_spans: &[(usize, usize)]) -> bool {
        let Some(line) = self.saved_line.take() else {
            return true;
        };
        let Some(&(start_row, row_count)) = line_spans.get(line) else {
            return false;
        };
        let offset = self.saved_row_in_line.min(row_count.saturating_sub(1));
        self.anchor_row = start_row + offset;
        self.saved_row_in_line = 0;
        true
    }
}

/// Snapshot published to `ScrollbackBuffer` for GPU rendering.
#[derive(Clone, Debug, Default)]
pub struct KittyFrameData {
    pub images: Vec<KittyImage>,
    pub placements: Vec<KittyPlacement>,
}

/// In-progress multi-chunk (`m=1`) Kitty graphics transmission.
#[derive(Clone, Debug)]
pub struct KittyChunkState {
    pub action: u8,
    pub quiet: u8,
    pub format: u32,
    pub medium: u8,
    pub compression: u8,
    pub image_id: u32,
    pub image_number: u32,
    pub placement_id: u32,
    pub width: u32,
    pub height: u32,
    pub src_x: u32,
    pub src_y: u32,
    pub src_w: u32,
    pub src_h: u32,
    pub cell_x_offset: u32,
    pub cell_y_offset: u32,
    pub cols: u32,
    pub rows: u32,
    pub no_cursor_move: bool,
    pub z_index: i32,
    pub payload: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct GraphicsState {
    pub images: FxHashMap<u32, KittyImage>,
    pub placements: Vec<KittyPlacement>,
    pub next_image_id: u32,
    pub access_counter: u64,
    pub total_bytes: usize,
    pub chunk: Option<KittyChunkState>,
    /// Monotonic counter bumped whenever `images` or `placements` change.
    pub generation: u64,
    pub sixel_data: Option<SixelData>,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            images: FxHashMap::default(),
            placements: Vec::new(),
            next_image_id: 1,
            access_counter: 0,
            total_bytes: 0,
            chunk: None,
            generation: 0,
            sixel_data: None,
        }
    }
}

impl GraphicsState {
    pub fn alloc_id(&mut self, requested: u32) -> u32 {
        if requested != 0 {
            if requested >= self.next_image_id {
                self.next_image_id = requested.saturating_add(1).max(1);
            }
            requested
        } else {
            let mut id = self.next_image_id.max(1);
            while self.images.contains_key(&id) {
                id = id.wrapping_add(1).max(1);
            }
            self.next_image_id = id.wrapping_add(1).max(1);
            id
        }
    }

    pub fn insert_image(&mut self, mut img: KittyImage) {
        self.access_counter = self.access_counter.wrapping_add(1);
        img.last_used = self.access_counter;
        let new_bytes = img.rgba.len();

        if let Some(old) = self.images.remove(&img.id) {
            self.total_bytes = self.total_bytes.saturating_sub(old.rgba.len());
        }

        // Evict least-recently-used images if over the per-PTY budget.
        while self.total_bytes + new_bytes > KITTY_MAX_MEMORY_BYTES && !self.images.is_empty() {
            let oldest_id = self
                .images
                .values()
                .min_by_key(|e| e.last_used)
                .map(|e| e.id);
            let Some(evict_id) = oldest_id else {
                break;
            };
            if let Some(removed) = self.images.remove(&evict_id) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.rgba.len());
                self.placements.retain(|p| p.image_id != evict_id);
            }
        }

        self.total_bytes += new_bytes;
        self.images.insert(img.id, img);
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn add_placement(&mut self, placement: KittyPlacement) {
        if let Some(img) = self.images.get_mut(&placement.image_id) {
            self.access_counter = self.access_counter.wrapping_add(1);
            img.last_used = self.access_counter;
        }
        // Replace existing placement with the same (image_id, placement_id) if non-zero.
        if placement.placement_id != 0 {
            self.placements.retain(|p| {
                !(p.image_id == placement.image_id && p.placement_id == placement.placement_id)
            });
        }
        if self.placements.len() >= KITTY_MAX_PLACEMENTS {
            self.placements.remove(0);
        }
        self.placements.push(placement);
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn clear_screen_placements(&mut self, is_alt: bool) {
        let before = self.placements.len();
        self.placements.retain(|p| p.is_alt != is_alt);
        if self.placements.len() != before {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    pub fn clear_all(&mut self) {
        let had_any = !self.images.is_empty() || !self.placements.is_empty();
        self.images.clear();
        self.placements.clear();
        self.total_bytes = 0;
        self.chunk = None;
        self.sixel_data = None;
        if had_any {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    pub fn prune_unreferenced_images(&mut self) {
        let referenced: rustc_hash::FxHashSet<u32> =
            self.placements.iter().map(|p| p.image_id).collect();
        let before = self.images.len();
        self.images.retain(|id, img| {
            let keep = referenced.contains(id);
            if !keep {
                self.total_bytes = self.total_bytes.saturating_sub(img.rgba.len());
            }
            keep
        });
        if self.images.len() != before {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    pub fn snapshot(&self) -> KittyFrameData {
        KittyFrameData {
            images: self.images.values().cloned().collect(),
            placements: self.placements.clone(),
        }
    }
}
