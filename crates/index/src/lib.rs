//! The optional search index: every file and folder under chosen folders, by name, searched
//! as you type. Built on threads of its own, kept in `~/.cache/wayplorer/index` so it's there
//! at the next start, and searched with SIMD substring search over one buffer of names.

use rayon::prelude::*;
use std::{
    ffi::OsString,
    io::{self, Read, Write},
    os::unix::ffi::{OsStrExt as _, OsStringExt as _},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// Folders not worth searching: caches, build output, version control's insides.
mod live;
pub use live::{Change, Changes, watch};

const SKIPPED: &[&str] = &[
    ".cache", ".git", "node_modules", "target", ".cargo", ".rustup", ".npm", ".local/share/Trash",
    ".var", "__pycache__", ".venv", ".gradle", ".m2",
];

/// The index: each entry's full path, and its name lowercased, all names in one buffer.
#[derive(Default)]
pub struct Index {
    paths: Vec<PathBuf>,
    folders: Vec<bool>,
    /// Every name, lowercased, each followed by a NUL.
    names: Vec<u8>,
    /// Where each name starts in `names`.
    starts: Vec<u32>,
}

/// One result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub folder: bool,
}

impl Index {
    pub fn len(&self) -> usize {
        self.paths.len()
    }

    /// Every folder in it.
    pub fn folders(&self) -> impl Iterator<Item = &Path> {
        self.paths.iter().zip(&self.folders).filter(|(_, folder)| **folder).map(|(path, _)| path.as_path())
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    fn push(&mut self, path: PathBuf, folder: bool) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        self.starts.push(self.names.len() as u32);
        self.names.extend_from_slice(name.as_bytes());
        self.names.push(0);
        self.paths.push(path);
        self.folders.push(folder);
    }

    /// Walks `roots` on threads of their own, leaving out caches and the like (and hidden
    /// files unless `hidden`). `stop` stops it early; `counted` says how far it's got.
    pub fn build(roots: &[PathBuf], hidden: bool, stop: &AtomicBool, counted: &AtomicUsize) -> Index {
        let found: Vec<(PathBuf, bool)> = roots
            .par_iter()
            .flat_map(|root| {
                let mut found = Vec::new();
                walk(root, root, hidden, stop, counted, &mut found);
                found
            })
            .collect();
        let mut index = Index::default();
        for (path, folder) in found {
            index.push(path, folder);
        }
        index
    }

    /// Like [`Index::search`], keeping only the entries `keep` passes, on every core, in the
    /// same order. With no `query`, every entry `keep` passes, shortest paths first.
    pub fn search_where(
        &self,
        query: &str,
        most: usize,
        keep: impl Fn(&Found) -> bool + Sync,
    ) -> Vec<Found> {
        let mut kept: Vec<Found> = if query.trim().is_empty() {
            (0..self.paths.len())
                .into_par_iter()
                .map(|at| Found { path: self.paths[at].clone(), folder: self.folders[at] })
                .filter(|found| keep(found))
                .collect()
        } else {
            // Enough to fill `most` once some are left out, without taking every match.
            self.search(query, most.saturating_mul(4).max(most + 1_000))
                .into_par_iter()
                .filter(|found| keep(found))
                .collect()
        };
        if query.trim().is_empty() {
            kept.sort_by_key(|found| found.path.as_os_str().len());
        }
        kept.truncate(most);
        kept
    }

    /// The entries whose names have `query` in them, ignoring case, best first: the whole
    /// name, then names starting with it, then names with a word starting with it, then the
    /// rest; shorter paths first within each. At most `most`.
    pub fn search(&self, query: &str, most: usize) -> Vec<Found> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let finder = memchr::memmem::Finder::new(query.as_bytes());
        let mut hits: Vec<(u8, usize, usize)> = Vec::new();
        let mut at = 0;
        while let Some(found) = finder.find(&self.names[at..]) {
            let position = at + found;
            // Which entry it falls in, and where its name starts and ends.
            let entry = self.starts.partition_point(|start| *start as usize <= position) - 1;
            let start = self.starts[entry] as usize;
            let end = self.names[start..]
                .iter()
                .position(|byte| *byte == 0)
                .map_or(self.names.len(), |zero| start + zero);
            if position + query.len() <= end {
                let name = &self.names[start..end];
                let offset = position - start;
                let rank = if name.len() == query.len() {
                    0
                } else if offset == 0 {
                    1
                } else if !name[offset - 1].is_ascii_alphanumeric() {
                    2
                } else {
                    3
                };
                hits.push((rank, self.paths[entry].as_os_str().len(), entry));
            }
            // On to the next name: one hit per entry is enough.
            at = end + 1;
            if at >= self.names.len() {
                break;
            }
        }
        hits.sort_unstable();
        hits.into_iter()
            .take(most)
            .map(|(_, _, entry)| Found {
                path: self.paths[entry].clone(),
                folder: self.folders[entry],
            })
            .collect()
    }

    /// Keeps the index in `file`: `d` (a folder) or `f`, the path's bytes, then a NUL.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temporary = file.with_extension("part");
        {
            let mut out = io::BufWriter::new(std::fs::File::create(&temporary)?);
            for (path, folder) in self.paths.iter().zip(&self.folders) {
                out.write_all(if *folder { b"d" } else { b"f" })?;
                out.write_all(path.as_os_str().as_bytes())?;
                out.write_all(&[0])?;
            }
            out.flush()?;
        }
        std::fs::rename(temporary, file)
    }

    pub fn load(file: &Path) -> io::Result<Index> {
        let mut bytes = Vec::new();
        std::fs::File::open(file)?.read_to_end(&mut bytes)?;
        let mut index = Index::default();
        for record in bytes.split(|byte| *byte == 0).filter(|record| record.len() > 1) {
            let path = PathBuf::from(OsString::from_vec(record[1..].to_vec()));
            index.push(path, record[0] == b'd');
        }
        Ok(index)
    }

    /// Where the index is kept.
    pub fn file() -> PathBuf {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".cache")))
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("wayplorer/index/names")
    }
}

