//! Sizes, dates and types, as the Details view shows them.

use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _, time::SystemTime};
use wayplorer_fs::{Entry, Kind};

/// "4.2 MB", counting in 1024s as Windows Explorer does.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.;
    let mut unit = 0;
    while value >= 1024. && unit < UNITS.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    if value < 10. {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// "19 Dec 2026, 14:02", in the system's time zone.
pub fn date(time: SystemTime) -> String {
    let Ok(stamp) = jiff::Timestamp::try_from(time) else {
        return String::new();
    };
    stamp
        .to_zoned(jiff::tz::TimeZone::system())
        .strftime("%-d %b %Y, %H:%M")
        .to_string()
}

/// "Folder", "PNG file", "File".
pub fn kind(entry: &Entry) -> String {
    if entry.is_folder() {
        return if entry.kind == Kind::Link {
            "Folder (link)".into()
        } else {
            "Folder".into()
        };
    }
    let name = entry.name.as_bytes();
    let file = match name.iter().rposition(|byte| *byte == b'.') {
        Some(0) | None => "File".into(),
        Some(dot) => format!(
            "{} file",
            OsStr::from_bytes(&name[dot + 1..])
                .to_string_lossy()
                .to_uppercase()
        ),
    };
    if entry.kind == Kind::Link {
        format!("{file} (link)")
    } else {
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_count_in_1024s() {
        assert_eq!(size(0), "0 bytes");
        assert_eq!(size(1023), "1023 bytes");
        assert_eq!(size(1024), "1.0 KB");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(20 * 1024 * 1024), "20 MB");
        assert_eq!(size(5 * 1024 * 1024 * 1024), "5.0 GB");
    }

    #[test]
    fn kinds() {
        let entry = |name: &str, kind| Entry {
            name: name.into(),
            kind,
            hidden: false,
            meta: None,
        };
        assert_eq!(super::kind(&entry("Photos", Kind::Folder)), "Folder");
        assert_eq!(super::kind(&entry("cat.png", Kind::File)), "PNG file");
        assert_eq!(super::kind(&entry("Makefile", Kind::File)), "File");
        assert_eq!(super::kind(&entry(".bashrc", Kind::File)), "File");
        assert_eq!(
            super::kind(&entry("x.tar.gz", Kind::Link)),
            "GZ file (link)"
        );
    }
}
