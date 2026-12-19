//! Wayplorer's file system layer: listing folders without blocking, sorting, hidden files,
//! reading what's typed in the address bar, and opening files with their default app.
//!
//! Nothing here touches the UI, so all of it is tested without a window.

mod actions;
mod listing;
mod ops;
mod open;
mod path;
mod places;
mod sort;
mod watch;

pub use actions::{
    Measure, delete_forever, new_file, empty_trash, free_name, is_in_trash, measure, move_to_trash, new_folder, open_terminal,
    rename, restore_from_trash, trash_files,
};
pub use ops::{OnConflict, OpKind, Outcome, Progress, conflicts, is_partial_copy, run, start};
pub use listing::{Entry, Kind, ListEvent, Listing, Meta, RealFs, Source, list};
pub use open::open_with_default_app;
pub use places::{Drive, Place, Space, drives, space, templates, templates_folder, user_folders};
pub use path::{display_name, resolve_typed_path};
pub use sort::{Field, SortKey, natural_cmp, sort_order};
pub use watch::FolderWatch;
