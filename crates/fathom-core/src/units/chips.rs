//! Hardware monitoring chips (/sys/class/hwmon): temperatures, fans, voltages, currents and power.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{Context, Emit, pci_address, pci_slug};
use crate::metric::{Group, Kind, Metric, slug};
use crate::probe::{self, PowerState, Probe};
use crate::unit::{Found, Gone, Unit};

struct Sensor {
    /// `temp1`
    name: String,
    file: PathBuf,
    kind: SensorKind,
    label: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
struct SensorKind {
    prefix: &'static str,
    id: &'static str,
    group: Group,
    kind: Kind,
    scale: f64,
    word: &'static str,
}

const KINDS: &[SensorKind] = &[
    SensorKind {
        prefix: "temp",
        id: "temp",
        group: Group::Temperature,
        kind: Kind::Celsius,
        scale: 1e-3,
        word: "Sensor",
    },
    SensorKind { prefix: "fan", id: "fan", group: Group::Fan, kind: Kind::Rpm, scale: 1.0, word: "Fan" },
    SensorKind {
        prefix: "in",
        id: "volt",
        group: Group::Voltage,
        kind: Kind::Volt,
        scale: 1e-3,
        word: "Input",
    },
    SensorKind {
        prefix: "curr",
        id: "current",
        group: Group::Power,
        kind: Kind::Ampere,
        scale: 1e-3,
        word: "Current",
    },
    SensorKind {
        prefix: "power",
        id: "power",
        group: Group::Power,
        kind: Kind::Watt,
        scale: 1e-6,
        word: "Power",
    },
];

struct Chip {
    dir: PathBuf,
    /// Driver name without the numbers that change between boots.
    name: String,
    /// Where the chip sits: PCI slot, I²C address or device name.
    place: String,
    /// Kernel name of the device: `nvme0`.
    node: String,
    sensors: Vec<Sensor>,
}

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let base = context.sys("class/hwmon");
    let mut chips: Vec<Chip> =
        probe::entries(&base).iter().filter_map(|entry| chip(&base.join(entry))).collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for chip in &chips {
        *seen.entry(chip.name.clone()).or_default() += 1;
    }
    let processor = processor_sensor(&chips);
    for (i, chip) in chips.drain(..).enumerate() {
        let shared = seen.get(&chip.name).is_some_and(|n| *n > 1);
        let alias = processor.filter(|(c, _)| *c == i).map(|(_, s)| s);
        if !emit(describe(chip, shared, alias)) {
            return;
        }
    }
}

fn chip(dir: &Path) -> Option<Chip> {
    let name = probe::text(dir.join("name"))?;
    let real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
    let elsewhere = ["amdgpu", "nouveau", "i915", "xe"].contains(&name.as_str())
        || real.components().any(|c| c.as_os_str() == "power_supply");
    if elsewhere {
        // Graphics cards and batteries have their own units.
        return None;
    }
    let mut sensors = Vec::new();
    for file in probe::entries(dir) {
        let Some((sensor, field)) = file.split_once('_') else { continue };
        if field != "input" && !(field == "average" && !dir.join(format!("{sensor}_input")).exists()) {
            continue;
        }
        let digits = sensor.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let Some(kind) = KINDS.iter().find(|k| k.prefix == &sensor[..sensor.len() - digits.len()]) else {
            continue;
        };
        let label = probe::text(dir.join(format!("{sensor}_label")));
        sensors.push(Sensor { name: sensor.to_owned(), file: dir.join(&file), kind: *kind, label });
    }
    let device = std::fs::canonicalize(dir.join("device")).unwrap_or(real);
    let last = device.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let place = match (pci_address(&device), i2c_address(&last)) {
        // Numbers of I²C buses change, the controller and the address on the bus do not.
        (Some(controller), Some(address)) => format!("{} {address}", pci_slug(&controller)),
        (Some(address), None) => pci_slug(&address),
        (None, Some(address)) => address.to_owned(),
        (None, None) => last.clone(),
    };
    (!sensors.is_empty()).then(|| Chip {
        dir: dir.to_owned(),
        name: driver(&name),
        place,
        node: last,
        sensors,
    })
}

/// `0051` of `1-0051`
fn i2c_address(name: &str) -> Option<&str> {
    let (bus, address) = name.split_once('-')?;
    let hex = address.len() == 4 && address.bytes().all(|b| b.is_ascii_hexdigit());
    (hex && !bus.is_empty() && bus.bytes().all(|b| b.is_ascii_digit())).then_some(address)
}

