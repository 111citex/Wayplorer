//! The sidebar's places: the user's own folders, and the drives that are mounted.

use std::{
    collections::HashMap,
    ffi::OsString,
    io,
    os::unix::ffi::OsStringExt as _,
    path::{Path, PathBuf},
};

/// A folder in Quick access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
}

/// The user's own folders, in the order Explorer lists them: Home, then Desktop, Downloads,
/// The templates folder `user-dirs.dirs` names (`~/Templates` if it names none): files there
/// are offered for New in the right-click menu.
pub fn templates_folder(home: &Path) -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    parse_user_dirs(&dirs, home)
        .remove("XDG_TEMPLATES_DIR")
        .filter(|folder| folder != home)
        .unwrap_or_else(|| home.join("Templates"))
}

/// The templates there are, by name: the files in the templates folder (not hidden ones).
pub fn templates(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(templates_folder(home))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// Documents, Pictures, Music and Videos, where `user-dirs.dirs` says they are (or where they
/// usually are). Only folders that exist.
pub fn user_folders(home: &Path) -> Vec<Place> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    let set = parse_user_dirs(&dirs, home);
    let mut places = vec![Place {
        name: "Home".into(),
        path: home.to_path_buf(),
    }];
    for (key, name) in [
        ("DESKTOP", "Desktop"),
        ("DOWNLOAD", "Downloads"),
        ("DOCUMENTS", "Documents"),
        ("PICTURES", "Pictures"),
        ("MUSIC", "Music"),
        ("VIDEOS", "Videos"),
    ] {
        let path = set.get(key).cloned().unwrap_or_else(|| home.join(name));
        // The spec says a folder set to home itself means "none".
        if path != home && path.is_dir() {
            places.push(Place {
                name: name.into(),
                path,
            });
        }
    }
    places
}

/// `XDG_DESKTOP_DIR="$HOME/Desktop"` lines, as (DESKTOP, /home/me/Desktop).
fn parse_user_dirs(text: &str, home: &Path) -> HashMap<String, PathBuf> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let (key, value) = line.strip_prefix("XDG_")?.split_once("_DIR=")?;
            let value = value.trim().trim_matches('"');
            let path = match value.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None if value.starts_with('/') => PathBuf::from(value),
                None => return None,
            };
            Some((key.to_string(), path))
        })
        .collect()
}

/// A mounted drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// Its label, else the folder it's mounted on, or "File System" for `/`.
    pub name: String,
    pub path: PathBuf,
    /// The file system: ext4, btrfs, ntfs3, vfat, nfs…
    pub fs_type: String,
    /// Over the network, so the window never waits on it.
    pub network: bool,
}

/// File systems that hold the user's files, as opposed to the kernel's own (proc, cgroup…).
const DISK: &[&str] = &[
    "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "bcachefs", "zfs", "jfs", "reiserfs", "vfat",
    "exfat", "ntfs", "ntfs3", "fuseblk", "hfsplus", "apfs", "iso9660", "udf",
];
const NETWORK: &[&str] = &["nfs", "nfs4", "cifs", "smb3", "fuse.sshfs", "fuse.rclone", "9p"];

/// The drives worth showing: the root, and what's mounted under `/run/media`, `/media` or
/// `/mnt`, plus network shares anywhere. Read from `/proc/self/mountinfo`, which never blocks.
pub fn drives() -> io::Result<Vec<Drive>> {
    let info = std::fs::read_to_string("/proc/self/mountinfo")?;
    Ok(parse_mounts(&info, &labels()))
}

/// Mount points, by the device they're on, to the label `/dev/disk/by-label` gives them.
fn labels() -> HashMap<PathBuf, String> {
    let Ok(entries) = std::fs::read_dir("/dev/disk/by-label") else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let device = std::fs::canonicalize(entry.path()).ok()?;
            Some((device, unescape_label(&entry.file_name().to_string_lossy())))
        })
        .collect()
}

