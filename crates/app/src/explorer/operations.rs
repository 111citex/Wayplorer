//! Cut, copy, paste and duplicate, through the system's clipboard (so it works with other file
//! managers), the question when names clash, operations running with their progress, and undo
//! and redo.

use super::*;
use waykit::{
    ClipboardEntry, ClipboardFileOperation, ClipboardItem, ExternalPaths,
    components::{Alert, AlertButton, AlertRole},
};
use wayplorer_fs::{
    OnConflict, OpKind, Progress, conflicts, move_to_trash, rename, restore_from_trash,
};

/// Something that can be undone, and undoing it gives what redoes it.
#[derive(Clone, Debug)]
pub(super) enum Undo {
    Renamed { folder: PathBuf, from: OsString, to: OsString },
    /// A new folder, or copies: undoing moves them to the Trash.
    Made(Vec<PathBuf>),
    /// Moved to the Trash: where each was, and where it is in the Trash.
    Trashed(Vec<(PathBuf, PathBuf)>),
    /// Put back from the Trash: undoing sends them back.
    Untrashed(Vec<PathBuf>),
    /// Moved: from, to.
    Moved(Vec<(PathBuf, PathBuf)>),
}

/// An operation waiting for an answer about clashing names.
pub(super) struct Asking {
    kind: OpKind,
    sources: Vec<PathBuf>,
    destination: PathBuf,
    clashing: usize,
    first: String,
}

/// An operation under way.
pub(super) struct Running {
    kind: OpKind,
    count: usize,
    destination: PathBuf,
    progress: Arc<Progress>,
}

use std::ffi::OsString;

