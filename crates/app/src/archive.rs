//! What's inside archives, for the preview, and taking one file out when it's dragged to
//! another app. ZIP (and what's built on it: JAR, APK, EPUB, CBZ, DOCX…), 7z, and TAR plain or
//! compressed with gzip, xz, zstd or bzip2 are read in Rust; RAR through the system's `unrar`.

use std::{
    fs::File,
    hash::{Hash, Hasher},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The most entries listed, so a huge archive doesn't take forever.
pub const MOST: usize = 5_000;

/// One entry of an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// Its path inside the archive, with `/` between folders.
    pub name: String,
    /// Its size once taken out.
    pub size: u64,
    pub folder: bool,
}

/// How a TAR is compressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compression {
    None,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Zip,
    SevenZ,
    Tar(Compression),
    Rar,
}

/// The format, by the file's name.
fn format_of(name: &str) -> Option<Format> {
    let name = name.to_lowercase();
    let ends = |suffixes: &[&str]| suffixes.iter().any(|suffix| name.ends_with(suffix));
    Some(if ends(&[".tar.gz", ".tgz"]) {
        Format::Tar(Compression::Gzip)
    } else if ends(&[".tar.xz", ".txz"]) {
        Format::Tar(Compression::Xz)
    } else if ends(&[".tar.zst", ".tzst"]) {
        Format::Tar(Compression::Zstd)
    } else if ends(&[".tar.bz2", ".tbz2", ".tbz"]) {
        Format::Tar(Compression::Bzip2)
    } else if ends(&[".tar"]) {
        Format::Tar(Compression::None)
    } else if ends(&[".7z"]) {
        Format::SevenZ
    } else if ends(&[".rar"]) {
        Format::Rar
    } else if ends(&[
        ".zip", ".jar", ".apk", ".epub", ".cbz", ".xpi", ".docx", ".xlsx", ".pptx", ".odt",
        ".ods", ".odp",
    ]) {
        Format::Zip
    } else {
        return None;
    })
}

/// Whether the preview can look inside this file.
pub fn can_list(name: &std::ffi::OsStr) -> bool {
    format_of(&name.to_string_lossy()).is_some()
}

fn format(path: &Path) -> io::Result<Format> {
    format_of(&path.to_string_lossy()).ok_or_else(|| io::Error::other("not an archive"))
}

/// A TAR's bytes, uncompressed.
fn tar_reader(path: &Path, compression: Compression) -> io::Result<Box<dyn Read>> {
    let file = io::BufReader::new(File::open(path)?);
    Ok(match compression {
        Compression::None => Box::new(file),
        Compression::Gzip => Box::new(flate2::read::MultiGzDecoder::new(file)),
        Compression::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
        Compression::Zstd => Box::new(
            ruzstd::decoding::StreamingDecoder::new(file).map_err(io::Error::other)?,
        ),
        Compression::Bzip2 => Box::new(bzip2::read::MultiBzDecoder::new(file)),
    })
}

