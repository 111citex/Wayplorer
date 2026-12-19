//! Things done to files and folders: a terminal in a folder, new folders, renaming, and the
//! Trash, the freedesktop one other file managers share.

use std::{
    ffi::{OsStr, OsString},
    io,
    os::unix::{ffi::OsStrExt as _, fs::MetadataExt as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Terminals tried when neither `xdg-terminal-exec` nor `$TERMINAL` is there.
const TERMINALS: &[&str] = &[
    "ghostty",
    "kitty",
    "foot",
    "alacritty",
    "wezterm",
    "konsole",
    "gnome-terminal",
    "xfce4-terminal",
    "xterm",
];

/// Opens the user's terminal in `folder`: `xdg-terminal-exec` if it's there, else
/// `$TERMINAL`, else the first terminal found. Every terminal starts its shell in the folder
/// it's started in, so nothing else needs saying.
pub fn open_terminal(folder: &Path, configured: Option<&str>) -> io::Result<()> {
    let mut tried: Vec<String> = Vec::new();
    if let Some(configured) = configured.filter(|command| !command.trim().is_empty()) {
        tried.push(configured.to_string());
    }
    tried.push("xdg-terminal-exec".into());
    if let Ok(terminal) = std::env::var("TERMINAL") {
        tried.push(terminal);
    }
    tried.extend(TERMINALS.iter().map(|terminal| terminal.to_string()));
    for command in tried {
        let mut parts = command.split_whitespace();
        let Some(program) = parts.next() else { continue };
        let spawned = Command::new(program)
            .args(parts)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = spawned {
            std::thread::spawn(move || {
                child.wait().ok();
            });
            return Ok(());
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "no terminal was found"))
}

/// `name` in `folder`, or `name 2`, `name 3`… the first that's free. The number goes before
/// the extension: `notes 2.txt`.
pub fn free_name(folder: &Path, name: &OsStr) -> OsString {
    if !folder.join(name).exists() {
        return name.to_owned();
    }
    let bytes = name.as_bytes();
    let (stem, extension) = match bytes.iter().rposition(|byte| *byte == b'.') {
        Some(dot) if dot > 0 => (&bytes[..dot], &bytes[dot..]),
        _ => (bytes, &b""[..]),
    };
    (2u32..)
        .map(|n| {
            let mut candidate = stem.to_vec();
            candidate.extend_from_slice(format!(" {n}").as_bytes());
            candidate.extend_from_slice(extension);
            <OsString as std::os::unix::ffi::OsStringExt>::from_vec(candidate)
        })
        .find(|candidate: &OsString| !folder.join(candidate).exists())
        .expect("some number is free")
}

/// Makes a folder called `New Folder` (or `New Folder 2`…) in `folder`, and gives its name.
pub fn new_folder(folder: &Path) -> io::Result<OsString> {
    let name = free_name(folder, OsStr::new("New Folder"));
    std::fs::create_dir(folder.join(&name))?;
    Ok(name)
}

/// Makes a new file in `folder`: a copy of `template`, named like it, or an empty
/// "Untitled.txt". Says the name it got, numbered if that one's taken.
pub fn new_file(folder: &Path, template: Option<&Path>) -> io::Result<OsString> {
    let wanted = template
        .and_then(Path::file_name)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| OsString::from("Untitled.txt"));
    let name = free_name(folder, &wanted);
    let to = folder.join(&name);
    match template {
        Some(template) => {
            // Made empty first, so nothing of the same name can be replaced.
            std::fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
            std::fs::copy(template, &to)?;
        }
        None => {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&to)?;
        }
    }
    Ok(name)
}

/// Renames `name` in `folder` to `to`, refusing to replace what's already there, and names
/// with a slash or that are empty.
pub fn rename(folder: &Path, name: &OsStr, to: &OsStr) -> io::Result<()> {
    if to.is_empty() || to.as_bytes().contains(&b'/') || to == "." || to == ".." {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a name can't be empty or have a / in it",
        ));
    }
    if name == to {
        return Ok(());
    }
    let target = folder.join(to);
    // Changing only the case of a name is allowed even where the file system ignores case.
    if target.symlink_metadata().is_ok() && !name.eq_ignore_ascii_case(to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "something with that name is already here",
        ));
    }
    std::fs::rename(folder.join(name), target)
}

