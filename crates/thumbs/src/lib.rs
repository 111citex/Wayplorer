//! Thumbnails, kept where the freedesktop thumbnail spec says, so they're shared with other
//! file managers and apps (and theirs with us): `~/.cache/thumbnails/<size>/<md5 of the
//! file's URI>.png`, with the file's address and modified time written in the PNG. A thumbnail
//! whose time doesn't match the file is old and made again. Files that fail are noted under
//! `fail/wayplorer/`, so they aren't tried on every visit.

pub mod pdf;

use md5::{Digest, Md5};
use std::{
    fs::File,
    io::{self, BufWriter},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// The spec's sizes: the most pixels a side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    Normal,
    Large,
    XLarge,
    XXLarge,
}

impl Size {
    pub fn pixels(self) -> u32 {
        match self {
            Size::Normal => 128,
            Size::Large => 256,
            Size::XLarge => 512,
            Size::XXLarge => 1024,
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Size::Normal => "normal",
            Size::Large => "large",
            Size::XLarge => "x-large",
            Size::XXLarge => "xx-large",
        }
    }

    /// The smallest size at least `pixels` big (on screen, in device pixels).
    pub fn for_pixels(pixels: f32) -> Size {
        [Size::Normal, Size::Large, Size::XLarge]
            .into_iter()
            .find(|size| size.pixels() as f32 >= pixels)
            .unwrap_or(Size::XXLarge)
    }
}

/// Whether a thumbnail can be made of the file, by its name: by this crate, or by one of the
/// system's thumbnailers (videos, PDFs, office files, fonts… whatever is installed).
pub fn can_thumbnail(name: &std::ffi::OsStr) -> bool {
    can_make(name) || external::for_name(name).is_some()
}

/// Whether this crate makes the thumbnail itself, by the file's name.
pub fn can_make(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff"]
        .iter()
        .any(|extension| {
            name.strip_suffix(extension)
                .is_some_and(|stem| stem.ends_with('.'))
        })
}

fn cache_home() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("thumbnails")
}

/// The file's address, as the spec has it: `file://` and the path, URL-encoded.
fn uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~!$&'()*+,;=:@".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn md5_hex(text: &str) -> String {
    Md5::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Where the thumbnail of `path` at `size` is kept, made or not.
pub fn cache_path(path: &Path, size: Size) -> PathBuf {
    cache_home()
        .join(size.folder())
        .join(format!("{}.png", md5_hex(&uri(path))))
}

fn fail_path(path: &Path) -> PathBuf {
    cache_home()
        .join("fail")
        .join("wayplorer")
        .join(format!("{}.png", md5_hex(&uri(path))))
}

fn modified_seconds(path: &Path) -> io::Result<u64> {
    Ok(path
        .metadata()?
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs()))
}

/// The `Thumb::MTime` written in a thumbnail, if it has one.
fn thumb_mtime(thumbnail: &Path) -> Option<u64> {
    let decoder = png::Decoder::new(io::BufReader::new(File::open(thumbnail).ok()?));
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    info.uncompressed_latin1_text
        .iter()
        .find(|chunk| chunk.keyword == "Thumb::MTime")
        .and_then(|chunk| chunk.text.trim().parse().ok())
}

/// The thumbnail of `path` at `size`, if one is kept and still matches the file.
pub fn cached(path: &Path, size: Size) -> Option<PathBuf> {
    let thumbnail = cache_path(path, size);
    let file_time = modified_seconds(path).ok()?;
    (thumb_mtime(&thumbnail)? == file_time).then_some(thumbnail)
}

/// Whether making a thumbnail of `path` failed before, since it last changed.
pub fn failed_before(path: &Path) -> bool {
    match (thumb_mtime(&fail_path(path)), modified_seconds(path)) {
        (Some(failed), Ok(now)) => failed == now,
        _ => false,
    }
}

/// Makes (or finds) the thumbnail of `path` at `size`, and says where it is. Slow: call it off
/// the window's thread.
pub fn thumbnail(path: &Path, size: Size) -> io::Result<PathBuf> {
    if let Some(kept) = cached(path, size) {
        return Ok(kept);
    }
    let path = std::path::absolute(path)?;
    let file_time = modified_seconds(&path)?;
    let source = if can_make(path.file_name().unwrap_or_default()) {
        path.clone()
    } else {
        // Made by one of the system's thumbnailers, into a temporary PNG read below.
        match path
            .file_name()
            .and_then(external::for_name)
            .map(|thumbnailer| thumbnailer.run(&path, &uri(&path), size.pixels()))
        {
            Some(Ok(made)) => made,
            failed => {
                write_png(&fail_path(&path), 1, 1, &[0, 0, 0, 0], &path, file_time).ok();
                return Err(match failed {
                    Some(Err(error)) => error,
                    _ => io::Error::other("no thumbnailer for it"),
                });
            }
        }
    };
    let decoded = image::ImageReader::open(&source)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(io::Error::other)
        .and_then(|reader| reader.decode().map_err(io::Error::other));
    if source != path {
        std::fs::remove_file(&source).ok();
    }
    let picture = match decoded {
        Ok(picture) => picture,
        Err(error) => {
            // Noted, so it isn't tried again until the file changes.
            write_png(&fail_path(&path), 1, 1, &[0, 0, 0, 0], &path, file_time).ok();
            return Err(error);
        }
    };
    let side = size.pixels();
    let small = if picture.width() > side || picture.height() > side {
        picture.thumbnail(side, side)
    } else {
        picture
    }
    .into_rgba8();
    let target = cache_path(&path, size);
    write_png(&target, small.width(), small.height(), small.as_raw(), &path, file_time)?;
    Ok(target)
}

