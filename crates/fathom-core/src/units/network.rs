use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use procfs_core::FromBufRead;
use procfs_core::net::InterfaceDeviceStatus;

use super::{Context, Emit};
use crate::metric::{Group, Kind, Metric, slug};
use crate::probe::{self, Probe};
use crate::unit::{Found, Gone, Rates, Unit};

struct Interface {
    name: String,
    /// Real hardware counts towards the total; tunnels and bridges would count the same bytes again.
    physical: bool,
}

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    let base = context.sys("class/net");
    let mut interfaces: Vec<Interface> = probe::entries(&base)
        .into_iter()
        .filter(|name| name != "lo" && base.join(name).is_dir() && !is_container_side(name))
        .map(|name| Interface { physical: base.join(&name).join("device").exists(), name })
        .collect();
    if interfaces.is_empty() {
        return;
    }
    if !interfaces.iter().any(|i| i.physical) {
        // A container or virtual machine without passed-through hardware: everything counts.
        interfaces.iter_mut().for_each(|i| i.physical = true);
    }

    let rate = |id: String, label: &str| Metric::new(id, Group::Network, Kind::Rate, label);
    let mut metrics = vec![rate("net.rx".into(), "Download"), rate("net.tx".into(), "Upload")];
    for interface in &interfaces {
        let (name, id) = (&interface.name, slug(&interface.name));
        let bytes = |field: &str, label: &str| {
            Metric::new(format!("net.{id}.{field}"), Group::Network, Kind::Bytes, label)
        };
        let device = device_name(&base.join(name), name, interface.physical);
        metrics.extend(
            [
                rate(format!("net.{id}.rx"), "Download"),
                rate(format!("net.{id}.tx"), "Upload"),
                bytes("rx.total", "Received"),
                bytes("tx.total", "Sent"),
            ]
            .map(|m| m.device(device.clone()).source(name.clone())),
        );
    }
    let identity = interfaces.iter().map(|i| format!("{}{} ", i.name, i.physical)).collect::<String>();
    let names: Vec<String> = interfaces.iter().map(|i| i.name.clone()).collect();
    lock(&context.network).retain(|key| names.iter().any(|n| key[1..] == **n));
    let unit = Network {
        probe: Probe::new(context.proc("net/dev")),
        buf: Vec::new(),
        interfaces,
        rates: context.network.clone(),
    };
    emit(Found::new("network", metrics, unit).identity(identity));

    let wireless: Vec<&String> = names.iter().filter(|n| base.join(n).join("wireless").exists()).collect();
    if !wireless.is_empty() {
        let metrics = wireless.iter().enumerate().flat_map(|(i, name)| {
            let prefix = if i == 0 { "wifi".to_owned() } else { format!("wifi.{}", slug(name)) };
            [
                Metric::new(format!("{prefix}.quality"), Group::Network, Kind::Percent, "Wi-Fi quality")
                    .max(100.0),
                Metric::new(format!("{prefix}.signal"), Group::Network, Kind::Dbm, "Wi-Fi signal"),
            ]
            .map(|m| m.device("Wi-Fi").source(name.to_string()))
        });
        let unit = Wireless {
            probe: Probe::new(context.proc("net/wireless")),
            names: wireless.iter().map(|n| n.to_string()).collect(),
        };
        emit(Found::new("wifi", metrics.collect(), unit).identity(format!("{wireless:?}")));
    }
}

/// The host side of a container or virtual machine link. They come and go and mean nothing to people.
fn is_container_side(name: &str) -> bool {
    ["veth", "vnet", "tap", "cali", "lxc", "vethernet"].iter().any(|p| name.starts_with(p))
}

fn device_name(dir: &Path, name: &str, physical: bool) -> String {
    if dir.join("wireless").exists() {
        "Wi-Fi".into()
    } else if name.starts_with("ww") {
        "Mobile broadband".into()
    } else if physical {
        "Ethernet".into()
    } else {
        name.into()
    }
}

fn lock(rates: &Mutex<Rates>) -> std::sync::MutexGuard<'_, Rates> {
    rates.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Network {
    probe: Probe,
    buf: Vec<u8>,
    interfaces: Vec<Interface>,
    rates: Arc<Mutex<Rates>>,
}

