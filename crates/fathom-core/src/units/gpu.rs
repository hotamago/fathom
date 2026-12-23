//! Graphics cards. NVIDIA goes through NVML (see `nvidia.rs`), the others through sysfs.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::{Context, Emit, is_pci_address, nvidia, pci_address, pci_slug};
use crate::metric::{Group, Kind, Metric, slug};
use crate::probe::{self, PowerState, Probe};
use crate::unit::{Found, Gone, Rate, Unit};

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let drm = context.sys("class/drm");
    let entries = probe::entries(&drm);
    if context.is_real() {
        // Also finds cards that no display driver uses.
        for address in
            probe::entries(context.sys("bus/pci/drivers/nvidia")).iter().filter(|n| is_pci_address(n))
        {
            let device = context.sys("bus/pci/devices").join(address);
            let is_display = probe::text(device.join("class")).is_some_and(|class| class.starts_with("0x03"));
            if is_display {
                emit(nvidia::describe(context, address, &device));
            }
        }
    }
    for card in entries.iter().filter(|n| n.starts_with("card") && !n.contains('-')) {
        let dir = drm.join(card);
        let Ok(device) = std::fs::canonicalize(dir.join("device")) else { continue };
        let driver = std::fs::read_link(device.join("driver")).unwrap_or_default();
        let driver = driver.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if driver == "nvidia" {
            continue;
        }
        if let Some(found) = describe(&dir, &device, &driver) {
            emit(found);
        }
    }
}

/// One value of a card: how to read it.
enum Reading {
    /// File and factor.
    File(Probe, f64),
    /// Share of time not spent in the deepest idle state, from counters in milliseconds. One per engine group.
    Awake(Vec<(Probe, Rate)>),
    /// Energy counter in microjoules.
    Energy(Probe, Rate),
    /// Used and total.
    Share(Probe, Probe),
    /// 1 while the card is powered.
    Powered,
}

fn describe(card: &Path, device: &Path, driver: &str) -> Option<Found> {
    let address = pci_address(device);
    let id = address
        .as_deref()
        .map_or_else(|| slug(&device.file_name().unwrap_or_default().to_string_lossy()), pci_slug);
    let name = name(device).unwrap_or_else(|| driver.to_owned());
    let mut metrics = Vec::new();
    let mut readings = Vec::new();
    let mut add = |field: &str, kind: Kind, label: &str, reading: Reading| {
        let metric =
            Metric::new(format!("gpu.{id}.{field}"), Group::Gpu, kind, label).source(driver).device(&name);
        metrics.push(match (field, kind) {
            ("temperature", _) => metric.limits(85.0, 95.0),
            (_, Kind::Percent) => metric.max(100.0),
            _ => metric,
        });
        readings.push(reading);
    };
    let file = |path: PathBuf| Probe::existing(path);

    if let Some(probe) = file(device.join("gpu_busy_percent")) {
        add("usage", Kind::Percent, "Usage", Reading::File(probe, 1.0));
    } else {
        let idle = idle_counters(card, device);
        if !idle.is_empty() {
            let counters = idle.into_iter().map(|path| (Probe::new(path), Rate::default())).collect();
            add("usage", Kind::Percent, "Active time", Reading::Awake(counters));
        }
    }
    let (used, total) = (device.join("mem_info_vram_used"), device.join("mem_info_vram_total"));
    if used.exists() && total.exists() {
        let share = Reading::Share(Probe::new(&used), Probe::new(&total));
        add("memory.percent", Kind::Percent, "Memory usage", share);
        add("memory.used", Kind::Bytes, "Memory used", Reading::File(Probe::new(used), 1.0));
        add("memory.total", Kind::Bytes, "Memory", Reading::File(Probe::new(total), 1.0));
    }
    let clocks = ["gt/gt0/rps_act_freq_mhz", "gt_act_freq_mhz", "device/tile0/gt0/freq0/act_freq"]
        .map(|f| card.join(f));
    if let Some(probe) = clocks.into_iter().find_map(file) {
        add("clock", Kind::Hertz, "Clock", Reading::File(probe, 1e6));
    }
    for monitor in probe::entries(device.join("hwmon")) {
        let dir = device.join("hwmon").join(monitor);
        for (sensor, field, label) in [
            ("temp1", "temperature", "Temperature"),
            ("temp2", "temperature.hotspot", "Hottest spot"),
            ("temp3", "temperature.memory", "Memory temperature"),
        ] {
            if let Some(probe) = file(dir.join(format!("{sensor}_input"))) {
                add(field, Kind::Celsius, label, Reading::File(probe, 1e-3));
            }
        }
        if let Some(probe) = file(dir.join("fan1_input")) {
            add("fan", Kind::Rpm, "Fan", Reading::File(probe, 1.0));
        }
        if let Some(probe) = file(dir.join("power1_average")).or_else(|| file(dir.join("power1_input"))) {
            add("power", Kind::Watt, "Power", Reading::File(probe, 1e-6));
        } else if let Some(probe) = file(dir.join("energy1_input")) {
            add("power", Kind::Watt, "Power", Reading::Energy(probe, Rate::default()));
        }
        if let Some(probe) = file(dir.join("freq1_input")) {
            add("clock", Kind::Hertz, "Clock", Reading::File(probe, 1.0));
        }
    }
    if metrics.is_empty() {
        return None;
    }
    let power = PowerState::of(device);
    let metric = Metric::new(format!("gpu.{id}.powered"), Group::Gpu, Kind::Count, "Powered");
    metrics.push(metric.source(driver).device(&name));
    readings.push(Reading::Powered);
    let identity = format!("{} {}", card.display(), device.display());
    Some(
        Found::new(format!("gpu {id}"), metrics, Card { readings, power })
            .identity(identity)
            .info(format!("gpu.{id}.name"), name)
            .info(format!("gpu.{id}.driver"), driver),
    )
}