/// The archive's entries, in its own order.
pub fn list(path: &Path) -> io::Result<Vec<ArchiveEntry>> {
    match format(path)? {
        Format::Zip => {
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
        Format::SevenZ => {
            let reader = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
                .map_err(io::Error::other)?;
            Ok(reader
                .archive()
                .files
                .iter()
                .take(MOST)
                .map(|entry| ArchiveEntry {
                    name: entry.name().to_string(),
                    size: entry.size(),
                    folder: entry.is_directory(),
                })
                .collect())
        }
        Format::Tar(compression) => {
            let mut archive = tar::Archive::new(tar_reader(path, compression)?);
            let mut entries = Vec::new();
            for entry in archive.entries()?.take(MOST) {
                let entry = entry?;
                entries.push(ArchiveEntry {
                    name: entry.path()?.to_string_lossy().into_owned(),
                    size: entry.header().size().unwrap_or(0),
                    folder: entry.header().entry_type().is_dir(),
                });
            }
            Ok(entries)
        }
        Format::Rar => {
            let output = Command::new("unrar")
                .args(["lt", "-p-", "--"])
                .arg(path)
                .stdin(Stdio::null())
                .output()
                .map_err(|_| io::Error::other("RAR files need unrar installed"))?;
            let entries = parse_unrar(&String::from_utf8_lossy(&output.stdout));
            if entries.is_empty() && !output.status.success() {
                return Err(io::Error::other("unrar couldn't read it"));
            }
            Ok(entries)
        }
    }
}

/// `unrar lt` lists each entry as lines of `Name:`, `Type:` and `Size:`.
fn parse_unrar(text: &str) -> Vec<ArchiveEntry> {
    let mut entries = Vec::new();
    let mut name: Option<String> = None;
    let mut folder = false;
    let mut size = 0;
    let mut finish = |name: &mut Option<String>, folder: &mut bool, size: &mut u64| {
        if let Some(done) = name.take() {
            entries.push(ArchiveEntry {
                name: done,
                size: *size,
                folder: *folder,
            });
        }
        *folder = false;
        *size = 0;
    };
    for line in text.lines() {
        let line = line.trim_start();
        if let Some(value) = line.strip_prefix("Name: ") {
            finish(&mut name, &mut folder, &mut size);
            name = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("Type: ") {
            folder = value.trim() == "Directory";
        } else if let Some(value) = line.strip_prefix("Size: ") {
            size = value.trim().parse().unwrap_or(0);
        }
    }
    finish(&mut name, &mut folder, &mut size);
    entries.truncate(MOST);
    entries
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
    let file_name = Path::new(name.trim_end_matches('/'))
        .file_name()
        .ok_or_else(|| io::Error::other("an entry without a name"))?;
    let target = folder.join(file_name);
    match format(path)? {
        Format::Zip => {
            let mut archive = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
            let mut entry = archive.by_name(name).map_err(io::Error::other)?;
            io::copy(&mut entry, &mut File::create(&target)?)?;
        }
        Format::SevenZ => {
            let mut reader =
                sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
                    .map_err(io::Error::other)?;
            let bytes = reader.read_file(name).map_err(io::Error::other)?;
            std::fs::write(&target, bytes)?;
        }
        Format::Tar(compression) => {
            let mut archive = tar::Archive::new(tar_reader(path, compression)?);
            let mut found = false;
            for entry in archive.entries()? {
                let mut entry = entry?;
                if entry.path()?.to_string_lossy() == name {
                    io::copy(&mut entry, &mut File::create(&target)?)?;
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(io::Error::new(io::ErrorKind::NotFound, "not in the archive"));
            }
        }
        Format::Rar => {
            let output = Command::new("unrar")
                .args(["p", "-inul", "-p-", "--"])
                .arg(path)
                .arg(name)
                .stdin(Stdio::null())
                .output()?;
            if !output.status.success() {
                return Err(io::Error::other("unrar couldn't take it out"));
            }
            std::fs::write(&target, output.stdout)?;
        }
    }
    Ok(target)
}

/// Takes everything out of the archive at `path` into a new folder beside it, named after
/// it ("photos" for "photos.zip", or "photos 2" if that's taken). Says where it went. Entries
/// can't land outside that folder.
pub fn extract_all(path: &Path) -> io::Result<PathBuf> {
    let parent = path.parent().unwrap_or(Path::new("/"));
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = [".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2", ".tgz", ".txz", ".tzst", ".tbz2", ".tbz"]
        .iter()
        .find_map(|suffix| {
            name.to_lowercase()
                .ends_with(suffix)
                .then(|| name[..name.len() - suffix.len()].to_string())
        })
        .unwrap_or_else(|| match name.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem.to_string(),
            _ => format!("{name} contents"),
        });
    let folder = parent.join(wayplorer_fs::free_name(parent, std::ffi::OsStr::new(&stem)));
    std::fs::create_dir_all(&folder)?;
    if let Err(error) = unpack(path, &folder) {
        std::fs::remove_dir_all(&folder).ok();
        return Err(error);
    }
    Ok(folder)
}

/// Takes everything out of the archive at `path` straight into the folder it's in. What's
/// already there under the same name is replaced with `replace`, else both are kept, the new
/// one numbered. Says what came out, at the top level.
pub fn extract_here(path: &Path, replace: bool) -> io::Result<Vec<PathBuf>> {
    let parent = path.parent().unwrap_or(Path::new("/"));
    // Out of sight first, so a failure leaves nothing half done beside the archive.
    let hidden = parent.join(wayplorer_fs::free_name(
        parent,
        std::ffi::OsStr::new(".wayplorer-extracting"),
    ));
    std::fs::create_dir_all(&hidden)?;
    let result = unpack(path, &hidden).and_then(|()| {
        let mut out = Vec::new();
        for item in std::fs::read_dir(&hidden)? {
            let item = item?;
            let name = item.file_name();
            let mut to = parent.join(&name);
            if std::fs::symlink_metadata(&to).is_ok() {
                if replace {
                    wayplorer_fs::delete_forever(&to)?;
                } else {
                    to = parent.join(wayplorer_fs::free_name(parent, &name));
                }
            }
            std::fs::rename(item.path(), &to)?;
            out.push(to);
        }
        Ok(out)
    });
    std::fs::remove_dir_all(&hidden).ok();
    result
}

/// Takes everything out of the archive at `path` into `folder`, which is there already.
/// Entries can't land outside it.
fn unpack(path: &Path, folder: &Path) -> io::Result<()> {
    let folder = folder.to_path_buf();
    match format(path)? {
        Format::Zip => zip::ZipArchive::new(File::open(path)?)
            .and_then(|mut archive| archive.extract(&folder))
            .map_err(io::Error::other),
        Format::SevenZ => sevenz_rust2::decompress_file(path, &folder).map_err(io::Error::other),
        Format::Tar(compression) => tar::Archive::new(tar_reader(path, compression)?).unpack(&folder),
        Format::Rar => {
            let mut target = folder.as_os_str().to_owned();
            target.push("/");
            let status = Command::new("unrar")
                .args(["x", "-o-", "-p-", "-inul", "--"])
                .arg(path)
                .arg(target)
                .stdin(Stdio::null())
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other("unrar couldn't take it all out"))
            }
        }
    }
}