impl Explorer {
    /// Puts the selection on the clipboard, to be copied (or moved, for `cut`) where it's
    /// pasted, here or in another file manager.
    pub(super) fn copy_selection(&mut self, cut: bool, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self
            .selected
            .iter()
            .map(|&at| self.path.join(&self.entries[at as usize].name))
            .collect();
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(paths.into()))],
            file_operation: if cut {
                ClipboardFileOperation::Cut
            } else {
                ClipboardFileOperation::Copy
            },
        });
        self.message = Some(
            format!(
                "{} {} — paste them where they should go",
                if cut { "Cut" } else { "Copied" },
                if count == 1 { "1 item".into() } else { format!("{count} items") }
            )
            .into(),
        );
        cx.notify();
    }

    /// The files on the clipboard, and whether they were cut.
    pub(super) fn clipboard_files(&self, cx: &App) -> Option<(Vec<PathBuf>, bool)> {
        let item = cx.read_from_clipboard()?;
        let cut = item.file_operation == ClipboardFileOperation::Cut;
        let paths: Vec<PathBuf> = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
                _ => None,
            })
            .flatten()
            .collect();
        (!paths.is_empty()).then_some((paths, cut))
    }

    /// Pastes the clipboard's files into `destination`.
    pub(super) fn paste_into(&mut self, destination: PathBuf, cx: &mut Context<Self>) {
        let Some((paths, cut)) = self.clipboard_files(cx) else {
            self.message = Some("Nothing to paste: copy some files first".into());
            cx.notify();
            return;
        };
        let kind = if cut { OpKind::Move } else { OpKind::Copy };
        self.begin(kind, paths, destination, cx);
        if cut {
            // Moved once, they're not on the clipboard to move again.
            cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        }
    }

    /// Copies the selection beside itself: "notes 2.txt".
    pub(super) fn duplicate_selection(&mut self, cx: &mut Context<Self>) {
        let paths = self.selected_paths_all();
        if !paths.is_empty() {
            let here = self.path.clone();
            self.start_op(OpKind::Copy, paths, here, OnConflict::KeepBoth, cx);
        }
    }

    pub(super) fn selected_paths_all(&self) -> Vec<PathBuf> {
        self.selected
            .iter()
            .map(|&at| self.path.join(&self.entries[at as usize].name))
            .collect()
    }

    /// Starts copying or moving, asking first if names clash.
    pub(super) fn begin(
        &mut self,
        kind: OpKind,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let clashing = conflicts(kind, &sources, &destination);
        // Copying into the folder things are already in always keeps both.
        let into_itself = kind == OpKind::Copy
            && clashing.iter().all(|source| source.parent() == Some(&destination));
        if clashing.is_empty() || into_itself {
            self.start_op(kind, sources, destination, OnConflict::KeepBoth, cx);
            return;
        }
        let first = clashing[0]
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.asking = Some(Asking {
            kind,
            sources,
            destination,
            clashing: clashing.len(),
            first,
        });
        cx.notify();
    }

    fn answer(&mut self, choice: Option<OnConflict>, cx: &mut Context<Self>) {
        if let (Some(asking), Some(choice)) = (self.asking.take(), choice) {
            self.start_op(asking.kind, asking.sources, asking.destination, choice, cx);
        }
        cx.notify();
    }

    pub(super) fn start_op(
        &mut self,
        kind: OpKind,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        on_conflict: OnConflict,
        cx: &mut Context<Self>,
    ) {
        let count = sources.len();
        let progress = wayplorer_fs::start(kind, sources, destination.clone(), on_conflict);
        self.running.push(Running {
            kind,
            count,
            destination,
            progress: progress.clone(),
        });
        // Watched until it's done: progress shown, then the folder listed again.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let finished = progress.finished.load(std::sync::atomic::Ordering::Acquire);
                let going = this
                    .update(cx, |this, cx| {
                        if finished {
                            this.finish_op(&progress, cx);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if finished || !going {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn finish_op(&mut self, progress: &Arc<Progress>, cx: &mut Context<Self>) {
        let Some(at) = self
            .running
            .iter()
            .position(|running| Arc::ptr_eq(&running.progress, progress))
        else {
            return;
        };
        let running = self.running.remove(at);
        let outcome = progress.outcome.lock().unwrap().take().unwrap_or_default();
        if !outcome.done.is_empty() {
            self.push_undo(match running.kind {
                OpKind::Copy => {
                    Undo::Made(outcome.done.iter().map(|(_, to)| to.clone()).collect())
                }
                OpKind::Move => Undo::Moved(outcome.done.clone()),
            });
        }
        self.message = if let Some(first) = outcome.errors.first() {
            Some(format!("Not everything went: {first}").into())
        } else if outcome.cancelled {
            Some("Stopped".into())
        } else {
            None
        };
        // The folder shown is listed again if anything changed in it.
        let touched = running.destination == self.path
            || outcome
                .done
                .iter()
                .any(|(from, _)| from.parent() == Some(self.path.as_path()));
        if touched {
            self.relist(cx);
        }
        cx.notify();
    }

    /// Lists the folder again, keeping the selection by name.
    pub(super) fn relist(&mut self, cx: &mut Context<Self>) {
        let keep: Vec<OsString> = self
            .selected
            .iter()
            .map(|&at| self.entries[at as usize].name.clone())
            .collect();
        let path = self.path.clone();
        self.relist_path(path, cx);
        self.keep_selected = keep;
    }

    pub(super) fn push_undo(&mut self, undo: Undo) {
        self.undo.push(undo);
        self.redo.clear();
    }

    /// Undoes the last thing done (Ctrl + Z), keeping how to redo it (Ctrl + Y).
    pub(super) fn undo_last(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.undo.pop() else {
            self.message = Some("Nothing to undo".into());
            return cx.notify();
        };
        match reverse(undo) {
            Ok(redo) => self.redo.push(redo),
            Err(error) => self.message = Some(format!("Couldn't undo it: {error}").into()),
        }
        self.relist(cx);
    }

    pub(super) fn redo_last(&mut self, cx: &mut Context<Self>) {
        let Some(redo) = self.redo.pop() else {
            self.message = Some("Nothing to redo".into());
            return cx.notify();
        };
        match reverse(redo) {
            Ok(undo) => self.undo.push(undo),
            Err(error) => self.message = Some(format!("Couldn't redo it: {error}").into()),
        }
        self.relist(cx);
    }

    /// The question about clashing names, when there is one.
    pub(super) fn asking_view(&self, cx: &mut Context<Self>) -> Option<Alert> {
        let asking = self.asking.as_ref()?;
        let this = cx.entity().downgrade();
        let choose = |choice: Option<OnConflict>| {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.answer(choice, cx)).ok();
            }
        };
        let title = if asking.clashing == 1 {
            format!("“{}” is already here", asking.first)
        } else {
            format!("{} items are already here", asking.clashing)
        };
        Some(
            Alert::new("clash", title)
                .message(format!(
                    "{} them, keep both (the new ones get a number), or skip them?",
                    if asking.kind == OpKind::Move {
                        "Replace what's here with"
                    } else {
                        "Replace what's here with copies of"
                    }
                ))
                .button(AlertButton::new(
                    "Keep Both",
                    AlertRole::Main,
                    choose(Some(OnConflict::KeepBoth)),
                ))
                .button(AlertButton::new(
                    "Replace",
                    AlertRole::Destructive,
                    choose(Some(OnConflict::Replace)),
                ))
                .button(AlertButton::new(
                    "Skip",
                    AlertRole::Normal,
                    choose(Some(OnConflict::Skip)),
                ))
                .button(AlertButton::new("Cancel", AlertRole::Cancel, choose(None))),
        )
    }

    /// Operations under way, for the status bar: what, how far, and a way to stop them.
    pub(super) fn running_view(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let running = self.running.first()?;
        let theme = cx.theme();
        let fraction = running.progress.fraction();
        let speed = running.progress.speed();
        let what = match running.kind {
            OpKind::Copy => "Copying",
            OpKind::Move => "Moving",
        };
        let items = if running.count == 1 {
            "1 item".to_string()
        } else {
            format!("{} items", running.count)
        };
        let more = self.running.len() - 1;
        let progress = running.progress.clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_color(theme.label)
                .child(format!(
                    "{what} {items}{}",
                    if more > 0 {
                        format!(" (and {more} more)")
                    } else {
                        String::new()
                    }
                ))
                .child(div().w(px(120.)).child(ProgressBar::new("copying", fraction)))
                .child(format!(
                    "{:.0}%{}",
                    fraction * 100.,
                    if speed > 0. {
                        format!(" · {}/s", format::size(speed as u64))
                    } else {
                        String::new()
                    }
                ))
                .child(
                    Button::icon_only("stop-copy", icons::CLOSE, "Stop")
                        .style(ButtonStyle::Plain)
                        .size(ButtonSize::Mini)
                        .on_click(move |_, _, _| {
                            progress
                                .cancel
                                .store(true, std::sync::atomic::Ordering::Relaxed);
                        }),
                ),
        )
    }
}

/// Does the opposite of `undo`, and says what does the opposite of that.
fn reverse(undo: Undo) -> std::io::Result<Undo> {
    Ok(match undo {
        Undo::Renamed { folder, from, to } => {
            rename(&folder, &to, &from)?;
            Undo::Renamed {
                folder,
                from: to,
                to: from,
            }
        }
        Undo::Made(paths) => {
            let mut trashed = Vec::new();
            for path in paths {
                let in_trash = move_to_trash(&path)?;
                trashed.push((path, in_trash));
            }
            Undo::Trashed(trashed)
        }
        Undo::Trashed(pairs) => {
            let mut back = Vec::new();
            for (_, in_trash) in pairs {
                back.push(restore_from_trash(&in_trash)?);
            }
            Undo::Untrashed(back)
        }
        Undo::Untrashed(paths) => {
            let mut trashed = Vec::new();
            for path in paths {
                let in_trash = move_to_trash(&path)?;
                trashed.push((path, in_trash));
            }
            Undo::Trashed(trashed)
        }
        Undo::Moved(pairs) => {
            let mut back = Vec::new();
            for (from, to) in pairs {
                let folder = from.parent().unwrap_or(Path::new("/")).to_path_buf();
                let outcome = wayplorer_fs::run(
                    OpKind::Move,
                    std::slice::from_ref(&to),
                    &folder,
                    OnConflict::KeepBoth,
                    &Progress::default(),
                );
                if let Some(error) = outcome.errors.first() {
                    return Err(std::io::Error::other(error.clone()));
                }
                back.extend(outcome.done);
            }
            Undo::Moved(back)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undoing_and_redoing() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir_in(data.path()).unwrap();
        // SAFETY: the only test here that reads XDG_DATA_HOME.
        unsafe { std::env::set_var("XDG_DATA_HOME", data.path()) };
        let at = root.path();

        // A rename, undone and redone.
        std::fs::write(at.join("a"), b"1").unwrap();
        rename(at, "a".as_ref(), "b".as_ref()).unwrap();
        let undo = Undo::Renamed { folder: at.into(), from: "a".into(), to: "b".into() };
        let redo = reverse(undo).unwrap();
        assert!(at.join("a").exists() && !at.join("b").exists());
        reverse(redo).unwrap();
        assert!(at.join("b").exists());

        // A new folder, undone (to the Trash) and redone (back).
        std::fs::create_dir(at.join("New Folder")).unwrap();
        let redo = reverse(Undo::Made(vec![at.join("New Folder")])).unwrap();
        assert!(!at.join("New Folder").exists());
        reverse(redo).unwrap();
        assert!(at.join("New Folder").is_dir());

        // A move, undone.
        std::fs::create_dir(at.join("to")).unwrap();
        std::fs::rename(at.join("b"), at.join("to/b")).unwrap();
        reverse(Undo::Moved(vec![(at.join("b"), at.join("to/b"))])).unwrap();
        assert!(at.join("b").exists() && !at.join("to/b").exists());
    }
}
