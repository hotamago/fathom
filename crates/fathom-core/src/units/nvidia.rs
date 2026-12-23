//! NVIDIA cards through NVML, which is loaded when needed and only from the installed driver.
//!
//! Asking a card anything wakes it, and asking again and again keeps it awake: a laptop would lose hours of battery to
//! its own monitor. So a card that may sleep is only asked while something else uses it. When it looks idle, NVML is
//! let go and the card left alone for a while, long enough for the driver to put it to sleep.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};

use super::{Context, pci_slug};
use crate::metric::{Group, Kind, Metric};
use crate::probe::{self, PowerState};
use crate::unit::{Found, Gone, Unit};

const IDLE_READINGS: u32 = 3;
const FIRST_BREAK: Duration = Duration::from_secs(30);
const LAST_BREAK: Duration = Duration::from_secs(300);
/// After NVML failed to start (driver was updated and waits for a reboot).
const RETRY: Duration = Duration::from_secs(60);

/// Order of the values below.
const FIELDS: &[(&str, Kind, &str)] = &[
    ("usage", Kind::Percent, "Usage"),
    ("memory.percent", Kind::Percent, "Memory usage"),
    ("memory.used", Kind::Bytes, "Memory used"),
    ("memory.total", Kind::Bytes, "Memory"),
    ("temperature", Kind::Celsius, "Temperature"),
    ("power", Kind::Watt, "Power"),
    ("clock", Kind::Hertz, "Clock"),
    ("memory.clock", Kind::Hertz, "Memory clock"),
    ("fan", Kind::Percent, "Fan"),
    ("encoder", Kind::Percent, "Video encoder"),
    ("decoder", Kind::Percent, "Video decoder"),
    ("powered", Kind::Count, "Powered"),
];
const USAGE: usize = 0;
const POWERED: usize = 11;

pub fn describe(context: &Context, address: &str, device: &Path) -> Found {
    let id = pci_slug(address);
    let information =
        std::fs::read_to_string(context.proc(&format!("driver/nvidia/gpus/{address}/information")))
            .unwrap_or_default();
    let name = information
        .lines()
        .find_map(|line| line.strip_prefix("Model:"))
        .map_or_else(|| "NVIDIA graphics".to_owned(), |name| name.trim().to_owned());
    let metrics = FIELDS
        .iter()
        .map(|(field, kind, label)| {
            let metric = Metric::new(format!("gpu.{id}.{field}"), Group::Gpu, *kind, *label);
            let metric = metric.device(&name).source("NVML");
            match *field {
                "temperature" => metric.limits(83.0, 90.0),
                "memory.percent" => metric.max(100.0).limits(90.0, 98.0),
                _ if *kind == Kind::Percent => metric.max(100.0),
                _ => metric,
            }
        })
        .collect();
    let mut found = Found::new(
        format!("gpu {id}"),
        metrics,
        Nvidia {
            address: address.to_owned(),
            control: device.join("power/control"),
            displays: context.sys("class/drm"),
            power: PowerState::of(device),
            nvml: None,
            not_before: None,
            idle: 0,
            pause: FIRST_BREAK,
        },
    )
    .identity(address)
    .info(format!("gpu.{id}.name"), name);
    if let Some(version) = probe::text(context.sys("module/nvidia/version")) {
        found = found.info(format!("gpu.{id}.driver"), format!("nvidia {version}"));
    }
    // Loading the library and waking the card takes a moment.
    found.patience = Duration::from_millis(1500);
    found
}

struct Nvidia {
    address: String,
    control: PathBuf,
    displays: PathBuf,
    power: PowerState,
    nvml: Option<Nvml>,
    not_before: Option<Instant>,
    idle: u32,
    pause: Duration,
}

