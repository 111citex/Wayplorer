//! File types: a name's MIME type from shared-mime-info's globs, and matching names against
//! the patterns apps give a file picker (globs like `*.png`, MIME types like `image/*`).

use std::{collections::HashMap, path::PathBuf, sync::OnceLock};

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
        .into_iter()
        .collect();
    let system =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(system.split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from));
    dirs
}

/// What shared-mime-info says of names: extensions (lowercase, as in `tar.gz`), the ones that
/// care about case (`C` is C++, `c` is C), whole names (`Makefile`), and other globs (`*.tar.*`,
/// `*~`), heaviest first; aliases, to their real names; and which types are kinds of others.
struct Globs {
    extensions: HashMap<String, String>,
    exact_case: HashMap<String, String>,
    names: HashMap<String, String>,
    others: Vec<(String, String)>,
    aliases: HashMap<String, String>,
    parents: HashMap<String, Vec<String>>,
}

fn globs() -> &'static Globs {
    static GLOBS: OnceLock<Globs> = OnceLock::new();
    GLOBS.get_or_init(|| {
        let mut globs = Globs {
            extensions: HashMap::new(),
            exact_case: HashMap::new(),
            names: HashMap::new(),
            others: Vec::new(),
            aliases: HashMap::new(),
            parents: HashMap::new(),
        };
        // Earlier folders matter more, so they're read last and win.
        for dir in data_dirs().iter().rev() {
            let mime = dir.join("mime");
            // globs2 (weight:type:glob[:flags]), heaviest first; the old globs (type:glob) where
            // there's no globs2.
            let lines: Vec<(String, String, bool)> = match std::fs::read_to_string(mime.join("globs2")) {
                Ok(text) => text
                    .lines()
                    .filter(|line| !line.starts_with('#'))
                    .filter_map(|line| {
                        let mut parts = line.split(':');
                        let (_weight, kind, glob) = (parts.next()?, parts.next()?, parts.next()?);
                        let flags = parts.next().unwrap_or("");
                        Some((kind.to_string(), glob.to_string(), flags.split(',').any(|flag| flag == "cs")))
                    })
                    .collect(),
                Err(_) => std::fs::read_to_string(mime.join("globs"))
                    .unwrap_or_default()
                    .lines()
                    .filter(|line| !line.starts_with('#'))
                    .filter_map(|line| {
                        let (kind, glob) = line.split_once(':')?;
                        Some((kind.to_string(), glob.to_string(), false))
                    })
                    .collect(),
            };
            // The first line for a glob is the one that counts in a folder.
            let mut extensions = HashMap::new();
            let mut exact_case = HashMap::new();
            let mut names = HashMap::new();
            for (kind, glob, case_sensitive) in lines {
                let simple = |text: &str| !text.contains(['*', '?', '[']);
                match glob.strip_prefix("*.") {
                    Some(extension) if simple(extension) && case_sensitive => {
                        exact_case.entry(extension.to_string()).or_insert(kind);
                    }
                    Some(extension) if simple(extension) => {
                        extensions.entry(extension.to_lowercase()).or_insert(kind);
                    }
                    _ if simple(&glob) => {
                        names.entry(glob.to_lowercase()).or_insert(kind);
                    }
                    _ => globs.others.push((glob, kind)),
                }
            }
            globs.extensions.extend(extensions);
            globs.exact_case.extend(exact_case);
            globs.names.extend(names);
            for line in std::fs::read_to_string(mime.join("aliases")).unwrap_or_default().lines() {
                if let Some((alias, real)) = line.split_once(' ') {
                    globs.aliases.insert(alias.to_string(), real.trim().to_string());
                }
            }
            for line in std::fs::read_to_string(mime.join("subclasses")).unwrap_or_default().lines() {
                if let Some((kind, parent)) = line.split_once(' ') {
                    let parents = globs.parents.entry(kind.to_string()).or_default();
                    if !parents.iter().any(|known| known == parent.trim()) {
                        parents.push(parent.trim().to_string());
                    }
                }
            }
        }
        globs
    })
}

