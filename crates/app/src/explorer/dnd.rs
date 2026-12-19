//! Drag and drop: files dragged between folders, tabs and the sidebar, out to other apps, and
//! in from them. Same drive moves, another drive copies; Ctrl copies, Shift moves. Hovering a
//! folder with a drag for a moment opens it.

use super::*;
use waykit::{Div, DragMoveEvent, ExternalPaths, Stateful};
use wayplorer_fs::OpKind;

/// How long a drag hovers a folder before it opens.
const SPRING: Duration = Duration::from_millis(900);

/// Files being dragged, and what the drag shows.
#[derive(Clone)]
pub(super) struct FileDrag {
    pub(super) paths: Vec<PathBuf>,
    label: SharedString,
}


impl Explorer {
    /// What dragging the entry at `at` drags: the whole selection if it's in it, else itself.
    fn drag_of(&self, at: u32) -> FileDrag {
        let paths: Vec<PathBuf> = if self.selected.contains(&at) {
            self.selected
                .iter()
                .map(|&at| self.path.join(&self.entries[at as usize].name))
                .collect()
        } else {
            vec![self.path.join(&self.entries[at as usize].name)]
        };
        let label = if paths.len() == 1 {
            display_name(&paths[0]).into_owned()
        } else {
            format!("{} items", paths.len())
        };
        FileDrag {
            paths,
            label: label.into(),
        }
    }

    /// Copies or moves `paths` into `destination`: moving on the same drive, copying across
    /// drives, Ctrl always copying and Shift always moving.
    pub(super) fn drop_files(
        &mut self,
        paths: Vec<PathBuf>,
        destination: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use std::os::unix::fs::MetadataExt as _;
        self.spring = None;
        // Dropped on the Trash: moved to it properly, so they can be put back.
        if destination == wayplorer_fs::trash_files() {
            let mut trashed = Vec::new();
            let mut failed = Vec::new();
            for path in paths.into_iter().filter(|path| !wayplorer_fs::is_in_trash(path)) {
                match wayplorer_fs::move_to_trash(&path) {
                    Ok(in_trash) => trashed.push((path, in_trash)),
                    Err(error) => failed.push(format!("{}: {error}", display_name(&path))),
                }
            }
            if !trashed.is_empty() {
                self.push_undo(Undo::Trashed(trashed));
            }
            if let Some(first) = failed.first() {
                self.message = Some(format!("Couldn't move it to the Trash. {first}").into());
            }
            self.refresh(window, cx);
            return;
        }
        // Dropped where they already are, or onto themselves: nothing to do.
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| path.parent() != Some(destination.as_path()) && *path != destination)
            .collect();
        if paths.is_empty() {
            return;
        }
        let keys = window.modifiers();
        let same_drive = |path: &PathBuf| {
            match (path.symlink_metadata(), destination.metadata()) {
                (Ok(a), Ok(b)) => a.dev() == b.dev(),
                _ => false,
            }
        };
        let kind = if keys.control {
            OpKind::Copy
        } else if keys.shift || paths.iter().all(same_drive) {
            OpKind::Move
        } else {
            OpKind::Copy
        };
        self.begin(kind, paths, destination, cx);
    }

    /// Makes an item draggable (out to other apps too), and a folder a place to drop on.
    pub(super) fn dnd_item(
        &self,
        element: Stateful<Div>,
        at: u32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let entry = &self.entries[at as usize];
        let element = element
            .on_drag(self.drag_of(at), |drag, at, _, cx| drag_chip(drag.label.clone(), at, cx))
            .external_drag_payload(|drag: &FileDrag, _, _| {
                Some(ExternalDragPayload::Files(FileDragPaths::new(
                    drag.paths.iter().map(|path| (path.clone(), path.is_dir())),
                )))
            });
        if entry.is_folder() {
            let folder = self.path.join(&entry.name);
            self.drop_target(element, folder, true, true, cx)
        } else {
            element
        }
    }

    /// Makes `element` a place to drop files into `folder`, from here or from other apps. With
    /// `light`, it lights up while something is over it (not the area behind the files, so only
    /// the folder under the pointer does), but never for a folder being dragged onto itself.
    /// With `spring`, hovering it with a drag opens it.
    pub(super) fn drop_target<E>(
        &self,
        element: E,
        folder: PathBuf,
        spring: bool,
        light: bool,
        cx: &Context<Self>,
    ) -> E
    where
        E: InteractiveElement + 'static,
    {
        let highlight = cx.theme().selection;
        let (inside, outside, archived, itself, springing) =
            (folder.clone(), folder.clone(), folder.clone(), folder.clone(), folder);
        let element = if light {
            element
                .on_drag_over::<FileDrag>(move |style, drag: &FileDrag, _, _| {
                    if drag.paths.contains(&itself) {
                        style
                    } else {
                        style.bg(highlight)
                    }
                })
                .on_drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(highlight))
                .on_drag_over::<ArchiveDrag>(move |style, _, _, _| style.bg(highlight))
        } else {
            element
        };
        let element = element
            .on_drop(cx.listener(move |this, drag: &FileDrag, window, cx| {
                this.drop_files(drag.paths.clone(), inside.clone(), window, cx)
            }))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                this.drop_files(paths.paths().to_vec(), outside.clone(), window, cx)
            }))
            // A file from an archive's preview: taken out, then copied in.
            .on_drop(cx.listener(move |this, drag: &ArchiveDrag, window, cx| {
                match crate::archive::extract(&drag.archive, &drag.name) {
                    Ok(taken) => this.drop_files(vec![taken], archived.clone(), window, cx),
                    Err(error) => {
                        this.message = Some(format!("Couldn't take it out: {error}").into());
                        cx.notify();
                    }
                }
            }));
        if !spring {
            return element;
        }
        element.on_drag_move(cx.listener(move |this, event: &DragMoveEvent<FileDrag>, window, cx| {
            if !event.bounds.contains(&event.event.position) {
                if this.spring.as_ref().is_some_and(|(path, _)| *path == springing) {
                    this.spring = None;
                }
                return;
            }
            match &this.spring {
                Some((path, since)) if *path == springing => {
                    if since.elapsed() >= SPRING {
                        this.spring = None;
                        this.go(springing.clone(), window, cx);
                    }
                }
                _ => this.spring = Some((springing.clone(), Instant::now())),
            }
        }))
    }
}
