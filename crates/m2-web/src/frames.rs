//! Frames counted a second at a time, for the line the map page draws over
//! the map.

/// Counts frames and says how many a second came over the last second
/// counted.
#[derive(Debug, Default)]
pub struct FrameRate {
    /// When the second being counted started, in milliseconds.
    since: Option<f64>,
    /// Frames since then.
    frames: u32,
    /// Frames a second over the last whole second counted.
    rate: Option<f64>,
}

impl FrameRate {
    /// A frame drawn at `now`, in milliseconds.
    pub fn frame(&mut self, now: f64) {
        let Some(since) = self.since else {
            self.since = Some(now);
            return;
        };
        self.frames += 1;
        let elapsed = now - since;
        if elapsed >= 1000.0 {
            self.rate = Some(f64::from(self.frames) * 1000.0 / elapsed);
            self.since = Some(now);
            self.frames = 0;
        }
    }

    /// Frames a second over the last second counted; none during the first.
    pub fn rate(&self) -> Option<f64> {
        self.rate
    }

    /// The rate in words, rounded: `42 frames a second`, `1 frame a
    /// second`; none during the first second.
    pub fn said(&self) -> Option<String> {
        let rate = self.rate?.round();
        let frames = if rate == 1.0 { "frame" } else { "frames" };
        Some(format!("{rate:.0} {frames} a second"))
    }
}