/// What a new archive is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pack {
    Zip,
    SevenZ,
    TarGz,
}

impl Pack {
    pub const ALL: [Pack; 3] = [Pack::Zip, Pack::SevenZ, Pack::TarGz];

    pub fn label(self) -> &'static str {
        match self {
            Pack::Zip => "ZIP",
            Pack::SevenZ => "7z",
            Pack::TarGz => "TAR.GZ",
        }
    }

    /// The name's ending, with its dot.
    pub fn extension(self) -> &'static str {
        match self {
            Pack::Zip => ".zip",
            Pack::SevenZ => ".7z",
            Pack::TarGz => ".tar.gz",
        }
    }

    /// Whether it can be locked with a password.
    pub fn takes_password(self) -> bool {
        matches!(self, Pack::Zip | Pack::SevenZ)
    }
}

/// How hard to squeeze: from fastest to smallest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Squeeze {
    Store,
    Fast,
    Normal,
    Smallest,
}

impl Squeeze {
    pub const ALL: [Squeeze; 4] = [Squeeze::Store, Squeeze::Fast, Squeeze::Normal, Squeeze::Smallest];

    pub fn label(self) -> &'static str {
        match self {
            Squeeze::Store => "None",
            Squeeze::Fast => "Fast",
            Squeeze::Normal => "Normal",
            Squeeze::Smallest => "Smallest",
        }
    }

    /// The level on a 0 to 9 scale.
    fn level(self) -> u32 {
        match self {
            Squeeze::Store => 0,
            Squeeze::Fast => 1,
            Squeeze::Normal => 6,
            Squeeze::Smallest => 9,
        }
    }
}

/// How to make a new archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackOptions {
    pub pack: Pack,
    pub squeeze: Squeeze,
    /// Locks it, for the formats that can be locked.
    pub password: Option<String>,
}

/// Puts `paths` (folders with all that's in them) into a new archive called `to`, as `options`
/// say: written under another name first, so a failure leaves nothing behind.
pub fn compress_with(paths: &[PathBuf], to: &Path, options: &PackOptions) -> io::Result<()> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let temporary = PathBuf::from(part);
    let result = match options.pack {
        Pack::Zip => write_zip(paths, &temporary, options),
        Pack::SevenZ => write_7z(paths, &temporary, options),
        Pack::TarGz => write_tar_gz(paths, &temporary, options),
    };
    match result {
        Ok(()) => std::fs::rename(&temporary, to),
        Err(error) => {
            std::fs::remove_file(&temporary).ok();
            Err(error)
        }
    }
}

