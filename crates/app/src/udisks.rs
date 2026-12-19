//! Drives through UDisks2, on the system bus: the volumes that aren't mounted (a USB stick
//! just plugged in, another disk's partitions), mounting them as the user, and unmounting and
//! ejecting them. Polkit asks for a password where the system wants one.

use std::{collections::HashMap, path::PathBuf};

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};


const UDISKS: &str = "org.freedesktop.UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";

/// A volume with a file system UDisks2 knows of.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    /// Its block device's object, for mounting and unmounting.
    pub object: String,
    /// Its label, or its size when it has none.
    pub name: String,
    pub size: u64,
    pub fs_type: String,
    /// Where it's mounted, if it is.
    pub mounted: Option<PathBuf>,
    /// Its drive's object, and whether the drive can be ejected or powered off (a USB stick).
    pub drive: Option<String>,
    pub removable: bool,
    /// Its file system's UUID, which stays the same between plugs, for remembering it hidden.
    pub uuid: String,
}

impl Volume {
    /// What it's remembered by: its UUID, else its object.
    pub fn id(&self) -> &str {
        if self.uuid.is_empty() { &self.object } else { &self.uuid }
    }

    /// Whether it may be formatted: only a removable drive's (a USB stick, a card), and never
    /// one mounted where the system lives, whatever the drive says of itself.
    pub fn can_format(&self) -> bool {
        const SYSTEM: [&str; 6] = ["/", "/boot", "/efi", "/home", "/usr", "/var"];
        self.removable
            && self.drive.is_some()
            && !self.mounted.as_ref().is_some_and(|at| {
                SYSTEM.iter().any(|system| at == std::path::Path::new(system))
                    || at.starts_with("/mnt")
                    || at.starts_with("/boot")
            })
    }
}

/// File systems a drive can be formatted with: what's shown, and UDisks2's name for it.
pub const FORMATS: [(&str, &str); 4] =
    [("exFAT", "exfat"), ("FAT32", "vfat"), ("NTFS", "ntfs"), ("ext4", "ext4")];

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

fn get<'a, T>(properties: &'a HashMap<String, OwnedValue>, name: &str) -> Option<T>
where
    T: TryFrom<&'a OwnedValue>,
{
    properties.get(name).and_then(|value| T::try_from(value).ok())
}

