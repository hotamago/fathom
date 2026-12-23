//! Who wants which metrics, and when to read them. Knows nothing about D-Bus: calls come in as [`Call`], results go
//! out as [`Event`]. Runs on its own thread, because reading may block for a moment.

use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use fathom_core::{Engine, Metric};
use tokio::sync::{mpsc, oneshot};

const SHORTEST: Duration = Duration::from_millis(250);
const LONGEST: Duration = Duration::from_secs(60);
/// Speeds need two readings: take the second one soon after a subscription starts.
const SECOND_READING: Duration = Duration::from_millis(350);
const MAX_METRICS: usize = 2000;
const MAX_POINTS: u32 = 600;

pub struct Catalog {
    pub generation: u32,
    pub metrics: Vec<Metric>,
    pub info: HashMap<String, String>,
}

pub enum Call {
    Catalog(oneshot::Sender<Catalog>),
    Subscribe {
        client: String,
        metrics: Vec<String>,
        interval_ms: u32,
        reply: oneshot::Sender<u32>,
    },
    Unsubscribe {
        client: String,
    },
    History {
        metrics: Vec<String>,
        step_ms: u32,
        count: u32,
        reply: oneshot::Sender<HashMap<String, Vec<f64>>>,
    },
    Slow(oneshot::Sender<Vec<String>>),
    /// Answered when the thread gets to it: proof that it is alive. Tells how many clients there are.
    Ping(oneshot::Sender<usize>),
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Frame { client: String, serial: u32, values: Vec<f64> },
    CatalogChanged { client: String, generation: u32 },
}

struct Client {
    name: String,
    serial: u32,
    metrics: Vec<String>,
    interval: Duration,
    sent: Option<Instant>,
}

pub struct Station {
    engine: Engine,
    clients: Vec<Client>,
    serial: u32,
    /// Everything any client wants.
    wanted: BTreeSet<String>,
    last_reading: Option<Instant>,
    second_reading: Option<Instant>,
}

impl Station {
    pub fn new(engine: Engine) -> Self {
        Self {
            engine,
            clients: Vec::new(),
            serial: 0,
            wanted: BTreeSet::new(),
            last_reading: None,
            second_reading: None,
        }
    }

