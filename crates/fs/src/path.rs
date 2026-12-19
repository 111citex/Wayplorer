//! What's typed in the address bar, as a folder to go to.

use std::{
    borrow::Cow,
    ffi::OsStr,
    os::unix::ffi::OsStrExt as _,
    path::{Component, Path, PathBuf},
};

/// Where the address bar's `text` leads, from the folder shown now. Takes `~` and `~/…`,
/// `$VARIABLE` and `${VARIABLE}` (looked up with `variable`), `file://` addresses, and paths
/// relative to `current`; `.` and `..` are worked out without asking the disk.
pub fn resolve_typed_path(
    text: &str,
    current: &Path,
    home: &Path,
    variable: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    let text = text.trim();
    let text: Cow<str> = match text.strip_prefix("file://") {
        Some(rest) => Cow::Owned(percent_decode(rest)),
        None => Cow::Borrowed(text),
    };
    let text = expand_variables(&text, &variable);
    let path = if text == "~" {
        home.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home.join(rest)
    } else if text.is_empty() {
        current.to_path_buf()
    } else {
        current.join(&*text)
    };
    normalize(&path)
}

/// `$NAME` and `${NAME}`, replaced by `variable(NAME)`; unknown ones are left as typed.
fn expand_variables(text: &str, variable: &impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let (name, used) = if let Some(braced) = after.strip_prefix('{') {
            match braced.find('}') {
                Some(end) => (&braced[..end], end + 2),
                None => ("", 0),
            }
        } else {
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            (&after[..end], end)
        };
        match (!name.is_empty()).then(|| variable(name)).flatten() {
            Some(value) => {
                out.push_str(&value);
                rest = &after[used..];
            }
            None => {
                out.push('$');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `%20` and the like, decoded to their bytes (kept as text, lossily).
fn percent_decode(text: &str) -> String {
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
    String::from_utf8_lossy(&out).into_owned()
}

/// Removes `.` and works out `..`, without following links (like the address bar of most file
/// managers). Above `/` stays at `/`.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push("/");
    }
    out
}

/// A folder's name for showing in tabs and titles: its last part, or "/" for the root.
pub fn display_name(path: &Path) -> Cow<'_, str> {
    match path.file_name() {
        Some(name) => name.to_string_lossy(),
        None if path.as_os_str().as_bytes() == b"/" => Cow::Borrowed("/"),
        None => OsStr::new(path).to_string_lossy(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(text: &str) -> PathBuf {
        resolve_typed_path(
            text,
            Path::new("/home/me/Projects"),
            Path::new("/home/me"),
            |name| match name {
                "HOME" => Some("/home/me".into()),
                "XDG_DOWNLOAD_DIR" => Some("/home/me/Downloads".into()),
                _ => None,
            },
        )
    }

    #[test]
    fn typed_paths() {
        assert_eq!(resolve("/usr/lib"), Path::new("/usr/lib"));
        assert_eq!(resolve("~"), Path::new("/home/me"));
        assert_eq!(resolve("~/Music"), Path::new("/home/me/Music"));
        assert_eq!(
            resolve("waykit/src"),
            Path::new("/home/me/Projects/waykit/src")
        );
        assert_eq!(resolve(".."), Path::new("/home/me"));
        assert_eq!(resolve("../../../../.."), Path::new("/"));
        assert_eq!(resolve("/usr/./lib/../share"), Path::new("/usr/share"));
        assert_eq!(resolve("$HOME/Videos"), Path::new("/home/me/Videos"));
        assert_eq!(
            resolve("${XDG_DOWNLOAD_DIR}"),
            Path::new("/home/me/Downloads")
        );
        assert_eq!(
            resolve("/tmp/$NOPE"),
            Path::new("/tmp/$NOPE"),
            "unknown ones stay"
        );
        assert_eq!(
            resolve("file:///home/me/My%20Files"),
            Path::new("/home/me/My Files")
        );
        assert_eq!(resolve("  /etc  "), Path::new("/etc"));
        assert_eq!(resolve(""), Path::new("/home/me/Projects"));
    }

    #[test]
    fn display_names() {
        assert_eq!(display_name(Path::new("/home/me")), "me");
        assert_eq!(display_name(Path::new("/")), "/");
    }
}
