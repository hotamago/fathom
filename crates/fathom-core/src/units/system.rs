use std::io::Cursor;
use std::time::Instant;

use procfs_core::{CpuPressure, FromRead, IoPressure, LoadAverage, MemoryPressure};

use super::{Context, Emit};
use crate::metric::{Group, Kind, Metric};
use crate::probe::{self, Probe};
use crate::unit::{Found, Gone, Unit};

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let threads = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
    let load = |id: &str, label: &str| {
        Metric::new(id, Group::System, Kind::Load, label).max(threads).limits(threads, threads * 2.0)
    };
    let count = |id: &str, label: &str| Metric::new(id, Group::System, Kind::Count, label);
    let metrics = vec![
        load("load.1", "Load, 1 minute"),
        load("load.5", "Load, 5 minutes"),
        load("load.15", "Load, 15 minutes"),
        count("system.running", "Running threads"),
        count("system.threads", "Threads"),
        Metric::new("system.uptime", Group::System, Kind::Seconds, "Up for"),
        count("system.files", "Open files"),
    ];
    let unit = System {
        loadavg: Probe::new(context.proc("loadavg")),
        uptime: Probe::new(context.proc("uptime")),
        files: Probe::new(context.proc("sys/fs/file-nr")),
    };
    let mut found = Found::new("system", metrics, unit);
    for (key, path) in [("system.kernel", "sys/kernel/osrelease"), ("system.hostname", "sys/kernel/hostname")]
    {
        if let Some(text) = probe::text(context.proc(path)) {
            found = found.info(key, text);
        }
    }
    emit(found);

    let probes = ["cpu", "memory", "io"].map(|name| Probe::new(context.proc(&format!("pressure/{name}"))));
    if probes[0].path().exists() {
        let pressure = |id: &str, label: &str| {
            Metric::new(id, Group::System, Kind::Percent, label)
                .max(100.0)
                .source("pressure stall information")
        };
        let metrics = vec![
            pressure("pressure.cpu", "Waiting for the processor"),
            pressure("pressure.memory", "Waiting for memory"),
            pressure("pressure.io", "Waiting for disks"),
        ];
        emit(Found::new("pressure", metrics, Pressure(probes)));
    }
}

struct System {
    loadavg: Probe,
    uptime: Probe,
    files: Probe,
}

impl Unit for System {
    fn sample(&mut self, _: Instant, want: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let mut buf = Vec::new();
        if want[..5].contains(&true)
            && self.loadavg.read_into(&mut buf).is_ok()
            && let Ok(load) = LoadAverage::from_read(Cursor::new(&buf))
        {
            out[0] = load.one.into();
            out[1] = load.five.into();
            out[2] = load.fifteen.into();
            out[3] = load.cur.into();
            out[4] = load.max.into();
        }
        let mut first_number = |probe: &mut Probe| {
            probe.read_into(&mut buf).ok()?;
            probe::parse_number(buf.split(u8::is_ascii_whitespace).next()?)
        };
        if want[5] {
            out[5] = first_number(&mut self.uptime).unwrap_or(f64::NAN);
        }
        if want[6] {
            out[6] = first_number(&mut self.files).unwrap_or(f64::NAN);
        }
        Ok(())
    }
}

struct Pressure([Probe; 3]);

impl Unit for Pressure {
    fn sample(&mut self, _: Instant, want: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let mut buf = Vec::new();
        for (i, probe) in self.0.iter_mut().enumerate() {
            if !want[i] || probe.read_into(&mut buf).is_err() {
                continue;
            }
            let text = Cursor::new(&buf);
            let some = match i {
                0 => CpuPressure::from_read(text).map(|p| p.some),
                1 => MemoryPressure::from_read(text).map(|p| p.some),
                _ => IoPressure::from_read(text).map(|p| p.some),
            };
            out[i] = some.map_or(f64::NAN, |some| some.avg10.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;

    #[test]
    fn load_uptime_and_pressure() {
        let line = "avg10=1.50 avg60=0.00 avg300=0.00 total=5";
        let tree = Tree::new(&[
            ("proc/loadavg", "0.50 1.25 2.00 3/900 4242\n"),
            ("proc/uptime", "3600.50 9000.00\n"),
            ("proc/sys/fs/file-nr", "12345\t0\t9223372036854775807\n"),
            ("proc/sys/kernel/osrelease", "7.0.0\n"),
            ("proc/pressure/cpu", &format!("some {line}\nfull {line}\n")),
            ("proc/pressure/memory", &format!("some {line}\nfull {line}\n")),
        ]);
        let mut found = find_all(&tree.context(), find);
        assert_eq!(found[0].info, [("system.kernel".to_owned(), "7.0.0".to_owned())]);
        let v = sample(&mut found, Instant::now());
        assert_eq!((v["load.1"], v["load.5"], v["load.15"]), (0.5, 1.25, 2.0));
        assert_eq!((v["system.running"], v["system.threads"], v["system.files"]), (3.0, 900.0, 12345.0));
        assert_eq!((v["system.uptime"], v["pressure.cpu"], v["pressure.memory"]), (3600.5, 1.5, 1.5));
        assert!(v["pressure.io"].is_nan());
    }
}
