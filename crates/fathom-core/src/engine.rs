//! Keeps the list of units and their latest values, and reads what is asked for.

use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::history::History;
use crate::lanes::{Job, Lanes, SharedUnit};
use crate::metric::{Group, Kind, Metric};
use crate::probe::Roots;
use crate::unit::Found;
use crate::units::{self, Context};

/// How often to look for hardware that came or went.
const RESCAN: Duration = Duration::from_secs(5);
/// A unit nobody asked for during this time may let go of its handles.
const REST_AFTER: Duration = Duration::from_secs(30);
/// Finding hardware reads driver names only; still, do not wait forever for a broken one.
const DISCOVERY_PATIENCE: Duration = Duration::from_secs(2);

/// Always recorded, so that a graph is there when the menu opens. All of them come from procfs.
pub const HEADLINES: &[&str] =
    &["cpu.usage", "memory.percent", "net.rx", "net.tx", "disk.read", "disk.write"];

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub roots: Roots,
}

struct Slot {
    id: u64,
    key: String,
    identity: String,
    metrics: Vec<Metric>,
    info: Vec<(String, String)>,
    min_period: Duration,
    patience: Duration,
    unit: SharedUnit,
    values: Vec<f64>,
    /// Which values the last reading covered.
    covered: Vec<bool>,
    sampled: Option<Instant>,
    /// Last time somebody asked; `None` once the unit was told to rest.
    asked: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Value { slot: usize, index: usize },
    Average,
    Maximum,
}

pub struct Engine {
    context: Context,
    slots: Vec<Slot>,
    places: HashMap<String, Place>,
    lanes: Lanes,
    history: History,
    next_id: u64,
    generation: u32,
    fingerprint: Option<String>,
    scanned: Option<Instant>,
}

impl Engine {
    pub fn new(options: Options) -> Self {
        Self {
            context: Context::new(options.roots),
            slots: Vec::new(),
            places: HashMap::new(),
            lanes: Lanes::default(),
            history: History::default(),
            next_id: 0,
            generation: 0,
            fingerprint: None,
            scanned: None,
        }
    }

    /// Grows by one each time the set of metrics changes.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Look for hardware if it is time to (or `now_please`). Returns whether the set of metrics changed.
    pub fn rescan(&mut self, now: Instant, now_please: bool) -> bool {
        let due = self.scanned.is_none_or(|t| now.saturating_duration_since(t) >= RESCAN);
        if !due && !now_please {
            return false;
        }
        self.scanned = Some(now);
        let fingerprint = units::fingerprint(&self.context.roots);
        if self.fingerprint.as_ref() == Some(&fingerprint) && !now_please {
            return false;
        }
        self.fingerprint = Some(fingerprint);
        let (found, complete) = self.discover();
        self.adopt(found, complete)
    }

