//! Wayplorer on the session bus: one instance (a second `wayplorer` hands its folders to the
//! running one and quits), and `org.freedesktop.FileManager1`, which browsers and other apps
//! call for "Show in folder".

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

/// Wayplorer's own name on the bus, so another file manager is never taken for it.
const OWN_NAME: &str = "io.github.wayplorer.Wayplorer";
const OWN_PATH: &str = "/io/github/wayplorer/Wayplorer";

/// What the running instance is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Open these folders, each in a window of its own: a run with paths asked for them.
    Folders(Vec<PathBuf>),
    /// Open the folders these are in, with them selected, each in a window of its own.
    Items(Vec<PathBuf>),
    /// Show these in the window that's open, each in a new tab there, and bring it forward:
    /// what "Show in folder" asks. Items are shown selected in their folders. `token` lets
    /// the window come forward on Wayland.
    Show { paths: Vec<PathBuf>, select: bool, token: String },
    /// Bring the window that's open forward: a run with nothing asked, from the launcher.
    Focus { token: String },
    /// The properties of these, in windows of their own.
    Properties(Vec<PathBuf>),
}

/// Shows `path` in a Wayplorer window (selected, if it's a file): in the one open, as a new
/// tab there, when a Wayplorer is running, else in a Wayplorer started for it. For the file
/// picker, which runs apart from the explorer.
pub fn show_in_explorer(path: &Path) -> std::io::Result<()> {
    let running = zbus::blocking::Connection::session().ok().and_then(|bus| {
        let reply = bus
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &(OWN_NAME,),
            )
            .ok()?;
        let owned: bool = reply.body().deserialize().ok()?;
        owned.then_some(bus)
    });
    if let Some(bus) = running {
        let uri = format!("file://{}", path.display());
        let method = if path.is_dir() { "ShowFolders" } else { "ShowItems" };
        bus.call_method(
            Some(OWN_NAME),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            method,
            &(vec![uri], ""),
        )
        .map_err(std::io::Error::other)?;
        return Ok(());
    }
    std::process::Command::new(std::env::current_exe()?)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .spawn()?;
    Ok(())
}

/// The token the launcher gave this run for bringing a window forward, if any.
pub fn activation_token() -> String {
    std::env::var("XDG_ACTIVATION_TOKEN")
        .or_else(|_| std::env::var("DESKTOP_STARTUP_ID"))
        .unwrap_or_default()
}

/// A path from an argument or a URI: `file://` addresses decoded, relative paths made whole.
pub fn path_of(argument: &str) -> PathBuf {
    let path = match argument.strip_prefix("file://") {
        Some(rest) => PathBuf::from(std::ffi::OsString::from(
            <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(percent_decode(
                // `file://host/path`: only the path matters here.
                rest.find('/').map_or(rest, |at| &rest[at..]),
            )),
        )),
        None => PathBuf::from(argument),
    };
    std::path::absolute(&path).unwrap_or(path)
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(byte) = bytes
                .get(at + 1..at + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

fn to_strings(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

struct Own(mpsc::Sender<Request>);

#[zbus::interface(name = "io.github.wayplorer.Wayplorer")]
impl Own {
    /// Opens folders (`select` false) or shows items in theirs (`select` true), in windows of
    /// their own; with no paths, brings the open window forward. `token` is the run's
    /// activation token.
    fn open(&self, paths: Vec<String>, select: bool, token: String) {
        let paths: Vec<PathBuf> = paths.iter().map(|path| path_of(path)).collect();
        self.0
            .send(if paths.is_empty() {
                Request::Focus { token }
            } else if select {
                Request::Items(paths)
            } else {
                Request::Folders(paths)
            })
            .ok();
    }
}

struct FileManager(mpsc::Sender<Request>);

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, uris: Vec<String>, startup_id: &str) {
        let paths = uris.iter().map(|uri| path_of(uri)).collect();
        self.0
            .send(Request::Show { paths, select: false, token: startup_id.to_string() })
            .ok();
    }

    fn show_items(&self, uris: Vec<String>, startup_id: &str) {
        let paths = uris.iter().map(|uri| path_of(uri)).collect();
        self.0
            .send(Request::Show { paths, select: true, token: startup_id.to_string() })
            .ok();
    }

    fn show_item_properties(&self, uris: Vec<String>, _startup_id: &str) {
        self.0
            .send(Request::Properties(uris.iter().map(|uri| path_of(uri)).collect()))
            .ok();
    }
}

/// The bus connections, kept alive while the app runs.
pub struct Service {
    _own: zbus::blocking::Connection,
    _file_manager: Option<zbus::blocking::Connection>,
}

/// Takes Wayplorer's name on the bus, and `FileManager1` if nothing else has it. `Err` with
/// the requests handed on when another Wayplorer is running: this one should quit.
pub fn start(requests: mpsc::Sender<Request>) -> Result<Service, ()> {
    let own = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.name(OWN_NAME))
        .and_then(|builder| builder.serve_at(OWN_PATH, Own(requests.clone())))
        // FileManager1 on Wayplorer's own name too, so the picker reaches a running Wayplorer
        // even when another file manager holds the shared name.
        .and_then(|builder| builder.serve_at("/org/freedesktop/FileManager1", FileManager(requests.clone())))
        .and_then(|builder| builder.build());
    let own = match own {
        Ok(own) => own,
        Err(zbus::Error::NameTaken) => return Err(()),
        Err(error) => {
            // No bus at all: carry on without one.
            eprintln!("wayplorer: the session bus isn't there ({error}), so there's no single instance");
            return Ok(Service {
                _own: match zbus::blocking::Connection::session() {
                    Ok(connection) => connection,
                    Err(_) => return Err(()),
                },
                _file_manager: None,
            });
        }
    };
    let file_manager = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.name("org.freedesktop.FileManager1"))
        .and_then(|builder| builder.serve_at("/org/freedesktop/FileManager1", FileManager(requests)))
        .and_then(|builder| builder.build())
        .ok();
    Ok(Service {
        _own: own,
        _file_manager: file_manager,
    })
}

