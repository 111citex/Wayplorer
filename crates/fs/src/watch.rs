//! Telling when a folder changes, so what's shown follows what other apps do in it.

use inotify::{Inotify, WatchMask};
use std::{io, path::Path};

/// Watches one folder's own entries (not what's inside its folders).
pub struct FolderWatch {
    inotify: Inotify,
    buffer: Vec<u8>,
}

impl FolderWatch {
    pub fn new(folder: &Path) -> io::Result<Self> {
        let inotify = Inotify::init()?;
        inotify.watches().add(
            folder,
            WatchMask::CREATE
                | WatchMask::DELETE
                | WatchMask::MOVED_FROM
                | WatchMask::MOVED_TO
                | WatchMask::CLOSE_WRITE
                | WatchMask::ATTRIB
                | WatchMask::DELETE_SELF
                | WatchMask::MOVE_SELF,
        )?;
        Ok(Self {
            inotify,
            buffer: vec![0; 4096],
        })
    }

    /// Whether anything changed since the last call. Never waits.
    pub fn changed(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.inotify.read_events(&mut self.buffer) {
                Ok(events) => {
                    let mut any = false;
                    for _ in events {
                        any = true;
                    }
                    if !any {
                        break;
                    }
                    changed = true;
                }
                Err(_) => break,
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_removed_files_are_told() {
        let folder = tempfile::tempdir().unwrap();
        let mut watch = FolderWatch::new(folder.path()).unwrap();
        assert!(!watch.changed());
        std::fs::write(folder.path().join("new.txt"), b"x").unwrap();
        assert!(watch.changed());
        assert!(!watch.changed(), "told once");
        std::fs::remove_file(folder.path().join("new.txt")).unwrap();
        assert!(watch.changed());
    }
}