fn walk(
    root: &Path,
    folder: &Path,
    hidden: bool,
    stop: &AtomicBool,
    counted: &AtomicUsize,
    found: &mut Vec<(PathBuf, bool)>,
) {
    if stop.load(Ordering::Relaxed) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !hidden && name.as_bytes().first() == Some(&b'.') {
            continue;
        }
        let path = entry.path();
        let relative = path.strip_prefix(root).unwrap_or(&path);
        if SKIPPED.iter().any(|skipped| relative == Path::new(skipped) || name == *skipped) {
            continue;
        }
        // Links aren't followed, so nothing is walked twice or forever.
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_folder {
            folders.push(path.clone());
        }
        found.push((path, is_folder));
    }
    counted.fetch_add(found.len(), Ordering::Relaxed);
    // Big trees go wide across threads.
    let deeper: Vec<Vec<(PathBuf, bool)>> = folders
        .par_iter()
        .map(|folder| {
            let mut found = Vec::new();
            walk(root, folder, hidden, stop, counted, &mut found);
            found
        })
        .collect();
    for more in deeper {
        found.extend(more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let at = root.path();
        for folder in ["Projects/waykit/src", "Projects/notes", "node_modules/junk", ".hidden"] {
            std::fs::create_dir_all(at.join(folder)).unwrap();
        }
        for file in [
            "Projects/waykit/src/main.rs",
            "Projects/waykit/README.md",
            "Projects/notes/waykit ideas.md",
            "node_modules/junk/waykit.js",
            ".hidden/waykit.txt",
            "Waykit",
        ] {
            std::fs::write(at.join(file), b"").unwrap();
        }
        root
    }

    #[test]
    fn builds_searches_and_ranks() {
        let root = tree();
        let index = Index::build(
            &[root.path().to_path_buf()],
            false,
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
        );
        let found = index.search("waykit", 10);
        let names: Vec<String> = found
            .iter()
            .map(|found| found.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        // The exact names first (the file "Waykit", then the folder), then a word in a name.
        assert_eq!(names, ["Waykit", "waykit", "waykit ideas.md"]);
        assert!(found.iter().any(|found| found.folder));
        assert!(index.search("junk", 10).is_empty(), "node_modules is left out");
        assert!(index.search("hidden", 10).is_empty(), "hidden files are left out");
        assert_eq!(index.search("MAIN", 10).len(), 1, "case doesn't matter");
    }

    #[test]
    fn saved_and_loaded_the_same() {
        let root = tree();
        let index = Index::build(&[root.path().to_path_buf()], true, &AtomicBool::new(false), &AtomicUsize::new(0));
        let file = root.path().join("index/names");
        index.save(&file).unwrap();
        let loaded = Index::load(&file).unwrap();
        assert_eq!(loaded.len(), index.len());
        assert_eq!(loaded.search("waykit", 10), index.search("waykit", 10));
    }

    #[test]
    fn a_hundred_thousand_names_search_fast() {
        let mut index = Index::default();
        for n in 0..100_000 {
            index.push(PathBuf::from(format!("/home/me/files/document {n}.txt")), false);
        }
        index.push(PathBuf::from("/home/me/the needle.txt"), false);
        let started = std::time::Instant::now();
        let found = index.search("needle", 10);
        let took = started.elapsed();
        assert_eq!(found.len(), 1);
        eprintln!("100,001 names searched in {took:?}");
    }
}

#[cfg(test)]
mod measure {
    use super::*;

    /// Builds the index of `INDEX_ROOT` and searches it, saying how long each took.
    #[test]
    #[ignore]
    fn a_real_folder() {
        let root = PathBuf::from(std::env::var_os("INDEX_ROOT").expect("INDEX_ROOT"));
        let started = std::time::Instant::now();
        let index = Index::build(&[root], false, &AtomicBool::new(false), &AtomicUsize::new(0));
        let built = started.elapsed();
        let started = std::time::Instant::now();
        let found = index.search("readme", 500);
        eprintln!("{} entries indexed in {built:?}; \"readme\": {} found in {:?}", index.len(), found.len(), started.elapsed());
    }
}