/// A type's real name, if `kind` is another name for it.
fn real_name(kind: &str) -> &str {
    globs().aliases.get(kind).map_or(kind, String::as_str)
}

/// Whether type `kind` is `wanted`, another name for it, or a kind of it: through
/// shared-mime-info's subclasses, with every `text/*` a kind of `text/plain` and everything a
/// kind of `application/octet-stream`, as the spec says.
pub fn is_a(kind: &str, wanted: &str) -> bool {
    let (kind, wanted) = (real_name(kind), real_name(wanted));
    if kind.eq_ignore_ascii_case(wanted) || wanted == "application/octet-stream" {
        return true;
    }
    if wanted == "text/plain" && kind.starts_with("text/") {
        return true;
    }
    let mut seen = vec![kind.to_string()];
    let mut at = 0;
    while at < seen.len() {
        for parent in globs().parents.get(&seen[at]).into_iter().flatten() {
            let parent = real_name(parent);
            if parent.eq_ignore_ascii_case(wanted) {
                return true;
            }
            if !seen.iter().any(|known| known == parent) {
                seen.push(parent.to_string());
            }
        }
        at += 1;
    }
    false
}

/// The MIME type of a file called `name`: by its whole name (`Makefile`), then its
/// extension (the longest that's known, case-sensitive ones first), then other globs.
pub fn mime_of(name: &str) -> Option<&'static str> {
    let globs = globs();
    let lower = name.to_lowercase();
    if let Some(kind) = globs.names.get(&lower) {
        return Some(kind.as_str());
    }
    let mut rest = name;
    while let Some((_, extension)) = rest.split_once('.') {
        if let Some(kind) = globs.exact_case.get(extension) {
            return Some(kind.as_str());
        }
        if let Some(kind) = globs.extensions.get(&extension.to_lowercase()) {
            return Some(kind.as_str());
        }
        rest = extension;
    }
    globs
        .others
        .iter()
        .find(|(glob, _)| glob_matches(glob, name))
        .map(|(_, kind)| kind.as_str())
}

/// Whether `name` matches a glob such as `*.png`, `photo-??.jpg` or `*.[pP][nN][gG]` (as
/// browsers and GTK send them: bracket classes, with ranges and `!` or `^`), ignoring case.
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    /// A bracket class at the start of `pattern` (just after its `[`): whether `c` is in it,
    /// and how long the class is, its closing `]` included.
    fn class(pattern: &[char], c: char) -> Option<(bool, usize)> {
        let negated = matches!(pattern.first(), Some('!' | '^'));
        let mut at = usize::from(negated);
        let mut found = false;
        let mut first = true;
        while at < pattern.len() {
            let here = pattern[at];
            if here == ']' && !first {
                return Some((found != negated, at + 1));
            }
            first = false;
            if pattern.get(at + 1) == Some(&'-') && pattern.get(at + 2).is_some_and(|end| *end != ']') {
                found |= (here..=pattern[at + 2]).contains(&c);
                at += 3;
            } else {
                found |= here == c;
                at += 1;
            }
        }
        // No closing bracket: not a class.
        None
    }
    fn go(pattern: &[char], name: &[char]) -> bool {
        match (pattern.first(), name.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&pattern[1..], name) || (!name.is_empty() && go(pattern, &name[1..])),
            (Some('?'), Some(_)) => go(&pattern[1..], &name[1..]),
            (Some('['), Some(&c)) => match class(&pattern[1..], c) {
                Some((true, length)) => go(&pattern[1 + length..], &name[1..]),
                Some((false, _)) => false,
                None => c == '[' && go(&pattern[1..], &name[1..]),
            },
            (Some(a), Some(b)) if a == b => go(&pattern[1..], &name[1..]),
            _ => false,
        }
    }
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let name: Vec<char> = name.to_lowercase().chars().collect();
    go(&pattern, &name)
}

