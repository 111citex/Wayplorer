//! The file picker, as an xdg-desktop-portal backend: `org.freedesktop.impl.portal.FileChooser`,
//! so every app that asks the portal for "Open" or "Save" gets Wayplorer's window.

use futures::channel::oneshot;
use std::{collections::HashMap, path::PathBuf, sync::mpsc};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

/// The portal backend's name on the bus, which a `.portal` file points at.
pub const NAME: &str = "org.freedesktop.impl.portal.desktop.wayplorer";

/// What the picker is for.
#[derive(Clone, Debug, PartialEq)]
pub enum PickKind {
    /// Pick one file, or several, or folders.
    Open { multiple: bool, folders: bool },
    /// Name a file to save, starting from this name.
    Save { name: String },
    /// Pick a folder to save these files in.
    SaveFiles { names: Vec<String> },
}

/// One of the app's file type filters: its name, and its patterns (0: a glob, 1: a MIME type).
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<(u32, String)>,
}

impl Filter {
    /// Whether a file called `name` passes it.
    pub fn allows(&self, name: &str) -> bool {
        self.patterns.iter().any(|(kind, pattern)| match kind {
            0 => wayplorer_mime::glob_matches(pattern, name),
            _ => wayplorer_mime::mime_matches(pattern, name),
        })
    }
}

/// The answer: 0 picked, 1 cancelled, 2 something else; and the results.
pub type Answer = (u32, HashMap<String, OwnedValue>);

/// A request for a picker window.
pub struct Pick {
    pub kind: PickKind,
    pub title: String,
    pub accept_label: Option<String>,
    pub filters: Vec<Filter>,
    pub current_filter: Option<usize>,
    pub folder: Option<PathBuf>,
    /// The asking app's window, as the portal names it (`wayland:…`), for the picker to sit
    /// over as its dialog.
    pub parent: String,
    reply: Option<oneshot::Sender<Answer>>,
}

impl Pick {
    /// Answers with what was picked, as `file://` addresses.
    pub fn picked(&mut self, paths: &[PathBuf], filter: Option<usize>) {
        let uris: Vec<String> = paths.iter().map(|path| uri(path)).collect();
        let mut results = HashMap::new();
        if let Ok(value) = OwnedValue::try_from(Value::from(uris)) {
            results.insert("uris".to_string(), value);
        }
        if let Some(filter) = filter.and_then(|at| self.filters.get(at)) {
            let current = (filter.name.clone(), filter.patterns.clone());
            if let Ok(value) = OwnedValue::try_from(Value::from(current)) {
                results.insert("current_filter".to_string(), value);
            }
        }
        if let Some(reply) = self.reply.take() {
            reply.send((0, results)).ok();
        }
    }

    pub fn cancel(&mut self) {
        if let Some(reply) = self.reply.take() {
            reply.send((1, HashMap::new())).ok();
        }
    }
}

impl Drop for Pick {
    /// A window closed without an answer is a cancel.
    fn drop(&mut self) {
        self.cancel();
    }
}

