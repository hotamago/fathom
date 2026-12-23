use std::collections::HashMap;
use std::time::Instant;

use super::{Context, Emit};
use crate::metric::{Group, Kind, Metric, slug};
use crate::probe::Probe;
use crate::unit::{Found, Gone, Unit};

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let base = context.sys("class/power_supply");
    for name in crate::probe::entries(&base) {
        let mut probe = Probe::new(base.join(&name).join("uevent"));
        let Some(fields) = read(&mut probe).ok().filter(|f| f.get("TYPE").is_some_and(|t| t == "Battery"))
        else {
            continue;
        };
        let percent = |id: String, label: &str| {
            Metric::new(id, Group::Battery, Kind::Percent, label).max(100.0).source(&name)
        };
        if fields.get("SCOPE").is_some_and(|s| s == "Device") {
            // Mouse, keyboard, headset. Asking one may go over the air.
            let model = fields.get("MODEL_NAME").cloned().unwrap_or_else(|| name.clone());
            let metric = percent(format!("battery.{}.percent", slug(&model)), "Charge")
                .limits(20.0, 10.0)
                .device(model);
            let unit = Battery { probe, watts: None, only_charge: true };
            emit(Found::new(format!("battery {name}"), vec![metric], unit).min_period(60));
            continue;
        }
        let id = slug(&name);
        let metric = |field: &str, kind: Kind, label: &str| {
            Metric::new(format!("battery.{id}.{field}"), Group::Battery, kind, label).source(&name)
        };
        let metrics = vec![
            percent(format!("battery.{id}.percent"), "Charge").limits(20.0, 10.0),
            metric("state", Kind::BatteryState, "State"),
            metric("power", Kind::Watt, "Power"),
            metric("time", Kind::Seconds, "Time left"),
            metric("energy", Kind::WattHour, "Energy"),
            metric("energy.full", Kind::WattHour, "Energy when full"),
            percent(format!("battery.{id}.health"), "Health"),
            metric("cycles", Kind::Count, "Charge cycles"),
            metric("voltage", Kind::Volt, "Voltage"),
        ];
        let model = [fields.get("MANUFACTURER"), fields.get("MODEL_NAME")];
        let model = model.into_iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" ");
        let metrics = metrics.into_iter().map(|m| m.device(&name)).collect();
        let unit = Battery { probe, watts: None, only_charge: false };
        emit(
            Found::new(format!("battery {name}"), metrics, unit)
                .identity(model.clone())
                .info(format!("battery.{id}.model"), model)
                .min_period(4),
        );
    }
}