/// Whether `name`'s type matches `pattern`: `image/png`, or `image/*` for all pictures.
pub fn mime_matches(pattern: &str, name: &str) -> bool {
    let Some(kind) = mime_of(name) else {
        return false;
    };
    match pattern.trim().strip_suffix("/*") {
        Some("*") | None if pattern.trim() == "*/*" || pattern.trim() == "*" => true,
        Some(family) => {
            kind.split('/').next().is_some_and(|own| own.eq_ignore_ascii_case(family))
                || real_name(kind).split('/').next().is_some_and(|own| own.eq_ignore_ascii_case(family))
        }
        None => is_a(kind, pattern.trim()),
    }
}

/// An app that can open files, from its `.desktop` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopApp {
    /// Its desktop file's name, such as `org.gnome.Loupe.desktop`.
    pub id: String,
    pub name: String,
    exec: String,
    /// Its icon's name in the icon theme, or a path.
    pub icon: Option<String>,
}

impl DesktopApp {
    /// Starts it with `paths`, filling its `Exec` line's field codes.
    pub fn launch(&self, paths: &[PathBuf]) -> std::io::Result<()> {
        let mut words: Vec<String> = Vec::new();
        let mut placed = false;
        for word in self.exec.split_whitespace() {
            match word {
                "%f" | "%u" => {
                    words.extend(paths.first().map(|path| path.to_string_lossy().into_owned()));
                    placed = true;
                }
                "%F" | "%U" => {
                    words.extend(paths.iter().map(|path| path.to_string_lossy().into_owned()));
                    placed = true;
                }
                // Icons, names and the like aren't needed.
                code if code.starts_with('%') => {}
                word => words.push(word.trim_matches('"').to_string()),
            }
        }
        if !placed {
            words.extend(paths.iter().map(|path| path.to_string_lossy().into_owned()));
        }
        let (program, arguments) = words
            .split_first()
            .ok_or_else(|| std::io::Error::other("it has no command"))?;
        let mut child = std::process::Command::new(program)
            .args(arguments)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        std::thread::spawn(move || {
            child.wait().ok();
        });
        Ok(())
    }
}

/// Every app installed, by the MIME types it opens.
fn apps() -> &'static (Vec<DesktopApp>, HashMap<String, Vec<usize>>) {
    static APPS: OnceLock<(Vec<DesktopApp>, HashMap<String, Vec<usize>>)> = OnceLock::new();
    APPS.get_or_init(|| {
        let mut apps: Vec<DesktopApp> = Vec::new();
        let mut by_mime: HashMap<String, Vec<usize>> = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        for dir in data_dirs() {
            let Ok(entries) = std::fs::read_dir(dir.join("applications")) else {
                continue;
            };
            for entry in entries.flatten() {
                let id = entry.file_name().to_string_lossy().into_owned();
                // The first folder with a desktop file of that name wins, as the spec says.
                if !id.ends_with(".desktop") || !seen.insert(id.clone()) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
                let mut in_entry = false;
                let (mut name, mut exec, mut types, mut hidden) = (None, None, None, false);
                let mut icon = None;
                for line in text.lines() {
                    let line = line.trim();
                    if line.starts_with('[') {
                        in_entry = line == "[Desktop Entry]";
                        continue;
                    }
                    if !in_entry {
                        continue;
                    }
                    if let Some(value) = line.strip_prefix("Name=") {
                        name.get_or_insert(value.to_string());
                    } else if let Some(value) = line.strip_prefix("Icon=") {
                        icon = Some(value.to_string());
                    } else if let Some(value) = line.strip_prefix("Exec=") {
                        exec = Some(value.to_string());
                    } else if let Some(value) = line.strip_prefix("MimeType=") {
                        types = Some(value.to_string());
                    } else if line == "NoDisplay=true" || line == "Hidden=true" {
                        hidden = true;
                    }
                }
                let (Some(name), Some(exec), Some(types)) = (name, exec, types) else {
                    continue;
                };
                if hidden {
                    continue;
                }
                let at = apps.len();
                apps.push(DesktopApp { id, name, exec, icon });
                for kind in types.split(';').filter(|kind| !kind.is_empty()) {
                    by_mime.entry(kind.to_string()).or_default().push(at);
                }
            }
        }
        (apps, by_mime)
    })
}