/// Moves `path` to the Trash: the home one when it's on the same drive as home, else the
/// drive's own `.Trash-<uid>`, as the freedesktop Trash spec says. Writes the `.trashinfo`
/// that lets it be put back.
pub fn move_to_trash(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let device = path.symlink_metadata()?.dev();
    let home_trash = data_home().join("Trash");
    let trash = if home_trash
        .parent()
        .and_then(|data| existing_ancestor(data).metadata().ok())
        .is_some_and(|data| data.dev() == device)
    {
        home_trash
    } else {
        mount_top(&path, device).join(format!(".Trash-{}", unsafe_uid()))
    };
    let files = trash.join("files");
    let info = trash.join("info");
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("the root can't go to the Trash"))?;
    // A name free in both folders, its info file made first so two moves can't pick the same.
    let mut candidate = name.to_owned();
    let mut n = 1;
    let info_file = loop {
        let mut info_name = candidate.clone();
        info_name.push(".trashinfo");
        let info_file = info.join(&info_name);
        if !files.join(&candidate).exists() {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info_file)
            {
                Ok(_) => break info_file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        n += 1;
        candidate = free_name_numbered(name, n);
    };
    let deleted = jiff::Zoned::now().strftime("%Y-%m-%dT%H:%M:%S").to_string();
    let text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={deleted}\n",
        percent_encode(path.as_os_str().as_bytes())
    );
    std::fs::write(&info_file, text)?;
    let to = files.join(&candidate);
    if let Err(error) = std::fs::rename(&path, &to) {
        std::fs::remove_file(&info_file).ok();
        return Err(error);
    }
    Ok(to)
}

/// Deletes `path` for good, folders with all that's in them; a link goes, not what it leads
/// to. From a Trash, its `.trashinfo` goes too.
pub fn delete_forever(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    if is_in_trash(path)
        && let (Some(trash), Some(name)) = (path.parent().and_then(Path::parent), path.file_name())
    {
        let mut info_name = name.to_owned();
        info_name.push(".trashinfo");
        std::fs::remove_file(trash.join("info").join(info_name)).ok();
    }
    Ok(())
}

/// What a folder holds, counted as it goes, for its properties.
#[derive(Default)]
pub struct Measure {
    pub files: std::sync::atomic::AtomicU64,
    pub folders: std::sync::atomic::AtomicU64,
    /// The files' sizes added up (a link counts as itself, not what it leads to).
    pub bytes: std::sync::atomic::AtomicU64,
}

/// Counts what's in `folder`, at every depth, on every core, into `measure`, until `stop` is
/// set. Links aren't followed, so nothing is counted twice and loops can't happen.
pub fn measure(folder: &Path, measure: &Measure, stop: &std::sync::atomic::AtomicBool) {
    use rayon::prelude::*;
    use std::sync::atomic::Ordering::Relaxed;
    if stop.load(Relaxed) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let entries: Vec<_> = entries.flatten().collect();
    entries.par_iter().for_each(|entry| {
        let Ok(meta) = entry.path().symlink_metadata() else { return };
        if meta.is_dir() {
            measure.folders.fetch_add(1, Relaxed);
            self::measure(&entry.path(), measure, stop);
        } else {
            measure.files.fetch_add(1, Relaxed);
            measure.bytes.fetch_add(meta.len(), Relaxed);
        }
    });
}

/// Where the home Trash keeps what's in it, made the first time it's asked for if it isn't
/// there yet, so it can always be opened.
pub fn trash_files() -> PathBuf {
    static MADE: std::sync::Once = std::sync::Once::new();
    let files = data_home().join("Trash/files");
    MADE.call_once(|| {
        std::fs::create_dir_all(&files).ok();
        std::fs::create_dir_all(data_home().join("Trash/info")).ok();
    });
    files
}

