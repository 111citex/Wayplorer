//! Wayplorer: a file explorer and file picker for Wayland.

mod archive;
mod explorer;
mod file_icon;
mod fonts;
mod format;
mod history;
mod icons;
mod settings;

use std::path::PathBuf;
use waykit::{App, Bounds, Theme, WindowBounds, WindowOptions, application, prelude::*, px, size};

fn main() {
    // A folder given on the command line, else the home folder.
    let start = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .and_then(|path| std::path::absolute(path).ok())
        .or_else(std::env::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"));
    application().run(move |cx: &mut App| {
        // The Black theme, and the system's SF Pro for every text, menus included.
        Theme::black().apply(cx);
        cx.text_system()
            .set_default_family(Some(fonts::TEXT.into()));
        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("wayplorer".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| explorer::Explorer::new(start, window, cx)),
        )
        .expect("the window could not be opened");
    });
}
