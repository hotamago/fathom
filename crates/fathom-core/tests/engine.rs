//! The engine as a whole on a fake machine, with a sensor that hangs like a broken driver does.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use fathom_core::{Engine, Options, Roots};

struct Machine(tempfile::TempDir);

impl Machine {
    fn new() -> Self {
        let machine = Self(tempfile::tempdir().unwrap());
        machine.write("proc/stat", "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 100 0 100 800 0 0 0 0 0 0\n");
        machine.write("proc/loadavg", "0.50 1.25 2.00 3/900 4242\n");
        machine.write("proc/uptime", "10.0 9.0\n");
        machine.chip("hwmon0", "acpitz", &[("temp1_input", "40000\n")]);
        machine
    }

    fn path(&self, path: &str) -> std::path::PathBuf {
        self.0.path().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn chip(&self, number: &str, name: &str, files: &[(&str, &str)]) {
        self.write(&format!("sys/class/hwmon/{number}/name"), name);
        for (file, content) in files {
            self.write(&format!("sys/class/hwmon/{number}/{file}"), content);
        }
    }

    fn engine(&self) -> Engine {
        Engine::new(Options { roots: Roots { proc: self.path("proc"), sys: self.path("sys") } })
    }
}

fn fifo(path: &Path) {
    let _ = std::fs::remove_file(path);
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

#[test]
fn only_what_is_asked_for_is_read() {
    let machine = Machine::new();
    let mut engine = machine.engine();
    let now = Instant::now();
    assert!(engine.rescan(now, false));
    assert!(!engine.rescan(now, false));
    engine.sample(now, ["load.1", "no.such.metric"].into_iter());
    assert_eq!(engine.value("load.1"), 0.5);
    assert!(engine.value("system.uptime").is_nan(), "not asked for");
    assert!(engine.value("cpu.temperature").is_nan(), "not asked for");
    assert!(engine.value("no.such.metric").is_nan());
}

#[test]
fn a_hanging_sensor_costs_one_short_wait() {
    let machine = Machine::new();
    machine.chip("hwmon1", "broken", &[]);
    fifo(&machine.path("sys/class/hwmon/hwmon1/temp1_input"));
    let mut engine = machine.engine();
    let wanted = ["temp.broken.temp1", "cpu.temperature", "load.1", "temp.average", "temp.maximum"];
    let start = Instant::now();
    engine.rescan(start, false);
    engine.sample(start, wanted.into_iter());
    assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
    assert_eq!((engine.value("cpu.temperature"), engine.value("load.1")), (40.0, 0.5));
    assert_eq!((engine.value("temp.average"), engine.value("temp.maximum")), (40.0, 40.0));
    assert!(engine.value("temp.broken.temp1").is_nan());
    assert_eq!(engine.slow(), ["sensor broken"]);

    let again = Instant::now();
    for _ in 0..10 {
        engine.sample(Instant::now(), wanted.into_iter());
    }
    assert!(again.elapsed() < Duration::from_millis(200), "{:?}", again.elapsed());
}

#[test]
fn hardware_comes_and_goes() {
    let machine = Machine::new();
    let mut engine = machine.engine();
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    engine.rescan(start, false);
    engine.sample(start, ["load.1"].into_iter());
    let generation = engine.generation();

    machine.chip("hwmon1", "usbfan", &[("fan1_input", "1500\n")]);
    assert!(!engine.rescan(at(1), false), "not time to look yet");
    assert!(engine.rescan(at(6), false));
    assert_eq!(engine.generation(), generation + 1);
    // Units that stayed keep their counters: usage needs no second first reading.
    machine.write("proc/stat", "cpu  150 0 100 850 0 0 0 0 0 0\ncpu0 150 0 100 850 0 0 0 0 0 0\n");
    engine.sample(at(6), ["fan.usbfan.fan1"].into_iter());
    assert_eq!((engine.value("fan.usbfan.fan1"), engine.value("cpu.usage")), (1500.0, 50.0));

    std::fs::remove_dir_all(machine.path("sys/class/hwmon/hwmon1")).unwrap();
    engine.sample(at(7), ["fan.usbfan.fan1"].into_iter());
    assert!(engine.rescan(at(12), false));
    assert!(engine.value("fan.usbfan.fan1").is_nan());
    assert!(engine.catalog().iter().all(|m| m.id != "fan.usbfan.fan1"));

    let history = engine.history("cpu.usage", at(7), Duration::from_secs(1), 2);
    assert_eq!(history[0], 50.0);
}
