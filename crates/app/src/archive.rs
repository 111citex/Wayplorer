//! What's inside ZIP files (and the formats built on them: JAR, APK, EPUB, CBZ…), for the
//! preview, and taking one file out when it's dragged to another app.

use std::{
    fs::File,
    hash::{Hash, Hasher},
    io,
    path::{Path, PathBuf},
};

/// The most entries listed, so a huge archive doesn't take forever.
pub const MOST: usize = 5_000;

/// One entry of an archive.
#[derive(Clone, Debug)]
pub struct ArchiveEntry {
    /// Its path inside the archive, with `/` between folders.
    pub name: String,
    /// Its size once taken out.
    pub size: u64,
    pub folder: bool,
}

/// Whether the preview can look inside this file.
pub fn can_list(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    ["zip", "jar", "apk", "epub", "cbz", "xpi", "docx", "xlsx", "pptx", "odt", "ods"]
        .iter()
        .any(|extension| {
            name.strip_suffix(extension)
                .is_some_and(|stem| stem.ends_with('.'))
        })
}

/// The archive's entries, in its own order. Reads only its directory, not what's in them.
pub fn list(path: &Path) -> io::Result<Vec<ArchiveEntry>> {
    let mut archive = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    let mut entries = Vec::new();
    for at in 0..archive.len().min(MOST) {
        let entry = archive.by_index_raw(at).map_err(io::Error::other)?;
        entries.push(ArchiveEntry {
            name: entry.name().map_err(io::Error::other)?.to_string(),
            size: entry.size(),
            folder: entry.is_dir(),
        });
    }
    Ok(entries)
}

/// Takes `name` out of the archive at `path`, into a folder of its own under the runtime
/// folder, and says where it went: what a drag to another app hands over.
pub fn extract(path: &Path, name: &str) -> io::Result<PathBuf> {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (path, name).hash(&mut hash);
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let folder = base
        .join("wayplorer")
        .join("dragged")
        .join(format!("{:016x}", hash.finish()));
    std::fs::create_dir_all(&folder)?;
    // Only the last part of its name, so nothing can land outside that folder.
    let file_name = Path::new(name)
        .file_name()
        .ok_or_else(|| io::Error::other("an entry without a name"))?;
    let target = folder.join(file_name);
    let mut archive = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    let mut entry = archive.by_name(name).map_err(io::Error::other)?;
    io::copy(&mut entry, &mut File::create(&target)?)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn lists_and_takes_out_entries() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("test.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.add_directory("docs/", options).unwrap();
            writer.start_file("docs/readme.txt", options).unwrap();
            writer.write_all(b"hello from inside").unwrap();
            writer.finish().unwrap();
        }
        let entries = list(&path).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].folder);
        assert_eq!(entries[1].name, "docs/readme.txt");
        assert_eq!(entries[1].size, 17);
        let out = extract(&path, "docs/readme.txt").unwrap();
        assert_eq!(out.file_name().unwrap(), "readme.txt");
        assert_eq!(std::fs::read(&out).unwrap(), b"hello from inside");
    }

    #[test]
    fn archives_by_name() {
        assert!(can_list(std::ffi::OsStr::new("Mod.JAR")));
        assert!(can_list(std::ffi::OsStr::new("a.zip")));
        assert!(!can_list(std::ffi::OsStr::new("a.tar.gz")));
    }
}