    /// Serve until all senders are gone.
    pub fn run(mut self, calls: &Receiver<Call>, events: &mpsc::UnboundedSender<Event>) {
        let mut out = |event| drop(events.send(event));
        loop {
            let call = match self.next_reading() {
                None => calls.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => calls.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            match call {
                Ok(call) => self.handle(call, &mut out),
                Err(RecvTimeoutError::Timeout) => self.read(Instant::now(), &mut out),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn base_interval(&self) -> Option<Duration> {
        self.clients.iter().map(|c| c.interval).min()
    }

    fn next_reading(&self) -> Option<Instant> {
        let regular = self.base_interval().map(|i| self.last_reading.map_or_else(Instant::now, |t| t + i));
        regular.map(|at| self.second_reading.map_or(at, |second| at.min(second)))
    }

    pub fn handle(&mut self, call: Call, out: &mut impl FnMut(Event)) {
        let now = Instant::now();
        match call {
            Call::Catalog(reply) => {
                self.engine.rescan(now, false);
                let _ = reply.send(Catalog {
                    generation: self.engine.generation(),
                    metrics: self.engine.catalog(),
                    info: self.engine.info().into_iter().collect(),
                });
            }
            Call::Subscribe { client, mut metrics, interval_ms, reply } => {
                metrics.truncate(MAX_METRICS);
                self.serial = self.serial.wrapping_add(1);
                let serial = self.serial;
                self.clients.retain(|c| c.name != client);
                self.clients.push(Client {
                    name: client,
                    serial,
                    metrics,
                    interval: Duration::from_millis(interval_ms.into()).clamp(SHORTEST, LONGEST),
                    sent: None,
                });
                self.collect_wanted();
                // The caller learns the serial before the first frame arrives.
                let _ = reply.send(serial);
                self.read(now, out);
                let waits = |c: &Client| {
                    c.serial == serial && c.metrics.iter().any(|m| self.engine.value(m).is_nan())
                };
                if self.clients.iter().any(waits) {
                    self.second_reading = Some(now + SECOND_READING);
                    if let Some(client) = self.clients.last_mut() {
                        client.sent = None;
                    }
                }
            }
            Call::Unsubscribe { client } => {
                self.clients.retain(|c| c.name != client);
                self.collect_wanted();
                if self.clients.is_empty() {
                    self.second_reading = None;
                }
            }
            Call::History { metrics, step_ms, count, reply } => {
                let step = Duration::from_millis(step_ms.clamp(100, 60_000).into());
                let count = count.min(MAX_POINTS) as usize;
                let at = self.last_reading.unwrap_or(now);
                let series = metrics.into_iter().take(MAX_METRICS).map(|id| {
                    let points = self.engine.history(&id, at, step, count);
                    (id, points)
                });
                let _ = reply.send(series.collect());
            }
            Call::Slow(reply) => drop(reply.send(self.engine.slow())),
            Call::Ping(reply) => drop(reply.send(self.clients.len())),
        }
    }

    fn collect_wanted(&mut self) {
        self.wanted = self.clients.iter().flat_map(|c| c.metrics.iter().cloned()).collect();
    }

    fn read(&mut self, now: Instant, out: &mut impl FnMut(Event)) {
        let Some(base) = self.base_interval() else { return };
        self.last_reading = Some(now);
        if self.second_reading.is_some_and(|t| t <= now) {
            self.second_reading = None;
        }
        if self.engine.rescan(now, false) {
            let generation = self.engine.generation();
            for client in &self.clients {
                out(Event::CatalogChanged { client: client.name.clone(), generation });
            }
        }
        self.engine.sample(now, self.wanted.iter().map(String::as_str));
        for client in &mut self.clients {
            // Clients with a longer interval get every n-th reading; half a step of tolerance for late timers.
            let due = client.sent.is_none_or(|t| now + base / 2 >= t + client.interval);
            if due {
                client.sent = Some(now);
                let values = client.metrics.iter().map(|id| self.engine.value(id)).collect();
                out(Event::Frame { client: client.name.clone(), serial: client.serial, values });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fathom_core::{Options, Roots};

    struct Fixture {
        _dir: tempfile::TempDir,
        station: Station,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("proc")).unwrap();
        std::fs::write(dir.path().join("proc/loadavg"), "0.50 1.25 2.00 3/900 4242\n").unwrap();
        std::fs::write(dir.path().join("proc/stat"), "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 1 0 1 8 0 0 0\n")
            .unwrap();
        let roots = Roots { proc: dir.path().join("proc"), sys: dir.path().join("sys") };
        Fixture { station: Station::new(Engine::new(Options { roots })), _dir: dir }
    }

    fn subscribe(
        station: &mut Station,
        client: &str,
        metrics: &[&str],
        interval_ms: u32,
    ) -> (u32, Vec<Event>) {
        let (reply, mut answer) = oneshot::channel();
        let mut events = Vec::new();
        let metrics = metrics.iter().map(|m| m.to_string()).collect();
        station.handle(Call::Subscribe { client: client.into(), metrics, interval_ms, reply }, &mut |e| {
            events.push(e)
        });
        (answer.try_recv().unwrap(), events)
    }

    fn frames(events: &[Event]) -> Vec<(&str, u32)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Frame { client, serial, .. } => Some((client.as_str(), *serial)),
                Event::CatalogChanged { .. } => None,
            })
            .collect()
    }

    #[test]
    fn first_frame_at_once_and_a_second_reading_for_speeds() {
        let mut f = fixture();
        assert_eq!(f.station.next_reading(), None, "nobody listens, nothing is read");
        let (serial, events) = subscribe(&mut f.station, ":1.1", &["load.1", "cpu.usage", "gone"], 2000);
        let Some(Event::Frame { values, .. }) = events.last() else { panic!("no frame") };
        assert_eq!(values[0], 0.5);
        assert!(values[1].is_nan() && values[2].is_nan());
        let second = f.station.next_reading().unwrap();
        assert!(second <= Instant::now() + SECOND_READING);
        let mut events = Vec::new();
        f.station.read(second, &mut |e| events.push(e));
        assert_eq!(frames(&events), [(":1.1", serial)]);
        assert_eq!(f.station.next_reading(), Some(second + Duration::from_secs(2)), "only one extra reading");
    }

    #[test]
    fn clients_keep_their_own_pace() {
        let mut f = fixture();
        let (slow, _) = subscribe(&mut f.station, ":1.1", &["load.1"], 3000);
        let (fast, _) = subscribe(&mut f.station, ":1.2", &["load.5"], 1000);
        let start = f.station.last_reading.unwrap();
        let mut counts = HashMap::new();
        for second in 1..=9 {
            let mut events = Vec::new();
            f.station.read(start + Duration::from_secs(second), &mut |e| events.push(e));
            for (_, serial) in frames(&events) {
                *counts.entry(serial).or_insert(0) += 1;
            }
        }
        assert_eq!((counts[&slow], counts[&fast]), (3, 9));
    }

    #[test]
    fn a_new_subscription_replaces_the_old_one() {
        let mut f = fixture();
        let (old, _) = subscribe(&mut f.station, ":1.1", &["load.1"], 1000);
        let (new, events) = subscribe(&mut f.station, ":1.1", &["load.5"], 1);
        assert_ne!(old, new);
        assert_eq!(frames(&events), [(":1.1", new)]);
        assert_eq!(f.station.base_interval(), Some(SHORTEST));
        f.station.handle(Call::Unsubscribe { client: ":1.1".into() }, &mut |_| {});
        assert_eq!(f.station.next_reading(), None);
    }
}