fn uri(path: &std::path::Path) -> String {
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

/// The options apps send, read into a request.
fn read_options(kind: PickKind, title: &str, options: &HashMap<String, OwnedValue>) -> (Pick, oneshot::Receiver<Answer>) {
    let string = |key: &str| {
        options
            .get(key)
            .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
    };
    let bytes_path = |key: &str| {
        options.get(key).and_then(|value| {
            let bytes = Vec::<u8>::try_from(value.try_clone().ok()?).ok()?;
            // A NUL-terminated byte string.
            let bytes: Vec<u8> = bytes.into_iter().take_while(|byte| *byte != 0).collect();
            (!bytes.is_empty()).then(|| {
                PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(bytes))
            })
        })
    };
    let filters: Vec<Filter> = options
        .get("filters")
        .and_then(|value| Vec::<(String, Vec<(u32, String)>)>::try_from(value.try_clone().ok()?).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|(name, patterns)| Filter { name, patterns })
        .collect();
    let current_filter = options
        .get("current_filter")
        .and_then(|value| <(String, Vec<(u32, String)>)>::try_from(value.try_clone().ok()?).ok())
        .and_then(|(name, _)| filters.iter().position(|filter| filter.name == name))
        .or((!filters.is_empty()).then_some(0));
    let mut folder = bytes_path("current_folder");
    let mut kind = kind;
    if let PickKind::Save { name } = &mut kind {
        if let Some(chosen) = string("current_name") {
            *name = chosen;
        }
        // Saving over a file: start in its folder, with its name.
        if let Some(file) = bytes_path("current_file") {
            if let Some(file_name) = file.file_name() {
                *name = file_name.to_string_lossy().into_owned();
            }
            folder = file.parent().map(PathBuf::from).or(folder);
        }
    }
    let (reply, answer) = oneshot::channel();
    (
        Pick {
            kind,
            title: title.to_string(),
            accept_label: string("accept_label"),
            filters,
            current_filter,
            folder,
            parent: String::new(),
            reply: Some(reply),
        },
        answer,
    )
}

struct Chooser(mpsc::Sender<Pick>);

