//! Listing a folder on threads of its own: names first, in batches, then sizes and dates. The
//! window never waits on the disk, and a folder that stops answering (a dead network mount)
//! shows up as a stall the window can tell, instead of a freeze.

use rayon::prelude::*;
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    io,
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime},
};

/// How many names go in one batch to the window.
const NAMES_BATCH: usize = 2_048;
/// How many entries one thread stats before it sends what it found.
const STATS_BATCH: usize = 512;

/// What a folder entry is, as far as the listing knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    File,
    /// A symbolic link. [`Meta::is_folder`] says whether it leads to a folder.
    Link,
    /// A device, socket or pipe.
    Other,
    /// The file system didn't say; the stat that follows does.
    Unknown,
}

/// One entry of a folder. Its name is the raw bytes Linux allows, valid UTF-8 or not.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    /// A dot file, or named in the folder's `.hidden` file.
    pub hidden: bool,
    /// Size and dates, once they're known.
    pub meta: Option<Meta>,
}

impl Entry {
    /// Whether it's a folder, or a link that leads to one.
    pub fn is_folder(&self) -> bool {
        match (&self.meta, self.kind) {
            (Some(meta), _) => meta.is_folder,
            (None, kind) => kind == Kind::Folder,
        }
    }
}

/// What a stat found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    /// What it is, which may be news when the listing said [`Kind::Unknown`].
    pub kind: Kind,
    /// Whether it's a folder, following a link.
    pub is_folder: bool,
    /// In bytes; for a link, the size of what it leads to.
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Where listings come from: the real file system, or a test's own.
pub trait Source: Send + Sync + 'static {
    /// The folder's names and what the file system says they are.
    fn read_dir(
        &self,
        path: &Path,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<(OsString, Kind)>> + Send>>;
    /// Size, dates and what it is, for one entry.
    fn stat(&self, path: &Path) -> io::Result<Meta>;
    /// The folder's `.hidden` file, if it has one.
    fn hidden_names(&self, folder: &Path) -> Option<Vec<u8>>;
}

/// The real file system.
#[derive(Clone, Copy, Debug, Default)]
pub struct RealFs;