fn read(probe: &mut Probe) -> std::io::Result<HashMap<String, String>> {
    let mut buf = Vec::new();
    probe.read_into(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    let fields = text.lines().filter_map(|line| line.strip_prefix("POWER_SUPPLY_")?.split_once('='));
    Ok(fields.map(|(key, value)| (key.to_owned(), value.trim().to_owned())).collect())
}

struct Battery {
    probe: Probe,
    /// Smoothed, so that the time left does not jump.
    watts: Option<f64>,
    only_charge: bool,
}

impl Unit for Battery {
    fn sample(&mut self, _: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let fields = read(&mut self.probe).map_err(|_| Gone)?;
        let field = |name: &str| fields.get(name).and_then(|v| v.parse::<f64>().ok());
        let micro = |name: &str| field(name).map(|v| v / 1e6);
        if fields.get("PRESENT").is_some_and(|p| p == "0") {
            return Ok(());
        }
        let nan = f64::NAN;
        out[0] = field("CAPACITY").unwrap_or(nan);
        if self.only_charge {
            return Ok(());
        }
        let state = match fields.get("STATUS").map(String::as_str) {
            Some("Charging") => 1.0,
            Some("Discharging") => 2.0,
            Some("Not charging") => 3.0,
            Some("Full") => 4.0,
            _ => 0.0,
        };
        // Some firmware counts charge (Ah) instead of energy (Wh), and some gives power a sign.
        let volts = micro("VOLTAGE_NOW");
        let nominal = micro("VOLTAGE_MIN_DESIGN").or(volts);
        let energy = |energy: &str, charge: &str| micro(energy).or_else(|| Some(micro(charge)? * nominal?));
        let watts = micro("POWER_NOW").or_else(|| Some(micro("CURRENT_NOW")? * volts?)).map(f64::abs);
        let now = energy("ENERGY_NOW", "CHARGE_NOW");
        let full = energy("ENERGY_FULL", "CHARGE_FULL");
        let design = energy("ENERGY_FULL_DESIGN", "CHARGE_FULL_DESIGN");
        self.watts = match (self.watts, watts) {
            _ if state != 1.0 && state != 2.0 => None,
            (Some(before), Some(watts)) => Some(before * 0.8 + watts * 0.2),
            (_, watts) => watts,
        };
        let seconds = match (state, now, full, self.watts) {
            (_, _, _, Some(watts)) if watts < 0.1 => None,
            (1.0, Some(now), Some(full), Some(watts)) => Some((full - now).max(0.0) / watts * 3600.0),
            (2.0, Some(now), _, Some(watts)) => Some(now / watts * 3600.0),
            _ => None,
        };
        out[1] = state;
        out[2] = watts.unwrap_or(nan);
        out[3] = seconds.unwrap_or(nan);
        out[4] = now.unwrap_or(nan);
        out[5] = full.unwrap_or(nan);
        out[6] = full.zip(design).filter(|(_, d)| *d > 0.0).map_or(nan, |(f, d)| f / d * 100.0);
        out[7] = field("CYCLE_COUNT").filter(|n| *n > 0.0).unwrap_or(nan);
        out[8] = volts.unwrap_or(nan);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;

    #[test]
    fn laptop_battery_and_mouse() {
        let tree = Tree::new(&[
            ("sys/class/power_supply/AC/uevent", "POWER_SUPPLY_TYPE=Mains\nPOWER_SUPPLY_ONLINE=0\n"),
            (
                "sys/class/power_supply/BAT0/uevent",
                "POWER_SUPPLY_NAME=BAT0\nPOWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Discharging\nPOWER_SUPPLY_PRESENT=1\nPOWER_SUPPLY_CYCLE_COUNT=49\nPOWER_SUPPLY_VOLTAGE_MIN_DESIGN=15000000\nPOWER_SUPPLY_VOLTAGE_NOW=16000000\nPOWER_SUPPLY_POWER_NOW=10000000\nPOWER_SUPPLY_ENERGY_FULL_DESIGN=64000000\nPOWER_SUPPLY_ENERGY_FULL=48000000\nPOWER_SUPPLY_ENERGY_NOW=20000000\nPOWER_SUPPLY_CAPACITY=42\nPOWER_SUPPLY_MANUFACTURER=COSMX\nPOWER_SUPPLY_MODEL_NAME=L24\n",
            ),
            (
                "sys/class/power_supply/BAT1/uevent",
                "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_STATUS=Charging\nPOWER_SUPPLY_VOLTAGE_MIN_DESIGN=10000000\nPOWER_SUPPLY_VOLTAGE_NOW=12000000\nPOWER_SUPPLY_CURRENT_NOW=-1000000\nPOWER_SUPPLY_CHARGE_FULL=4000000\nPOWER_SUPPLY_CHARGE_NOW=1600000\nPOWER_SUPPLY_CAPACITY=40\n",
            ),
            (
                "sys/class/power_supply/hidpp_battery_0/uevent",
                "POWER_SUPPLY_TYPE=Battery\nPOWER_SUPPLY_SCOPE=Device\nPOWER_SUPPLY_MODEL_NAME=MX Master 3\nPOWER_SUPPLY_CAPACITY=70\n",
            ),
        ]);
        let v = sample(&mut find_all(&tree.context(), find), Instant::now());
        assert_eq!(
            (v["battery.bat0.percent"], v["battery.bat0.state"], v["battery.bat0.power"]),
            (42.0, 2.0, 10.0)
        );
        assert_eq!((v["battery.bat0.time"], v["battery.bat0.health"]), (7200.0, 75.0));
        assert_eq!((v["battery.bat1.power"], v["battery.bat1.energy"]), (12.0, 16.0));
        assert_eq!(v["battery.bat1.time"], 7200.0);
        assert_eq!(v["battery.mx-master-3.percent"], 70.0);
    }
}
