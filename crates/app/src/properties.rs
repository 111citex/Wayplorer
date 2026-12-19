//! Properties, in a window of their own (so they can sit beside the explorer or go to another
//! workspace): a file's, a folder's (what it holds, counted as it goes), or a drive's.

use std::{
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, SystemTime},
};

use waykit::{
    ActiveTheme as _, App, Bounds, Context, FocusHandle, IntoElement, KeyDownEvent, Render,
    SharedString, Task, Window, WindowBounds, WindowOptions, div, prelude::*, px, size, svg,
};
use wayplorer_fs::{Measure, display_name};

use crate::{file_icon::file_icon, fonts, format, icons};

/// What the properties are of.
#[derive(Clone)]
pub enum Of {
    /// A file or a folder.
    Item(PathBuf),
    /// The drive a folder is on.
    Disk(PathBuf),
}

/// Opens a properties window for `of`.
pub fn open(of: Of, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(400.), px(540.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("wayplorer-properties".into()),
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| Properties::new(of, window, cx)),
    )
    .ok();
}

struct Properties {
    of: Of,
    focus: FocusHandle,
    /// A folder's contents, counted as it goes, and how to stop counting.
    measure: Option<(Arc<Measure>, Arc<AtomicBool>, Arc<AtomicBool>)>,
    /// A drive's: it, and its space once known.
    disk: Option<(wayplorer_fs::Drive, Option<wayplorer_fs::Space>)>,
    _work: Task<()>,
}

impl Drop for Properties {
    fn drop(&mut self) {
        if let Some((_, stop, _)) = &self.measure {
            stop.store(true, Relaxed);
        }
    }
}

impl Properties {
    fn new(of: Of, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self { of: of.clone(), focus, measure: None, disk: None, _work: Task::ready(()) };
        match of {
            Of::Item(path) if path.is_dir() => {
                let (counted, stop, done) =
                    (Arc::new(Measure::default()), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
                {
                    let (counted, stop, done) = (counted.clone(), stop.clone(), done.clone());
                    std::thread::spawn(move || {
                        wayplorer_fs::measure(&path, &counted, &stop);
                        done.store(true, Relaxed);
                    });
                }
                let finished = done.clone();
                this.measure = Some((counted, stop, done));
                // The counts show as they climb.
                this._work = cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(150)).await;
                        let going = this.update(cx, |_, cx| cx.notify()).is_ok();
                        if !going || finished.load(Relaxed) {
                            this.update(cx, |_, cx| cx.notify()).ok();
                            break;
                        }
                    }
                });
            }
            Of::Disk(folder) => {
                let drive = drive_of(&folder);
                let mount = drive.path.clone();
                this.disk = Some((drive, None));
                this._work = cx.spawn(async move |this, cx| {
                    let space = cx
                        .background_executor()
                        .spawn(async move { wayplorer_fs::space(&mount).ok() })
                        .await;
                    this.update(cx, |this, cx| {
                        if let Some((_, known)) = &mut this.disk {
                            *known = space;
                        }
                        cx.notify();
                    })
                    .ok();
                });
            }
            Of::Item(_) => {}
        }
        this
    }
}

/// The drive `folder` is on: the mounted one whose folder holds it most closely.
fn drive_of(folder: &Path) -> wayplorer_fs::Drive {
    wayplorer_fs::drives()
        .unwrap_or_default()
        .into_iter()
        .filter(|drive| folder.starts_with(&drive.path))
        .max_by_key(|drive| drive.path.as_os_str().len())
        .unwrap_or(wayplorer_fs::Drive {
            name: "File System".into(),
            path: PathBuf::from("/"),
            fs_type: String::new(),
            network: false,
        })
}

/// `n` with a comma every three digits.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// "1.2 MB (1,234,567 bytes)", or just the bytes when small.
fn exact_size(bytes: u64) -> String {
    if bytes < 1024 {
        format::size(bytes)
    } else {
        format!("{} ({} bytes)", format::size(bytes), grouped(bytes))
    }
}

/// `rwxr-xr-x (755)`.
fn permissions(mode: u32) -> String {
    let mut text = String::new();
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 7;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    format!("{text} ({:o})", mode & 0o777)
}

/// The name of user `uid`, from `/etc/passwd`, else the number.
fn user_name(uid: u32) -> String {
    std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|users| {
            users.lines().find_map(|line| {
                let mut fields = line.split(':');
                let name = fields.next()?;
                let id: u32 = fields.nth(1)?.parse().ok()?;
                (id == uid).then(|| name.to_string())
            })
        })
        .unwrap_or_else(|| uid.to_string())
}