impl Source for RealFs {
    fn read_dir(
        &self,
        path: &Path,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<(OsString, Kind)>> + Send>> {
        let entries = std::fs::read_dir(path)?;
        Ok(Box::new(entries.map(|entry| {
            let entry = entry?;
            // The type comes with the name on most file systems, without a stat.
            let kind = entry
                .file_type()
                .map_or(Kind::Unknown, |kind| kind_of(&kind));
            Ok((entry.file_name(), kind))
        })))
    }

    fn stat(&self, path: &Path) -> io::Result<Meta> {
        let own = std::fs::symlink_metadata(path)?;
        let kind = kind_of(&own.file_type());
        // A link reports what it leads to; a broken one, itself.
        let shown = if kind == Kind::Link {
            std::fs::metadata(path).unwrap_or(own)
        } else {
            own
        };
        Ok(Meta {
            kind,
            is_folder: shown.is_dir(),
            size: if shown.is_dir() { 0 } else { shown.len() },
            modified: shown.modified().ok(),
        })
    }

    fn hidden_names(&self, folder: &Path) -> Option<Vec<u8>> {
        std::fs::read(folder.join(".hidden")).ok()
    }
}

fn kind_of(kind: &std::fs::FileType) -> Kind {
    if kind.is_symlink() {
        Kind::Link
    } else if kind.is_dir() {
        Kind::Folder
    } else if kind.is_file() {
        Kind::File
    } else {
        Kind::Other
    }
}

/// What a listing reports, in this order: names, then the end of names, then stats, then done.
#[derive(Debug)]
pub enum ListEvent {
    /// More entries, in the order the file system gave them. Their place in the whole list
    /// is what [`ListEvent::Stats`] refers to.
    Names(Vec<Entry>),
    /// All names are in.
    NamesDone,
    /// Sizes and dates for entries, by their place.
    Stats(Vec<(usize, Meta)>),
    /// Everything is in.
    Done,
    /// The folder couldn't be read.
    Failed(io::Error),
}

/// A folder being listed. Dropping it stops the work: a listing stuck in the kernel (a dead
/// mount) is left to finish on its own thread, never waited for.
pub struct Listing {
    path: PathBuf,
    events: mpsc::Receiver<ListEvent>,
    stop: Arc<AtomicBool>,
    last_heard: Instant,
    finished: bool,
}

impl Listing {
    /// The folder.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What's arrived since the last call, without waiting.
    pub fn poll(&mut self) -> Vec<ListEvent> {
        let mut events = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    if matches!(event, ListEvent::Done | ListEvent::Failed(_)) {
                        self.finished = true;
                    }
                    events.push(event);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finished = true;
                    break;
                }
            }
        }
        if !events.is_empty() {
            self.last_heard = Instant::now();
        }
        events
    }

    /// Whether it's done, or failed.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Whether nothing has come for `limit` while it isn't finished: the folder isn't
    /// answering. It may still answer later; [`Listing::poll`] keeps working.
    pub fn is_stalled(&self, limit: Duration) -> bool {
        !self.finished && self.last_heard.elapsed() >= limit
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Starts listing `path` from `source`, on threads of its own.
pub fn list(path: impl Into<PathBuf>, source: Arc<dyn Source>) -> Listing {
    let path = path.into();
    let (send, events) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    {
        let path = path.clone();
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("wayplorer-list".into())
            .spawn(move || run(&path, &*source, &send, &stop))
            .expect("a listing thread could not be started");
    }
    Listing {
        path,
        events,
        stop,
        last_heard: Instant::now(),
        finished: false,
    }
}

fn run(path: &Path, source: &dyn Source, send: &mpsc::Sender<ListEvent>, stop: &AtomicBool) {
    let hidden: HashSet<Vec<u8>> = source
        .hidden_names(path)
        .map(|names| {
            names
                .split(|byte| *byte == b'\n')
                .filter(|name| !name.is_empty())
                .map(<[u8]>::to_vec)
                .collect()
        })
        .unwrap_or_default();
    let names = match source.read_dir(path) {
        Ok(names) => names,
        Err(error) => {
            send.send(ListEvent::Failed(error)).ok();
            return;
        }
    };

    // Names first, in batches, so the window shows them before any stat.
    let mut all: Vec<(OsString, Kind)> = Vec::new();
    let mut batch = Vec::with_capacity(NAMES_BATCH);
    for name in names {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        // An entry that vanished or can't be read is left out, not the whole folder.
        let Ok((name, kind)) = name else { continue };
        // A copy still being written isn't shown until it's renamed into place.
        if crate::ops::is_partial_copy(&name) {
            continue;
        }
        let bytes = name.as_bytes();
        batch.push(Entry {
            hidden: bytes.first() == Some(&b'.') || hidden.contains(bytes),
            name: name.clone(),
            kind,
            meta: None,
        });
        all.push((name, kind));
        if batch.len() == NAMES_BATCH
            && send
                .send(ListEvent::Names(std::mem::replace(
                    &mut batch,
                    Vec::with_capacity(NAMES_BATCH),
                )))
                .is_err()
        {
            return;
        }
    }
    if (!batch.is_empty() && send.send(ListEvent::Names(batch)).is_err())
        || send.send(ListEvent::NamesDone).is_err()
    {
        return;
    }

    // Then sizes and dates, in parallel.
    all.par_iter()
        .enumerate()
        .chunks(STATS_BATCH)
        .for_each(|chunk| {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let found: Vec<(usize, Meta)> = chunk
                .into_iter()
                .filter_map(|(at, (name, _))| {
                    source.stat(&path.join(name)).ok().map(|meta| (at, meta))
                })
                .collect();
            send.send(ListEvent::Stats(found)).ok();
        });
    if !stop.load(Ordering::Relaxed) {
        send.send(ListEvent::Done).ok();
    }
}

/// An entry's name as text, for showing: names that aren't valid UTF-8 get replacement
/// marks, while the entry keeps its real bytes for opening, renaming and copying.
pub(crate) fn shown(name: &OsStr) -> std::borrow::Cow<'_, str> {
    name.to_string_lossy()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt as _;

    /// Lists `path` to the end, waiting at most `limit`.
    fn list_all(path: &Path, limit: Duration) -> (Vec<Entry>, Duration, Duration) {
        let started = Instant::now();
        let mut listing = list(path, Arc::new(RealFs));
        let mut entries: Vec<Entry> = Vec::new();
        let mut names_done = None;
        while !listing.is_finished() {
            assert!(started.elapsed() < limit, "the listing took too long");
            for event in listing.poll() {
                match event {
                    ListEvent::Names(names) => entries.extend(names),
                    ListEvent::NamesDone => names_done = Some(started.elapsed()),
                    ListEvent::Stats(stats) => {
                        for (at, meta) in stats {
                            entries[at].meta = Some(meta);
                        }
                    }
                    ListEvent::Done => {}
                    ListEvent::Failed(error) => panic!("the listing failed: {error}"),
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        (entries, names_done.unwrap(), started.elapsed())
    }

    #[test]
    fn a_folder_lists_its_names_kinds_sizes_and_hidden_files() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        std::fs::write(at.join("notes.txt"), b"hello").unwrap();
        std::fs::create_dir(at.join("photos")).unwrap();
        std::fs::write(at.join(".config"), b"").unwrap();
        std::fs::write(at.join("build.log"), b"12345678").unwrap();
        std::fs::write(at.join(".hidden"), b"build.log\n").unwrap();
        std::os::unix::fs::symlink(at.join("photos"), at.join("pictures")).unwrap();
        std::os::unix::fs::symlink(at.join("gone"), at.join("broken")).unwrap();

        let (entries, ..) = list_all(at, Duration::from_secs(5));
        let get = |name: &str| entries.iter().find(|e| e.name == name).unwrap();
        assert_eq!(entries.len(), 7);
        assert!(
            entries.iter().all(|e| e.meta.is_some()),
            "every entry was stat'ed"
        );
        assert_eq!(get("notes.txt").kind, Kind::File);
        assert_eq!(get("notes.txt").meta.unwrap().size, 5);
        assert!(get("photos").is_folder());
        assert_eq!(get("pictures").kind, Kind::Link);
        assert!(
            get("pictures").is_folder(),
            "a link to a folder counts as one"
        );
        assert!(!get("broken").is_folder(), "a broken link is still listed");
        assert!(get(".config").hidden, "dot files are hidden");
        assert!(get("build.log").hidden, "names in .hidden are hidden");
        assert!(!get("notes.txt").hidden);
    }

    #[test]
    fn a_hundred_thousand_files_list_names_first() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        for n in 0..100_000 {
            std::fs::File::create(at.join(format!("file {n}"))).unwrap();
        }
        let (entries, names, all) = list_all(at, Duration::from_secs(60));
        assert_eq!(entries.len(), 100_000);
        assert!(entries.iter().all(|e| e.meta.is_some()));
        assert!(names <= all);
        eprintln!("100,000 files: names in {names:?}, everything in {all:?}");
    }

    #[test]
    fn names_that_arent_utf8_keep_their_bytes() {
        let folder = tempfile::tempdir().unwrap();
        let name = OsString::from_vec(b"caf\xe9 menu.txt".to_vec());
        std::fs::write(folder.path().join(&name), b"x").unwrap();
        let (entries, ..) = list_all(folder.path(), Duration::from_secs(5));
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].name, name,
            "the real bytes, for opening and renaming"
        );
        assert_eq!(entries[0].meta.unwrap().size, 1);
        assert_eq!(shown(&entries[0].name), "caf\u{fffd} menu.txt");
    }

    #[test]
    fn a_missing_folder_fails_instead_of_hanging() {
        let (_, ..) = (0, 0, 0);
        let mut listing = list("/no/such/folder/here", Arc::new(RealFs));
        let started = Instant::now();
        loop {
            let events = listing.poll();
            if let Some(ListEvent::Failed(error)) = events.into_iter().next() {
                assert_eq!(error.kind(), io::ErrorKind::NotFound);
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(listing.is_finished());
    }

    /// A file system that never answers, as a dead network mount does.
    struct Stuck(Arc<AtomicBool>);

    impl Source for Stuck {
        fn read_dir(
            &self,
            _: &Path,
        ) -> io::Result<Box<dyn Iterator<Item = io::Result<(OsString, Kind)>> + Send>> {
            while !self.0.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(Box::new(std::iter::once(Ok(("late".into(), Kind::File)))))
        }
        fn stat(&self, _: &Path) -> io::Result<Meta> {
            Ok(Meta {
                kind: Kind::File,
                is_folder: false,
                size: 0,
                modified: None,
            })
        }
        fn hidden_names(&self, _: &Path) -> Option<Vec<u8>> {
            None
        }
    }

    #[test]
    fn a_folder_that_doesnt_answer_stalls_without_blocking() {
        let answer = Arc::new(AtomicBool::new(false));
        let mut listing = list("/mnt/dead", Arc::new(Stuck(answer.clone())));
        let started = Instant::now();
        assert!(listing.poll().is_empty(), "polling never waits");
        assert!(started.elapsed() < Duration::from_millis(50));
        assert!(!listing.is_stalled(Duration::from_millis(100)));
        std::thread::sleep(Duration::from_millis(150));
        assert!(listing.poll().is_empty());
        assert!(
            listing.is_stalled(Duration::from_millis(100)),
            "it says it isn't answering"
        );

        // If the mount wakes up, the listing carries on.
        answer.store(true, Ordering::Relaxed);
        let mut names = 0;
        while !listing.is_finished() {
            for event in listing.poll() {
                if let ListEvent::Names(batch) = event {
                    names += batch.len();
                }
            }
            assert!(started.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(names, 1);
        assert!(!listing.is_stalled(Duration::from_millis(100)));
    }

    #[test]
    fn dropping_a_stuck_listing_returns_at_once() {
        let listing = list(
            "/mnt/dead",
            Arc::new(Stuck(Arc::new(AtomicBool::new(false)))),
        );
        let started = Instant::now();
        drop(listing);
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "nothing waits for the thread"
        );
    }
}