/// Whether `path` is right inside a Trash's `files` folder: the home one or a drive's.
pub fn is_in_trash(path: &Path) -> bool {
    let Some(files) = path.parent() else { return false };
    files.file_name().is_some_and(|name| name == "files")
        && files.parent().and_then(Path::file_name).is_some_and(|trash| {
            trash == "Trash" || trash.to_string_lossy().starts_with(".Trash-")
        })
}

/// Deletes everything in the home Trash for good. Says how many items went.
pub fn empty_trash() -> io::Result<usize> {
    let files = trash_files();
    let mut gone = 0;
    for item in std::fs::read_dir(&files)? {
        delete_forever(&item?.path())?;
        gone += 1;
    }
    // Info files whose items are gone already.
    if let Some(info) = files.parent().map(|trash| trash.join("info"))
        && let Ok(left) = std::fs::read_dir(info)
    {
        for item in left.flatten() {
            std::fs::remove_file(item.path()).ok();
        }
    }
    Ok(gone)
}

/// Puts something back from the Trash where its `.trashinfo` says it came from, refusing to
/// replace what's there now. Says where it went.
pub fn restore_from_trash(trashed: &Path) -> io::Result<PathBuf> {
    let files = trashed.parent().ok_or_else(|| io::Error::other("not in a Trash"))?;
    let trash = files.parent().ok_or_else(|| io::Error::other("not in a Trash"))?;
    let mut info_name = trashed.file_name().unwrap_or_default().to_owned();
    info_name.push(".trashinfo");
    let info_file = trash.join("info").join(info_name);
    let text = std::fs::read_to_string(&info_file)?;
    let encoded = text
        .lines()
        .find_map(|line| line.strip_prefix("Path="))
        .ok_or_else(|| io::Error::other("its trash info says nothing of where it came from"))?;
    let mut original = PathBuf::from(OsString::from(
        <OsString as std::os::unix::ffi::OsStringExt>::from_vec(percent_decode(encoded)),
    ));
    // Paths of a drive's own Trash are relative to the drive's top.
    if original.is_relative() {
        original = trash.parent().unwrap_or(Path::new("/")).join(original);
    }
    if original.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "something with its name is back where it was",
        ));
    }
    if let Some(folder) = original.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::rename(trashed, &original)?;
    std::fs::remove_file(info_file).ok();
    Ok(original)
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