/// `iwlwifi_1` and `r8169_0_400:00` get a new number now and then.
fn driver(name: &str) -> String {
    const NUMBERED: &[&str] = &[
        "iwlwifi",
        "r8169",
        "mt7921",
        "mt7925",
        "ath10k",
        "ath11k",
        "ath12k",
        "igc",
        "ixgbe",
        "acpitz",
        "hidpp_battery",
    ];
    let known =
        NUMBERED.iter().find(|known| name.strip_prefix(**known).is_some_and(|rest| rest.starts_with('_')));
    known.map_or(name, |known| known).to_owned()
}

/// The sensor that speaks for the processor: chip and sensor index.
fn processor_sensor(chips: &[Chip]) -> Option<(usize, usize)> {
    const WANTED: &[(&str, &[&str])] = &[
        ("coretemp", &["Package id 0"]),
        ("k10temp", &["Tdie", "Tctl"]),
        ("zenpower", &["Tdie", "Tctl"]),
        ("cpu_thermal", &[]),
        ("soc_thermal", &[]),
        ("thinkpad", &["CPU"]),
        ("dell_smm", &["CPU"]),
        ("acpitz", &[]),
    ];
    WANTED.iter().find_map(|(name, labels)| {
        let chip = chips.iter().position(|c| c.name == *name)?;
        let temperature = |s: &Sensor| s.kind.kind == Kind::Celsius;
        let sensors = &chips[chip].sensors;
        let labelled = labels.iter().find_map(|label| {
            sensors.iter().position(|s| temperature(s) && s.label.as_deref().is_some_and(|l| l == *label))
        });
        labelled.or_else(|| sensors.iter().position(temperature)).map(|sensor| (chip, sensor))
    })
}

fn describe(chip: Chip, shared: bool, processor: Option<usize>) -> Found {
    // One of a kind today, two after an upgrade: such chips carry their place in the id from the start.
    let often_many =
        ["nvme", "drivetemp", "spd5118", "jc42", "ucsi_source_psy"].contains(&chip.name.as_str());
    let id =
        if shared || often_many { slug(&format!("{} {}", chip.name, chip.place)) } else { slug(&chip.name) };
    let device = match device_name(&chip) {
        name if shared && !name.starts_with("Memory") => format!("{name} ({})", chip.node),
        name => name,
    };
    let mut metrics = Vec::new();
    let mut probes = Vec::new();
    let mut used = HashSet::new();
    let alone = |kind: Kind| chip.sensors.iter().filter(|s| s.kind.kind == kind).count() == 1;
    for sensor in &chip.sensors {
        let number = &sensor.name[sensor.kind.prefix.len()..];
        let label = match &sensor.label {
            Some(label) => label.clone(),
            None if alone(sensor.kind.kind) => String::new(),
            None => format!("{} {number}", sensor.kind.word),
        };
        let mut part = slug(sensor.label.as_deref().unwrap_or(&sensor.name));
        if part.is_empty() || !used.insert((sensor.kind.id, part.clone())) {
            part = format!("{part}-{}", sensor.name);
        }
        let metric = Metric::new(
            format!("{}.{id}.{part}", sensor.kind.id),
            sensor.kind.group,
            sensor.kind.kind,
            label,
        );
        metrics.push(
            with_limits(metric, &chip, sensor)
                .device(&device)
                .source(format!("{} {}", chip.name, sensor.name)),
        );
        probes.push((Probe::new(&sensor.file), sensor.kind));
    }
    if let Some(i) = processor {
        let sensor = &chip.sensors[i];
        let metric = Metric::new("cpu.temperature", Group::Cpu, Kind::Celsius, "Temperature");
        let mut metric = with_limits(metric, &chip, sensor).source(metrics[i].source.clone());
        if metric.crit.is_nan() {
            metric = metric.limits(85.0, 95.0);
        }
        metrics.push(metric);
        probes.push((Probe::new(&sensor.file), sensor.kind));
    }
    let device_dir = std::fs::canonicalize(chip.dir.join("device")).unwrap_or_else(|_| chip.dir.clone());
    let seconds = match chip.name.as_str() {
        // Reading these asks the drive or a slow bus.
        "nvme" | "spd5118" | "jc42" => 4,
        // Asking more often could keep a disk from spinning down.
        "drivetemp" => 60,
        _ => 0,
    };
    let identity =
        format!("{} {}", std::fs::canonicalize(&chip.dir).unwrap_or_default().display(), chip.sensors.len());
    let mut found =
        Found::new(format!("sensor {id}"), metrics, ChipUnit { probes, power: PowerState::of(&device_dir) })
            .identity(identity)
            .min_period(seconds);
    // Embedded controllers of laptops answer slowly.
    found.patience = Duration::from_millis(500);
    found
}

