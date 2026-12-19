//! Converting files to other formats: pictures with ImageMagick (and potrace, for an outline
//! traced into an SVG), videos and sounds with ffmpeg (just moved into the new container when
//! its codecs fit it, so MP4 to MOV is instant), documents with LibreOffice. Made under another
//! name first, so a failure leaves nothing half made.

use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// A format a file can be converted to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub label: &'static str,
    /// Its extension, without the dot.
    pub extension: &'static str,
}

const fn to(label: &'static str, extension: &'static str) -> Target {
    Target { label, extension }
}

const PICTURES: [&str; 12] =
    ["png", "jpg", "jpeg", "webp", "avif", "bmp", "tif", "tiff", "gif", "heic", "heif", "ico"];
const VIDEOS: [&str; 8] = ["mp4", "mov", "mkv", "webm", "avi", "m4v", "wmv", "flv"];
const SOUNDS: [&str; 8] = ["mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma"];
const WRITING: [&str; 5] = ["docx", "doc", "odt", "rtf", "txt"];
const SHEETS: [&str; 4] = ["xlsx", "xls", "ods", "csv"];
const SLIDES: [&str; 3] = ["pptx", "ppt", "odp"];

fn extension_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, extension)| extension.to_lowercase()).unwrap_or_default()
}

/// What a file called `name` can be converted to, leaving out what it is already.
pub fn targets(name: &str) -> Vec<Target> {
    let extension = extension_of(name);
    let is = |list: &[&str]| list.contains(&extension.as_str());
    let all: Vec<Target> = if is(&PICTURES) {
        vec![
            to("PNG", "png"),
            to("JPEG", "jpg"),
            to("WebP", "webp"),
            to("AVIF", "avif"),
            to("ICO (icon)", "ico"),
            to("BMP", "bmp"),
            to("TIFF", "tiff"),
            to("SVG (traced outline)", "svg"),
        ]
    } else if is(&VIDEOS) {
        vec![
            to("MP4", "mp4"),
            to("MOV", "mov"),
            to("MKV", "mkv"),
            to("WebM", "webm"),
            to("GIF", "gif"),
            to("MP3 (sound only)", "mp3"),
        ]
    } else if is(&SOUNDS) {
        vec![to("MP3", "mp3"), to("FLAC", "flac"), to("WAV", "wav"), to("Opus", "opus"), to("M4A", "m4a")]
    } else if is(&WRITING) {
        vec![to("PDF", "pdf"), to("DOCX", "docx"), to("ODT", "odt"), to("Plain text", "txt")]
    } else if is(&SHEETS) {
        vec![to("PDF", "pdf"), to("XLSX", "xlsx"), to("ODS", "ods"), to("CSV", "csv")]
    } else if is(&SLIDES) {
        vec![to("PDF", "pdf"), to("PPTX", "pptx"), to("ODP", "odp")]
    } else {
        Vec::new()
    };
    let same = |target: &Target| {
        target.extension == extension || (target.extension == "jpg" && extension == "jpeg")
            || (target.extension == "tiff" && extension == "tif")
    };
    all.into_iter().filter(|target| !same(target)).collect()
}

/// Converts `from` into a new file beside it (or in `folder`), named as it is with
/// `extension` (numbered if that's taken). Says where it went. Blocks: call it off the
/// window's thread.
pub fn convert(from: &Path, extension: &str, folder: Option<&Path>) -> io::Result<PathBuf> {
    let folder = folder.or(from.parent()).unwrap_or(Path::new("/"));
    let stem = from.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let name = wayplorer_fs::free_name(folder, std::ffi::OsStr::new(&format!("{stem}.{extension}")));
    let target = folder.join(name);
    convert_to(from, &target)?;
    Ok(target)
}

/// Converts `from` into `target`, its format by `target`'s extension.
pub fn convert_to(from: &Path, target: &Path) -> io::Result<()> {
    let folder = target.parent().unwrap_or(Path::new("/"));
    // Made in a hidden folder beside it, then moved into place.
    let making = folder.join(wayplorer_fs::free_name(folder, std::ffi::OsStr::new(".wayplorer-converting")));
    std::fs::create_dir_all(&making)?;
    let made = making.join(target.file_name().unwrap_or_default());
    let result = make(from, &made, &making).and_then(|()| std::fs::rename(&made, target));
    std::fs::remove_dir_all(&making).ok();
    result
}

