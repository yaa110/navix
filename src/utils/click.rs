use std::time::Instant;

const DEFAULT_DURATION_MS: u64 = 500;
const DEFAULT_DISTANCE: f32 = 5.0;

/// Detector for double-click mouse events.
pub struct DoubleClick {
    last_click: Option<(Instant, f32, f32)>,
    duration_ms: u64,
    distance: f32,
}

impl DoubleClick {
    /// Creates a new double-click detector with default thresholds.
    pub fn new() -> Self {
        Self {
            last_click: None,
            duration_ms: DEFAULT_DURATION_MS,
            distance: DEFAULT_DISTANCE,
        }
    }

    /// Sets the maximum duration between clicks.
    pub fn with_duration_ms(mut self, ms: u64) -> Self {
        self.duration_ms = ms;
        self
    }

    /// Sets the maximum pixel distance between clicks.
    pub fn with_distance(mut self, d: f32) -> Self {
        self.distance = d;
        self
    }

    /// Checks if a click at the given coordinates constitutes a double-click.
    pub fn check(&mut self, x: f32, y: f32) -> bool {
        let now = Instant::now();
        if let Some((time, lx, ly)) = self.last_click {
            if now.duration_since(time).as_millis() as u64 <= self.duration_ms
                && (x - lx).abs() <= self.distance
                && (y - ly).abs() <= self.distance
            {
                self.last_click = None;
                return true;
            }
            self.last_click = Some((now, x, y));
            return false;
        }
        self.last_click = Some((now, x, y));
        false
    }

    /// Resets the detector state.
    pub fn reset(&mut self) {
        self.last_click = None;
    }
}

impl Default for DoubleClick {
    fn default() -> Self {
        Self::new()
    }
}