/// The default app's id for `kind`, from `mimeapps.list`.
fn default_for(kind: &str) -> Option<String> {
    let mut files: Vec<PathBuf> = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
        .map(|config| config.join("mimeapps.list"))
        .into_iter()
        .collect();
    files.extend(data_dirs().into_iter().map(|dir| dir.join("applications/mimeapps.list")));
    for file in files {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let mut in_defaults = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_defaults = line == "[Default Applications]";
            } else if in_defaults
                && let Some(apps) = line.strip_prefix(kind).and_then(|rest| rest.strip_prefix('='))
                && let Some(first) = apps.split(';').find(|app| !app.is_empty())
            {
                return Some(first.to_string());
            }
        }
    }
    None
}

/// The icon theme in use, as GTK's settings name it.
fn icon_theme() -> String {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".config")));
    ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"]
        .iter()
        .filter_map(|file| std::fs::read_to_string(config.as_ref()?.join(file)).ok())
        .find_map(|text| {
            text.lines()
                .find_map(|line| line.trim().strip_prefix("gtk-icon-theme-name="))
                .map(|name| name.trim().trim_matches('"').to_string())
        })
        .unwrap_or_else(|| "hicolor".to_string())
}

/// Where icon themes are: the user's, then each data folder's, then pixmaps.
fn icon_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(home) = std::env::home_dir() {
        folders.push(home.join(".icons"));
    }
    folders.extend(data_dirs().into_iter().map(|dir| dir.join("icons")));
    folders
}

/// The file for an app's `icon`: itself if it's a path, else found in the icon theme in use,
/// the themes it inherits from, then hicolor and pixmaps; big and scalable ones first.
pub fn icon_path(icon: &str) -> Option<PathBuf> {
    use std::sync::Mutex;
    static FOUND: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    let found = FOUND.get_or_init(Default::default);
    if let Some(known) = found.lock().ok()?.get(icon) {
        return known.clone();
    }
    let path = if icon.starts_with('/') {
        Some(PathBuf::from(icon)).filter(|path| path.exists())
    } else {
        find_icon(icon)
    };
    found.lock().ok()?.insert(icon.to_string(), path.clone());
    path
}

fn find_icon(icon: &str) -> Option<PathBuf> {
    // Where themes keep apps' icons, in the two layouts there are, biggest first.
    const PLACES: [&str; 12] = [
        "apps/scalable", "scalable/apps", "512x512/apps", "256x256/apps", "128x128/apps",
        "96x96/apps", "64x64/apps", "48x48/apps", "apps/64", "apps/48", "apps/32", "32x32/apps",
    ];
    let folders = icon_folders();
    let mut themes = vec![icon_theme()];
    let mut at = 0;
    while at < themes.len() && at < 8 {
        let theme = themes[at].clone();
        for folder in &folders {
            let root = folder.join(&theme);
            for place in PLACES {
                for extension in ["svg", "png"] {
                    let file = root.join(place).join(format!("{icon}.{extension}"));
                    if file.exists() {
                        return Some(file);
                    }
                }
            }
            // The themes this one inherits from come after it.
            if let Ok(index) = std::fs::read_to_string(root.join("index.theme"))
                && let Some(inherits) = index.lines().find_map(|line| line.strip_prefix("Inherits="))
            {
                for parent in inherits.split(',').map(str::trim).filter(|name| !name.is_empty()) {
                    if !themes.iter().any(|known| known == parent) {
                        themes.push(parent.to_string());
                    }
                }
            }
        }
        if at + 1 == themes.len() && !themes.iter().any(|known| known == "hicolor") {
            themes.push("hicolor".to_string());
        }
        at += 1;
    }
    ["svg", "png", "xpm"]
        .iter()
        .map(|extension| PathBuf::from(format!("/usr/share/pixmaps/{icon}.{extension}")))
        .find(|file| file.exists())
}