/// Each path's own name, and every file and folder under it, with the names they get inside
/// an archive. Links aren't followed.
fn walk(paths: &[PathBuf]) -> io::Result<Vec<(PathBuf, String, bool)>> {
    fn add(path: &Path, inside: String, out: &mut Vec<(PathBuf, String, bool)>) -> io::Result<()> {
        let meta = path.symlink_metadata()?;
        if meta.is_dir() {
            out.push((path.to_path_buf(), inside.clone(), true));
            for entry in std::fs::read_dir(path)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                add(&entry.path(), format!("{inside}/{name}"), out)?;
            }
        } else if meta.is_file() {
            out.push((path.to_path_buf(), inside, false));
        }
        Ok(())
    }
    let mut out = Vec::new();
    for path in paths {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        add(path, name, &mut out)?;
    }
    Ok(out)
}

fn write_zip(paths: &[PathBuf], to: &Path, options: &PackOptions) -> io::Result<()> {
    use std::io::Write as _;
    let mut writer = zip::ZipWriter::new(File::create(to)?);
    let mut file_options = zip::write::SimpleFileOptions::default()
        .compression_method(if options.squeeze == Squeeze::Store {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        })
        .large_file(true);
    if options.squeeze != Squeeze::Store {
        file_options = file_options.compression_level(Some(i64::from(options.squeeze.level())));
    }
    if let Some(password) = options.password.as_deref().filter(|password| !password.is_empty()) {
        file_options = file_options.with_aes_encryption(zip::AesMode::Aes256, password);
    }
    for (path, inside, folder) in walk(paths)? {
        if folder {
            writer.add_directory(format!("{inside}/"), file_options).map_err(io::Error::other)?;
        } else {
            writer.start_file(inside, file_options).map_err(io::Error::other)?;
            io::copy(&mut File::open(&path)?, &mut writer)?;
        }
    }
    writer.finish().map_err(io::Error::other)?.flush()
}

fn write_7z(paths: &[PathBuf], to: &Path, options: &PackOptions) -> io::Result<()> {
    use sevenz_rust2::{ArchiveEntry as SevenEntry, ArchiveWriter, encoder_options::Lzma2Options};
    let mut writer = ArchiveWriter::create(to).map_err(io::Error::other)?;
    let threads = std::thread::available_parallelism().map_or(2, |cores| cores.get() as u32);
    let mut methods: Vec<sevenz_rust2::EncoderConfiguration> = Vec::new();
    if let Some(password) = options.password.as_deref().filter(|password| !password.is_empty()) {
        methods.push(sevenz_rust2::encoder_options::AesEncoderOptions::new(sevenz_rust2::Password::from(password)).into());
    }
    methods.push(Lzma2Options::from_level_mt(options.squeeze.level(), threads, 1 << 24).into());
    writer.set_content_methods(methods);
    for (path, inside, folder) in walk(paths)? {
        if folder {
            writer
                .push_archive_entry::<File>(SevenEntry::new_directory(&inside), None)
                .map_err(io::Error::other)?;
        } else {
            writer
                .push_archive_entry(SevenEntry::from_path(&path, inside), Some(File::open(&path)?))
                .map_err(io::Error::other)?;
        }
    }
    writer.finish().map_err(io::Error::other)?;
    Ok(())
}

fn write_tar_gz(paths: &[PathBuf], to: &Path, options: &PackOptions) -> io::Result<()> {
    let level = flate2::Compression::new(options.squeeze.level());
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(File::create(to)?, level));
    tar.follow_symlinks(false);
    for path in paths {
        let name = path.file_name().map(PathBuf::from).unwrap_or_default();
        if path.is_dir() {
            tar.append_dir_all(&name, path)?;
        } else {
            tar.append_path_with_name(path, &name)?;
        }
    }
    tar.into_inner()?.finish()?;
    Ok(())
}

/// Puts `paths` (folders with all that's in them) into a new ZIP file called `to`.
#[cfg(test)]
pub fn compress(paths: &[PathBuf], to: &Path) -> io::Result<()> {
    compress_with(paths, to, &PackOptions { pack: Pack::Zip, squeeze: Squeeze::Normal, password: None })
}