/// Writes an RGBA PNG with the spec's address and time in it, through a temporary file so a
/// half-written thumbnail is never read.
fn write_png(
    target: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    source: &Path,
    file_time: u64,
) -> io::Result<()> {
    let folder = target.parent().ok_or_else(|| io::Error::other("no folder"))?;
    std::fs::create_dir_all(folder)?;
    // The spec asks for the folder to be private.
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).ok();
    let temporary = target.with_extension(format!("{}.part", std::process::id()));
    {
        let mut encoder = png::Encoder::new(BufWriter::new(File::create(&temporary)?), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder
            .add_text_chunk("Thumb::URI".into(), uri(source))
            .map_err(io::Error::other)?;
        encoder
            .add_text_chunk("Thumb::MTime".into(), file_time.to_string())
            .map_err(io::Error::other)?;
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        writer.write_image_data(rgba).map_err(io::Error::other)?;
    }
    std::fs::rename(&temporary, target)
}

/// The system's thumbnailers: the `.thumbnailer` files apps install, matched to files by
/// MIME type, found from the file's extension with shared-mime-info's globs.
mod external {
    use super::*;
    use std::{collections::HashMap, process::Command, sync::OnceLock, time::Duration};

    pub struct Thumbnailer {
        exec: String,
    }

    impl Thumbnailer {
        /// Runs it for `path`, into a temporary PNG, killing it after ten seconds.
        pub fn run(&self, path: &Path, uri: &str, size: u32) -> io::Result<PathBuf> {
            let output = std::env::temp_dir().join(format!(
                "wayplorer-thumb-{}-{}.png",
                std::process::id(),
                md5_hex(uri)
            ));
            let mut words = self.exec.split_whitespace().map(|word| {
                word.replace("%i", &path.to_string_lossy())
                    .replace("%u", uri)
                    .replace("%o", &output.to_string_lossy())
                    .replace("%s", &size.to_string())
            });
            let program = words.next().ok_or_else(|| io::Error::other("an empty command"))?;
            let mut child = Command::new(program)
                .args(words)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            let started = std::time::Instant::now();
            loop {
                if let Some(status) = child.try_wait()? {
                    return if status.success() && output.exists() {
                        Ok(output)
                    } else {
                        Err(io::Error::other("the thumbnailer failed"))
                    };
                }
                if started.elapsed() > Duration::from_secs(10) {
                    child.kill().ok();
                    child.wait().ok();
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "the thumbnailer took too long"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    struct Known {
        /// MIME types to the thumbnailer for them.
        by_mime: HashMap<String, std::sync::Arc<Thumbnailer>>,
    }

    fn data_dirs() -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
            .into_iter()
            .collect();
        let system = std::env::var("XDG_DATA_DIRS")
            .unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
        dirs.extend(system.split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from));
        dirs
    }

    fn known() -> &'static Known {
        static KNOWN: OnceLock<Known> = OnceLock::new();
        KNOWN.get_or_init(|| {
            let mut by_mime = HashMap::new();
            // Later folders matter less, so earlier ones win.
            for dir in data_dirs().iter().rev() {
                let Ok(entries) = std::fs::read_dir(dir.join("thumbnailers")) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
                    let field = |name: &str| {
                        text.lines()
                            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                            .map(str::trim)
                    };
                    let (Some(exec), Some(types)) = (field("Exec"), field("MimeType")) else {
                        continue;
                    };
                    if let Some(try_exec) = field("TryExec")
                        && !program_exists(try_exec)
                    {
                        continue;
                    }
                    let thumbnailer = std::sync::Arc::new(Thumbnailer { exec: exec.into() });
                    for kind in types.split(';').filter(|kind| !kind.is_empty()) {
                        by_mime.insert(kind.to_string(), thumbnailer.clone());
                    }
                }
            }
            Known { by_mime }
        })
    }

