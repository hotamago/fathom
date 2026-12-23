use std::time::Instant;

use procfs_core::{FromBufRead, Meminfo};

use super::{Context, Emit};
use crate::metric::{Group, Kind, Metric};
use crate::probe::{self, Probe};
use crate::unit::{Found, Gone, Unit};

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let mut probe = Probe::new(context.proc("meminfo"));
    let mut buf = Vec::new();
    let Some(info) = read(&mut probe, &mut buf) else { return };
    let (total, swap) = (info.mem_total as f64, info.swap_total as f64);
    let bytes = |id: &str, label: &str| Metric::new(id, Group::Memory, Kind::Bytes, label);
    let percent = |id: &str, label: &str| {
        Metric::new(id, Group::Memory, Kind::Percent, label).max(100.0).limits(85.0, 95.0)
    };
    let mut metrics = vec![
        percent("memory.percent", "Usage"),
        bytes("memory.used", "Used").max(total).limits(total * 0.85, total * 0.95),
        bytes("memory.available", "Available").max(total),
        bytes("memory.cached", "Cached").max(total),
        bytes("memory.free", "Free").max(total),
        bytes("memory.total", "Total"),
    ];
    if swap > 0.0 {
        metrics.extend([
            percent("swap.percent", "Swap usage"),
            bytes("swap.used", "Swap used").max(swap),
            bytes("swap.total", "Swap total"),
        ]);
    }
    let identity = format!("{total} {swap}");
    emit(Found::new("memory", metrics, Memory { probe, buf }).identity(identity));

    let stats: Vec<Probe> = probe::entries(context.sys("block"))
        .into_iter()
        .filter(|name| name.starts_with("zram"))
        .filter_map(|name| Probe::existing(context.sys("block").join(name).join("mm_stat")))
        .collect();
    if !stats.is_empty() {
        let metrics = vec![
            bytes("zram.stored", "Compressed memory: content").source("zram"),
            bytes("zram.used", "Compressed memory: size in RAM").source("zram"),
            Metric::new("zram.ratio", Group::Memory, Kind::Ratio, "Compression").source("zram"),
        ];
        let identity = stats.len().to_string();
        emit(Found::new("zram", metrics, Zram(stats)).identity(identity));
    }
}

fn read(probe: &mut Probe, buf: &mut Vec<u8>) -> Option<Meminfo> {
    probe.read_into(buf).ok()?;
    Meminfo::from_buf_read(buf.as_slice()).ok()
}

struct Memory {
    probe: Probe,
    buf: Vec<u8>,
}

impl Unit for Memory {
    fn sample(&mut self, _: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let Some(info) = read(&mut self.probe, &mut self.buf) else { return Ok(()) };
        let total = info.mem_total;
        let available = info.mem_available.unwrap_or(info.mem_free + info.cached).min(total);
        let share = |part: u64, whole: u64| if whole == 0 { 0.0 } else { part as f64 / whole as f64 * 100.0 };
        let used = total - available;
        let cached = info.cached + info.buffers + info.s_reclaimable.unwrap_or(0);
        let swap_used = info.swap_total.saturating_sub(info.swap_free);
        let values = [
            share(used, total),
            used as f64,
            available as f64,
            cached as f64,
            info.mem_free as f64,
            total as f64,
            share(swap_used, info.swap_total),
            swap_used as f64,
            info.swap_total as f64,
        ];
        for (slot, value) in out.iter_mut().zip(values) {
            *slot = value;
        }
        Ok(())
    }
}

struct Zram(Vec<Probe>);

impl Unit for Zram {
    fn sample(&mut self, _: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let (mut stored, mut compressed, mut used) = (0u64, 0u64, 0u64);
        let mut buf = Vec::new();
        for probe in &mut self.0 {
            probe.read_into(&mut buf).map_err(|_| Gone)?;
            let text = String::from_utf8_lossy(&buf);
            let mut fields = text.split_ascii_whitespace().map(|f| f.parse().unwrap_or(0));
            stored += fields.next().unwrap_or(0);
            compressed += fields.next().unwrap_or(0);
            used += fields.next().unwrap_or(0);
        }
        out[0] = stored as f64;
        out[1] = used as f64;
        out[2] = if compressed == 0 { f64::NAN } else { stored as f64 / compressed as f64 };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;

    #[test]
    fn memory_swap_and_zram() {
        let tree = Tree::new(&[
            (
                "proc/meminfo",
                "MemTotal: 1000 kB\nMemFree: 100 kB\nMemAvailable: 600 kB\nBuffers: 10 kB\nCached: 300 kB\nSwapCached: 0 kB\nActive: 0 kB\nInactive: 0 kB\nSwapTotal: 200 kB\nSwapFree: 150 kB\nDirty: 0 kB\nWriteback: 0 kB\nMapped: 0 kB\nSlab: 0 kB\nSReclaimable: 90 kB\nCommitted_AS: 0 kB\nVmallocTotal: 0 kB\nVmallocUsed: 0 kB\nVmallocChunk: 0 kB\n",
            ),
            ("sys/block/zram0/mm_stat", "  4000 1000 1200 0 0 0 0 0 0\n"),
        ]);
        let v = sample(&mut find_all(&tree.context(), find), Instant::now());
        assert_eq!((v["memory.percent"], v["memory.used"]), (40.0, 400.0 * 1024.0));
        assert_eq!(v["memory.cached"], 400.0 * 1024.0);
        assert_eq!((v["swap.percent"], v["swap.used"]), (25.0, 50.0 * 1024.0));
        assert_eq!((v["zram.ratio"], v["zram.used"]), (4.0, 1200.0));
    }
}
