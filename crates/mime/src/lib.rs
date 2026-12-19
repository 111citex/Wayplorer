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

/// Extensions (lowercase, as in `tar.gz` or `png`) to MIME types.
fn globs() -> &'static HashMap<String, String> {
    static GLOBS: OnceLock<HashMap<String, String>> = OnceLock::new();
    GLOBS.get_or_init(|| {
        let mut globs = HashMap::new();
        // Earlier folders matter more, so they're read last and win.
        for dir in data_dirs().iter().rev() {
            let Ok(text) = std::fs::read_to_string(dir.join("mime/globs2")) else {
                continue;
            };
            // The file is sorted by weight, heaviest first, so the first line for an
            // extension is the one that counts in it.
            let mut here: HashMap<String, String> = HashMap::new();
            for line in text.lines().filter(|line| !line.starts_with('#')) {
                let mut parts = line.splitn(3, ':');
                let (_, kind, pattern) = (parts.next(), parts.next(), parts.next());
                if let (Some(kind), Some(pattern)) = (kind, pattern)
                    && let Some(extension) = pattern.strip_prefix("*.")
                    && !extension.contains(['*', '?', '['])
                {
                    here.entry(extension.to_lowercase())
                        .or_insert_with(|| kind.to_string());
                }
            }
            globs.extend(here);
        }
        globs
    })
}

/// The MIME type of a file called `name`, by its extension (the longest that's known).
pub fn mime_of(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    let globs = globs();
    let mut rest = name.as_str();
    while let Some((_, extension)) = rest.split_once('.') {
        if let Some(kind) = globs.get(extension) {
            return Some(kind.as_str());
        }
        rest = extension;
    }
    None
}

/// Whether `name` matches a glob such as `*.png` or `photo-??.jpg`, ignoring case.
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    fn go(pattern: &[char], name: &[char]) -> bool {
        match (pattern.first(), name.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&pattern[1..], name) || (!name.is_empty() && go(pattern, &name[1..])),
            (Some('?'), Some(_)) => go(&pattern[1..], &name[1..]),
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
    match pattern.strip_suffix("/*") {
        Some(family) => kind.split('/').next() == Some(family),
        None => kind.eq_ignore_ascii_case(pattern),
    }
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
}