/// Counters of the time spent idle, in milliseconds: one per group of engines (render, media).
fn idle_counters(card: &Path, device: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for gt in probe::entries(card.join("gt")) {
        out.push(card.join("gt").join(gt).join("rc6_residency_ms"));
    }
    for tile in probe::entries(device).iter().filter(|n| n.starts_with("tile")) {
        for gt in probe::entries(device.join(tile)).iter().filter(|n| n.starts_with("gt")) {
            out.push(device.join(tile).join(gt).join("gtidle/idle_residency_ms"));
        }
    }
    out.retain(|path| path.exists());
    if out.is_empty() {
        out.extend(Some(card.join("power/rc6_residency_ms")).filter(|path| path.exists()));
    }
    out
}

/// Name from the PCI database: "Navi 31 [Radeon RX 7900 XT]" gives "Radeon RX 7900 XT".
fn name(device: &Path) -> Option<String> {
    let id = |file: &str| Some(probe::text(device.join(file))?.trim_start_matches("0x").to_owned());
    let (vendor, product) = (id("vendor")?, id("device")?);
    let file = ["/usr/share/misc/pci.ids", "/usr/share/hwdata/pci.ids"]
        .iter()
        .find_map(|p| std::fs::File::open(p).ok());
    let found = file.and_then(|file| lookup(BufReader::new(file), &vendor, &product));
    let maker = match vendor.as_str() {
        "1002" => "AMD",
        "8086" => "Intel",
        "10de" => "NVIDIA",
        _ => "",
    };
    match found {
        Some(name) => {
            let short = name.rsplit_once('[').and_then(|(_, tail)| tail.strip_suffix(']')).unwrap_or(&name);
            Some(if short.starts_with(maker) { short.to_owned() } else { format!("{maker} {short}") })
        }
        None if maker.is_empty() => None,
        None => Some(format!("{maker} graphics")),
    }
}

fn lookup(database: impl BufRead, vendor: &str, product: &str) -> Option<String> {
    let mut inside = false;
    for line in database.split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        if !line.starts_with(['\t', '#']) {
            if inside {
                return None;
            }
            inside = line.starts_with(vendor);
        } else if inside && let Some(name) = line.strip_prefix('\t').and_then(|l| l.strip_prefix(product)) {
            return Some(name.trim().to_owned());
        }
    }
    None
}

struct Card {
    readings: Vec<Reading>,
    power: PowerState,
}

