//! Threads that read units, and what happens when a sensor does not answer.
//!
//! All units run one after the other on a single thread, the fast lane: one wake-up per tick. When a unit misses its
//! deadline, the thread is left behind with it (a read stuck in the kernel cannot be cancelled) and a new fast lane
//! takes over for the others. The unit is then *slow*: it runs alone, on its own thread, less and less often. Once it
//! answers quickly several times in a row it may come back. There is never more than one stuck thread per unit.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use crate::unit::{Gone, Unit};

/// A slow unit has to answer within this time to count as recovered.
const QUICK: Duration = Duration::from_millis(50);
/// A read that takes longer than this has no value to show.
const HANGING: Duration = Duration::from_millis(250);
const QUICK_ANSWERS_TO_RECOVER: u32 = 3;
const FIRST_RETRY: Duration = Duration::from_secs(10);
const LAST_RETRY: Duration = Duration::from_secs(300);

pub type SharedUnit = Arc<Mutex<Box<dyn Unit>>>;

/// Work for one unit.
pub struct Job {
    pub slot: u64,
    pub unit: SharedUnit,
    /// `None`: let the unit rest.
    pub want: Option<Vec<bool>>,
    /// How long the fast lane waits for it.
    pub patience: Duration,
}

/// What came back.
pub struct Outcome {
    pub slot: u64,
    pub values: Vec<f64>,
    pub want: Vec<bool>,
    pub at: Instant,
    pub gone: bool,
}

struct Answer {
    slot: u64,
    took: Duration,
    outcome: Option<Outcome>,
}

struct Lane {
    jobs: Sender<Job>,
    left_behind: Arc<AtomicBool>,
}

/// How a unit that once missed its deadline is treated.
#[derive(Debug)]
struct Quarantine {
    slot: u64,
    /// Since when a read has been running.
    running: Option<Instant>,
    next: Instant,
    pause: Duration,
    quick_answers: u32,
}

pub struct Lanes {
    fast: Option<Lane>,
    answers: (Sender<Answer>, Receiver<Answer>),
    slow: Vec<Quarantine>,
}

impl Default for Lanes {
    fn default() -> Self {
        Self { fast: None, answers: channel(), slow: Vec::new() }
    }
}

impl Lanes {
    /// Run the jobs and hand every outcome to `take`, including late ones of slow units. Returns after at most the
    /// patience for each newly stuck unit.
    pub fn run(&mut self, jobs: Vec<Job>, mut take: impl FnMut(Outcome)) {
        while let Ok(answer) = self.answers.1.try_recv() {
            self.settle(answer, &mut take);
        }
        let now = Instant::now();
        let mut queue: Vec<Job> = Vec::with_capacity(jobs.len());
        for job in jobs {
            match self.slow.iter_mut().find(|q| q.slot == job.slot) {
                None => queue.push(job),
                Some(q) if q.running.is_none() && now >= q.next => {
                    q.running = run_alone(job, self.answers.0.clone()).then_some(now);
                }
                Some(_) => {}
            }
        }
        while !queue.is_empty() {
            queue = self.run_fast(queue, &mut take);
        }
    }

    /// Returns the jobs that still have to run because one before them got stuck.
    fn run_fast(&mut self, mut queue: Vec<Job>, take: &mut impl FnMut(Outcome)) -> Vec<Job> {
        let Some(lane) = self.fast.take().or_else(|| start_lane(self.answers.0.clone())) else {
            tracing::error!("cannot start a thread to read sensors");
            return Vec::new();
        };
        let mut pending = std::collections::VecDeque::with_capacity(queue.len());
        for job in queue.drain(..) {
            pending.push_back(Job { unit: job.unit.clone(), want: job.want.clone(), ..job });
            if lane.jobs.send(job).is_err() {
                return Vec::new();
            }
        }
        while let Some((current, patience)) = pending.front().map(|job| (job.slot, job.patience)) {
            match self.answers.1.recv_timeout(patience) {
                Ok(answer) => {
                    if answer.slot == current {
                        pending.pop_front();
                    }
                    self.settle(answer, take);
                }
                Err(RecvTimeoutError::Timeout) => {
                    lane.left_behind.store(true, Ordering::Release);
                    pending.pop_front();
                    self.slow.push(Quarantine {
                        slot: current,
                        running: Instant::now().checked_sub(patience.max(HANGING)),
                        next: Instant::now(),
                        pause: FIRST_RETRY,
                        quick_answers: 0,
                    });
                    return pending.into();
                }
                Err(RecvTimeoutError::Disconnected) => return Vec::new(),
            }
        }
        self.fast = Some(lane);
        Vec::new()
    }

    fn settle(&mut self, answer: Answer, take: &mut impl FnMut(Outcome)) {
        if let Some(i) = self.slow.iter().position(|q| q.slot == answer.slot) {
            let q = &mut self.slow[i];
            q.running = None;
            if answer.took <= QUICK {
                q.quick_answers += 1;
                q.pause = FIRST_RETRY;
            } else {
                q.quick_answers = 0;
                q.pause = (q.pause * 2).min(LAST_RETRY);
            }
            q.next = Instant::now() + if q.quick_answers > 0 { Duration::ZERO } else { q.pause };
            if q.quick_answers >= QUICK_ANSWERS_TO_RECOVER {
                self.slow.swap_remove(i);
            }
        }
        if let Some(outcome) = answer.outcome {
            take(outcome);
        }
    }

