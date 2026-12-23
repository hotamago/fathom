use std::path::PathBuf;
use std::time::Instant;

use super::{Context, Emit};
use crate::metric::{Group, Kind, Metric};
use crate::probe::{self, Probe};
use crate::unit::{Found, Gone, Rate, Unit};

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let mut stat = Probe::new(context.proc("stat"));
    let mut buf = Vec::new();
    if stat.read_into(&mut buf).is_err() {
        return;
    }
    let cores: Vec<u32> = lines(&buf).filter_map(|(core, _)| core).collect();
    let percent = |id: String, label: String| Metric::new(id, Group::Cpu, Kind::Percent, label).max(100.0);
    let mut metrics = vec![
        percent("cpu.usage".into(), "Usage".into()).limits(90.0, 98.0),
        percent("cpu.user".into(), "User".into()),
        percent("cpu.system".into(), "System".into()),
        percent("cpu.iowait".into(), "Waiting for disks".into()),
    ];
    metrics.extend(cores.iter().map(|n| percent(format!("cpu.core.{n}.usage"), format!("Core {n}"))));
    let model = model(context).unwrap_or_default();
    let identity = format!("{cores:?}");
    emit(
        Found::new("cpu", metrics, Usage::new(stat, cores.clone()))
            .identity(identity.clone())
            .info("cpu.model", model)
            .info("cpu.threads", cores.len().to_string()),
    );

    let paths: Vec<(u32, PathBuf)> = cores
        .iter()
        .map(|n| (*n, context.sys(&format!("devices/system/cpu/cpu{n}/cpufreq/scaling_cur_freq"))))
        .filter(|(_, path)| path.exists())
        .collect();
    if !paths.is_empty() {
        let top = cores
            .iter()
            .filter_map(|n| {
                probe::number(context.sys(&format!("devices/system/cpu/cpu{n}/cpufreq/cpuinfo_max_freq")))
            })
            .fold(f64::NAN, f64::max)
            * 1000.0;
        let hertz = |id: String, label: String| {
            Metric::new(id, Group::Cpu, Kind::Hertz, label).max(top).source("cpufreq")
        };
        let mut metrics = vec![
            hertz("cpu.frequency".into(), "Frequency".into()),
            hertz("cpu.frequency.highest".into(), "Highest frequency".into()),
        ];
        metrics.extend(
            paths
                .iter()
                .map(|(n, _)| hertz(format!("cpu.core.{n}.frequency"), format!("Core {n} frequency"))),
        );
        let unit = Frequency(paths.into_iter().map(|(_, path)| Probe::new(path)).collect());
        emit(Found::new("cpu frequency", metrics, unit).identity(identity));
    }

    // Intel and AMD energy counter. Only root may read it on most systems (CVE-2020-8694).
    for zone in probe::entries(context.sys("class/powercap")) {
        let dir = context.sys("class/powercap").join(&zone);
        let is_package = zone.matches(':').count() == 1 && !zone.contains("mmio");
        let name = probe::text(dir.join("name")).unwrap_or_default();
        let mut energy = Probe::new(dir.join("energy_uj"));
        if is_package && name.starts_with("package") && energy.number().is_some() {
            let number = name.trim_start_matches("package-");
            let (id, label) = if number == "0" {
                ("cpu.power".to_owned(), "Power".to_owned())
            } else {
                (format!("cpu.{number}.power"), format!("Power of processor {number}"))
            };
            let metric = Metric::new(id, Group::Cpu, Kind::Watt, label).source(format!("powercap {name}"));
            emit(Found::new(
                format!("powercap {zone}"),
                vec![metric],
                Energy { energy, rate: Rate::default() },
            ));
        }
    }
}