impl Unit for Network {
    fn sample(&mut self, now: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        if self.probe.read_into(&mut self.buf).is_err() {
            return Ok(());
        }
        let Ok(status) = InterfaceDeviceStatus::from_buf_read(self.buf.as_slice()) else { return Ok(()) };
        let mut rates = lock(&self.rates);
        let mut sum = [f64::NAN; 2];
        for (i, interface) in self.interfaces.iter().enumerate() {
            let Some(s) = status.0.get(&interface.name) else { continue };
            for (direction, (mark, bytes)) in
                [("<", s.recv_bytes), (">", s.sent_bytes)].into_iter().enumerate()
            {
                let speed = rates.update(&format!("{mark}{}", interface.name), now, bytes);
                out[2 + i * 4 + direction] = speed;
                out[4 + i * 4 + direction] = bytes as f64;
                if interface.physical && speed.is_finite() {
                    sum[direction] = speed + if sum[direction].is_nan() { 0.0 } else { sum[direction] };
                }
            }
        }
        out[..2].copy_from_slice(&sum);
        Ok(())
    }
}

struct Wireless {
    probe: Probe,
    names: Vec<String>,
}

impl Unit for Wireless {
    fn sample(&mut self, _: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let mut buf = Vec::new();
        if self.probe.read_into(&mut buf).is_err() {
            return Ok(());
        }
        for line in String::from_utf8_lossy(&buf).lines().skip(2) {
            // "wlp5s0: 0000   58.  -52.  -256        0 …": status, link quality of 70, level in dBm
            let Some((name, rest)) = line.trim().split_once(':') else { continue };
            let Some(i) = self.names.iter().position(|n| n == name) else { continue };
            let mut fields =
                rest.split_ascii_whitespace().skip(1).map(|f| f.trim_end_matches('.').parse::<f64>());
            if let (Some(Ok(quality)), Some(Ok(level))) = (fields.next(), fields.next()) {
                out[i * 2] = (quality / 70.0 * 100.0).clamp(0.0, 100.0);
                out[i * 2 + 1] = if level < 0.0 { level } else { f64::NAN };
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Tree, find_all, sample};
    use super::*;
    use std::time::Duration;

    fn dev(eth: (u64, u64), tun: u64) -> String {
        format!(
            "Inter-|   Receive |  Transmit\n face |bytes packets\n    lo: 9 0 0 0 0 0 0 0 9 0 0 0 0 0 0 0\n  eth0: {} 0 0 0 0 0 0 0 {} 0 0 0 0 0 0 0\n  tun0: {tun} 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
            eth.0, eth.1
        )
    }

    #[test]
    fn total_counts_hardware_only_and_survives_a_new_interface() {
        let tree = Tree::new(&[
            ("proc/net/dev", &dev((1000, 500), 7000)),
            ("sys/class/net/lo/type", "772"),
            ("sys/class/net/eth0/device/vendor", "0x10ec"),
            ("sys/class/net/tun0/type", "65534"),
            ("sys/class/net/veth12/type", "1"),
        ]);
        let context = tree.context();
        let start = Instant::now();
        let mut found = find_all(&context, find);
        assert!(found[0].metrics.iter().all(|m| !m.id.contains("veth") && !m.id.contains("lo.")));
        assert!(sample(&mut found, start)["net.rx"].is_nan());

        // Hardware is looked for again (a VPN came up); the running counters go on.
        let mut found = find_all(&context, find);
        tree.write("proc/net/dev", &dev((3000, 600), 9000));
        let v = sample(&mut found, start + Duration::from_secs(2));
        assert_eq!((v["net.rx"], v["net.tx"], v["net.tun0.rx"]), (1000.0, 50.0, 1000.0));
        assert_eq!(v["net.eth0.rx.total"], 3000.0);
    }

    #[test]
    fn wifi_signal() {
        let tree = Tree::new(&[
            ("proc/net/dev", &dev((0, 0), 0)),
            ("sys/class/net/wlp5s0/wireless/x", ""),
            (
                "proc/net/wireless",
                "Inter-| sta-|   Quality\n face | tus | link level noise\nwlp5s0: 0000   35.  -52.  -256        0      0\n",
            ),
        ]);
        let v = sample(&mut find_all(&tree.context(), find), Instant::now());
        assert_eq!((v["wifi.quality"], v["wifi.signal"]), (50.0, -52.0));
    }
}
