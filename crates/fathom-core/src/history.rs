//! Recent values for the graphs.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const KEEP: Duration = Duration::from_secs(600);
const MAX_POINTS: usize = 600;

#[derive(Debug, Default)]
pub struct History {
    series: HashMap<String, VecDeque<(Instant, f32)>>,
}

impl History {
    pub fn push(&mut self, id: &str, now: Instant, value: f64) {
        if !value.is_finite() {
            return;
        }
        if !self.series.contains_key(id) {
            self.series.insert(id.to_owned(), VecDeque::new());
        }
        if let Some(points) = self.series.get_mut(id) {
            points.push_back((now, value as f32));
            while points.len() > MAX_POINTS || points.front().is_some_and(|(t, _)| now - *t > KEEP) {
                points.pop_front();
            }
        }
    }

    /// Drop series nobody has added to for a while.
    pub fn prune(&mut self, now: Instant) {
        self.series.retain(|_, points| points.back().is_some_and(|(t, _)| now - *t <= KEEP));
    }

    /// `count` values, `step` apart, the last one at `now`. A value is interpolated between its two neighbours, unless
    /// they are so far apart that nothing was measured in between.
    pub fn resample(&self, id: &str, now: Instant, step: Duration, count: usize) -> Vec<f64> {
        let mut out = vec![f64::NAN; count];
        let Some(points) = self.series.get(id) else { return out };
        let max_gap = step * 4 + Duration::from_secs(5);
        let mut right = points.len();
        for (i, slot) in out.iter_mut().rev().enumerate() {
            let Some(at) = now.checked_sub(step * i as u32) else { break };
            while right > 0 && points[right - 1].0 > at {
                right -= 1;
            }
            // points[right - 1] <= at < points[right]
            let left = right.checked_sub(1).map(|i| points[i]);
            *slot = match (left, points.get(right).copied()) {
                (Some((t0, v0)), Some((t1, v1))) if t1 - t0 <= max_gap => {
                    let part = (at - t0).as_secs_f64() / (t1 - t0).as_secs_f64().max(1e-9);
                    f64::from(v0) + (f64::from(v1) - f64::from(v0)) * part
                }
                (Some((t0, v0)), None) if at - t0 <= max_gap => f64::from(v0),
                (Some((t0, v0)), Some(_)) if at - t0 < step => f64::from(v0),
                _ => f64::NAN,
            };
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_interpolates_and_keeps_gaps() {
        let start = Instant::now() + Duration::from_secs(1000);
        let at = |s| start + Duration::from_secs(s);
        let mut history = History::default();
        for (t, v) in [(0, 0.0), (2, 20.0), (4, 40.0), (100, 5.0)] {
            history.push("a", at(t), v);
        }
        history.push("a", at(101), f64::NAN);
        let second = Duration::from_secs(1);
        assert_eq!(history.resample("a", at(4), second, 5), [0.0, 10.0, 20.0, 30.0, 40.0]);
        let gap = history.resample("a", at(101), second, 4);
        assert!(gap[0].is_nan() && gap[1].is_nan());
        assert_eq!(gap[2..], [5.0, 5.0]);
        assert!(history.resample("unknown", at(4), second, 2).iter().all(|v| v.is_nan()));
        history.prune(at(2000));
        assert!(history.series.is_empty());
    }

    #[test]
    fn history_is_bounded() {
        let start = Instant::now();
        let mut history = History::default();
        for i in 0..5000 {
            history.push("a", start + Duration::from_millis(i * 250), i as f64);
        }
        assert_eq!(history.series["a"].len(), MAX_POINTS);
    }
}