fn model(context: &Context) -> Option<String> {
    let text = std::fs::read_to_string(context.proc("cpuinfo")).ok()?;
    let line = text.lines().find(|l| l.starts_with("model name") || l.starts_with("Model"))?;
    let name = line.split_once(':')?.1;
    // "Intel(R) Core(TM) i5-14600K CPU @ 3.50GHz" and "AMD Ryzen 7 7700X 8-Core Processor"
    let name = name.replace("(R)", "").replace("(TM)", "").replace(" CPU", "").replace(" Processor", "");
    let name = name.split(" @ ").next().unwrap_or_default();
    Some(name.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The `cpu` lines of /proc/stat: core number (`None` for the sum) and the fields.
fn lines(stat: &[u8]) -> impl Iterator<Item = (Option<u32>, &str)> {
    stat.split(|b| *b == b'\n').map_while(|line| {
        let (name, fields) = std::str::from_utf8(line).ok()?.strip_prefix("cpu")?.split_once(' ')?;
        Some((name.parse().ok(), fields))
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct Ticks {
    user: u64,
    system: u64,
    iowait: u64,
    total: u64,
}

impl Ticks {
    fn parse(fields: &str) -> Self {
        // user nice system idle iowait irq softirq steal guest guest_nice; guest time is part of user time.
        let mut f = [0u64; 8];
        for (slot, field) in f.iter_mut().zip(fields.split_ascii_whitespace()) {
            *slot = field.parse().unwrap_or(0);
        }
        let [user, nice, system, idle, iowait, irq, softirq, steal] = f;
        Self {
            user: user + nice,
            system: system + irq + softirq,
            iowait,
            total: user + nice + system + idle + iowait + irq + softirq + steal,
        }
    }

    /// Shares of the time since `before` in percent: busy, user, system, iowait.
    fn since(&self, before: &Self, idle_now: u64, idle_before: u64) -> [f64; 4] {
        // Single counters can go backwards by a tick or two.
        let share = |a: u64, b: u64, total: f64| (a.saturating_sub(b) as f64 / total * 100.0).min(100.0);
        let total = self.total.saturating_sub(before.total) as f64;
        if total <= 0.0 {
            return [f64::NAN; 4];
        }
        [
            100.0 - share(idle_now, idle_before, total),
            share(self.user, before.user, total),
            share(self.system, before.system, total),
            share(self.iowait, before.iowait, total),
        ]
    }

    fn idle(fields: &str) -> u64 {
        fields.split_ascii_whitespace().skip(3).take(2).filter_map(|f| f.parse::<u64>().ok()).sum()
    }
}

struct Usage {
    stat: Probe,
    buf: Vec<u8>,
    cores: Vec<u32>,
    /// Sum first, then one entry per core.
    before: Vec<(Ticks, u64)>,
    at: Option<Instant>,
    last: Vec<f64>,
}

impl Usage {
    fn new(stat: Probe, cores: Vec<u32>) -> Self {
        Self { stat, buf: Vec::new(), cores, before: Vec::new(), at: None, last: Vec::new() }
    }
}

impl Unit for Usage {
    fn sample(&mut self, now: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let gap = self.at.map(|t| now.saturating_duration_since(t));
        if gap.is_some_and(|gap| gap < Rate::MIN_GAP) && !self.last.is_empty() {
            out.copy_from_slice(&self.last);
            return Ok(());
        }
        if self.stat.read_into(&mut self.buf).is_err() {
            return Ok(());
        }
        let first = gap.is_none_or(|gap| gap > Rate::MAX_GAP);
        self.at = Some(now);
        self.before.resize(self.cores.len() + 1, Default::default());
        for (core, fields) in lines(&self.buf) {
            let place = match core {
                None => 0,
                Some(core) => match self.cores.binary_search(&core) {
                    Ok(i) => i + 1,
                    Err(_) => continue,
                },
            };
            let ticks = (Ticks::parse(fields), Ticks::idle(fields));
            let before = std::mem::replace(&mut self.before[place], ticks);
            if first {
                continue;
            }
            let shares = ticks.0.since(&before.0, ticks.1, before.1);
            if place == 0 {
                out[..4].copy_from_slice(&shares);
            } else {
                out[3 + place] = shares[0];
            }
        }
        self.last.clear();
        if !first {
            self.last.extend_from_slice(out);
        }
        Ok(())
    }
}

struct Frequency(Vec<Probe>);

impl Unit for Frequency {
    fn sample(&mut self, _: Instant, want: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let all = want[0] || want[1];
        let (mut sum, mut count, mut top) = (0.0, 0.0, f64::NAN);
        for (i, probe) in self.0.iter_mut().enumerate() {
            if !all && !want[i + 2] {
                continue;
            }
            let hertz = probe.scaled(1000.0);
            out[i + 2] = hertz;
            if hertz.is_finite() {
                sum += hertz;
                count += 1.0;
                top = f64::max(top, hertz);
            }
        }
        if all && count > 0.0 {
            out[0] = sum / count;
            out[1] = top;
        }
        Ok(())
    }
}

struct Energy {
    energy: Probe,
    rate: Rate,
}

impl Unit for Energy {
    fn sample(&mut self, now: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        if let Some(microjoules) = self.energy.number() {
            out[0] = self.rate.update(now, microjoules as u64) / 1e6;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;

    #[test]
    fn usage_of_cores_with_a_gap_in_their_numbers() {
        let tree = Tree::new(&[
            (
                "proc/stat",
                "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\ncpu2 50 0 50 400 0 0 0 0 0 0\nintr 1 2 3\n",
            ),
            ("proc/cpuinfo", "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i5-14600K CPU @ 3.50GHz\n"),
            ("sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq", "2000000\n"),
            ("sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq", "5300000\n"),
            ("sys/devices/system/cpu/cpu2/cpufreq/scaling_cur_freq", "4000000\n"),
        ]);
        let mut found = find_all(&tree.context(), find);
        assert_eq!(found[0].info[0], ("cpu.model".into(), "Intel Core i5-14600K".into()));
        let now = Instant::now();
        assert!(sample(&mut found, now)["cpu.usage"].is_nan());
        // 100 ticks later: 40 user, 10 system, 45 idle, 5 iowait
        tree.write(
            "proc/stat",
            "cpu  140 0 110 845 5 0 0 0 0 0\ncpu0 90 0 60 400 0 0 0 0 0 0\ncpu2 50 0 50 445 5 0 0 0 0 0\n",
        );
        let v = sample(&mut found, now + std::time::Duration::from_secs(1));
        assert_eq!(
            (v["cpu.usage"], v["cpu.user"], v["cpu.system"], v["cpu.iowait"]),
            (50.0, 40.0, 10.0, 5.0)
        );
        assert_eq!((v["cpu.core.0.usage"], v["cpu.core.2.usage"]), (100.0, 0.0));
        assert_eq!((v["cpu.frequency"], v["cpu.frequency.highest"]), (3e9, 4e9));
        assert_eq!(v["cpu.core.2.frequency"], 4e9);
    }
}