/// The entries as a tree, ready to show: every folder there (some archives leave folders out,
/// naming only the files in them), each followed by what's in it, folders first, then by name.
pub fn as_tree(entries: Vec<ArchiveEntry>) -> Vec<ArchiveEntry> {
    use std::collections::BTreeMap;
    // Every entry by its path without a trailing slash, folders made up where only implied.
    let mut all: BTreeMap<String, ArchiveEntry> = BTreeMap::new();
    for entry in entries {
        let path = entry.name.trim_end_matches('/').to_string();
        if path.is_empty() {
            continue;
        }
        let mut parent = path.as_str();
        while let Some((above, _)) = parent.rsplit_once('/') {
            all.entry(above.to_string()).or_insert_with(|| ArchiveEntry {
                name: format!("{above}/"),
                size: 0,
                folder: true,
            });
            parent = above;
        }
        all.insert(path, entry);
    }
    // Folders first, then names, at each level: compared piece by piece.
    let mut ordered: Vec<ArchiveEntry> = all.into_values().collect();
    let key = |entry: &ArchiveEntry| -> Vec<(bool, String)> {
        let path = entry.name.trim_end_matches('/');
        let pieces: Vec<&str> = path.split('/').collect();
        pieces
            .iter()
            .enumerate()
            .map(|(at, piece)| {
                let is_folder = at + 1 < pieces.len() || entry.folder;
                (!is_folder, piece.to_lowercase())
            })
            .collect()
    };
    ordered.sort_by_cached_key(key);
    ordered
}