    fn program_exists(program: &str) -> bool {
        if program.contains('/') {
            return Path::new(program).exists();
        }
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(program).exists())
        })
    }

    /// The thumbnailer for a file of this name, if one is installed.
    pub fn for_name(name: &std::ffi::OsStr) -> Option<std::sync::Arc<Thumbnailer>> {
        let kind = wayplorer_mime::mime_of(&name.to_string_lossy())?;
        known().by_mime.get(kind).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_and_names_follow_the_spec() {
        // The spec's own example.
        assert_eq!(
            md5_hex("file:///home/jens/photos/me.png"),
            "c6ee772d9e49320e97ec29a7eb5b1697"
        );
        assert_eq!(uri(Path::new("/a b/ü.png")), "file:///a%20b/%C3%BC.png");
    }

    #[test]
    fn thumbnails_are_made_kept_and_made_again_when_the_file_changes() {
        let cache = tempfile::tempdir().unwrap();
        // SAFETY: the only test here that reads XDG_CACHE_HOME.
        unsafe { std::env::set_var("XDG_CACHE_HOME", cache.path()) };
        let folder = tempfile::tempdir().unwrap();
        let picture = folder.path().join("big.png");
        image::RgbaImage::from_pixel(600, 300, image::Rgba([200, 30, 30, 255]))
            .save(&picture)
            .unwrap();
        let made = thumbnail(&picture, Size::Normal).unwrap();
        assert!(made.starts_with(cache.path().join("thumbnails/normal")));
        let small = image::open(&made).unwrap();
        assert_eq!((small.width(), small.height()), (128, 64));
        assert_eq!(cached(&picture, Size::Normal), Some(made.clone()));
        // A newer file makes the kept one old.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        File::options().write(true).open(&picture).unwrap().set_modified(later).unwrap();
        assert_eq!(cached(&picture, Size::Normal), None);
        // A broken file is noted, and not tried again.
        let broken = folder.path().join("broken.png");
        std::fs::write(&broken, b"not a png").unwrap();
        assert!(thumbnail(&broken, Size::Normal).is_err());
        assert!(failed_before(&broken));
    }

    /// Makes a thumbnail with the system's thumbnailers, of the file in `THUMB_FILE`.
    #[test]
    #[ignore]
    fn a_system_thumbnailer_makes_one() {
        let file = PathBuf::from(std::env::var_os("THUMB_FILE").expect("THUMB_FILE"));
        let cache = tempfile::tempdir().unwrap();
        // SAFETY: run on its own.
        unsafe { std::env::set_var("XDG_CACHE_HOME", cache.path()) };
        assert!(can_thumbnail(file.file_name().unwrap()));
        let started = std::time::Instant::now();
        let made = thumbnail(&file, Size::Large).unwrap();
        let picture = image::open(&made).unwrap();
        eprintln!("made {}x{} in {:?}", picture.width(), picture.height(), started.elapsed());
        assert!(picture.width().max(picture.height()) <= 256);
    }

    #[test]
    fn sizes_for_pixels() {
        assert_eq!(Size::for_pixels(48.), Size::Normal);
        assert_eq!(Size::for_pixels(180.), Size::Large);
        assert_eq!(Size::for_pixels(400.), Size::XLarge);
        assert_eq!(Size::for_pixels(2000.), Size::XXLarge);
    }
}

/// Pictures from through a video, for scrubbing over its thumbnail: `count` of them, evenly
/// spread (5% to 95% in), `pixels` on their longer side, made with ffmpegthumbnailer all at once
/// and kept in the session's runtime folder. Blocks: call it off the window's thread. Missing
/// pictures (a video too short, or no ffmpegthumbnailer) are left out.
pub fn video_frames(path: &Path, count: usize, pixels: u32) -> Vec<PathBuf> {
    let changed = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    let folder = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("wayplorer/scrub")
        .join(md5_hex(&format!("{}\n{changed}\n{pixels}", path.display())));
    if std::fs::create_dir_all(&folder).is_err() {
        return Vec::new();
    }
    let frames: Vec<(usize, PathBuf)> =
        (0..count).map(|at| (at, folder.join(format!("{at}.png")))).collect();
    std::thread::scope(|scope| {
        for (at, frame) in &frames {
            if frame.exists() {
                continue;
            }
            let percent = 5 + at * 90 / count.saturating_sub(1).max(1);
            scope.spawn(move || {
                let part = frame.with_extension("part.png");
                let made = std::process::Command::new("ffmpegthumbnailer")
                    .arg("-i")
                    .arg(path)
                    .arg("-o")
                    .arg(&part)
                    .args(["-s", &pixels.to_string(), "-t", &format!("{percent}%"), "-c", "png"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success());
                if made {
                    std::fs::rename(&part, frame).ok();
                }
            });
        }
    });
    frames.into_iter().map(|(_, frame)| frame).filter(|frame| frame.exists()).collect()
}

/// How long scrubbing pictures take for a real video: `SCRUB_FILE=video.mp4 cargo test -p
/// wayplorer-thumbs scrub -- --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn scrub_frames_are_made() {
    let Some(file) = std::env::var_os("SCRUB_FILE") else { return };
    let started = std::time::Instant::now();
    let frames = video_frames(Path::new(&file), 8, 256);
    eprintln!("{} pictures in {:?}", frames.len(), started.elapsed());
    assert_eq!(frames.len(), 8);
}