/// Every app that says it opens some kind of file, by name.
pub fn all_apps() -> Vec<DesktopApp> {
    let (all, _) = apps();
    let mut all = all.clone();
    all.sort_by_key(|app| app.name.to_lowercase());
    all.dedup_by(|a, b| a.id == b.id);
    all
}

/// Makes `app` (its desktop file's id) the default for files like `name`, with `xdg-mime`.
pub fn set_default(name: &str, app: &str) -> std::io::Result<()> {
    let kind = mime_of(name).ok_or_else(|| std::io::Error::other("its type isn't known"))?;
    let status = std::process::Command::new("xdg-mime").args(["default", app, kind]).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("xdg-mime couldn't set it"))
    }
}

/// The apps that open a file called `name`, its default first.
pub fn apps_for(name: &str) -> Vec<DesktopApp> {
    let Some(kind) = mime_of(name) else {
        return Vec::new();
    };
    let (all, by_mime) = apps();
    let mut found: Vec<DesktopApp> = by_mime
        .get(kind)
        .into_iter()
        .flatten()
        .map(|&at| all[at].clone())
        .collect();
    if let Some(default) = default_for(kind)
        && let Some(at) = found.iter().position(|app| app.id == default)
    {
        let app = found.remove(at);
        found.insert(0, app);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match() {
        assert!(glob_matches("*.png", "Photo.PNG"));
        assert!(glob_matches("photo-??.jpg", "photo-01.jpg"));
        assert!(!glob_matches("*.png", "photo.jpg"));
        assert!(glob_matches("*", "anything"));
        assert!(glob_matches("*.tar.*", "a.tar.gz"));
    }

    #[test]
    fn mime_types_from_names() {
        // shared-mime-info is on every desktop this runs on.
        assert_eq!(mime_of("cat.png"), Some("image/png"));
        assert!(mime_matches("image/*", "cat.jpeg"));
        assert!(mime_matches("image/png", "cat.png"));
        assert!(!mime_matches("image/*", "notes.txt"));
        assert_eq!(mime_of("noextension"), None);
    }

    /// Finds some apps' icons in this machine's theme, for a look.
    #[test]
    #[ignore]
    fn icons_are_found() {
        for app in all_apps().into_iter().take(15) {
            println!("{}: {:?}", app.name, app.icon.as_deref().and_then(icon_path));
        }
    }

    #[test]
    fn types_old_and_new() {
        // Case matters where shared-mime-info says so.
        assert_eq!(mime_of("main.c"), Some("text/x-csrc"));
        assert_eq!(mime_of("Makefile"), Some("text/x-makefile"));
        assert_eq!(mime_of("archive.tar.gz"), Some("application/x-compressed-tar"));
        // Kinds of a type count as it; other names for it too.
        assert!(mime_matches("text/plain", "script.py"));
        assert!(mime_matches("application/x-pdf", "paper.pdf"));
        assert!(mime_matches("*/*", "anything.xyz") || mime_of("anything.xyz").is_none());
        assert!(!mime_matches("image/png", "notes.txt"));
    }

    #[test]
    fn globs_as_browsers_send_them() {
        assert!(glob_matches("*.[pP][nN][gG]", "Shot.PNG"));
        assert!(glob_matches("*.[pP][nN][gG]", "shot.png"));
        assert!(!glob_matches("*.[pP][nN][gG]", "shot.jpg"));
        assert!(glob_matches("photo-[0-9][0-9].jpg", "photo-42.jpg"));
        assert!(!glob_matches("photo-[!0-9]*", "photo-4"));
        assert!(glob_matches("*.png", "a.png"));
        assert!(glob_matches("[x", "[x"));
    }

    #[test]
    fn exec_lines_are_filled() {
        let app = DesktopApp {
            id: "echo.desktop".into(),
            name: "Echo".into(),
            exec: "true --open %F --icon %i".into(),
            icon: None,
        };
        assert!(app.launch(&[PathBuf::from("/tmp/a b")]).is_ok());
    }
}