/// The folders that hold `name`, outermost first: `a/` and `a/b/` for `a/b/c.txt`.
pub fn parents_of(name: &str) -> impl Iterator<Item = &str> {
    let path = name.trim_end_matches('/');
    path.match_indices('/').map(move |(at, _)| &path[..at])
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_format_round_trips() {
        use super::{Pack, PackOptions, Squeeze};
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("stuff");
        std::fs::create_dir_all(source.join("deep")).unwrap();
        std::fs::write(source.join("deep/a.txt"), "hello").unwrap();
        std::fs::write(folder.path().join("b.txt"), "bee").unwrap();
        let inputs = [source.clone(), folder.path().join("b.txt")];
        for pack in Pack::ALL {
            for password in [None, Some("secret".to_string())] {
                if password.is_some() && !pack.takes_password() {
                    continue;
                }
                let to = folder.path().join(format!("out{}", pack.extension()));
                let options = PackOptions { pack, squeeze: Squeeze::Normal, password: password.clone() };
                super::compress_with(&inputs, &to, &options).unwrap();
                assert!(std::fs::metadata(&to).unwrap().len() > 0, "{pack:?}");
                // What's inside is listed, the folder's name kept.
                if password.is_none() {
                    let names: Vec<String> = super::list(&to).unwrap().into_iter().map(|entry| entry.name).collect();
                    assert!(names.iter().any(|name| name.trim_end_matches('/') == "stuff/deep/a.txt"), "{pack:?}: {names:?}");
                    assert!(names.iter().any(|name| name == "b.txt"), "{pack:?}: {names:?}");
                }
                std::fs::remove_file(&to).unwrap();
            }
        }
    }

    #[test]
    fn extracting_here_keeps_both() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.txt"), "old").unwrap();
        std::fs::write(folder.path().join("b.txt"), "b").unwrap();
        let zip = folder.path().join("pack.zip");
        super::compress(&[folder.path().join("a.txt"), folder.path().join("b.txt")], &zip).unwrap();
        std::fs::write(folder.path().join("a.txt"), "changed").unwrap();
        let out = super::extract_here(&zip, false).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(std::fs::read_to_string(folder.path().join("a.txt")).unwrap(), "changed");
        assert_eq!(std::fs::read_to_string(folder.path().join("a 2.txt")).unwrap(), "old");
        super::extract_here(&zip, true).unwrap();
        assert_eq!(std::fs::read_to_string(folder.path().join("a.txt")).unwrap(), "old");
        // Nothing left out of sight.
        assert!(!folder.path().join(".wayplorer-extracting").exists());
    }

    #[test]
    fn listings_become_trees() {
        let entry = |name: &str, folder| super::ArchiveEntry { name: name.into(), size: 0, folder };
        let tree = super::as_tree(vec![
            entry("b.txt", false),
            entry("src/z.rs", false),
            entry("src/deep/x.rs", false),
            entry("A.md", false),
        ]);
        let names: Vec<&str> = tree.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["src/", "src/deep/", "src/deep/x.rs", "src/z.rs", "A.md", "b.txt"]);
        let parents: Vec<&str> = super::parents_of("a/b/c.txt").collect();
        assert_eq!(parents, ["a", "a/b"]);
    }

    use super::*;
    use std::io::Write;

    fn names(entries: &[ArchiveEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn zip_lists_and_takes_out_entries() {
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

    /// A TAR of one folder and one file, compressed by `compress`.
    fn tar_with(path: &Path, compress: impl FnOnce(File) -> Box<dyn Write>) {
        let mut builder = tar::Builder::new(compress(File::create(path).unwrap()));
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o755);
        builder.append_data(&mut header, "src/", io::empty()).unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        builder.append_data(&mut header, "src/main.rs", &b"fn(){"[..]).unwrap();
        builder.into_inner().unwrap().flush().unwrap();
    }

    #[test]
    fn tars_plain_gzip_and_bzip2() {
        let folder = tempfile::tempdir().unwrap();
        let plain = folder.path().join("a.tar");
        tar_with(&plain, |file| Box::new(file));
        let gzip = folder.path().join("a.tar.gz");
        tar_with(&gzip, |file| {
            Box::new(flate2::write::GzEncoder::new(file, flate2::Compression::fast()))
        });
        let bzip = folder.path().join("a.tbz2");
        tar_with(&bzip, |file| {
            Box::new(bzip2::write::BzEncoder::new(file, bzip2::Compression::fast()))
        });
        for path in [&plain, &gzip, &bzip] {
            let entries = list(path).unwrap();
            assert_eq!(names(&entries), ["src/", "src/main.rs"], "{path:?}");
            assert!(entries[0].folder);
            assert_eq!(entries[1].size, 5);
            let out = extract(path, "src/main.rs").unwrap();
            assert_eq!(std::fs::read(&out).unwrap(), b"fn(){");
        }
    }

    #[test]
    fn seven_z_lists_and_takes_out_entries() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("source");
        std::fs::create_dir_all(source.join("inner")).unwrap();
        std::fs::write(source.join("inner/note.txt"), b"seven").unwrap();
        let path = folder.path().join("a.7z");
        sevenz_rust2::compress_to_path(&source, &path).unwrap();
        let entries = list(&path).unwrap();
        let note = entries
            .iter()
            .find(|entry| entry.name.ends_with("note.txt"))
            .expect("the file is listed");
        assert_eq!(note.size, 5);
        let out = extract(&path, &note.name).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"seven");
    }

    #[test]
    fn compressing_and_extracting_round_trip() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("album");
        std::fs::create_dir_all(source.join("inner")).unwrap();
        std::fs::write(source.join("inner/a.txt"), b"aaa").unwrap();
        let zip = folder.path().join("album.zip");
        compress(&[source.clone()], &zip).unwrap();
        // "album" is taken, so it goes into "album 2".
        let out = extract_all(&zip).unwrap();
        assert_eq!(out, folder.path().join("album 2"));
        assert_eq!(std::fs::read(out.join("album/inner/a.txt")).unwrap(), b"aaa");
    }

    #[test]
    fn unrar_listings_are_read() {
        let text = "
UNRAR 7.10 freeware

Archive: test.rar
Details: RAR 5

        Name: photos
        Type: Directory
    Modified: 2026-12-19 10:00

        Name: photos/cat.png
        Type: File
        Size: 2048
 Packed size: 1900
";
        assert_eq!(
            parse_unrar(text),
            [
                ArchiveEntry {
                    name: "photos".into(),
                    size: 0,
                    folder: true
                },
                ArchiveEntry {
                    name: "photos/cat.png".into(),
                    size: 2048,
                    folder: false
                },
            ]
        );
    }

    #[test]
    fn archives_by_name() {
        let can = |name: &str| can_list(std::ffi::OsStr::new(name));
        for name in ["Mod.JAR", "a.zip", "a.tar.gz", "a.tar.xz", "a.tar.zst", "a.7z", "a.rar"] {
            assert!(can(name), "{name}");
        }
        assert!(!can("a.gz"));
        assert!(!can("a.txt"));
    }
}