/// Labels in `/dev/disk/by-label` escape spaces and slashes as `\x20` and `\x2f`.
fn unescape_label(label: &str) -> String {
    let mut out = String::new();
    let mut rest = label;
    while let Some(at) = rest.find("\\x") {
        out.push_str(&rest[..at]);
        match u8::from_str_radix(rest.get(at + 2..at + 4).unwrap_or(""), 16) {
            Ok(byte) => {
                out.push(byte as char);
                rest = &rest[at + 4..];
            }
            Err(_) => {
                out.push_str("\\x");
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse_mounts(info: &str, labels: &HashMap<PathBuf, String>) -> Vec<Drive> {
    let mut drives: Vec<Drive> = Vec::new();
    for line in info.lines() {
        let Some((before, after)) = line.split_once(" - ") else {
            continue;
        };
        let Some(mount) = before.split(' ').nth(4) else {
            continue;
        };
        let mut after = after.split(' ');
        let (Some(fs_type), Some(source)) = (after.next(), after.next()) else {
            continue;
        };
        let path = PathBuf::from(OsString::from_vec(unescape_octal(mount)));
        let network = NETWORK.contains(&fs_type);
        let shown_place = path == Path::new("/")
            || ["/run/media/", "/media/", "/mnt/"]
                .iter()
                .any(|under| path.starts_with(under) && path != Path::new(under));
        if !(network || (DISK.contains(&fs_type) && shown_place)) {
            continue;
        }
        let name = if path == Path::new("/") {
            "File System".to_string()
        } else {
            labels
                .get(Path::new(source))
                .cloned()
                .or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| path.to_string_lossy().into_owned())
        };
        // Mounted twice (a bind mount): the first one is enough.
        if drives.iter().any(|drive| drive.path == path) {
            continue;
        }
        drives.push(Drive {
            name,
            path,
            fs_type: fs_type.to_string(),
            network,
        });
    }
    drives
}

/// mountinfo writes spaces and such as `\040`.
fn unescape_octal(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'\\'
            && let Some(value) = bytes
                .get(at + 1..at + 4)
                .and_then(|octal| std::str::from_utf8(octal).ok())
                .and_then(|octal| u8::from_str_radix(octal, 8).ok())
        {
            out.push(value);
            at += 4;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

/// How big a drive is, and how much is free, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
}

/// The space on the drive that holds `path`. This can block on a network drive that isn't
/// answering, so call it off the window's thread.
pub fn space(path: &Path) -> io::Result<Space> {
    let stats = rustix::fs::statvfs(path)?;
    Ok(Space {
        total: stats.f_blocks.saturating_mul(stats.f_frsize),
        free: stats.f_bavail.saturating_mul(stats.f_frsize),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_dirs_are_read() {
        let text = r#"
# A comment
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_MUSIC_DIR="/data/Music"
XDG_PUBLICSHARE_DIR="$HOME/"
"#;
        let dirs = parse_user_dirs(text, Path::new("/home/me"));
        assert_eq!(dirs["DESKTOP"], Path::new("/home/me/Desktop"));
        assert_eq!(dirs["DOWNLOAD"], Path::new("/home/me/Downloads"));
        assert_eq!(dirs["MUSIC"], Path::new("/data/Music"));
        assert_eq!(dirs["PUBLICSHARE"], Path::new("/home/me"));
    }

    #[test]
    fn real_drives_are_kept_and_the_kernels_mounts_left_out() {
        let info = "\
22 1 259:2 / / rw,noatime shared:1 - ext4 /dev/nvme0n1p2 rw
23 22 0:21 / /proc rw shared:5 - proc proc rw
24 22 259:1 / /boot rw shared:2 - vfat /dev/nvme0n1p1 rw
25 22 259:3 / /mnt/windows rw shared:3 - ntfs3 /dev/nvme1n1p3 rw
26 22 8:1 / /run/media/me/My\\040Stick rw shared:4 - exfat /dev/sda1 rw
27 22 0:50 / /home/me/nas rw shared:6 - nfs4 nas:/share rw
28 22 0:30 / /tmp rw shared:7 - tmpfs tmpfs rw
29 22 259:3 / /mnt/windows rw shared:3 - ntfs3 /dev/nvme1n1p3 rw";
        let labels = HashMap::from([(PathBuf::from("/dev/nvme1n1p3"), "Windows".to_string())]);
        let drives = parse_mounts(info, &labels);
        let shown: Vec<(&str, &Path, bool)> = drives
            .iter()
            .map(|d| (d.name.as_str(), d.path.as_path(), d.network))
            .collect();
        assert_eq!(
            shown,
            [
                ("File System", Path::new("/"), false),
                ("Windows", Path::new("/mnt/windows"), false),
                ("My Stick", Path::new("/run/media/me/My Stick"), false),
                ("nas", Path::new("/home/me/nas"), true),
            ]
        );
    }

    #[test]
    fn labels_are_unescaped() {
        assert_eq!(unescape_label("My\\x20Drive"), "My Drive");
        assert_eq!(unescape_label("plain"), "plain");
    }

    #[test]
    fn the_root_has_space() {
        let space = space(Path::new("/")).unwrap();
        assert!(space.total > 0 && space.free <= space.total);
    }
}
