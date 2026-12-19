//! What a picture or a video is, for the status bar: `3440 × 1440`, or `1080p60 · AV1`. Read
//! with ffprobe, which knows every format (pictures included), off the window's thread.

use std::path::Path;

/// A short description of a picture's or video's size, frame rate and codec.
pub fn describe(path: &Path, video: bool) -> Option<String> {
    let output = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,codec_name,avg_frame_rate",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(str::trim)
    };
    let width: u32 = field("width")?.parse().ok()?;
    let height: u32 = field("height")?.parse().ok()?;
    if !video {
        return Some(format!("{width} × {height}"));
    }
    let rate = field("avg_frame_rate").and_then(|rate| {
        let (top, bottom) = rate.split_once('/')?;
        let (top, bottom): (f64, f64) = (top.parse().ok()?, bottom.parse().ok()?);
        (bottom > 0.).then(|| (top / bottom).round() as u32).filter(|fps| *fps > 0)
    });
    let codec = field("codec_name").map(codec_name).unwrap_or_default();
    // Named by its height, as videos are; a portrait video by its width.
    let lines = width.min(height);
    let mut text = format!("{lines}p");
    if let Some(rate) = rate {
        text.push_str(&rate.to_string());
    }
    if !codec.is_empty() {
        text.push_str(&format!(" · {codec}"));
    }
    Some(text)
}

/// A codec's usual name: `AV1`, `HEVC`, `H.264`.
fn codec_name(codec: &str) -> String {
    match codec {
        "av1" => "AV1".into(),
        "hevc" | "h265" => "HEVC".into(),
        "h264" => "H.264".into(),
        "vp9" => "VP9".into(),
        "vp8" => "VP8".into(),
        "mpeg4" => "MPEG-4".into(),
        "mpeg2video" => "MPEG-2".into(),
        "prores" => "ProRes".into(),
        "dnxhd" => "DNxHD".into(),
        "theora" => "Theora".into(),
        "gif" => "GIF".into(),
        other => other.to_uppercase(),
    }
}

/// A file's name, for the icon views: a break allowed just before its extension, and none
/// inside the extension, so a name too long for a line breaks there and `.pdf` is never split.
pub fn wrappable(name: &str, folder: bool) -> String {
    let Some(dot) = name.rfind('.').filter(|dot| *dot > 0 && !folder) else {
        return name.to_string();
    };
    let (stem, extension) = name.split_at(dot);
    let mut text = String::with_capacity(name.len() + 8);
    text.push_str(stem);
    text.push('\u{200B}');
    let mut letters = extension.chars().peekable();
    while let Some(letter) = letters.next() {
        text.push(letter);
        if letters.peek().is_some() {
            // A word joiner: no break here.
            text.push('\u{2060}');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_break_before_their_extension() {
        assert_eq!(super::wrappable("a_b.pdf", false), "a_b\u{200B}.\u{2060}p\u{2060}d\u{2060}f");
        assert_eq!(super::wrappable("folder.d", true), "folder.d");
        assert_eq!(super::wrappable(".bashrc", false), ".bashrc");
    }

    #[test]
    fn codecs_read_well() {
        assert_eq!(super::codec_name("hevc"), "HEVC");
        assert_eq!(super::codec_name("h264"), "H.264");
    }
}
