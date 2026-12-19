//! Copying and moving, on a thread of their own, with progress and cancelling. A copy goes to a
//! temporary name and is renamed into place once complete, so a cancelled or failed copy never
//! leaves half a file under the real name. Files are copied with `copy_file_range`, which lets
//! the kernel copy them (and Btrfs or XFS share their blocks instead).

use crate::actions::free_name;
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

/// Copy, or move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Copy,
    Move,
}

/// What happens when something of the same name is already where things go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnConflict {
    /// The new one takes its place (folders are merged, their files replaced).
    Replace,
    /// The one already there stays, and this one isn't copied or moved.
    Skip,
    /// Both stay: the new one gets a number, "notes 2.txt".
    KeepBoth,
}

/// How an operation is going, read by the window while it runs.
#[derive(Default)]
pub struct Progress {
    /// Bytes to copy in all, and copied so far.
    pub total: AtomicU64,
    pub done: AtomicU64,
    /// Asked to stop; it stops at the next chunk, cleaning up what it was writing.
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    /// What it did, once finished.
    pub outcome: Mutex<Option<Outcome>>,
    pub started: Mutex<Option<Instant>>,
}

impl Progress {
    /// From 0 to 1.
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.;
        }
        (self.done.load(Ordering::Relaxed) as f64 / total as f64).min(1.) as f32
    }

    /// Bytes a second so far.
    pub fn speed(&self) -> f64 {
        let started = *self.started.lock().unwrap();
        let seconds = started.map_or(0., |at| at.elapsed().as_secs_f64());
        if seconds < 0.2 {
            return 0.;
        }
        self.done.load(Ordering::Relaxed) as f64 / seconds
    }
}

/// What an operation did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Each top-level item done: where it was, and where it is now.
    pub done: Vec<(PathBuf, PathBuf)>,
    /// What went wrong, as messages for people.
    pub errors: Vec<String>,
    pub cancelled: bool,
}

/// The names among `sources` that something already has in `destination`: what to ask about
/// before starting. Moving something into the folder it's already in isn't a conflict.
pub fn conflicts(kind: OpKind, sources: &[PathBuf], destination: &Path) -> Vec<PathBuf> {
    sources
        .iter()
        .filter(|source| {
            let Some(name) = source.file_name() else {
                return false;
            };
            let target = destination.join(name);
            target.symlink_metadata().is_ok()
                && !(kind == OpKind::Move && source.parent() == Some(destination))
                && **source != target
        })
        .cloned()
        .collect()
}

/// Starts copying or moving `sources` into `destination`, on a thread of its own.
pub fn start(
    kind: OpKind,
    sources: Vec<PathBuf>,
    destination: PathBuf,
    on_conflict: OnConflict,
) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    let running = progress.clone();
    std::thread::Builder::new()
        .name("wayplorer-copy".into())
        .spawn(move || {
            let outcome = run(kind, &sources, &destination, on_conflict, &running);
            *running.outcome.lock().unwrap() = Some(outcome);
            running.finished.store(true, Ordering::Release);
        })
        .expect("a copying thread could not be started");
    progress
}

/// Does the whole operation here, and says what it did.
pub fn run(
    kind: OpKind,
    sources: &[PathBuf],
    destination: &Path,
    on_conflict: OnConflict,
    progress: &Progress,
) -> Outcome {
    *progress.started.lock().unwrap() = Some(Instant::now());
    let mut outcome = Outcome::default();
    // Only what has to be copied byte by byte counts toward the total.
    let total: u64 = sources
        .iter()
        .filter(|source| kind == OpKind::Copy || !same_device(source, destination))
        .map(|source| size_of_tree(source))
        .sum();
    progress.total.store(total.max(1), Ordering::Relaxed);
    for source in sources {
        if progress.cancel.load(Ordering::Relaxed) {
            outcome.cancelled = true;
            break;
        }
        let Some(name) = source.file_name() else {
            continue;
        };
        if destination.starts_with(source) {
            outcome
                .errors
                .push(format!("“{}” can't go inside itself", name.to_string_lossy()));
            continue;
        }
        let mut target = destination.join(name);
        let here_already = target.symlink_metadata().is_ok();
        if *source == target && kind == OpKind::Move {
            continue;
        }
        if here_already {
            match on_conflict {
                OnConflict::Skip => continue,
                OnConflict::KeepBoth => target = destination.join(free_name(destination, name)),
                OnConflict::Replace if *source == target => {
                    // Copying onto itself: keep both instead.
                    target = destination.join(free_name(destination, name));
                }
                OnConflict::Replace => {}
            }
        }
        let result = match kind {
            OpKind::Copy => copy_tree(source, &target, progress),
            OpKind::Move => move_item(source, &target, progress),
        };
        match result {
            Ok(()) => outcome.done.push((source.clone(), target)),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                outcome.cancelled = true;
                break;
            }
            Err(error) => outcome
                .errors
                .push(format!("{}: {error}", name.to_string_lossy())),
        }
    }
    outcome
}