impl Render for Properties {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        waykit::theme_window(window, cx);
        let theme = cx.theme();
        let (secondary, accent, separator) = (theme.secondary_label, theme.accent, theme.separator);
        let mut page = theme.label;
        page.alpha = 0.2;
        let row = |name: &'static str, value: String| {
            div()
                .flex()
                .justify_between()
                .gap_4()
                .py_1()
                .child(div().flex_none().text_color(secondary).child(name))
                .child(div().min_w_0().text_right().text_selectable(true).child(value))
        };
        let line = || div().h(px(1.)).my_2().bg(separator);
        let (icon, title, subtitle, rows): (waykit::AnyElement, String, String, Vec<waykit::Div>) =
            match &self.of {
                Of::Disk(_) => {
                    let (drive, space) = self.disk.clone().unwrap_or((drive_of(Path::new("/")), None));
                    window.set_window_title(&format!("{} Properties", drive.name));
                    let mut rows = vec![
                        row("Mounted at", drive.path.to_string_lossy().into_owned()),
                        row("File system", if drive.fs_type.is_empty() { "—".into() } else { drive.fs_type.clone() }),
                    ];
                    let bar = space.map(|space| {
                        let used = space.total.saturating_sub(space.free);
                        rows.push(row("Capacity", exact_size(space.total)));
                        rows.push(row("Used", exact_size(used)));
                        rows.push(row("Free", exact_size(space.free)));
                        used as f32 / space.total.max(1) as f32
                    });
                    if let Some(used) = bar {
                        rows.push(
                            div().pt_2().child(
                                div()
                                    .h(px(8.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(theme.control)
                                    .child(div().h_full().w(waykit::relative(used)).rounded_full().bg(accent)),
                            ),
                        );
                    }
                    (
                        svg().data(icons::PLACE_DRIVE).size(px(56.)).text_color(accent).into_any_element(),
                        drive.name.clone(),
                        if drive.network { "Network drive".into() } else { "Drive".into() },
                        rows,
                    )
                }
                Of::Item(path) => {
                    let name = display_name(path).into_owned();
                    window.set_window_title(&format!("{name} Properties"));
                    let meta = std::fs::symlink_metadata(path).ok();
                    let followed = std::fs::metadata(path).ok();
                    let folder = followed.as_ref().is_some_and(|meta| meta.is_dir());
                    let link = meta.as_ref().is_some_and(|meta| meta.file_type().is_symlink());
                    let mut rows = Vec::new();
                    if folder {
                        if let Some((counted, _, done)) = &self.measure {
                            let (files, folders, bytes) = (
                                counted.files.load(Relaxed),
                                counted.folders.load(Relaxed),
                                counted.bytes.load(Relaxed),
                            );
                            let more = if done.load(Relaxed) { "" } else { "…" };
                            rows.push(row(
                                "Contains",
                                format!("{} files, {} folders{more}", grouped(files), grouped(folders)),
                            ));
                            rows.push(row("Size", format!("{}{more}", exact_size(bytes))));
                        }
                    } else if let Some(meta) = &followed {
                        rows.push(row("Size", exact_size(meta.len())));
                    }
                    rows.push(row(
                        "Where",
                        path.parent().map(|parent| parent.to_string_lossy().into_owned()).unwrap_or_default(),
                    ));
                    if link && let Ok(to) = std::fs::read_link(path) {
                        rows.push(row("Links to", to.to_string_lossy().into_owned()));
                    }
                    if let Some(meta) = &followed {
                        let when = |time: std::io::Result<SystemTime>| time.ok().map(format::date);
                        if let Some(created) = when(meta.created()) {
                            rows.push(row("Created", created));
                        }
                        if let Some(modified) = when(meta.modified()) {
                            rows.push(row("Modified", modified));
                        }
                        if let Some(opened) = when(meta.accessed()) {
                            rows.push(row("Opened", opened));
                        }
                    }
                    if !folder {
                        if let Some(mime) = wayplorer_mime::mime_of(&name) {
                            rows.push(row("Type", mime.to_string()));
                        }
                        if let Some(app) = wayplorer_mime::apps_for(&name).into_iter().next() {
                            rows.push(row("Opens with", app.name));
                        }
                    }
                    if let Some(meta) = &meta {
                        rows.push(row("Permissions", permissions(meta.permissions().mode())));
                        rows.push(row("Owner", user_name(meta.uid())));
                    }
                    let icon = if folder {
                        svg().data(icons::FOLDER).size(px(64.)).text_color(accent).into_any_element()
                    } else {
                        file_icon(std::ffi::OsStr::new(&name), 64., page, None)
                    };
                    let subtitle = if folder {
                        "Folder".to_string()
                    } else if link {
                        "Link".to_string()
                    } else {
                        followed.as_ref().map_or("File".into(), |meta| format::size(meta.len()))
                    };
                    (icon, name, subtitle, rows)
                }
            };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, _| {
                if event.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .p_5()
            .bg(theme.window)
            .text_color(theme.label)
            .text_size(px(13.))
            .font(fonts::ui())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(div().flex_none().size(px(64.)).flex().items_center().justify_center().child(icon))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(waykit::FontWeight::SEMIBOLD)
                                    .text_selectable(true)
                                    .child(SharedString::from(title)),
                            )
                            .child(div().text_color(secondary).child(subtitle)),
                    ),
            )
            .child(line())
            .child(div().flex().flex_col().children(rows))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_read_well() {
        assert_eq!(super::grouped(1234567), "1,234,567");
        assert_eq!(super::grouped(999), "999");
        assert_eq!(super::permissions(0o100755), "rwxr-xr-x (755)");
        assert_eq!(super::exact_size(10), "10 bytes");
    }
}
