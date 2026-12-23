//! Small easing/tween helpers for compositor animations （動き）.
//!
//! Deliberately tiny and dependency-free: a [`Tween`] interpolates
//! one `f64` (a scroll offset, a slide offset, a window coordinate)
//! from `from` to `to` over a fixed duration with an ease-out cubic
//! curve — fast at first, settling gently, like a train braking
//! into a station. The workspace owns the tweens and advances them
//! once per frame from `Compositor::refresh`, which both backends
//! already call after presenting a frame, so no extra timer or
//! redraw scheduling is needed: when no tween is active, nothing
//! here runs and nothing is repositioned.
//!
//! Only window *positions* are animated. Sizes are configured to
//! their final value immediately, so clients never see a stream of
//! resize configures during an animation.

use std::time::{Duration, Instant};

/// Ease-out cubic: `1 - (1 - t)^3`, with `t` clamped to `0..=1`.
/// Starts fast and decelerates into the target.
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// One animated scalar value.
#[derive(Debug, Clone, Copy)]
pub struct Tween {
    from: f64,
    to: f64,
    start: Instant,
    duration: Duration,
}

impl Tween {
    pub fn new(from: f64, to: f64, start: Instant, duration: Duration) -> Self {
        Self {
            from,
            to,
            start,
            duration,
        }
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    /// Interpolated value at `now`. Before `start` this is `from`;
    /// at or after `start + duration` it is exactly `to`.
    pub fn value(&self, now: Instant) -> f64 {
        if self.duration.is_zero() {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.start);
        let t = elapsed.as_secs_f64() / self.duration.as_secs_f64();
        if t >= 1.0 {
            self.to
        } else {
            self.from + (self.to - self.from) * ease_out_cubic(t)
        }
    }

    pub fn done(&self, now: Instant) -> bool {
        self.duration.is_zero() || now.saturating_duration_since(self.start) >= self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_endpoints_and_shape() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        // Clamped outside the range.
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        // Ease-out: past halfway at t=0.5, monotonic.
        assert!(ease_out_cubic(0.5) > 0.5);
        let mut prev = 0.0;
        for i in 1..=10 {
            let v = ease_out_cubic(i as f64 / 10.0);
            assert!(v > prev, "not monotonic at {i}");
            prev = v;
        }
    }

    #[test]
    fn tween_interpolates_and_finishes() {
        let start = Instant::now();
        let tween = Tween::new(100.0, 300.0, start, Duration::from_millis(200));
        assert_eq!(tween.value(start), 100.0);
        assert!(!tween.done(start));
        let mid = tween.value(start + Duration::from_millis(100));
        assert!(mid > 200.0 && mid < 300.0, "mid={mid}");
        let end = start + Duration::from_millis(200);
        assert_eq!(tween.value(end), 300.0);
        assert!(tween.done(end));
        // Long after the end it stays exactly on target.
        assert_eq!(tween.value(end + Duration::from_secs(5)), 300.0);
        assert_eq!(tween.target(), 300.0);
    }

    #[test]
    fn zero_duration_tween_is_instant() {
        let start = Instant::now();
        let tween = Tween::new(0.0, 42.0, start, Duration::ZERO);
        assert_eq!(tween.value(start), 42.0);
        assert!(tween.done(start));
    }

    #[test]
    fn tween_runs_backwards_too() {
        let start = Instant::now();
        let tween = Tween::new(640.0, 0.0, start, Duration::from_millis(100));
        let mid = tween.value(start + Duration::from_millis(50));
        assert!(mid > 0.0 && mid < 320.0, "mid={mid}");
        assert_eq!(tween.value(start + Duration::from_millis(100)), 0.0);
    }
}
