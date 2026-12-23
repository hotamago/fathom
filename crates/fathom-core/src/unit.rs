//! A unit is one piece of hardware (or one kernel file) that is read as a whole.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::metric::Metric;

/// The hardware is gone; look for hardware again.
#[derive(Debug, PartialEq, Eq)]
pub struct Gone;

pub trait Unit: Send {
    /// Read the metrics with `want[i]` set into `out[i]` (same order as in [`Found::metrics`]). `out` is NaN on entry.
    fn sample(&mut self, now: Instant, want: &[bool], out: &mut [f64]) -> Result<(), Gone>;

    /// Nobody has asked for this unit for a while: let go of handles that cost memory or keep a device busy.
    fn rest(&mut self) {}
}

/// A unit together with everything known about it without sampling.
pub struct Found {
    /// Name of the unit in logs and in the `Slow` property.
    pub key: String,
    /// Changes when the same key means other hardware. A unit is kept while key and identity stay the same.
    pub identity: String,
    pub metrics: Vec<Metric>,
    pub info: Vec<(String, String)>,
    /// Values do not change faster than this, or reading them is not free.
    pub min_period: Duration,
    /// How long the others wait for this unit before it is moved out of their way.
    pub patience: Duration,
    pub unit: Box<dyn Unit>,
}

impl Found {
    pub fn new(key: impl Into<String>, metrics: Vec<Metric>, unit: impl Unit + 'static) -> Self {
        Self {
            key: key.into(),
            identity: String::new(),
            metrics,
            info: Vec::new(),
            min_period: Duration::ZERO,
            patience: Duration::from_millis(250),
            unit: Box::new(unit),
        }
    }

    pub fn identity(mut self, identity: impl Into<String>) -> Self {
        self.identity = identity.into();
        self
    }

    pub fn info(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.info.push((key.into(), value.into()));
        self
    }

    pub fn min_period(mut self, seconds: u64) -> Self {
        self.min_period = Duration::from_secs(seconds);
        self
    }
}

/// Speed of a counter that only grows.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rate {
    last: Option<(Instant, u64)>,
    speed: Option<f64>,
}

impl Rate {
    /// Two readings closer than this say nothing about the speed.
    pub const MIN_GAP: Duration = Duration::from_millis(100);
    /// Readings further apart than the longest interval belong to different periods of use.
    pub const MAX_GAP: Duration = Duration::from_secs(65);

    /// Units per second since the last reading, NaN after the first one and after the counter was reset.
    pub fn update(&mut self, now: Instant, value: u64) -> f64 {
        if let Some((then, before)) = self.last {
            let gap = now.saturating_duration_since(then);
            if gap < Self::MIN_GAP && self.speed.is_some() {
                return self.speed.unwrap_or(f64::NAN);
            }
            self.speed = (value >= before && gap >= Self::MIN_GAP && gap <= Self::MAX_GAP)
                .then(|| (value - before) as f64 / gap.as_secs_f64());
            if self.speed.is_none() && gap < Self::MIN_GAP && value >= before {
                return f64::NAN;
            }
        }
        self.last = Some((now, value));
        self.speed.unwrap_or(f64::NAN)
    }
}

/// Counters by name that outlive the unit using them, so that plugging in one device does not restart the others.
#[derive(Debug, Default)]
pub struct Rates(HashMap<String, Rate>);

impl Rates {
    pub fn update(&mut self, name: &str, now: Instant, value: u64) -> f64 {
        if let Some(rate) = self.0.get_mut(name) {
            return rate.update(now, value);
        }
        self.0.entry(name.to_owned()).or_default().update(now, value)
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|name, _| keep(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_needs_two_readings_and_survives_resets() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut rate = Rate::default();
        assert!(rate.update(at(0), 1000).is_nan());
        assert!(rate.update(at(10), 1010).is_nan(), "too close to say anything");
        assert_eq!(rate.update(at(1000), 3000), 2000.0);
        assert_eq!(rate.update(at(1050), 9000), 2000.0, "too close: keep the last speed");
        assert_eq!(rate.update(at(2000), 3000), 0.0);
        assert!(rate.update(at(3000), 10).is_nan(), "counter was reset");
        assert_eq!(rate.update(at(4000), 20), 10.0);
        assert!(rate.update(at(100_000), 30).is_nan(), "a pause lies between");
        assert_eq!(rate.update(at(101_000), 40), 10.0);
    }
}