fn with_limits(metric: Metric, chip: &Chip, sensor: &Sensor) -> Metric {
    if sensor.kind.kind != Kind::Celsius {
        return metric;
    }
    // Firmware often leaves nonsense here.
    let limit = |field: &str| {
        probe::number(chip.dir.join(format!("{}_{field}", sensor.name)))
            .map(|v| v / 1000.0)
            .filter(|v| (40.0..=125.0).contains(v))
    };
    let crit = limit("crit").or_else(|| limit("emergency"));
    let warn =
        limit("max").filter(|max| crit.is_none_or(|crit| *max < crit)).or(crit.map(|crit| crit - 10.0));
    metric.limits(warn.unwrap_or(f64::NAN), crit.unwrap_or(f64::NAN))
}

fn device_name(chip: &Chip) -> String {
    let model = || probe::text(chip.dir.join("device/model"));
    // I²C addresses of memory modules start at 0x50 (0x18 for older sensors) in slot order.
    let module = |first: u32| {
        let address = chip.place.rsplit(' ').next().and_then(|a| u32::from_str_radix(a, 16).ok());
        address.and_then(|a| a.checked_sub(first)).map(|slot| format!("Memory module {}", slot + 1))
    };
    let fixed = match chip.name.as_str() {
        "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "soc_thermal" => "Processor",
        "iwlwifi" | "mt7921" | "mt7925" | "ath10k" | "ath11k" | "ath12k" => "Wi-Fi",
        "r8169" | "igc" | "ixgbe" => "Ethernet",
        "acpitz" => "ACPI",
        "acpi_fan" => "ACPI fan",
        "thinkpad" | "dell_smm" | "hp" | "asus" | "applesmc" => "Laptop",
        "asusec" | "asus_ec_sensors" | "gigabyte_wmi" => "Mainboard",
        name if ["nct", "it8", "f718", "w83", "sch5"].iter().any(|p| name.starts_with(p)) => "Mainboard",
        name if name.starts_with("ucsi_source_psy") => "USB-C port",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.into();
    }
    match chip.name.as_str() {
        "nvme" | "drivetemp" => model(),
        "spd5118" => module(0x50),
        "jc42" => module(0x18),
        _ => None,
    }
    .unwrap_or_else(|| chip.name.clone())
}

struct ChipUnit {
    probes: Vec<(Probe, SensorKind)>,
    power: PowerState,
}