/// Every volume with a file system that isn't hidden from users: what's mounted and what isn't.
pub fn volumes() -> zbus::Result<Vec<Volume>> {
    let bus = zbus::blocking::Connection::system()?;
    let reply = bus.call_method(
        Some(UDISKS),
        "/org/freedesktop/UDisks2",
        Some("org.freedesktop.DBus.ObjectManager"),
        "GetManagedObjects",
        &(),
    )?;
    let objects: Objects = reply.body().deserialize()?;
    let mut found = Vec::new();
    for (object, interfaces) in &objects {
        let (Some(block), Some(filesystem)) = (interfaces.get(BLOCK), interfaces.get(FILESYSTEM)) else {
            continue;
        };
        if get::<bool>(block, "HintIgnore").unwrap_or(false)
            || get::<&str>(block, "IdUsage").is_some_and(|usage| usage != "filesystem")
        {
            continue;
        }
        let drive = match block.get("Drive").map(|value| &**value) {
            Some(Value::ObjectPath(drive)) if drive.as_str() != "/" => Some(drive.to_string()),
            _ => None,
        };
        let drive_properties = drive
            .as_deref()
            .and_then(|drive| objects.iter().find(|(path, _)| path.as_str() == drive))
            .and_then(|(_, interfaces)| interfaces.get(DRIVE));
        let removable = drive_properties.is_some_and(|drive| {
            get::<bool>(drive, "Removable").unwrap_or(false)
                || get::<bool>(drive, "MediaRemovable").unwrap_or(false)
                || get::<bool>(drive, "Ejectable").unwrap_or(false)
        });
        // An internal disk's small partitions (EFI, recovery, boot) stay out of sight; its data
        // partitions show, to be mounted (or hidden), and removable ones always do.
        let size: u64 = get(block, "Size").unwrap_or(0);
        let fs_type = get::<&str>(block, "IdType").unwrap_or("");
        if !removable && (size < 1 << 30 || (fs_type == "vfat" && size < 4 << 30)) {
            continue;
        }
        let mounted = filesystem
            .get("MountPoints")
            .and_then(|points| <Vec<Vec<u8>>>::try_from(points.try_clone().ok()?).ok())
            .and_then(|points| points.into_iter().next())
            .map(|point| {
                use std::os::unix::ffi::OsStringExt as _;
                let point = point.strip_suffix(&[0]).map(<[u8]>::to_vec).unwrap_or(point);
                PathBuf::from(std::ffi::OsString::from_vec(point))
            });
        let label = get::<&str>(block, "HintName")
            .filter(|name| !name.is_empty())
            .or_else(|| get::<&str>(block, "IdLabel").filter(|label| !label.is_empty()))
            .map(str::to_string);
        found.push(Volume {
            object: object.to_string(),
            name: label.unwrap_or_else(|| format!("{} Volume", crate::format::size(size))),
            size,
            fs_type: fs_type.to_string(),
            mounted,
            drive,
            removable,
            uuid: get::<&str>(block, "IdUUID").unwrap_or("").to_string(),
        });
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(found)
}

fn no_options() -> HashMap<&'static str, Value<'static>> {
    HashMap::new()
}

/// Mounts the volume as the user; says where.
pub fn mount(object: &str) -> zbus::Result<PathBuf> {
    let bus = zbus::blocking::Connection::system()?;
    let reply = bus.call_method(Some(UDISKS), object, Some(FILESYSTEM), "Mount", &(no_options(),))?;
    let path: String = reply.body().deserialize()?;
    Ok(PathBuf::from(path))
}

/// Unmounts the volume.
pub fn unmount(object: &str) -> zbus::Result<()> {
    let bus = zbus::blocking::Connection::system()?;
    bus.call_method(Some(UDISKS), object, Some(FILESYSTEM), "Unmount", &(no_options(),))?;
    Ok(())
}

/// Unmounts the volume and ejects its drive, or powers it off when it can't be ejected, so it
/// can be pulled out.
pub fn eject(volume: &Volume) -> zbus::Result<()> {
    if volume.mounted.is_some() {
        unmount(&volume.object)?;
    }
    let Some(drive) = volume.drive.as_deref() else { return Ok(()) };
    let bus = zbus::blocking::Connection::system()?;
    if bus.call_method(Some(UDISKS), drive, Some(DRIVE), "Eject", &(no_options(),)).is_err() {
        bus.call_method(Some(UDISKS), drive, Some(DRIVE), "PowerOff", &(no_options(),))?;
    }
    Ok(())
}

/// Erases the volume and makes a new, empty file system on it: `kind` from `FORMATS`, named
/// `label`, overwriting every byte with zeros first when `zero` (slow). Refuses a volume that
/// isn't on a removable drive.
pub fn format(volume: &Volume, kind: &str, label: &str, zero: bool) -> zbus::Result<()> {
    if !volume.can_format() {
        return Err(zbus::Error::Failure("only removable drives can be formatted here".into()));
    }
    let bus = zbus::blocking::Connection::system()?;
    let mut options: HashMap<&str, Value> = HashMap::new();
    if !label.is_empty() {
        options.insert("label", Value::from(label.to_string()));
    }
    if zero {
        options.insert("erase", Value::from("zero"));
    }
    // Unmounted first, and the partition's type set to match.
    options.insert("tear-down", Value::from(true));
    options.insert("update-partition-type", Value::from(true));
    bus.call_method(Some(UDISKS), volume.object.as_str(), Some(BLOCK), "Format", &(kind, options))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    fn volume(removable: bool, mounted: Option<&str>) -> super::Volume {
        super::Volume {
            object: "/org/freedesktop/UDisks2/block_devices/sdz1".into(),
            name: "Stick".into(),
            size: 1,
            fs_type: "vfat".into(),
            mounted: mounted.map(Into::into),
            drive: Some("/org/freedesktop/UDisks2/drives/Stick".into()),
            removable,
            uuid: String::new(),
        }
    }

    #[test]
    fn only_removable_drives_format() {
        assert!(volume(true, None).can_format());
        assert!(volume(true, Some("/run/media/me/STICK")).can_format());
        assert!(!volume(false, None).can_format());
        assert!(!volume(true, Some("/")).can_format());
        assert!(!volume(true, Some("/mnt/windows")).can_format());
        assert!(!volume(true, Some("/home")).can_format());
    }

    /// Lists this machine's volumes, for a look: `cargo test -p wayplorer udisks -- --ignored
    /// --nocapture`. Mounts nothing.
    #[test]
    #[ignore]
    fn lists_volumes() {
        for volume in super::volumes().unwrap() {
            println!("{volume:?}");
        }
    }
}