    /// What was found, and whether the search came to its end.
    fn discover(&self) -> (Vec<Found>, bool) {
        let (send, receive) = channel();
        let context = self.context.clone();
        let started = std::thread::Builder::new()
            .name("fathom-scan".into())
            .spawn(move || units::discover(&context, &mut |found| send.send(found).is_ok()));
        if started.is_err() {
            tracing::error!("cannot start a thread to look for hardware");
        }
        let deadline = Instant::now() + DISCOVERY_PATIENCE;
        let mut found = Vec::new();
        loop {
            match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(unit) => found.push(unit),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return (found, true),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    tracing::warn!("looking for hardware takes too long, going on with what was found");
                    return (found, false);
                }
            }
        }
    }

    fn adopt(&mut self, found: Vec<Found>, complete: bool) -> bool {
        let mut old: Vec<Slot> = std::mem::take(&mut self.slots);
        let mut changed = false;
        for unit in found {
            let kept = old.iter().position(|s| s.key == unit.key && s.identity == unit.identity);
            if let Some(i) = kept {
                self.slots.push(old.remove(i));
                continue;
            }
            changed = true;
            self.next_id += 1;
            self.slots.push(Slot {
                id: self.next_id,
                key: unit.key,
                identity: unit.identity,
                values: vec![f64::NAN; unit.metrics.len()],
                covered: vec![false; unit.metrics.len()],
                metrics: unit.metrics,
                info: unit.info,
                min_period: unit.min_period,
                patience: unit.patience,
                unit: Arc::new(Mutex::new(unit.unit)),
                sampled: None,
                asked: None,
            });
        }
        if complete {
            for gone in &old {
                changed = true;
                self.lanes.forget(gone.id);
            }
        } else {
            // It may just not have been its turn.
            self.slots.append(&mut old);
            self.fingerprint = None;
        }
        if changed {
            self.index();
            self.generation += 1;
            tracing::debug!(generation = self.generation, units = self.slots.len(), "hardware changed");
        }
        changed
    }

    fn index(&mut self) {
        self.places.clear();
        for (slot, s) in self.slots.iter().enumerate() {
            for (index, metric) in s.metrics.iter().enumerate() {
                self.places.entry(metric.id.clone()).or_insert(Place::Value { slot, index });
            }
        }
        if self.temperatures().next().is_some() {
            self.places.insert("temp.average".into(), Place::Average);
            self.places.insert("temp.maximum".into(), Place::Maximum);
        }
    }

    fn temperatures(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.slots.iter().enumerate().flat_map(|(slot, s)| {
            s.metrics
                .iter()
                .enumerate()
                .filter(|(_, m)| m.group == Group::Temperature)
                .map(move |(index, _)| (slot, index))
        })
    }

    /// Read `ids` (unknown ones are skipped) and the headline metrics, unless their values are fresh enough.
    pub fn sample<'a>(&mut self, now: Instant, ids: impl Iterator<Item = &'a str>) {
        let mut want: Vec<Vec<bool>> = vec![Vec::new(); self.slots.len()];
        let mut ask = |slot: usize, index: usize, slots: &[Slot]| {
            let flags = &mut want[slot];
            if flags.is_empty() {
                flags.resize(slots[slot].metrics.len(), false);
            }
            flags[index] = true;
        };
        let mut recorded: Vec<(&str, usize, usize)> = Vec::new();
        for id in HEADLINES.iter().copied().chain(ids) {
            match self.places.get(id) {
                Some(Place::Value { slot, index }) => {
                    ask(*slot, *index, &self.slots);
                    recorded.push((id, *slot, *index));
                }
                Some(Place::Average | Place::Maximum) => {
                    self.temperatures().for_each(|(slot, index)| ask(slot, index, &self.slots));
                }
                None => {}
            }
        }

        let mut jobs = Vec::new();
        for (slot, want) in self.slots.iter_mut().zip(&mut want) {
            let job = |want| Job { slot: slot.id, unit: slot.unit.clone(), want, patience: slot.patience };
            if want.is_empty() {
                if slot.asked.is_some_and(|t| now.saturating_duration_since(t) >= REST_AFTER) {
                    jobs.push(job(None));
                    slot.asked = None;
                }
                continue;
            }
            let fresh = slot.sampled.is_some_and(|t| now.saturating_duration_since(t) < slot.min_period)
                && want.iter().zip(&slot.covered).all(|(want, covered)| !want || *covered);
            if !fresh {
                jobs.push(job(Some(std::mem::take(want))));
            }
            slot.asked = Some(now);
        }

        let slots = &mut self.slots;
        let mut updated = vec![false; slots.len()];
        let mut gone = false;
        self.lanes.run(jobs, |outcome| {
            let Some(i) = slots.iter().position(|s| s.id == outcome.slot) else { return };
            let slot = &mut slots[i];
            for ((value, new), want) in slot.values.iter_mut().zip(&outcome.values).zip(&outcome.want) {
                if *want {
                    *value = *new;
                }
            }
            slot.covered = outcome.want;
            slot.sampled = Some(outcome.at);
            updated[i] = true;
            gone |= outcome.gone;
        });
        if gone {
            self.scanned = None;
            self.fingerprint = None;
        }
        recorded.sort_unstable();
        recorded.dedup();
        for (id, slot, index) in recorded {
            if updated[slot] {
                self.history.push(id, now, self.slots[slot].values[index]);
            }
        }
        self.history.prune(now);
    }

    /// The latest value, NaN when there is none.
    pub fn value(&self, id: &str) -> f64 {
        match self.places.get(id) {
            Some(Place::Value { slot, index }) => self.read(*slot, *index),
            Some(Place::Average) => {
                let (sum, count) = self.plausible().fold((0.0, 0), |(sum, n), v| (sum + v, n + 1));
                if count == 0 { f64::NAN } else { sum / f64::from(count) }
            }
            Some(Place::Maximum) => self.plausible().fold(f64::NAN, f64::max),
            None => f64::NAN,
        }
    }

    fn read(&self, slot: usize, index: usize) -> f64 {
        let slot = &self.slots[slot];
        if self.lanes.stuck(slot.id) { f64::NAN } else { slot.values[index] }
    }

    /// Temperatures that can be real: boards report 0 or less for inputs that are not connected.
    fn plausible(&self) -> impl Iterator<Item = f64> + '_ {
        self.temperatures().map(|(slot, index)| self.read(slot, index)).filter(|v| *v > 0.0)
    }

    pub fn history(&self, id: &str, now: Instant, step: Duration, count: usize) -> Vec<f64> {
        self.history.resample(id, now, step, count)
    }

    pub fn catalog(&self) -> Vec<Metric> {
        let mut out: Vec<Metric> = self.slots.iter().flat_map(|s| s.metrics.iter().cloned()).collect();
        for (id, label) in [("temp.average", "Average"), ("temp.maximum", "Highest")] {
            if self.places.contains_key(id) {
                out.push(Metric::new(id, Group::Temperature, Kind::Celsius, label).source("all sensors"));
            }
        }
        out
    }

    pub fn info(&self) -> Vec<(String, String)> {
        self.slots.iter().flat_map(|s| s.info.iter().cloned()).collect()
    }

    /// Names of the units that did not answer in time.
    pub fn slow(&self) -> Vec<String> {
        self.lanes.slow().filter_map(|id| Some(self.slots.iter().find(|s| s.id == id)?.key.clone())).collect()
    }
}