impl Nvidia {
    /// The driver may cut the power: allowed by policy and no display on this card.
    fn may_sleep(&self) -> bool {
        if probe::text(&self.control).is_none_or(|control| control != "auto") {
            return false;
        }
        !probe::entries(&self.displays).iter().filter(|name| name.contains('-')).any(|connector| {
            let dir = self.displays.join(connector);
            let ours = std::fs::canonicalize(&dir)
                .is_ok_and(|path| path.components().any(|c| c.as_os_str() == self.address.as_str()));
            ours && probe::text(dir.join("status")).is_some_and(|status| status == "connected")
        })
    }

    fn read(&mut self, want: &[bool], out: &mut [f64]) -> Result<bool, nvml_wrapper::error::NvmlError> {
        if self.nvml.is_none() {
            let library = std::ffi::OsStr::new("libnvidia-ml.so.1");
            // Starting does not touch any card, asking for one below does.
            self.nvml = Some(Nvml::builder().lib_path(library).init()?);
        }
        let Some(nvml) = &self.nvml else { return Ok(false) };
        let device = nvml.device_by_pci_bus_id(self.address.as_str())?;
        let mut set = |i: usize, value: f64| out[i] = value;
        let usage = device.utilization_rates().ok().map(|u| f64::from(u.gpu));
        set(USAGE, usage.unwrap_or(f64::NAN));
        if want[1..4].contains(&true)
            && let Ok(memory) = device.memory_info()
        {
            set(1, memory.used as f64 / memory.total.max(1) as f64 * 100.0);
            set(2, memory.used as f64);
            set(3, memory.total as f64);
        }
        if want[4] {
            set(4, device.temperature(TemperatureSensor::Gpu).map_or(f64::NAN, f64::from));
        }
        if want[5] {
            set(5, device.power_usage().map_or(f64::NAN, |milliwatts| f64::from(milliwatts) / 1000.0));
        }
        for (i, clock) in [(6, Clock::Graphics), (7, Clock::Memory)] {
            if want[i] {
                set(i, device.clock_info(clock).map_or(f64::NAN, |megahertz| f64::from(megahertz) * 1e6));
            }
        }
        if want[8] {
            set(8, device.fan_speed(0).map_or(f64::NAN, f64::from));
        }
        if want[9] {
            set(9, device.encoder_utilization().map_or(f64::NAN, |u| f64::from(u.utilization)));
        }
        if want[10] {
            set(10, device.decoder_utilization().map_or(f64::NAN, |u| f64::from(u.utilization)));
        }
        let unused = usage.is_none_or(|u| u == 0.0)
            && device.running_graphics_processes_count().unwrap_or(0) == 0
            && device.running_compute_processes_count().unwrap_or(0) == 0;
        Ok(unused)
    }
}

impl Unit for Nvidia {
    fn sample(&mut self, now: Instant, want: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        if self.power.asleep() {
            self.rest();
            self.not_before = None;
            self.pause = FIRST_BREAK;
            out[POWERED] = 0.0;
            return Ok(());
        }
        out[POWERED] = 1.0;
        if self.not_before.is_some_and(|t| now < t) {
            if self.idle > 0 {
                out[USAGE] = 0.0;
            }
            return Ok(());
        }
        self.not_before = None;
        match self.read(want, out) {
            Ok(unused) => {
                self.idle = if unused { self.idle + 1 } else { 0 };
                if !unused {
                    self.pause = FIRST_BREAK;
                }
                if self.idle >= IDLE_READINGS && self.may_sleep() {
                    self.nvml = None;
                    self.not_before = Some(now + self.pause);
                    self.pause = (self.pause * 2).min(LAST_BREAK);
                    // One reading after the break is enough to see whether it is still unused.
                    self.idle = IDLE_READINGS - 1;
                }
            }
            Err(error) => {
                tracing::debug!(%error, card = self.address, "NVML does not answer");
                self.nvml = None;
                self.idle = 0;
                self.not_before = Some(now + RETRY);
            }
        }
        Ok(())
    }

    fn rest(&mut self) {
        self.nvml = None;
        self.idle = 0;
    }
}
