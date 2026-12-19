//! PDF pages as pictures, for the preview, with `hayro`: a PDF renderer in pure Rust, so a
//! crafted file can't reach C code. Pages are kept as PNGs in the session's runtime folder,
//! named after the file and when it changed, so showing the same PDF again is instant.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::UNIX_EPOCH,
};

use hayro::{
    PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings,
    hayro_syntax::Pdf, render, vello_cpu::color::palette::css::WHITE,
};

/// A page drawn: its picture, and its width over its height.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfPage {
    pub file: PathBuf,
    pub ratio: f32,
}

/// The most pages a preview shows.
pub const MOST_PAGES: usize = 50;

/// Where a PDF's pages are kept, at `width` pixels wide.
fn folder_for(path: &Path, width: u32) -> PathBuf {
    let changed = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    let key = crate::md5_hex(&format!("{}\n{changed}\n{width}", path.display()));
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("wayplorer/pdf")
        .join(key)
}

/// Draws the PDF's pages `width` pixels wide, on white, one after another (up to
/// `MOST_PAGES`), each going to `pages` as soon as it's drawn. Returns how many pages the PDF
/// has. Setting `stop` stops it between pages.
pub fn render_pages(
    path: &Path,
    width: u32,
    stop: &AtomicBool,
    pages: &Mutex<Vec<PdfPage>>,
) -> io::Result<usize> {
    let data = std::fs::read(path)?;
    let pdf = Pdf::new(data).map_err(|error| io::Error::other(format!("{error:?}")))?;
    let folder = folder_for(path, width);
    std::fs::create_dir_all(&folder)?;
    let all = pdf.pages();
    let count = all.len();
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    let settings = RenderSettings::default();
    for (at, page) in all.iter().take(MOST_PAGES).enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let file = folder.join(format!("{at}.png"));
        let (page_width, page_height) = page.render_dimensions();
        if !file.exists() {
            let scale = width as f32 / page_width.max(1.);
            let pixmap = render(
                page,
                &cache,
                &interpreter,
                &settings,
                &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
            );
            let png = pixmap.into_png().map_err(io::Error::other)?;
            // Written whole under another name first, so a half-written page never shows.
            let part = folder.join(format!("{at}.png.part"));
            std::fs::write(&part, png)?;
            std::fs::rename(&part, &file)?;
        }
        pages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PdfPage { file, ratio: page_width.max(1.) / page_height.max(1.) });
    }
    Ok(count)
}

/// How fast pages are drawn: `WAYPLORER_PDF=file.pdf cargo test -p wayplorer-thumbs pdf --
/// --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn measure_pdf_pages() {
    let Some(path) = std::env::var_os("WAYPLORER_PDF") else { return };
    let pages = Mutex::new(Vec::new());
    let start = std::time::Instant::now();
    let count = render_pages(Path::new(&path), 900, &AtomicBool::new(false), &pages).unwrap();
    let pages = pages.into_inner().unwrap();
    println!("{} of {count} pages in {:?}, first at {}", pages.len(), start.elapsed(), pages[0].file.display());
}
