//! Wayplorer: a file explorer and file picker for Wayland.

mod archive;
mod convert;
mod dbus;
mod explorer;
mod file_icon;
mod fonts;
mod format;
mod history;
mod icons;
mod media;
mod portal;
mod properties;
mod settings;
mod udisks;

use dbus::Request;
use std::{path::PathBuf, sync::mpsc, time::Duration};
use waykit::{
    App, Bounds, QuitMode, Theme, WindowBounds, WindowHandle, WindowOptions, application, prelude::*, px,
    size,
};

fn main() {
    keep_crashes();
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    // Started by D-Bus for "Show in folder": no window until it's asked for one.
    let service = arguments.iter().any(|argument| argument == "--service");
    let make_default = arguments.iter().any(|argument| argument == "--make-default");
    // Started by D-Bus as the portal's file picker.
    if arguments.iter().any(|argument| argument == "--portal") {
        return run_portal();
    }
    // --properties PATH: a Properties window, as other apps' "Show properties" opens.
    let properties = arguments.iter().any(|argument| argument == "--properties");
    arguments.retain(|argument| !argument.starts_with("--"));
    if make_default {
        let executable = std::env::current_exe().expect("where this program is");
        match dbus::make_default(&executable) {
            Ok(()) => println!("Wayplorer is now the default file manager."),
            Err(error) => eprintln!("Couldn't make Wayplorer the default: {error}"),
        }
        return;
    }

    // Folders open; files open their folder with them selected. Nothing: the home folder.
    let paths: Vec<PathBuf> = arguments.iter().map(|argument| dbus::path_of(argument)).collect();
    let (folders, items): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|path| path.is_dir() || !path.exists());
    let mut first: Vec<Request> = Vec::new();
    if properties {
        first.push(Request::Properties(
            arguments.iter().map(|argument| dbus::path_of(argument)).collect(),
        ));
        arguments.clear();
    }
    if !folders.is_empty() {
        first.push(Request::Folders(folders));
    }
    if !items.is_empty() {
        first.push(Request::Items(items));
    }
    let asked_for_paths = !first.is_empty();
    if first.is_empty() && !service {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        first.push(Request::Folders(vec![home]));
    }

    let (requests, asked) = mpsc::channel();
    let Ok(bus) = dbus::start(requests) else {
        // Another Wayplorer is running. Asked for nothing (the launcher, "Files"), its window
        // comes forward; asked for paths, it opens them in new windows.
        if !asked_for_paths {
            first = vec![Request::Focus { token: String::new() }];
        }
        for request in &first {
            if let Err(error) = dbus::forward(request) {
                eprintln!("wayplorer: couldn't reach the running Wayplorer: {error}");
            }
        }
        return;
    };

    application()
        .with_quit_mode(if service {
            QuitMode::Explicit
        } else {
            QuitMode::LastWindowClosed
        })
        .run(move |cx: &mut App| {
            // The Black theme unless the user chose another for all apps, and the system's SF Pro for every text, menus included.
            Theme::follow_settings(Theme::black(), cx);
            cx.text_system()
                .set_default_family(Some(fonts::TEXT.into()));
            for request in first {
                handle(request, cx);
            }
            // Requests from D-Bus: "Show in folder", and other `wayplorer` runs.
            cx.spawn(async move |cx| {
                let _bus = bus;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    let waiting: Vec<Request> = asked.try_iter().collect();
                    if !waiting.is_empty() {
                        cx.update(|cx| {
                            for request in waiting {
                                handle(request, cx);
                            }
                        });
                    }
                }
            })
            .detach();
        });
}

/// Opens a window for each folder asked for, or each item's folder with the item selected.
fn handle(request: Request, cx: &mut App) {
    match request {
        Request::Folders(folders) => {
            for folder in folders {
                open_window(folder, None, cx);
            }
        }
        Request::Items(items) => {
            for item in items {
                let folder = item
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/"));
                open_window(folder, item.file_name().map(ToOwned::to_owned), cx);
            }
        }
        Request::Show { paths, select, token } => {
            let Some(open) = open_explorer(cx) else {
                return handle(if select { Request::Items(paths) } else { Request::Folders(paths) }, cx);
            };
            open.update(cx, |explorer, window, cx| {
                for path in paths {
                    let (folder, item) = if select {
                        (
                            path.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")),
                            path.file_name().map(ToOwned::to_owned),
                        )
                    } else {
                        (path, None)
                    };
                    explorer.show_in_tab(folder, item, window, cx);
                }
                if !window.activate_with_token(&token) {
                    window.activate();
                }
            })
            .ok();
        }
        Request::Focus { token } => match open_explorer(cx) {
            Some(open) => {
                open.update(cx, |_, window, _| {
                    if !window.activate_with_token(&token) {
                        window.activate();
                    }
                })
                .ok();
            }
            None => {
                let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                open_window(home, None, cx);
            }
        },
        Request::Properties(paths) => {
            for path in paths {
                properties::open(properties::Of::Item(path), settings::Settings::load().zoom, cx);
            }
        }
    }
}

/// The explorer window last used, if one is open.
fn open_explorer(cx: &mut App) -> Option<WindowHandle<explorer::Explorer>> {
    cx.active_window()
        .and_then(|window| window.downcast::<explorer::Explorer>())
        .or_else(|| cx.windows().into_iter().find_map(|window| window.downcast::<explorer::Explorer>()))
}

fn open_window(folder: PathBuf, select: Option<std::ffi::OsString>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("wayplorer".into()),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| explorer::Explorer::new_selecting(folder, select, window, cx))
        },
    )
    .ok();
}

/// The file picker for the portal: no window until an app asks, then one per request.
fn run_portal() {
    let (bus, asked) = match portal::start() {
        Ok(started) => started,
        Err(error) => {
            eprintln!("wayplorer: couldn't become the file picker: {error}");
            return;
        }
    };
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            Theme::follow_settings(Theme::black(), cx);
            cx.text_system()
                .set_default_family(Some(fonts::TEXT.into()));
            cx.spawn(async move |cx| {
                let _bus = bus;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    let waiting: Vec<portal::Pick> = asked.try_iter().collect();
                    for pick in waiting {
                        cx.update(|cx| open_picker(pick, cx));
                    }
                }
            })
            .detach();
        });
}

fn open_picker(pick: portal::Pick, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(980.), px(640.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // Its own app id, so window rules can float it as a dialog.
            app_id: Some("wayplorer-picker".into()),
            ..Default::default()
        },
        move |window, cx| {
            // Over the asking app's window, as its dialog, where the compositor can.
            window.set_foreign_parent(&pick.parent);
            cx.new(|cx| explorer::Explorer::new_picker(pick, window, cx))
        },
    )
    .ok();
}

/// Writes every crash, with where it happened, to `~/.cache/wayplorer/crash.log` (as well as
/// the terminal): started from a launcher, there's no terminal to read it in.
fn keep_crashes() {
    let file = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cache")))
        .map(|cache| cache.join("wayplorer/crash.log"));
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        eprintln!("{info}\n{backtrace}");
        if let Some(file) = &file {
            use std::io::Write as _;
            std::fs::create_dir_all(file.parent().unwrap_or(file)).ok();
            if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
                writeln!(log, "{}  {info}\n{backtrace}\n", jiff::Zoned::now()).ok();
            }
        }
    }));
}
