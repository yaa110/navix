use std::time::{Duration, Instant};

pub const SLIDE_DURATION: Duration = Duration::from_millis(120);

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlideAnimation {
    pub start_y: f64,
    pub target_y: f64,
    pub started_at: Instant,
    pub duration: Duration,
}

impl SlideAnimation {
    pub fn new(start_y: f64, target_y: f64, started_at: Instant) -> Self {
        Self {
            start_y,
            target_y,
            started_at,
            duration: SLIDE_DURATION,
        }
    }

    pub fn sample(&self, now: Instant) -> f64 {
        let duration = self.duration.as_secs_f64();
        if duration <= 0.0 {
            return self.target_y;
        }
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        let t = (elapsed / duration).clamp(0.0, 1.0);
        let eased = f64::from(ease_out_cubic(t as f32));
        self.start_y + (self.target_y - self.start_y) * eased
    }

    pub fn is_done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started_at) >= self.duration
    }

    pub fn reversed(&self, now: Instant, new_target_y: f64) -> Self {
        Self::new(self.sample(now), new_target_y, now)
    }
}
