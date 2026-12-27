use std::{fs, io, path::Path, process};

use serde::{Deserialize, Serialize};

use crate::manifest::QuickTerminalPosition;

pub const DEFAULT_WIDTH: f64 = 1.0;
pub const DEFAULT_HEIGHT: f64 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF64 {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizedSize {
    pub width: f64,
    pub height: f64,
}

impl Default for NormalizedSize {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
        }
    }
}

impl NormalizedSize {
    pub fn sanitized(self) -> Self {
        let width = if self.width.is_finite() {
            self.width.clamp(0.0, 1.0)
        } else {
            DEFAULT_WIDTH
        };
        let height = if self.height.is_finite() {
            self.height.clamp(0.0, 1.0)
        } else {
            DEFAULT_HEIGHT
        };
        Self { width, height }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthEdge {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickResizeHandle {
    pub width_edge: Option<WidthEdge>,
    pub height: bool,
}

/// Loads persisted geometry, falling back to defaults for missing/corrupt data.
pub fn load_geometry(path: &Path) -> NormalizedSize {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_saphyr::from_str::<NormalizedSize>(&raw).ok())
        .map(NormalizedSize::sanitized)
        .unwrap_or_default()
}

/// Atomically persists normalized Quick Terminal geometry.
pub fn save_geometry(path: &Path, size: NormalizedSize) -> io::Result<()> {
    let size = size.sanitized();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let yaml = serde_saphyr::to_string(&size).map_err(|err| io::Error::other(err.to_string()))?;
    let tmp = path.with_extension(format!("yaml.tmp.{}", process::id()));
    fs::write(&tmp, yaml)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)?;
    Ok(())
}

/// Computes the anchored window rect from normalized size and display work area.
pub fn anchor_rect(
    work: RectF64,
    size: NormalizedSize,
    anchor: QuickTerminalPosition,
    min_size: (f64, f64),
) -> RectF64 {
    let size = size.sanitized();
    let max_w = work.width.max(0.0);
    let max_h = work.height.max(0.0);
    let min_w = min_size.0.max(0.0).min(max_w);
    let min_h = min_size.1.max(0.0).min(max_h);
    let width = (work.width * size.width).clamp(min_w, max_w);
    let height = (work.height * size.height).clamp(min_h, max_h);
    let x = work.x + (work.width - width) * 0.5;
    let y = match anchor {
        QuickTerminalPosition::Top => work.y,
        QuickTerminalPosition::Bottom => work.y + work.height - height,
    };
    RectF64 {
        x,
        y,
        width,
        height,
    }
}

/// Hit-tests the invisible resize zones for a borderless Quick window.
/// `local_x`/`local_y` are window-relative logical coordinates.
pub fn hit_test_resize(
    local_x: f64,
    local_y: f64,
    window_width: f64,
    window_height: f64,
    anchor: QuickTerminalPosition,
    edge_zone: f64,
) -> Option<QuickResizeHandle> {
    let edge_zone = edge_zone.max(0.0);
    let width_edge = if local_x <= edge_zone {
        Some(WidthEdge::Left)
    } else if local_x >= window_width - edge_zone {
        Some(WidthEdge::Right)
    } else {
        None
    };
    let height = match anchor {
        QuickTerminalPosition::Top => local_y >= window_height - edge_zone,
        QuickTerminalPosition::Bottom => local_y <= edge_zone,
    };
    if width_edge.is_none() && !height {
        None
    } else {
        Some(QuickResizeHandle { width_edge, height })
    }
}

/// Applies a pointer drag delta to normalized geometry.
/// Width changes symmetrically around the display center; height stays anchored
/// to the selected screen edge.
pub fn resize_geometry(
    work: RectF64,
    start: NormalizedSize,
    anchor: QuickTerminalPosition,
    handle: QuickResizeHandle,
    delta: (f64, f64),
    min_size: (f64, f64),
) -> (NormalizedSize, RectF64) {
    let start = start.sanitized();
    let max_w = work.width.max(0.0);
    let max_h = work.height.max(0.0);
    let min_w = min_size.0.max(0.0).min(max_w);
    let min_h = min_size.1.max(0.0).min(max_h);

    let mut width = start.width * work.width;
    if let Some(edge) = handle.width_edge {
        let outward = match edge {
            WidthEdge::Left => -delta.0,
            WidthEdge::Right => delta.0,
        };
        width = (width + 2.0 * outward).clamp(min_w, max_w);
    }

    let mut height = start.height * work.height;
    if handle.height {
        let outward = match anchor {
            QuickTerminalPosition::Top => delta.1,
            QuickTerminalPosition::Bottom => -delta.1,
        };
        height = (height + outward).clamp(min_h, max_h);
    }

    let size = NormalizedSize {
        width: if max_w > 0.0 {
            width / max_w
        } else {
            start.width
        },
        height: if max_h > 0.0 {
            height / max_h
        } else {
            start.height
        },
    }
    .sanitized();
    let rect = anchor_rect(work, size, anchor, min_size);
    (size, rect)
}
