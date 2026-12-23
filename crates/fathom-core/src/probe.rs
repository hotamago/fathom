//! Cheap repeated reads of small files in procfs and sysfs.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use crate::unit::Gone;

/// Where procfs and sysfs are. Tests point them at a directory tree.
#[derive(Debug, Clone)]
pub struct Roots {
    pub proc: PathBuf,
    pub sys: PathBuf,
}

impl Default for Roots {
    fn default() -> Self {
        Self { proc: "/proc".into(), sys: "/sys".into() }
    }
}

/// A file that is read again and again. It stays open between reads, which saves the path lookup.
#[derive(Debug)]
pub struct Probe {
    path: PathBuf,
    file: Option<File>,
}

impl Probe {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), file: None }
    }

    /// `Some` when the file exists (whether or not it can be read right now).
    pub fn existing(path: impl Into<PathBuf>) -> Option<Self> {
        let path = path.into();
        path.exists().then(|| Self::new(path))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Fill `buf` from the start of the file, replacing what was in it.
    pub fn read_into(&mut self, buf: &mut Vec<u8>) -> io::Result<()> {
        let result = self.try_read(buf);
        if result.is_err() {
            // The device may come back under the same path: open it anew next time.
            self.file = None;
        }
        result
    }

    fn try_read(&mut self, buf: &mut Vec<u8>) -> io::Result<()> {
        if self.file.is_none() {
            self.file = Some(File::open(&self.path)?);
        }
        let Some(file) = &self.file else { return Err(io::ErrorKind::NotFound.into()) };
        const STEP: usize = 4096;
        buf.clear();
        loop {
            let len = buf.len();
            buf.resize(len + STEP, 0);
            let n = file.read_at(&mut buf[len..], len as u64)?;
            buf.truncate(len + n);
            // sysfs files fit into one read; procfs returns short reads at record borders.
            if n == 0 || (len == 0 && n < 512) {
                return Ok(());
            }
        }
    }

    pub fn number(&mut self) -> Option<f64> {
        let mut buf = Vec::new();
        self.read_into(&mut buf).ok()?;
        parse_number(&buf)
    }

    /// The number times `scale`, NaN when it cannot be read.
    pub fn scaled(&mut self, scale: f64) -> f64 {
        self.number().map_or(f64::NAN, |v| v * scale)
    }
}

impl Probe {
    /// Like [`Probe::scaled`], but tells when the device behind the file is gone.
    pub fn reading(&mut self, scale: f64) -> Result<f64, Gone> {
        const ENODEV: i32 = 19;
        let mut buf = Vec::new();
        match self.read_into(&mut buf) {
            Ok(()) => Ok(parse_number(&buf).map_or(f64::NAN, |v| v * scale)),
            Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(ENODEV) => Err(Gone),
            // Sensors report "no data" and "not now" in many ways.
            Err(_) => Ok(f64::NAN),
        }
    }
}

pub fn parse_number(bytes: &[u8]) -> Option<f64> {
    std::str::from_utf8(bytes).ok()?.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// Trimmed content of a small file; `None` when missing, unreadable or empty.
pub fn text(path: impl AsRef<Path>) -> Option<String> {
    let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

pub fn number(path: impl AsRef<Path>) -> Option<f64> {
    text(path)?.parse().ok().filter(|v: &f64| v.is_finite())
}

/// Sorted entry names of a directory, numbers in natural order (`hwmon2` before `hwmon10`).
pub fn entries(dir: impl AsRef<Path>) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = read.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort_by_key(|n| natural_key(n));
    names
}

fn natural_key(name: &str) -> (String, u64, String) {
    let digits = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
    let (head, tail) = name.split_at(digits);
    let end = tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len());
    (head.to_owned(), tail[..end].parse().unwrap_or(0), tail[end..].to_owned())
}

/// Runtime power state of the device a sysfs directory belongs to. Reading it never wakes the device.
#[derive(Debug)]
pub struct PowerState(Option<Probe>);

impl PowerState {
    pub fn of(device: &Path) -> Self {
        Self(Probe::existing(device.join("power/runtime_status")))
    }

    pub fn asleep(&mut self) -> bool {
        let Some(probe) = &mut self.0 else { return false };
        let mut buf = Vec::new();
        probe.read_into(&mut buf).is_ok() && (buf.starts_with(b"suspended") || buf.starts_with(b"suspending"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_sees_new_content_and_recovers_after_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("temp1_input");
        std::fs::write(&path, "42000\n").unwrap();
        let mut probe = Probe::new(&path);
        assert_eq!(probe.scaled(0.001), 42.0);
        std::fs::write(&path, "7\n").unwrap();
        assert_eq!(probe.number(), Some(7.0));
        std::fs::write(&path, "garbage").unwrap();
        assert!(probe.scaled(1.0).is_nan());
        let mut missing = Probe::new(dir.path().join("late"));
        assert_eq!(missing.number(), None);
        std::fs::write(dir.path().join("late"), "1").unwrap();
        assert_eq!(missing.number(), Some(1.0));
    }

    #[test]
    fn long_files_are_read_completely() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long");
        let content = "x".repeat(10_000);
        std::fs::write(&path, &content).unwrap();
        let mut buf = Vec::new();
        Probe::new(&path).read_into(&mut buf).unwrap();
        assert_eq!(buf, content.as_bytes());
    }

    #[test]
    fn entries_sort_naturally() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["hwmon10", "hwmon2", "card0"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        assert_eq!(entries(dir.path()), ["card0", "hwmon2", "hwmon10"]);
    }
}
