use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::Instant;

use procfs_core::process::MountInfo;

use super::{Context, Emit};
use crate::metric::{Group, Kind, Metric, slug};
use crate::probe::Roots;
use crate::unit::{Found, Gone, Unit};

pub struct Mount {
    pub device: String,
    pub point: PathBuf,
}

/// Local file systems people keep files on, each device once (the mount point closest to the root).
pub fn mounts(roots: &Roots) -> Vec<Mount> {
    const KINDS: &[&str] = &[
        "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "zfs", "bcachefs", "ntfs3", "ntfs", "exfat", "vfat",
        "jfs",
    ];
    const SKIP: &[&str] =
        &["/boot", "/snap", "/var/snap", "/nix/store", "/var/lib/docker", "/var/lib/containers"];
    let Ok(text) = std::fs::read_to_string(roots.proc.join("self/mountinfo")) else { return Vec::new() };
    let mut found: Vec<Mount> = Vec::new();
    for mount in text.lines().filter_map(|line| MountInfo::from_line(line).ok()) {
        let mount_point = unescape(&mount.mount_point.to_string_lossy());
        let hidden = SKIP.iter().any(|prefix| mount_point.starts_with(prefix));
        if !KINDS.contains(&mount.fs_type.as_str()) || hidden {
            continue;
        }
        // Subvolumes of btrfs and datasets of zfs share a device but not its number.
        let device = match (&mount.mount_source, mount.fs_type.as_str()) {
            (Some(source), "btrfs") => source.clone(),
            (Some(source), "zfs") => source.split('/').next().unwrap_or_default().to_owned(),
            _ => mount.majmin,
        };
        let depth = |p: &PathBuf| p.components().count();
        match found.iter_mut().find(|m| m.device == device) {
            Some(known) if depth(&known.point) <= depth(&mount_point) => {}
            Some(known) => known.point = mount_point,
            None => found.push(Mount { device, point: mount_point }),
        }
    }
    found
}

/// The kernel writes spaces and a few other characters as `\040`.
fn unescape(text: &str) -> PathBuf {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let code =
            tail.get(..3).filter(|_| *first == b'\\').and_then(|digits| std::str::from_utf8(digits).ok());
        if let Some(byte) = code.and_then(|digits| u8::from_str_radix(digits, 8).ok()) {
            out.push(byte);
            rest = &tail[3..];
        } else {
            out.push(*first);
            rest = tail;
        }
    }
    std::ffi::OsString::from_vec(out).into()
}

pub fn find(context: &Context, emit: &mut Emit<'_>) {
    for mount in mounts(&context.roots) {
        let name = mount.point.to_string_lossy().into_owned();
        let id = if name == "/" { "root".to_owned() } else { slug(&name) };
        let bytes = |field: &str, label: &str| {
            Metric::new(format!("fs.{id}.{field}"), Group::Storage, Kind::Bytes, label)
        };
        let metrics = vec![
            Metric::new(format!("fs.{id}.percent"), Group::Storage, Kind::Percent, "Space used")
                .max(100.0)
                .limits(90.0, 97.0),
            bytes("used", "Used"),
            bytes("free", "Free"),
            bytes("total", "Size"),
        ];
        let metrics =
            metrics.into_iter().map(|m| m.device(name.clone()).source(mount.device.clone())).collect();
        emit(
            Found::new(format!("file system {name}"), metrics, FileSystem(mount.point))
                .identity(mount.device)
                .min_period(10),
        );
    }
}

struct FileSystem(PathBuf);

impl Unit for FileSystem {
    fn sample(&mut self, _: Instant, _: &[bool], out: &mut [f64]) -> Result<(), Gone> {
        let stat = rustix::fs::statvfs(&self.0).map_err(|_| Gone)?;
        let size = stat.f_frsize as f64;
        // Like df: space reserved for root is neither used nor free.
        let used = stat.f_blocks.saturating_sub(stat.f_bfree) as f64 * size;
        let free = stat.f_bavail as f64 * size;
        out[0] = if used + free > 0.0 { used / (used + free) * 100.0 } else { f64::NAN };
        out[1] = used;
        out[2] = free;
        out[3] = stat.f_blocks as f64 * size;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    #[test]
    fn local_file_systems_once() {
        let tree = Tree::new(&[(
            "proc/self/mountinfo",
            "21 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n\
             22 21 0:20 / /proc rw - proc proc rw\n\
             23 21 259:2 /var/x /srv/bind rw - ext4 /dev/nvme0n1p2 rw\n\
             24 21 259:1 / /boot/efi rw - vfat /dev/nvme0n1p1 rw\n\
             25 21 0:50 / /mnt/nas rw - nfs4 nas:/x rw\n\
             26 21 7:1 / /snap/core/1 ro - squashfs /dev/loop1 ro\n\
             27 21 0:41 /@home /home rw - btrfs /dev/sdb1 rw\n\
             28 21 0:42 /@ /pool rw - btrfs /dev/sdb1 rw\n\
             29 21 8:17 / /run/media/me/My\\040Stick rw - vfat /dev/sdb2 rw\n",
        )]);
        let points: Vec<String> =
            mounts(&tree.roots()).iter().map(|m| m.point.to_string_lossy().into_owned()).collect();
        assert_eq!(points, ["/", "/home", "/run/media/me/My Stick"]);
    }

    #[test]
    fn space_adds_up() {
        let mut out = [f64::NAN; 4];
        FileSystem("/".into()).sample(Instant::now(), &[true; 4], &mut out).unwrap();
        assert!(out[1] + out[2] <= out[3] && out[0] > 0.0 && out[0] <= 100.0, "{out:?}");
        assert_eq!(
            FileSystem("/does/not/exist".into()).sample(Instant::now(), &[true; 4], &mut out),
            Err(Gone)
        );
    }
}