impl Chooser {
    async fn ask(
        &self,
        kind: PickKind,
        title: &str,
        parent: &str,
        options: HashMap<String, OwnedValue>,
    ) -> Answer {
        let (mut pick, answer) = read_options(kind, title, &options);
        pick.parent = parent.to_string();
        if self.0.send(pick).is_err() {
            return (2, HashMap::new());
        }
        answer.await.unwrap_or((1, HashMap::new()))
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Chooser {
    async fn open_file(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> Answer {
        let flag = |key: &str| {
            options
                .get(key)
                .and_then(|value| bool::try_from(value).ok())
                .unwrap_or(false)
        };
        let kind = PickKind::Open {
            multiple: flag("multiple"),
            folders: flag("directory"),
        };
        self.ask(kind, title, parent_window, options).await
    }

    async fn save_file(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> Answer {
        self.ask(PickKind::Save { name: String::new() }, title, parent_window, options).await
    }

    async fn save_files(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
    ) -> Answer {
        let names = options
            .get("files")
            .and_then(|value| Vec::<Vec<u8>>::try_from(value.try_clone().ok()?).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|bytes| {
                String::from_utf8_lossy(&bytes)
                    .trim_end_matches('\0')
                    .to_string()
            })
            .collect();
        self.ask(PickKind::SaveFiles { names }, title, parent_window, options).await
    }
}

/// Takes the backend's name on the bus. Requests come out of the returned channel.
pub fn start() -> zbus::Result<(zbus::blocking::Connection, mpsc::Receiver<Pick>)> {
    let (picks, asked) = mpsc::channel();
    let connection = zbus::blocking::connection::Builder::session()?
        .name(NAME)?
        .serve_at("/org/freedesktop/portal/desktop", Chooser(picks))?
        .build()?;
    Ok((connection, asked))
}

/// Makes Wayplorer the portal's file picker for this user: the D-Bus service that starts it,
/// its `.portal` file, and `FileChooser=wayplorer` in the Hyprland portals config (other lines
/// kept). Restarting xdg-desktop-portal makes it take effect.
pub fn make_default(executable: &std::path::Path) -> std::io::Result<()> {
    let home = std::env::home_dir().ok_or_else(|| std::io::Error::other("no home folder"))?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let services = data.join("dbus-1/services");
    std::fs::create_dir_all(&services)?;
    std::fs::write(
        services.join(format!("{NAME}.service")),
        format!("[D-BUS Service]\nName={NAME}\nExec={} --portal\n", executable.display()),
    )?;
    let portals = data.join("xdg-desktop-portal/portals");
    std::fs::create_dir_all(&portals)?;
    std::fs::write(
        portals.join("wayplorer.portal"),
        format!("[portal]\nDBusName={NAME}\nInterfaces=org.freedesktop.impl.portal.FileChooser;\n"),
    )?;
    let folder = config.join("xdg-desktop-portal");
    std::fs::create_dir_all(&folder)?;
    let file = folder.join("hyprland-portals.conf");
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    std::fs::write(&file, with_file_chooser(&old))?;
    crate::dbus::reload_services()?;
    std::process::Command::new("systemctl")
        .args(["--user", "restart", "xdg-desktop-portal"])
        .status()
        .ok();
    Ok(())
}

/// `text` with `org.freedesktop.impl.portal.FileChooser=wayplorer` under `[preferred]`.
fn with_file_chooser(text: &str) -> String {
    const LINE: &str = "org.freedesktop.impl.portal.FileChooser=wayplorer";
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("org.freedesktop.impl.portal.FileChooser="))
        .map(str::to_string)
        .collect();
    match lines.iter().position(|line| line.trim() == "[preferred]") {
        Some(at) => lines.insert(at + 1, LINE.into()),
        None => {
            lines.push("[preferred]".into());
            lines.push("default=hyprland;gtk".into());
            lines.push(LINE.into());
        }
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_match_by_glob_and_type() {
        let images = Filter {
            name: "Images".into(),
            patterns: vec![(0, "*.png".into()), (1, "image/jpeg".into())],
        };
        assert!(images.allows("a.PNG"));
        assert!(images.allows("b.jpg"));
        assert!(!images.allows("c.txt"));
    }

    #[test]
    fn options_are_read() {
        let mut options = HashMap::new();
        let filters = vec![
            ("Text".to_string(), vec![(0u32, "*.txt".to_string())]),
            ("Images".to_string(), vec![(1u32, "image/*".to_string())]),
        ];
        options.insert("filters".into(), OwnedValue::try_from(Value::from(filters)).unwrap());
        options.insert(
            "current_filter".into(),
            OwnedValue::try_from(Value::from(("Images".to_string(), vec![(1u32, "image/*".to_string())]))).unwrap(),
        );
        options.insert("current_name".into(), OwnedValue::try_from(Value::from("draft.txt")).unwrap());
        options.insert(
            "current_folder".into(),
            OwnedValue::try_from(Value::from(b"/tmp\0".to_vec())).unwrap(),
        );
        let (pick, _) = read_options(PickKind::Save { name: String::new() }, "Save", &options);
        assert_eq!(pick.filters.len(), 2);
        assert_eq!(pick.current_filter, Some(1));
        assert_eq!(pick.kind, PickKind::Save { name: "draft.txt".into() });
        assert_eq!(pick.folder.as_deref(), Some(std::path::Path::new("/tmp")));
    }

    #[test]
    fn the_portals_config_gets_its_line() {
        let old = "[preferred]\ndefault=hyprland;gtk\norg.freedesktop.impl.portal.FileChooser=hyprland\norg.freedesktop.impl.portal.Screenshot=hyprland\n";
        let new = with_file_chooser(old);
        assert!(new.contains("FileChooser=wayplorer"));
        assert!(!new.contains("FileChooser=hyprland"));
        assert!(new.contains("Screenshot=hyprland"));
        assert!(with_file_chooser("").contains("[preferred]"));
    }

    #[test]
    fn picking_answers_with_uris() {
        let (mut pick, mut answer) = read_options(
            PickKind::Open { multiple: false, folders: false },
            "Open",
            &HashMap::new(),
        );
        pick.picked(&[PathBuf::from("/a b/c.txt")], None);
        let (code, results) = answer.try_recv().unwrap().unwrap();
        assert_eq!(code, 0);
        let uris = Vec::<String>::try_from(results["uris"].try_clone().unwrap()).unwrap();
        assert_eq!(uris, ["file:///a%20b/c.txt"]);
    }
}
