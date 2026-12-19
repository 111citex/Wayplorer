//! Keeping the index up to date while the app runs: inotify on every folder in it, so a file
//! made, removed or renamed anywhere in the home folder shows in results within a moment,
//! without walking everything again.

use std::{
    collections::HashMap,
    ffi::OsStr,
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};

use crate::{Found, Index, SKIPPED, walk};

/// What changed: something new (a folder brings what's in it), or something gone (with all
/// that was in it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Added(Found),
    Removed(PathBuf),
}

fn mask() -> WatchMask {
    WatchMask::CREATE | WatchMask::DELETE | WatchMask::MOVED_FROM | WatchMask::MOVED_TO | WatchMask::ONLYDIR
}

/// Whether a name below `root` is one the index leaves out.
fn left_out(root: &Path, path: &Path, hidden: bool) -> bool {
    let Some(name) = path.file_name() else { return true };
    if !hidden && name.as_bytes().first() == Some(&b'.') {
        return true;
    }
    let relative = path.strip_prefix(root).unwrap_or(path);
    SKIPPED.iter().any(|skipped| relative == Path::new(skipped) || name == OsStr::new(skipped))
}

/// Watches every folder of `index` under `root`, on a thread of its own, sending what changes
/// to `changed` in batches, until `stop` is set.
pub fn watch(
    index: &Index,
    root: PathBuf,
    hidden: bool,
    stop: Arc<AtomicBool>,
    changed: impl Fn(Vec<Change>) + Send + 'static,
) -> std::io::Result<()> {
    let mut folders: Vec<PathBuf> = vec![root.clone()];
    folders.extend(index.folders().map(Path::to_path_buf));
    let mut inotify = Inotify::init()?;
    std::thread::Builder::new().name("wayplorer-index-watch".into()).spawn(move || {
        let mut watched: HashMap<WatchDescriptor, PathBuf> = HashMap::new();
        for folder in folders {
            if let Ok(watch) = inotify.watches().add(&folder, mask()) {
                watched.insert(watch, folder);
            }
        }
        let mut buffer = vec![0; 64 * 1024];
        while !stop.load(Ordering::Relaxed) {
            let events = match inotify.read_events(&mut buffer) {
                Ok(events) => events,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                Err(_) => break,
            };
            let mut batch = Vec::new();
            let mut new_folders = Vec::new();
            for event in events {
                let (Some(folder), Some(name)) = (watched.get(&event.wd), event.name) else { continue };
                let path = folder.join(name);
                if left_out(&root, &path, hidden) {
                    continue;
                }
                let is_folder = event.mask.contains(EventMask::ISDIR);
                if event.mask.intersects(EventMask::DELETE | EventMask::MOVED_FROM) {
                    batch.push(Change::Removed(path));
                } else if event.mask.intersects(EventMask::CREATE | EventMask::MOVED_TO) {
                    batch.push(Change::Added(Found { path: path.clone(), folder: is_folder }));
                    if is_folder {
                        new_folders.push(path);
                    }
                }
            }
            // A folder that came brings what's in it, and is watched from now on.
            for folder in new_folders {
                if let Ok(watch) = inotify.watches().add(&folder, mask()) {
                    watched.insert(watch, folder.clone());
                }
                let mut inside = Vec::new();
                walk(&root, &folder, hidden, &AtomicBool::new(false), &AtomicUsize::new(0), &mut inside);
                for (path, is_folder) in inside {
                    if is_folder && let Ok(watch) = inotify.watches().add(&path, mask()) {
                        watched.insert(watch, path.clone());
                    }
                    batch.push(Change::Added(Found { path, folder: is_folder }));
                }
            }
            if !batch.is_empty() {
                changed(batch);
            }
        }
    })?;
    Ok(())
}

/// What's changed since the index was built, kept beside it: searched along with it.
#[derive(Default, Clone)]
pub struct Changes {
    added: Vec<Found>,
    removed: Vec<PathBuf>,
}

impl Changes {
    pub fn apply(&mut self, changes: Vec<Change>) {
        for change in changes {
            match change {
                Change::Added(found) => {
                    self.removed.retain(|gone| *gone != found.path);
                    if !self.added.iter().any(|known| known.path == found.path) {
                        self.added.push(found);
                    }
                }
                Change::Removed(path) => {
                    self.added.retain(|known| !known.path.starts_with(&path));
                    self.removed.push(path);
                }
            }
        }
    }

    /// Whether `path` is gone, or what it's in is.
    pub fn is_gone(&self, path: &Path) -> bool {
        self.removed.iter().any(|gone| path.starts_with(gone))
            && !self.added.iter().any(|known| known.path == path)
    }

    /// What's been added whose names have `query` in them (any case), that `keep` passes.
    pub fn added_matching<'a>(
        &'a self,
        query: &'a str,
        keep: impl Fn(&Found) -> bool + 'a,
    ) -> impl Iterator<Item = &'a Found> + 'a {
        let query = query.trim().to_lowercase();
        self.added.iter().filter(move |found| {
            found
                .path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().to_lowercase().contains(&query))
                && keep(found)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn changes_arrive_and_are_searched() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("docs")).unwrap();
        std::fs::write(root.path().join("docs/old.txt"), "x").unwrap();
        let index = Index::build(
            &[root.path().to_path_buf()],
            false,
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
        );
        let seen: Arc<Mutex<Changes>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let seen = seen.clone();
            watch(&index, root.path().to_path_buf(), false, stop.clone(), move |changes| {
                seen.lock().unwrap().apply(changes)
            })
            .unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        std::fs::rename(root.path().join("docs/old.txt"), root.path().join("docs/renamed.txt")).unwrap();
        std::fs::create_dir_all(root.path().join("docs/new/deep")).unwrap();
        std::fs::write(root.path().join("docs/new/deep/inside.md"), "x").unwrap();
        // Within a second.
        let mut waited = 0;
        loop {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
            let seen = seen.lock().unwrap();
            let renamed = seen.added_matching("renamed", |_| true).count() == 1;
            let inside = seen.added_matching("inside", |_| true).count() == 1;
            if (renamed && inside) || waited >= 1500 {
                assert!(renamed && inside, "after {waited} ms");
                assert!(seen.is_gone(&root.path().join("docs/old.txt")));
                assert!(!seen.is_gone(&root.path().join("docs/renamed.txt")));
                break;
            }
        }
        stop.store(true, Ordering::Relaxed);
    }
}