fn free_name_numbered(name: &OsStr, n: u32) -> OsString {
    let mut numbered = name.to_owned();
    numbered.push(format!(" {n}"));
    numbered
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn existing_ancestor(path: &Path) -> &Path {
    path.ancestors()
        .find(|ancestor| ancestor.exists())
        .unwrap_or(Path::new("/"))
}

/// The top folder of the drive `path` is on: the last ancestor on the same device.
fn mount_top(path: &Path, device: u64) -> PathBuf {
    let mut top = path.to_path_buf();
    for ancestor in path.ancestors().skip(1) {
        match ancestor.metadata() {
            Ok(meta) if meta.dev() == device => top = ancestor.to_path_buf(),
            _ => break,
        }
    }
    top
}

fn unsafe_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// Paths in `.trashinfo` files are URL-encoded, all but `/` and safe characters.
fn percent_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_files_from_templates() {
        let folder = tempfile::tempdir().unwrap();
        let template = folder.path().join("Letter.odt");
        std::fs::write(&template, "template").unwrap();
        let place = folder.path().join("here");
        std::fs::create_dir(&place).unwrap();
        assert_eq!(new_file(&place, None).unwrap(), "Untitled.txt");
        assert_eq!(new_file(&place, None).unwrap(), "Untitled 2.txt");
        assert_eq!(new_file(&place, Some(&template)).unwrap(), "Letter.odt");
        assert_eq!(std::fs::read_to_string(place.join("Letter.odt")).unwrap(), "template");
    }

    #[test]
    fn folders_are_measured() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join("a/b")).unwrap();
        std::fs::write(folder.path().join("a/one"), [0; 10]).unwrap();
        std::fs::write(folder.path().join("a/b/two"), [0; 5]).unwrap();
        std::os::unix::fs::symlink(folder.path().join("a"), folder.path().join("loop")).unwrap();
        let counted = Measure::default();
        measure(folder.path(), &counted, &std::sync::atomic::AtomicBool::new(false));
        use std::sync::atomic::Ordering::Relaxed;
        assert_eq!(counted.folders.load(Relaxed), 2);
        // The link is a file of its own, not a way back in.
        assert_eq!(counted.files.load(Relaxed), 3);
        assert!(counted.bytes.load(Relaxed) >= 15);
    }

    #[test]
    fn deleting_for_good() {
        let folder = tempfile::tempdir().unwrap();
        let tree = folder.path().join("tree");
        std::fs::create_dir_all(tree.join("deep")).unwrap();
        std::fs::write(tree.join("deep/a.txt"), "a").unwrap();
        let outside = folder.path().join("kept.txt");
        std::fs::write(&outside, "kept").unwrap();
        std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();
        delete_forever(&tree).unwrap();
        assert!(!tree.exists());
        // The link went, not what it led to.
        assert!(outside.exists());
        // From a Trash, its info file goes too.
        let trash = folder.path().join("Trash");
        std::fs::create_dir_all(trash.join("files")).unwrap();
        std::fs::create_dir_all(trash.join("info")).unwrap();
        std::fs::write(trash.join("files/x"), "x").unwrap();
        std::fs::write(trash.join("info/x.trashinfo"), "[Trash Info]").unwrap();
        assert!(is_in_trash(&trash.join("files/x")));
        assert!(!is_in_trash(&outside));
        delete_forever(&trash.join("files/x")).unwrap();
        assert!(!trash.join("info/x.trashinfo").exists());
    }

    #[test]
    fn free_names_count_up_before_the_extension() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        assert_eq!(free_name(at, OsStr::new("notes.txt")), "notes.txt");
        std::fs::write(at.join("notes.txt"), b"").unwrap();
        std::fs::write(at.join("notes 2.txt"), b"").unwrap();
        assert_eq!(free_name(at, OsStr::new("notes.txt")), "notes 3.txt");
        assert_eq!(new_folder(at).unwrap(), "New Folder");
        assert_eq!(new_folder(at).unwrap(), "New Folder 2");
    }

    #[test]
    fn renaming_refuses_to_replace() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        std::fs::write(at.join("a"), b"1").unwrap();
        std::fs::write(at.join("b"), b"2").unwrap();
        assert!(rename(at, OsStr::new("a"), OsStr::new("b")).is_err());
        assert!(rename(at, OsStr::new("a"), OsStr::new("x/y")).is_err());
        assert!(rename(at, OsStr::new("a"), OsStr::new("")).is_err());
        rename(at, OsStr::new("a"), OsStr::new("c")).unwrap();
        assert_eq!(std::fs::read(at.join("c")).unwrap(), b"1");
    }

    #[test]
    fn the_trash_keeps_where_things_came_from() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir_in(data.path()).unwrap();
        // SAFETY: tests in this crate don't read XDG_DATA_HOME from other threads.
        unsafe { std::env::set_var("XDG_DATA_HOME", data.path()) };
        let file = folder.path().join("old notes.txt");
        std::fs::write(&file, b"gone").unwrap();
        let trashed = move_to_trash(&file).unwrap();
        assert!(!file.exists());
        assert_eq!(std::fs::read(&trashed).unwrap(), b"gone");
        let info = data.path().join("Trash/info/old notes.txt.trashinfo");
        let text = std::fs::read_to_string(info).unwrap();
        assert!(text.contains("old%20notes.txt"), "{text}");
        assert!(text.contains("DeletionDate="));
        // A second one of the same name gets a name of its own.
        std::fs::write(&file, b"again").unwrap();
        let second = move_to_trash(&file).unwrap();
        assert_ne!(second, trashed);
        // And they come back, the first where it was.
        assert_eq!(restore_from_trash(&trashed).unwrap(), file);
        assert_eq!(std::fs::read(&file).unwrap(), b"gone");
        assert!(restore_from_trash(&second).is_err(), "it won't replace what's back");
    }

    #[test]
    fn trash_paths_are_url_encoded() {
        assert_eq!(percent_encode(b"/home/me/a b#c"), "/home/me/a%20b%23c");
    }
}