    /// Units that missed a deadline and have not recovered.
    pub fn slow(&self) -> impl Iterator<Item = u64> + '_ {
        self.slow.iter().map(|q| q.slot)
    }

    /// Is a read of this unit hanging right now?
    pub fn stuck(&self, slot: u64) -> bool {
        self.slow.iter().any(|q| q.slot == slot && q.running.is_some_and(|since| since.elapsed() >= HANGING))
    }

    pub fn forget(&mut self, slot: u64) {
        self.slow.retain(|q| q.slot != slot);
    }
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> bool {
    // Reading small files needs little stack; NVML wants more than the minimum.
    thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(body).is_ok()
}

fn start_lane(answers: Sender<Answer>) -> Option<Lane> {
    let (jobs, queue) = channel::<Job>();
    let left_behind = Arc::new(AtomicBool::new(false));
    let flag = left_behind.clone();
    let started = spawn("fathom-lane", move || {
        for job in queue {
            // Everything after the stuck unit was given to another lane.
            if flag.load(Ordering::Acquire) || answers.send(execute(job)).is_err() {
                return;
            }
        }
    });
    started.then_some(Lane { jobs, left_behind })
}

fn run_alone(job: Job, answers: Sender<Answer>) -> bool {
    spawn("fathom-slow", move || {
        let _ = answers.send(execute(job));
    })
}

fn execute(job: Job) -> Answer {
    let start = Instant::now();
    let mut unit = match job.unit.try_lock() {
        Ok(unit) => unit,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        // Another thread still hangs in this unit.
        Err(TryLockError::WouldBlock) => {
            return Answer { slot: job.slot, took: Duration::MAX, outcome: None };
        }
    };
    let outcome = match job.want {
        Some(want) => {
            let mut values = vec![f64::NAN; want.len()];
            let gone = unit.sample(start, &want, &mut values) == Err(Gone);
            Some(Outcome { slot: job.slot, values, want, at: start, gone })
        }
        None => {
            unit.rest();
            None
        }
    };
    Answer { slot: job.slot, took: start.elapsed(), outcome }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Condvar;

    struct Fake {
        value: f64,
        gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    }

    impl Unit for Fake {
        fn sample(&mut self, _: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
            if let Some(gate) = &self.gate {
                let mut open = gate.0.lock().unwrap();
                while !*open {
                    open = gate.1.wait(open).unwrap();
                }
            }
            out[0] = self.value;
            Ok(())
        }
    }

    fn unit(value: f64, gate: Option<Arc<(Mutex<bool>, Condvar)>>) -> SharedUnit {
        Arc::new(Mutex::new(Box::new(Fake { value, gate })))
    }

    fn run(lanes: &mut Lanes, units: &[SharedUnit]) -> Vec<(u64, f64)> {
        let jobs = units
            .iter()
            .enumerate()
            .map(|(i, unit)| Job {
                slot: i as u64,
                unit: unit.clone(),
                want: Some(vec![true]),
                patience: Duration::from_millis(30),
            })
            .collect();
        let mut got = Vec::new();
        lanes.run(jobs, |o| got.push((o.slot, o.values[0])));
        got.sort_by_key(|(slot, _)| *slot);
        got
    }

    #[test]
    fn a_stuck_unit_only_loses_its_own_values() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let units = [unit(1.0, None), unit(2.0, Some(gate.clone())), unit(3.0, None)];
        let mut lanes = Lanes::default();

        let start = Instant::now();
        assert_eq!(run(&mut lanes, &units), [(0, 1.0), (2, 3.0)]);
        assert!(start.elapsed() < Duration::from_millis(400));
        assert!(lanes.stuck(1) && !lanes.stuck(0));

        // Later ticks do not wait for it again and do not pile up threads on it.
        let start = Instant::now();
        for _ in 0..20 {
            assert_eq!(run(&mut lanes, &units), [(0, 1.0), (2, 3.0)]);
        }
        assert!(start.elapsed() < Duration::from_millis(40));

        thread::sleep(QUICK);
        // It answers at last: the late value is used, then it is tried again with pauses.
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        thread::sleep(Duration::from_millis(30));
        assert_eq!(run(&mut lanes, &units), [(0, 1.0), (1, 2.0), (2, 3.0)]);
        assert!(!lanes.stuck(1));
        assert_eq!(lanes.slow().collect::<Vec<_>>(), [1]);
        assert_eq!(run(&mut lanes, &units), [(0, 1.0), (2, 3.0)], "still pausing");

        // Three quick answers bring it back.
        lanes.slow[0].next = Instant::now();
        for _ in 0..QUICK_ANSWERS_TO_RECOVER {
            run(&mut lanes, &units);
            thread::sleep(Duration::from_millis(15));
        }
        run(&mut lanes, &units);
        assert_eq!(lanes.slow().count(), 0);
        assert_eq!(run(&mut lanes, &units), [(0, 1.0), (1, 2.0), (2, 3.0)]);
    }

    #[test]
    fn two_stuck_units_in_one_tick() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let units =
            [unit(1.0, Some(gate.clone())), unit(2.0, None), unit(3.0, Some(gate.clone())), unit(4.0, None)];
        let mut lanes = Lanes::default();
        assert_eq!(run(&mut lanes, &units), [(1, 2.0), (3, 4.0)]);
        assert!(lanes.stuck(0) && lanes.stuck(2));
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
    }
}