impl Unit for Card {
    fn sample(&mut self, now: Instant, want: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        if self.power.asleep() {
            for (slot, reading) in out.iter_mut().zip(&self.readings) {
                if matches!(reading, Reading::Powered) {
                    *slot = 0.0;
                }
            }
            return Ok(());
        }
        for (i, reading) in self.readings.iter_mut().enumerate() {
            if !want[i] {
                continue;
            }
            out[i] = match reading {
                Reading::File(probe, scale) => probe.reading(*scale)?,
                Reading::Share(used, total) => used.reading(100.0)? / total.reading(1.0)?,
                Reading::Energy(probe, rate) => rate.update(now, probe.reading(1.0)?.max(0.0) as u64) / 1e6,
                Reading::Awake(counters) => {
                    let mut busiest = f64::NAN;
                    for (probe, rate) in counters {
                        let idle = rate.update(now, probe.reading(1.0)?.max(0.0) as u64);
                        busiest = busiest.max(100.0 - (idle / 10.0).min(100.0));
                    }
                    busiest
                }
                Reading::Powered => 1.0,
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;
    use std::time::Duration;

    const AMD: &str = "sys/devices/pci0000:00/0000:03:00.0";
    const INTEL: &str = "sys/devices/pci0000:00/0000:00:02.0";

    #[test]
    fn amd_and_intel_cards() {
        let amd = |file: &str| format!("{AMD}/{file}");
        let intel = |file: &str| format!("{INTEL}/{file}");
        let tree = Tree::new(&[
            (&amd("gpu_busy_percent"), "37\n"),
            (&amd("mem_info_vram_used"), "2000\n"),
            (&amd("mem_info_vram_total"), "8000\n"),
            (&amd("hwmon/hwmon4/temp1_input"), "55000\n"),
            (&amd("hwmon/hwmon4/power1_average"), "120000000\n"),
            (&amd("hwmon/hwmon4/fan1_input"), "900\n"),
            (&amd("power/runtime_status"), "active\n"),
            (&intel("drm/card1/gt/gt0/rc6_residency_ms"), "1000\n"),
            (&intel("drm/card1/gt/gt1/rc6_residency_ms"), "1000\n"),
            (&intel("drm/card1/gt/gt0/rps_act_freq_mhz"), "800\n"),
        ]);
        tree.link("sys/class/drm/card0", &amd("drm/card0"));
        tree.link(&amd("drm/card0/device"), AMD);
        tree.link(&amd("driver"), "sys/bus/pci/drivers/amdgpu");
        tree.link("sys/class/drm/card1", &intel("drm/card1"));
        tree.link(&intel("drm/card1/device"), INTEL);
        tree.link(&intel("driver"), "sys/bus/pci/drivers/i915");
        let mut found = find_all(&tree.context(), find);
        let start = Instant::now();
        let v = sample(&mut found, start);
        assert_eq!((v["gpu.03-00-0.usage"], v["gpu.03-00-0.memory.percent"]), (37.0, 25.0));
        assert_eq!(
            (v["gpu.03-00-0.temperature"], v["gpu.03-00-0.power"], v["gpu.03-00-0.fan"]),
            (55.0, 120.0, 900.0)
        );
        assert_eq!(v["gpu.00-02-0.clock"], 8e8);

        // Render engines were busy a quarter of the second, media engines not at all. The AMD card fell asleep.
        tree.write(&intel("drm/card1/gt/gt0/rc6_residency_ms"), "1750\n");
        tree.write(&intel("drm/card1/gt/gt1/rc6_residency_ms"), "2000\n");
        tree.write(&amd("power/runtime_status"), "suspended\n");
        let v = sample(&mut found, start + Duration::from_secs(1));
        assert_eq!(v["gpu.00-02-0.usage"], 25.0);
        assert_eq!(v["gpu.03-00-0.powered"], 0.0);
        assert!(v["gpu.03-00-0.usage"].is_nan());
    }

    #[test]
    fn names_from_the_pci_database() {
        let db = "# x\n1002  AMD\n\t744c  Navi 31 [Radeon RX 7900 XT]\n\t\t1002 0e3b  Sub\n8086  Intel\n\t744c  Other\n";
        assert_eq!(lookup(db.as_bytes(), "1002", "744c").as_deref(), Some("Navi 31 [Radeon RX 7900 XT]"));
        assert_eq!(lookup(db.as_bytes(), "1002", "ffff"), None);
        assert_eq!(lookup(db.as_bytes(), "8086", "744c").as_deref(), Some("Other"));
    }
}