/// Hands `request` to the Wayplorer already running.
pub fn forward(request: &Request) -> zbus::Result<()> {
    let connection = zbus::blocking::Connection::session()?;
    let (paths, select) = match request {
        Request::Folders(paths) => (to_strings(paths), false),
        Request::Items(paths) | Request::Properties(paths) => (to_strings(paths), true),
        Request::Show { paths, select, .. } => (to_strings(paths), *select),
        Request::Focus { .. } => (Vec::new(), false),
    };
    let token = activation_token();
    connection.call_method(Some(OWN_NAME), OWN_PATH, Some(OWN_NAME), "Open", &(paths, select, token))?;
    Ok(())
}

/// Makes Wayplorer the user's file manager: its desktop entry for folders, the D-Bus service
/// that starts it for "Show in folder", and `inode/directory` set to it with `xdg-mime`.
pub fn make_default(executable: &Path) -> std::io::Result<()> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
        .ok_or_else(|| std::io::Error::other("no home folder"))?;
    let exe = executable.to_string_lossy();
    let applications = data.join("applications");
    std::fs::create_dir_all(&applications)?;
    std::fs::write(
        applications.join("wayplorer.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Files\nGenericName=File Manager\n\
             Comment=Wayplorer: browse your files\n\
             Keywords=Wayplorer;explorer;folders;\n\
             Exec={exe} %U\nIcon=system-file-manager\n\
             Terminal=false\nCategories=System;FileTools;FileManager;\n\
             MimeType=inode/directory;\nStartupWMClass=wayplorer\n"
        ),
    )?;
    let services = data.join("dbus-1/services");
    std::fs::create_dir_all(&services)?;
    std::fs::write(
        services.join("org.freedesktop.FileManager1.service"),
        format!("[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec={exe} --service\n"),
    )?;
    std::process::Command::new("xdg-mime")
        .args(["default", "wayplorer.desktop", "inode/directory"])
        .status()?;
    reload_services()
}

/// Has the session bus read its service files again, so names just written there can start
/// Wayplorer: until then, asking for them fails with "the name is not activatable".
pub fn reload_services() -> std::io::Result<()> {
    zbus::blocking::Connection::session()
        .and_then(|bus| {
            bus.call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "ReloadConfig",
                &(),
            )
        })
        .map(drop)
        .map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_from_arguments_and_uris() {
        assert_eq!(path_of("file:///home/me/My%20Files"), Path::new("/home/me/My Files"));
        assert_eq!(path_of("file://localhost/etc"), Path::new("/etc"));
        assert_eq!(path_of("/usr/lib"), Path::new("/usr/lib"));
        assert!(path_of("relative").is_absolute());
    }
}