fn same_device(a: &Path, folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    match (a.symlink_metadata(), folder.metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// The bytes of every file under `path`, or of `path` itself.
fn size_of_tree(path: &Path) -> u64 {
    let Ok(meta) = path.symlink_metadata() else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(path)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| size_of_tree(&entry.path()))
                    .sum()
            })
            .unwrap_or(0)
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

/// Moves `from` to `to`: a rename on the same drive, else a copy and then deleting `from`.
fn move_item(from: &Path, to: &Path, progress: &Progress) -> io::Result<()> {
    if to.symlink_metadata().map(|meta| meta.is_dir()).unwrap_or(false)
        && from.symlink_metadata()?.is_dir()
    {
        // Moving a folder onto one of the same name merges them.
        copy_tree(from, to, progress)?;
        return fs::remove_dir_all(from);
    }
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(rustix::io::Errno::XDEV.raw_os_error()) => {
            copy_tree(from, to, progress)?;
            if from.symlink_metadata()?.is_dir() {
                fs::remove_dir_all(from)
            } else {
                fs::remove_file(from)
            }
        }
        Err(error) => Err(error),
    }
}

/// Copies `from` to `to`, a folder with all that's in it (merging into one already there).
fn copy_tree(from: &Path, to: &Path, progress: &Progress) -> io::Result<()> {
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    let meta = from.symlink_metadata()?;
    if meta.file_type().is_symlink() {
        let link = fs::read_link(from)?;
        if to.symlink_metadata().is_ok() {
            fs::remove_file(to)?;
        }
        return std::os::unix::fs::symlink(link, to);
    }
    if meta.is_dir() {
        match fs::create_dir(to) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && to.is_dir() => {}
            Err(error) => return Err(error),
        }
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), progress)?;
        }
        fs::set_permissions(to, meta.permissions()).ok();
        return Ok(());
    }
    copy_file(from, to, &meta, progress)
}

/// Copies one file to a temporary name beside `to`, then renames it into place.
fn copy_file(from: &Path, to: &Path, meta: &fs::Metadata, progress: &Progress) -> io::Result<()> {
    let folder = to.parent().unwrap_or(Path::new("/"));
    let mut part_name = OsString::from(".");
    part_name.push(to.file_name().unwrap_or_default());
    part_name.push(".wayplorer-part");
    let part = folder.join(part_name);
    let written = (|| {
        let mut source = File::open(from)?;
        let mut target = File::create(&part)?;
        copy_bytes(&mut source, &mut target, progress)?;
        target.set_permissions(meta.permissions())?;
        if let Ok(modified) = meta.modified() {
            target.set_modified(modified).ok();
        }
        target.sync_data().ok();
        Ok::<_, io::Error>(())
    })();
    match written {
        Ok(()) => fs::rename(&part, to),
        Err(error) => {
            fs::remove_file(&part).ok();
            Err(error)
        }
    }
}

