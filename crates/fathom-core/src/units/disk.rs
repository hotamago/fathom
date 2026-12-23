use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use procfs_core::{DiskStats, FromBufRead};

use super::{Context, Emit};
use crate::metric::{Group, Kind, Metric, slug};
use crate::probe::{self, Probe};
use crate::unit::{Found, Gone, Rates, Unit};

/// /proc/diskstats counts sectors of 512 bytes, whatever the disk uses.
const SECTOR: u64 = 512;

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let base = context.sys("block");
    // Whole disks only: partitions, LVM and RAID would count the same bytes again.
    let names: Vec<String> = probe::entries(&base)
        .into_iter()
        .filter(|name| base.join(name).join("device").exists() && !name.starts_with("sr"))
        .collect();
    if names.is_empty() {
        return;
    }
    let rate = |id: String, label: &str| Metric::new(id, Group::Storage, Kind::Rate, label);
    let mut metrics = vec![rate("disk.read".into(), "Read"), rate("disk.write".into(), "Write")];
    let identities: Vec<_> = names.iter().map(|name| identify(&base.join(name), name)).collect();
    for (name, (id, model)) in names.iter().zip(&identities) {
        let twins = identities.iter().filter(|(_, m)| m == model).count() > 1;
        let model = if twins { format!("{model} ({name})") } else { model.clone() };
        metrics.extend(
            [
                rate(format!("disk.{id}.read"), "Read"),
                rate(format!("disk.{id}.write"), "Write"),
                Metric::new(format!("disk.{id}.busy"), Group::Storage, Kind::Percent, "Busy").max(100.0),
            ]
            .map(|m| m.device(model.clone()).source(name.clone())),
        );
    }
    lock(&context.disks).retain(|key| names.iter().any(|n| key[1..] == **n));
    let identity = names.join(" ");
    let unit = Disks {
        probe: Probe::new(context.proc("diskstats")),
        buf: Vec::new(),
        names,
        rates: context.disks.clone(),
    };
    emit(Found::new("disks", metrics, unit).identity(identity));
}

/// Id and name for people. Kernel names can swap between boots, so the id comes from model and serial number.
fn identify(dir: &Path, name: &str) -> (String, String) {
    let Some(model) = probe::text(dir.join("device/model")) else { return (slug(name), name.to_owned()) };
    let serial = ["device/serial", "device/wwid", "wwid"].iter().find_map(|file| probe::text(dir.join(file)));
    let tail = serial.map_or_else(|| name.to_owned(), |serial| short_hash(&serial));
    (slug(&format!("{model} {tail}")), model)
}

/// Six digits that stand for a serial number: disks of one batch differ in the middle of it, and settings that people
/// share should not contain it. FNV-1a, because the result must stay the same forever.
fn short_hash(text: &str) -> String {
    let hash =
        text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{:06x}", (hash ^ (hash >> 24) ^ (hash >> 48)) & 0xff_ffff)
}

fn lock(rates: &Mutex<Rates>) -> std::sync::MutexGuard<'_, Rates> {
    rates.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Disks {
    probe: Probe,
    buf: Vec<u8>,
    names: Vec<String>,
    rates: Arc<Mutex<Rates>>,
}

impl Unit for Disks {
    fn sample(&mut self, now: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        if self.probe.read_into(&mut self.buf).is_err() {
            return Ok(());
        }
        // Only the lines of whole disks: there can be dozens of loop devices.
        let text = String::from_utf8_lossy(&self.buf);
        let lines: String = text
            .lines()
            .filter(|line| {
                line.split_ascii_whitespace().nth(2).is_some_and(|name| self.names.iter().any(|n| n == name))
            })
            .flat_map(|line| [line, "\n"])
            .collect();
        let Ok(stats) = DiskStats::from_buf_read(lines.as_bytes()) else { return Ok(()) };
        let mut rates = lock(&self.rates);
        let mut sum = [f64::NAN; 2];
        for stat in stats.0 {
            let Some(i) = self.names.iter().position(|n| *n == stat.name) else { continue };
            let bytes = [("<", stat.sectors_read * SECTOR), (">", stat.sectors_written * SECTOR)];
            for (direction, (mark, bytes)) in bytes.into_iter().enumerate() {
                let speed = rates.update(&format!("{mark}{}", stat.name), now, bytes);
                out[2 + i * 3 + direction] = speed;
                if speed.is_finite() {
                    sum[direction] = speed + if sum[direction].is_nan() { 0.0 } else { sum[direction] };
                }
            }
            // Milliseconds with at least one request running, per second.
            let busy = rates.update(&format!("*{}", stat.name), now, stat.time_in_progress);
            out[4 + i * 3] = (busy / 10.0).min(100.0);
        }
        out[..2].copy_from_slice(&sum);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;
    use std::time::Duration;

    #[test]
    fn twins_from_one_batch_differ() {
        assert_ne!(short_hash("4ETKF0VLZ0E9"), short_hash("4ETKF0XPZ0E9"));
        assert_eq!(short_hash("4ETKF0XPZ0E9"), "c0b0d0");
    }

    #[test]
    fn whole_disks_with_stable_ids() {
        let line = |read: u64, busy: u64| {
            format!(
                "   7 0 loop0 1 0 8 0 0 0 0 0 0 0 0\n 259 0 nvme1n1 10 0 {read} 5 10 0 100 5 0 {busy} 10\n 259 1 nvme1n1p1 10 0 {read} 5 10 0 100 5 0 {busy} 10\n"
            )
        };
        let tree = Tree::new(&[
            ("proc/diskstats", &line(1000, 100)),
            ("sys/block/loop0/size", "8"),
            ("sys/block/nvme1n1/device/model", "KIOXIA EXCERIA G3                       \n"),
            ("sys/block/nvme1n1/device/serial", "  4ETKF0XPZ0E9 \n"),
        ]);
        let mut found = find_all(&tree.context(), find);
        let start = Instant::now();
        sample(&mut found, start);
        tree.write("proc/diskstats", &line(3000, 600));
        let v = sample(&mut found, start + Duration::from_secs(1));
        assert_eq!((v["disk.read"], v["disk.write"]), (2000.0 * 512.0, 0.0));
        assert_eq!(v["disk.kioxia-exceria-g3-c0b0d0.busy"], 50.0);
        assert_eq!(v.len(), 5);
    }
}
