//! Sorting by several keys at once, each with its own direction: the sort chips (PLAN.md
//! section 3). Names compare naturally, so "file2" comes before "file10".

use crate::{Entry, listing::shown};
use rayon::prelude::*;
use std::{cmp::Ordering, ffi::OsStr, os::unix::ffi::OsStrExt as _, time::SystemTime};

/// What to sort by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// Folders before files (after them, descending).
    FoldersFirst,
    /// By type: the extension, with folders as their own type.
    Type,
    Size,
    Modified,
    Name,
}

impl Field {
    /// Every field, in the order chips are offered.
    pub const ALL: [Field; 5] = [
        Field::FoldersFirst,
        Field::Type,
        Field::Size,
        Field::Modified,
        Field::Name,
    ];

    /// What a chip for it says.
    pub fn label(self) -> &'static str {
        match self {
            Field::FoldersFirst => "Folders first",
            Field::Type => "Type",
            Field::Size => "Size",
            Field::Modified => "Date modified",
            Field::Name => "Name",
        }
    }
}

/// One sort chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortKey {
    pub field: Field,
    pub descending: bool,
}

impl SortKey {
    pub fn ascending(field: Field) -> Self {
        Self {
            field,
            descending: false,
        }
    }
}

/// What's compared for one entry, worked out once rather than in every comparison.
struct Keys<'a> {
    folder: bool,
    extension: String,
    size: u64,
    modified: Option<SystemTime>,
    name: String,
    raw: &'a [u8],
}

/// The order to show `entries` in, as their places, sorted by `keys` in turn. Name ties are
/// broken by the raw name, so the order is always the same.
pub fn sort_order(entries: &[Entry], keys: &[SortKey], case_sensitive: bool) -> Vec<u32> {
    let prepared: Vec<Keys> = entries
        .par_iter()
        .map(|entry| {
            let name = shown(&entry.name);
            let name = if case_sensitive {
                name.into_owned()
            } else {
                name.to_lowercase()
            };
            let folder = entry.is_folder();
            Keys {
                folder,
                extension: if folder {
                    String::new()
                } else {
                    extension(&entry.name)
                },
                size: entry.meta.map_or(0, |meta| meta.size),
                modified: entry.meta.and_then(|meta| meta.modified),
                name,
                raw: entry.name.as_bytes(),
            }
        })
        .collect();
    let mut order: Vec<u32> = (0..entries.len() as u32).collect();
    order.par_sort_by(|&a, &b| {
        let (a, b) = (&prepared[a as usize], &prepared[b as usize]);
        for key in keys {
            let order = match key.field {
                // Folders are the "smaller" ones, so they come first ascending.
                Field::FoldersFirst => b.folder.cmp(&a.folder),
                // Folders before any type of file.
                Field::Type => (!a.folder, &a.extension).cmp(&(!b.folder, &b.extension)),
                Field::Size => a.size.cmp(&b.size),
                Field::Modified => a.modified.cmp(&b.modified),
                Field::Name => natural_cmp(&a.name, &b.name),
            };
            let order = if key.descending {
                order.reverse()
            } else {
                order
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        natural_cmp(&a.name, &b.name).then_with(|| a.raw.cmp(b.raw))
    });
    order
}

/// The lowercase extension, without its dot: "" for none, and for dot files like ".bashrc".
fn extension(name: &OsStr) -> String {
    let name = name.as_bytes();
    match name.iter().rposition(|byte| *byte == b'.') {
        Some(0) | None => String::new(),
        Some(dot) => String::from_utf8_lossy(&name[dot + 1..]).to_lowercase(),
    }
}

/// Compares names as people read them: runs of digits by their value, so "file2" comes
/// before "file10", and "file02" next to "file2".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = chars.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        chars.next();
                    }
                    digits
                };
                let (x, y) = (take(&mut a), take(&mut b));
                let (tx, ty) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let order = tx
                    .len()
                    .cmp(&ty.len())
                    .then_with(|| tx.cmp(ty))
                    // Equal values: fewer leading zeros first.
                    .then_with(|| x.len().cmp(&y.len()));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Meta};
    use std::time::Duration;

    fn entry(name: &str, folder: bool, size: u64, age: u64) -> Entry {
        Entry {
            name: name.into(),
            kind: if folder { Kind::Folder } else { Kind::File },
            hidden: false,
            meta: Some(Meta {
                kind: if folder { Kind::Folder } else { Kind::File },
                is_folder: folder,
                size,
                modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - age)),
            }),
        }
    }

    fn sorted(entries: &[Entry], keys: &[SortKey]) -> Vec<String> {
        sort_order(entries, keys, false)
            .into_iter()
            .map(|at| entries[at as usize].name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn names_sort_naturally() {
        let mut names = vec!["file10", "file2", "File1", "file02", "a", "file1b"];
        names.sort_by(|a, b| natural_cmp(&a.to_lowercase(), &b.to_lowercase()));
        assert_eq!(names, ["a", "File1", "file1b", "file2", "file02", "file10"]);
    }

    #[test]
    fn chips_apply_in_turn_with_their_own_directions() {
        let entries = [
            entry("b.txt", false, 10, 5),
            entry("Photos", true, 0, 1),
            entry("a.png", false, 500, 3),
            entry("c.txt", false, 300, 2),
            entry("Music", true, 0, 4),
        ];
        let name = [SortKey::ascending(Field::Name)];
        assert_eq!(
            sorted(&entries, &name),
            ["a.png", "b.txt", "c.txt", "Music", "Photos"]
        );

        let folders_then_name = [
            SortKey::ascending(Field::FoldersFirst),
            SortKey::ascending(Field::Name),
        ];
        assert_eq!(
            sorted(&entries, &folders_then_name),
            ["Music", "Photos", "a.png", "b.txt", "c.txt"]
        );

        let folders_then_biggest = [
            SortKey::ascending(Field::FoldersFirst),
            SortKey {
                field: Field::Size,
                descending: true,
            },
        ];
        assert_eq!(
            sorted(&entries, &folders_then_biggest),
            ["Music", "Photos", "a.png", "c.txt", "b.txt"]
        );

        let type_then_newest = [
            SortKey::ascending(Field::Type),
            SortKey {
                field: Field::Modified,
                descending: true,
            },
        ];
        assert_eq!(
            sorted(&entries, &type_then_newest),
            ["Photos", "Music", "a.png", "c.txt", "b.txt"]
        );

        let files_first = [SortKey {
            field: Field::FoldersFirst,
            descending: true,
        }];
        assert_eq!(
            sorted(&entries, &files_first),
            ["a.png", "b.txt", "c.txt", "Music", "Photos"],
            "ties fall back to the name"
        );
    }

    #[test]
    fn entries_without_stats_yet_still_sort() {
        let mut entries = vec![entry("b", false, 1, 1), entry("a", false, 1, 1)];
        entries[0].meta = None;
        assert_eq!(
            sorted(&entries, &[SortKey::ascending(Field::Size)]),
            ["b", "a"]
        );
    }

    #[test]
    fn extensions() {
        assert_eq!(extension(OsStr::new("Photo.JPG")), "jpg");
        assert_eq!(extension(OsStr::new("archive.tar.gz")), "gz");
        assert_eq!(extension(OsStr::new(".bashrc")), "");
        assert_eq!(extension(OsStr::new("README")), "");
    }
}