/// The bytes, by the kernel in large chunks where it can (`copy_file_range`), by reading and
/// writing where it can't, checking for cancelling between chunks.
fn copy_bytes(source: &mut File, target: &mut File, progress: &Progress) -> io::Result<()> {
    const CHUNK: usize = 16 * 1024 * 1024;
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        match rustix::fs::copy_file_range(&*source, None, &*target, None, CHUNK) {
            Ok(0) => return Ok(()),
            Ok(copied) => {
                progress.done.fetch_add(copied as u64, Ordering::Relaxed);
            }
            Err(error)
                if [
                    rustix::io::Errno::XDEV,
                    rustix::io::Errno::NOSYS,
                    rustix::io::Errno::INVAL,
                    rustix::io::Errno::OPNOTSUPP,
                ]
                .contains(&error) =>
            {
                return copy_by_reading(source, target, progress);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn copy_by_reading(source: &mut File, target: &mut File, progress: &Progress) -> io::Result<()> {
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let read = source.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        target.write_all(&buffer[..read])?;
        progress.done.fetch_add(read as u64, Ordering::Relaxed);
    }
}

/// Whether a name is one of this crate's temporary copies, hidden from listings.
pub fn is_partial_copy(name: &std::ffi::OsStr) -> bool {
    let name = name.as_bytes();
    name.starts_with(b".") && name.ends_with(b".wayplorer-part")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_now(kind: OpKind, sources: &[PathBuf], to: &Path, on: OnConflict) -> Outcome {
        run(kind, sources, to, on, &Progress::default())
    }

    #[test]
    fn copies_files_and_folders_with_progress() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        fs::create_dir_all(from.join("album/inner")).unwrap();
        fs::create_dir(&to).unwrap();
        fs::write(from.join("album/a.txt"), vec![1u8; 3000]).unwrap();
        fs::write(from.join("album/inner/b.txt"), b"bb").unwrap();
        std::os::unix::fs::symlink("a.txt", from.join("album/link")).unwrap();
        let progress = Progress::default();
        let outcome = run(OpKind::Copy, &[from.join("album")], &to, OnConflict::KeepBoth, &progress);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(fs::read(to.join("album/a.txt")).unwrap().len(), 3000);
        assert_eq!(fs::read(to.join("album/inner/b.txt")).unwrap(), b"bb");
        assert_eq!(fs::read_link(to.join("album/link")).unwrap(), Path::new("a.txt"));
        assert_eq!(progress.done.load(Ordering::Relaxed), 3002);
        assert_eq!(progress.fraction(), 1.);
        assert!(from.join("album/a.txt").exists(), "a copy leaves the original");
        // No temporary copy is left behind.
        assert!(fs::read_dir(to.join("album")).unwrap().flatten().all(|e| !is_partial_copy(&e.file_name())));
    }

    #[test]
    fn conflicts_are_kept_skipped_or_replaced() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(from.join("n.txt"), b"new").unwrap();
        fs::write(to.join("n.txt"), b"old").unwrap();
        let sources = [from.join("n.txt")];
        assert_eq!(conflicts(OpKind::Copy, &sources, &to), sources.to_vec());
        run_now(OpKind::Copy, &sources, &to, OnConflict::Skip);
        assert_eq!(fs::read(to.join("n.txt")).unwrap(), b"old");
        run_now(OpKind::Copy, &sources, &to, OnConflict::KeepBoth);
        assert_eq!(fs::read(to.join("n 2.txt")).unwrap(), b"new");
        run_now(OpKind::Copy, &sources, &to, OnConflict::Replace);
        assert_eq!(fs::read(to.join("n.txt")).unwrap(), b"new");
    }

    #[test]
    fn moving_renames_and_refuses_to_go_inside_itself() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        fs::create_dir_all(from.join("box")).unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(from.join("box/x"), b"x").unwrap();
        let outcome = run_now(OpKind::Move, &[from.join("box")], &to, OnConflict::KeepBoth);
        assert_eq!(outcome.done, [(from.join("box"), to.join("box"))]);
        assert!(!from.join("box").exists());
        assert_eq!(fs::read(to.join("box/x")).unwrap(), b"x");
        let inside = run_now(OpKind::Copy, &[to.join("box")], &to.join("box"), OnConflict::KeepBoth);
        assert_eq!(inside.errors.len(), 1);
        // Moving into the folder it's already in does nothing.
        let same = run_now(OpKind::Move, &[to.join("box")], &to, OnConflict::KeepBoth);
        assert!(same.done.is_empty() && same.errors.is_empty());
    }

    #[test]
    fn copying_into_the_same_folder_keeps_both() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("doc.md"), b"d").unwrap();
        let outcome = run_now(
            OpKind::Copy,
            &[root.path().join("doc.md")],
            root.path(),
            OnConflict::Replace,
        );
        assert_eq!(outcome.done[0].1, root.path().join("doc 2.md"));
    }

    #[test]
    fn a_cancelled_copy_leaves_nothing_half_written() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("big"), vec![7u8; 1024]).unwrap();
        let to = root.path().join("to");
        fs::create_dir(&to).unwrap();
        let progress = Progress::default();
        progress.cancel.store(true, Ordering::Relaxed);
        let outcome = run(OpKind::Copy, &[root.path().join("big")], &to, OnConflict::KeepBoth, &progress);
        assert!(outcome.cancelled);
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
    }
}