fn run(command: &mut Command) -> io::Result<()> {
    let output = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if output.status.success() {
        Ok(())
    } else {
        let error = String::from_utf8_lossy(&output.stderr);
        let last = error.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("it failed");
        Err(io::Error::other(last.trim().to_string()))
    }
}

fn make(from: &Path, made: &Path, scratch: &Path) -> io::Result<()> {
    let source = extension_of(&from.to_string_lossy());
    let target = extension_of(&made.to_string_lossy());
    let is = |list: &[&str], extension: &str| list.contains(&extension);
    if is(&PICTURES, &source) {
        return match target.as_str() {
            // Traced: the picture made black and white, then its outline drawn as paths.
            "svg" => {
                let bitmap = scratch.join("trace.pbm");
                run(Command::new("magick").arg(from).args(["-flatten", "-colorspace", "gray", "-threshold", "50%"]).arg(&bitmap))?;
                run(Command::new("potrace").args(["-s", "-o"]).arg(made).arg(&bitmap))
            }
            // Every size an icon is shown at, in one file.
            "ico" => run(Command::new("magick")
                .arg(from)
                .args(["-background", "none", "-define", "icon:auto-resize=256,128,64,48,32,16"])
                .arg(made)),
            _ => run(Command::new("magick").arg(from).arg("-auto-orient").arg(made)),
        };
    }
    if is(&VIDEOS, &source) || is(&SOUNDS, &source) {
        let ffmpeg = || {
            let mut command = Command::new("ffmpeg");
            command.args(["-hide_banner", "-y", "-i"]).arg(from);
            command
        };
        return match target.as_str() {
            // Into another container as it is, when its codecs fit; made again when they don't.
            "mp4" | "mov" | "mkv" if is(&VIDEOS, &source) => run(ffmpeg().args(["-map", "0", "-c", "copy"]).arg(made))
                .or_else(|_| {
                    run(ffmpeg()
                        .args(["-c:v", "libx264", "-crf", "20", "-preset", "medium", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"])
                        .arg(made))
                }),
            "webm" => run(ffmpeg()
                .args(["-c:v", "libvpx-vp9", "-crf", "32", "-b:v", "0", "-row-mt", "1", "-c:a", "libopus"])
                .arg(made)),
            "gif" => run(ffmpeg()
                .args(["-vf", "fps=15,scale=480:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse", "-loop", "0"])
                .arg(made)),
            "mp3" => run(ffmpeg().args(["-vn", "-c:a", "libmp3lame", "-q:a", "2"]).arg(made)),
            "opus" => run(ffmpeg().args(["-vn", "-c:a", "libopus", "-b:a", "160k"]).arg(made)),
            "m4a" => run(ffmpeg().args(["-vn", "-c:a", "aac", "-b:a", "256k"]).arg(made)),
            _ => run(ffmpeg().arg("-vn").arg(made)),
        };
    }
    // Documents: LibreOffice writes into a folder, named after the original.
    run(Command::new("soffice")
        .args(["--headless", "--convert-to", &target, "--outdir"])
        .arg(scratch)
        .arg(from))?;
    let stem = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    std::fs::rename(scratch.join(format!("{stem}.{target}")), made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_file_becomes() {
        let png: Vec<&str> = targets("cat.PNG").iter().map(|target| target.extension).collect();
        assert!(png.contains(&"webp") && png.contains(&"svg") && !png.contains(&"png"));
        assert!(!targets("photo.jpeg").iter().any(|target| target.extension == "jpg"));
        assert!(targets("clip.mov").iter().any(|target| target.extension == "mp4"));
        assert!(targets("report.docx").iter().any(|target| target.extension == "pdf"));
        assert!(targets("notes.unknown").is_empty());
    }

    /// Converts a real file: `CONVERT_FILE=… CONVERT_TO=webp cargo test -p wayplorer convert
    /// -- --ignored --nocapture`. The result goes in a temporary folder.
    #[test]
    #[ignore]
    fn a_real_file_converts() {
        let Some(file) = std::env::var_os("CONVERT_FILE") else { return };
        let extension = std::env::var("CONVERT_TO").unwrap_or_else(|_| "png".into());
        let folder = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let made = convert(Path::new(&file), &extension, Some(folder.path())).unwrap();
        eprintln!("{} in {:?}, {} bytes", made.display(), started.elapsed(), std::fs::metadata(&made).unwrap().len());
    }
}
