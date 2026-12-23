//! What a file is, by its name, and the icon that shows it: a page with the type's own glyph
//! in the type's color, and, on big icons, the extension written under it, as Finder does.

use crate::icons;
use std::ffi::OsStr;
use waykit::{AnyElement, IntoElement, Rgba, div, prelude::*, px, rgb, svg};

/// What kind of file, for its icon and color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Text,
    Pdf,
    Diff,
    Document,
    Spreadsheet,
    Presentation,
    Font,
    Executable,
    DiskImage,
    Other,
}

impl FileKind {
    /// From the extension, as most file managers do; the content isn't read.
    pub fn of(name: &OsStr) -> FileKind {
        let name = name.to_string_lossy().to_lowercase();
        let extension = match name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => extension,
            _ => return FileKind::Other,
        };
        use FileKind::*;
        match extension {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "ico"
            | "heic" | "heif" | "avif" | "raw" | "cr2" | "nef" | "arw" | "dng" | "psd" | "xcf" => {
                Image
            }
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "flv" | "mpg" | "mpeg"
            | "3gp" => Video,
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "aiff" | "mid" => {
                Audio
            }
            "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "lz" | "lz4"
            | "cab" | "deb" | "rpm" | "pkg" => Archive,
            "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "py" | "js" | "ts" | "tsx" | "jsx"
            | "java" | "kt" | "go" | "rb" | "php" | "swift" | "cs" | "lua" | "zig" | "sh"
            | "bash" | "zsh" | "fish" | "html" | "css" | "scss" | "json" | "toml" | "yaml"
            | "yml" | "xml" | "sql" | "nix" | "wgsl" | "glsl" | "vue" | "svelte" | "dart" => Code,
            "txt" | "md" | "log" | "ini" | "cfg" | "conf" | "rst" | "nfo" => Text,
            "pdf" => Pdf,
            "diff" | "patch" => Diff,
            "doc" | "docx" | "odt" | "rtf" | "pages" | "epub" => Document,
            "xls" | "xlsx" | "ods" | "csv" | "numbers" => Spreadsheet,
            "ppt" | "pptx" | "odp" | "key" => Presentation,
            "ttf" | "otf" | "woff" | "woff2" => Font,
            "appimage" | "exe" | "bin" | "run" | "msi" | "apk" | "so" => Executable,
            "iso" | "img" | "dmg" | "qcow2" | "vdi" | "vmdk" => DiskImage,
            _ => Other,
        }
    }

    /// The glyph on the page, if the kind has one.
    fn glyph(self) -> Option<&'static [u8]> {
        use FileKind::*;
        Some(match self {
            Image => icons::KIND_IMAGE,
            Video => icons::KIND_VIDEO,
            Audio => icons::KIND_AUDIO,
            Archive => icons::KIND_ARCHIVE,
            Code => icons::KIND_CODE,
            Text | Pdf | Document => icons::KIND_TEXT,
            Diff => icons::KIND_DIFF,
            Spreadsheet => icons::KIND_SHEET,
            Presentation => icons::KIND_SLIDES,
            Font => icons::KIND_FONT,
            Executable => icons::COG,
            DiskImage => icons::KIND_DISC,
            Other => return None,
        })
    }

    /// The type's color, in Apple's system palette.
    fn color(self) -> Rgba {
        use FileKind::*;
        rgb(match self {
            Image => 0x30d158,
            Video => 0xbf5af2,
            Audio => 0xff375f,
            Archive => 0xff9f0a,
            Code => 0x64d2ff,
            Text => 0x98989d,
            Pdf => 0xff453a,
            Diff => 0xffd60a,
            Document => 0x0a84ff,
            Spreadsheet => 0x32d74b,
            Presentation => 0xff9f0a,
            Font => 0xac8e68,
            Executable => 0x98989d,
            DiskImage => 0x98989d,
            Other => 0x98989d,
        })
    }
}

/// The extension in capitals, short enough to fit on a page: "ZIP", "PNG", "DIFF".
fn extension_label(name: &OsStr) -> Option<String> {
    let name = name.to_string_lossy();
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty() && !extension.is_empty() && extension.chars().count() <= 5)
        .then(|| extension.to_uppercase())
}

/// A file's icon, `size` pixels square. `page` is the page's color, the text's made faint, and
/// `selected` is the glyph's color on the selection, so it reads there.
pub fn file_icon(
    name: &OsStr,
    size: f32,
    page: Rgba,
    selected: Option<Rgba>,
) -> AnyElement {
    let kind = FileKind::of(name);
    let color = selected.unwrap_or_else(|| {
        let mut color = kind.color();
        // Dark text means a light theme, where these colors are too bright.
        if page.red + page.green + page.blue < 1.5 {
            color.red *= 0.55;
            color.green *= 0.55;
            color.blue *= 0.55;
        }
        color
    });
    let labelled = size >= 44.;
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            svg()
                .data(icons::PAGE)
                .size_full()
                .text_color(page),
        )
        .when_some(kind.glyph(), |this, glyph| {
            let glyph_size = (size * if labelled { 0.38 } else { 0.5 }).round();
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(size * if labelled { 0.26 } else { 0.32 }))
                    .flex()
                    .justify_center()
                    .child(svg().data(glyph).size(px(glyph_size)).text_color(color)),
            )
        })
        .when_some(labelled.then(|| extension_label(name)).flatten(), |this, label| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(size * 0.12))
                    .flex()
                    .justify_center()
                    .text_size(px((size * 0.15).clamp(8., 22.)))
                    .font_weight(waykit::FontWeight::BOLD)
                    .text_color(color)
                    .child(label),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_extension() {
        let kind = |name: &str| FileKind::of(OsStr::new(name));
        assert_eq!(kind("Photo.JPG"), FileKind::Image);
        assert_eq!(kind("backup.tar.gz"), FileKind::Archive);
        assert_eq!(kind("fix.diff"), FileKind::Diff);
        assert_eq!(kind("main.rs"), FileKind::Code);
        assert_eq!(kind("movie.mkv"), FileKind::Video);
        assert_eq!(kind(".bashrc"), FileKind::Other);
        assert_eq!(kind("Makefile"), FileKind::Other);
    }

    #[test]
    fn extension_labels() {
        assert_eq!(extension_label(OsStr::new("a.zip")).as_deref(), Some("ZIP"));
        assert_eq!(extension_label(OsStr::new(".bashrc")), None);
        assert_eq!(extension_label(OsStr::new("a.verylongext")), None);
    }
}
