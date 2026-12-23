//! Every kind of hardware and kernel statistic Fathom knows.

mod battery;
mod chips;
mod cpu;
mod disk;
mod filesystem;
mod gpu;
mod memory;
mod network;
mod nvidia;
mod system;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::probe::{self, Roots};
use crate::unit::{Found, Rates};

/// What units share.
#[derive(Clone)]
pub struct Context {
    pub roots: Roots,
    network: Arc<Mutex<Rates>>,
    disks: Arc<Mutex<Rates>>,
}

impl Context {
    pub fn new(roots: Roots) -> Self {
        Self { roots, network: Arc::default(), disks: Arc::default() }
    }

    fn sys(&self, path: &str) -> PathBuf {
        self.roots.sys.join(path)
    }

    fn proc(&self, path: &str) -> PathBuf {
        self.roots.proc.join(path)
    }

    /// Real hardware, not a test tree: only then ask libraries that look for the hardware themselves.
    fn is_real(&self) -> bool {
        self.roots.sys == Path::new("/sys")
    }
}

/// Receives units one by one; false means nobody listens any more.
pub type Emit<'a> = dyn FnMut(Found) -> bool + 'a;

/// Find everything. Cheap and safe parts come first, so a driver that hangs costs as little as possible.
pub fn discover(context: &Context, emit: &mut Emit<'_>) {
    type Finder = fn(&Context, &mut Emit<'_>);
    const FINDERS: &[Finder] = &[
        cpu::find,
        memory::find,
        system::find,
        network::find,
        disk::find,
        filesystem::find,
        gpu::find,
        battery::find,
        chips::find,
    ];
    for find in FINDERS {
        find(context, emit);
    }
}

/// Text that changes when hardware or file systems come or go. Reads only directory entries and kernel tables.
pub fn fingerprint(roots: &Roots) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(4096);
    for class in ["class/hwmon", "class/power_supply", "class/drm", "class/net", "block"] {
        let dir = roots.sys.join(class);
        for name in probe::entries(&dir) {
            if name.starts_with("loop") || name.starts_with("ram") {
                continue;
            }
            let target = std::fs::read_link(dir.join(&name)).unwrap_or_default();
            let _ = writeln!(out, "{class} {name} {}", target.display());
        }
    }
    for path in ["devices/system/cpu/online", "class/drm/version"] {
        let _ = writeln!(out, "{:?}", probe::text(roots.sys.join(path)));
    }
    for mount in filesystem::mounts(roots) {
        let _ = writeln!(out, "{} {}", mount.device, mount.point.display());
    }
    out
}

/// The PCI address a sysfs path runs through, the one closest to the device.
fn pci_address(path: &Path) -> Option<String> {
    path.components()
        .rev()
        .filter_map(|c| c.as_os_str().to_str())
        .find(|name| is_pci_address(name))
        .map(Into::into)
}

/// `0000:01:00.0`
fn is_pci_address(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 12
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b':',
            10 => *b == b'.',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Short stable form of a PCI address for ids: `01-00-0`, with the domain only when it is not 0.
fn pci_slug(address: &str) -> String {
    crate::metric::slug(address.strip_prefix("0000:").unwrap_or(address))
}

#[cfg(test)]
pub(crate) mod testing {
    //! Builds a small fake /proc and /sys.
    use super::*;
    use crate::unit::Unit;
    use std::collections::BTreeMap;
    use std::time::Instant;

    pub struct Tree(pub tempfile::TempDir);

    impl Tree {
        pub fn new(files: &[(&str, &str)]) -> Self {
            let tree = Self(tempfile::tempdir().unwrap());
            for (path, content) in files {
                tree.write(path, content);
            }
            tree
        }

        pub fn write(&self, path: &str, content: &str) {
            let path = self.0.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }

        pub fn link(&self, path: &str, target: &str) {
            let path = self.0.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::create_dir_all(self.0.path().join(target)).unwrap();
            std::os::unix::fs::symlink(self.0.path().join(target), path).unwrap();
        }

        pub fn context(&self) -> Context {
            Context::new(self.roots())
        }

        pub fn roots(&self) -> Roots {
            Roots { proc: self.0.path().join("proc"), sys: self.0.path().join("sys") }
        }
    }

    pub fn find_all(context: &Context, find: fn(&Context, &mut Emit<'_>)) -> Vec<Found> {
        let mut found = Vec::new();
        find(context, &mut |unit| {
            found.push(unit);
            true
        });
        found
    }

    /// Every metric of the units, by id.
    pub fn sample(found: &mut [Found], now: Instant) -> BTreeMap<String, f64> {
        let mut out = BTreeMap::new();
        for unit in found {
            let mut values = vec![f64::NAN; unit.metrics.len()];
            let _ = unit.unit.sample(now, &vec![true; values.len()], &mut values);
            out.extend(unit.metrics.iter().map(|m| m.id.clone()).zip(values));
        }
        out
    }

    #[allow(dead_code)]
    pub fn boxed(unit: impl Unit + 'static) -> Box<dyn Unit> {
        Box::new(unit)
    }

    #[test]
    fn pci_addresses() {
        assert_eq!(
            pci_address(Path::new("/sys/devices/pci0000:00/0000:00:01.0/0000:01:00.0/drm/card1")).as_deref(),
            Some("0000:01:00.0")
        );
        assert_eq!(pci_address(Path::new("/sys/devices/platform/coretemp.0")), None);
        assert_eq!(pci_slug("0000:01:00.0"), "01-00-0");
        assert_eq!(pci_slug("0001:01:00.0"), "0001-01-00-0");
    }
}