impl Unit for ChipUnit {
    fn sample(&mut self, _: Instant, want: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        if self.power.asleep() {
            return Ok(());
        }
        for (i, (probe, kind)) in self.probes.iter_mut().enumerate() {
            if want[i] {
                let value = probe.reading(kind.scale)?;
                // -273 °C, 65535 °C and the like mean "nothing there".
                let possible = kind.kind != Kind::Celsius || (-60.0..200.0).contains(&value);
                out[i] = if possible { value } else { f64::NAN };
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;

    fn board() -> Tree {
        let tree = Tree::new(&[
            ("sys/devices/platform/coretemp.0/hwmon/hwmon6/name", "coretemp\n"),
            ("sys/devices/platform/coretemp.0/hwmon/hwmon6/temp1_input", "45000\n"),
            ("sys/devices/platform/coretemp.0/hwmon/hwmon6/temp1_label", "Package id 0\n"),
            ("sys/devices/platform/coretemp.0/hwmon/hwmon6/temp1_max", "80000\n"),
            ("sys/devices/platform/coretemp.0/hwmon/hwmon6/temp1_crit", "100000\n"),
            ("sys/devices/platform/coretemp.0/hwmon/hwmon6/temp2_input", "41000\n"),
            ("sys/devices/platform/coretemp.0/hwmon/hwmon6/temp2_label", "Core 0\n"),
            ("sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0/hwmon0/name", "nvme\n"),
            ("sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0/hwmon0/temp1_input", "38850\n"),
            ("sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0/hwmon0/temp1_max", "-273150\n"),
            ("sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0/model", "KIOXIA G3\n"),
            ("sys/devices/platform/nct/hwmon1/name", "nct6798\n"),
            ("sys/devices/platform/nct/hwmon1/fan1_input", "0\n"),
            ("sys/devices/platform/nct/hwmon1/fan2_input", "1200\n"),
            ("sys/devices/platform/nct/hwmon1/in0_input", "1040\n"),
            ("sys/devices/platform/nct/hwmon1/temp1_input", "-275000\n"),
            ("sys/devices/platform/nct/hwmon1/temp1_label", "SYSTIN\n"),
            ("sys/devices/platform/nct/hwmon1/temp2_input", "30000\n"),
            ("sys/devices/platform/nct/hwmon1/temp2_label", "SYSTIN\n"),
            ("sys/devices/platform/nct/hwmon1/power1_average", "2500000\n"),
            ("sys/devices/LNX/power_supply/BAT0/hwmon3/name", "BAT0\n"),
            ("sys/devices/LNX/power_supply/BAT0/hwmon3/in0_input", "15000\n"),
        ]);
        tree.link("sys/class/hwmon/hwmon6", "sys/devices/platform/coretemp.0/hwmon/hwmon6");
        tree.link("sys/class/hwmon/hwmon0", "sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0/hwmon0");
        tree.link(
            "sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0/hwmon0/device",
            "sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0",
        );
        tree.link("sys/class/hwmon/hwmon1", "sys/devices/platform/nct/hwmon1");
        tree.link("sys/class/hwmon/hwmon3", "sys/devices/LNX/power_supply/BAT0/hwmon3");
        tree
    }

    #[test]
    fn ids_do_not_depend_on_hwmon_numbers() {
        let mut found = find_all(&board().context(), find);
        let ids: Vec<&str> = found.iter().flat_map(|f| f.metrics.iter().map(|m| m.id.as_str())).collect();
        assert_eq!(
            ids,
            [
                "temp.nvme-02-00-0.temp1",
                "fan.nct6798.fan1",
                "fan.nct6798.fan2",
                "volt.nct6798.in0",
                "power.nct6798.power1",
                "temp.nct6798.systin",
                "temp.nct6798.systin-temp2",
                "temp.coretemp.package-id-0",
                "temp.coretemp.core-0",
                "cpu.temperature",
            ]
        );
        found.clear();
    }

    #[test]
    fn values_limits_and_names() {
        let tree = board();
        let mut found = find_all(&tree.context(), find);
        let v = sample(&mut found, Instant::now());
        assert_eq!(
            (v["cpu.temperature"], v["fan.nct6798.fan2"], v["volt.nct6798.in0"]),
            (45.0, 1200.0, 1.04)
        );
        assert_eq!(v["power.nct6798.power1"], 2.5);
        assert!(v["temp.nct6798.systin"].is_nan(), "not connected");
        let metric = |id: &str| found.iter().flat_map(|f| &f.metrics).find(|m| m.id == id).unwrap();
        assert_eq!((metric("cpu.temperature").warn, metric("cpu.temperature").crit), (80.0, 100.0));
        let drive = metric("temp.nvme-02-00-0.temp1");
        assert!(drive.warn.is_nan());
        assert_eq!((drive.device.as_str(), drive.label.as_str()), ("KIOXIA G3", ""));
    }

    #[test]
    fn a_sleeping_device_is_left_alone_and_a_missing_one_is_reported() {
        let tree = board();
        let mut found = find_all(&tree.context(), find);
        let nct = &mut found[1];
        let all = vec![true; nct.metrics.len()];
        let mut out = vec![f64::NAN; all.len()];
        std::fs::remove_dir_all(tree.0.path().join("sys/devices/platform/nct")).unwrap();
        assert_eq!(nct.unit.sample(Instant::now(), &all, &mut out), Err(Gone));

        tree.write("sys/devices/pci0000:00/0000:02:00.0/nvme/nvme0/power/runtime_status", "suspended\n");
        let mut found = find_all(&tree.context(), find);
        assert!(sample(&mut found[..1], Instant::now())["temp.nvme-02-00-0.temp1"].is_nan());
    }

    #[test]
    fn memory_modules_by_slot() {
        let tree = Tree::new(&[]);
        for address in ["0051", "0053"] {
            let device = format!("sys/devices/pci0000:00/0000:00:1f.4/i2c-1/1-{address}");
            tree.write(&format!("{device}/hwmon/hwmon4/name"), "spd5118\n");
            tree.write(&format!("{device}/hwmon/hwmon4/temp1_input"), "32750\n");
            tree.link(&format!("{device}/hwmon/hwmon4/device"), &device);
            tree.link(&format!("sys/class/hwmon/hwmon{address}"), &format!("{device}/hwmon/hwmon4"));
        }
        let found = find_all(&tree.context(), find);
        let names: Vec<_> =
            found.iter().map(|f| (f.metrics[0].id.as_str(), f.metrics[0].device.as_str())).collect();
        assert_eq!(
            names,
            [
                ("temp.spd5118-00-1f-4-0051.temp1", "Memory module 2"),
                ("temp.spd5118-00-1f-4-0053.temp1", "Memory module 4")
            ]
        );
    }

    #[test]
    fn numbered_drivers() {
        assert_eq!(driver("iwlwifi_1_9"), "iwlwifi");
        assert_eq!(driver("r8169_0_400:00"), "r8169");
        assert_eq!(driver("nct6798"), "nct6798");
    }
}
