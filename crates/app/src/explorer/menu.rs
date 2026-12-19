//! The right-click menu, and what it does: open, open in a new tab, a terminal here, copy the
//! path, rename, a new folder, the Trash, and pinning folders to the sidebar.

use super::*;
use waykit::{ClipboardItem, Point, Pixels};
use wayplorer_fs::{move_to_trash, new_folder, open_terminal, rename};

/// What was right-clicked.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuTarget {
    /// The selected items (the one clicked is selected first), or the folder's empty space.
    Files,
    /// A place in the sidebar, and whether it's one the user pinned.
    Place(PathBuf, bool),
    /// A search result, by its place in the results.
    Result(usize),
    /// A drive from UDisks2 that isn't mounted.
    Volume(crate::udisks::Volume),
}

impl Explorer {
    /// Opens the menu at `at`, for `target`. Right-clicking an item selects it, unless it's
    /// already among the selected ones; right-clicking empty space clears the selection.
    pub(super) fn open_menu(
        &mut self,
        at: Point<Pixels>,
        item: Option<u32>,
        target: MenuTarget,
        cx: &mut Context<Self>,
    ) {
        if target == MenuTarget::Files {
            match item {
                Some(item) if !self.selected.contains(&item) => self.select_only(item),
                Some(_) => {}
                None => {
                    self.selected.clear();
                    self.cursor = None;
                }
            }
        }
        self.menu = Some((at, target));
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
    }

    /// The selected entries' full paths.
    pub(super) fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected
            .iter()
            .map(|&at| self.path.join(&self.entries[at as usize].name))
            .collect()
    }

    pub(super) fn terminal_here(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if let Err(error) = open_terminal(&folder, self.settings.terminal.as_deref()) {
            self.message = Some(format!("Couldn't open a terminal: {error}").into());
            cx.notify();
        }
    }

    pub(super) fn copy_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let text = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Moves the selection to the Trash, then lists the folder again.
    pub(super) fn trash_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        let mut trashed = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        for path in &paths {
            match move_to_trash(path) {
                Ok(in_trash) => trashed.push((path.clone(), in_trash)),
                Err(error) => failed.push(format!("{}: {error}", display_name(path))),
            }
        }
        if !trashed.is_empty() {
            self.push_undo(Undo::Trashed(trashed));
        }
        self.refresh(window, cx);
        if let Some(first) = failed.first() {
            self.message = Some(
                if failed.len() == 1 {
                    format!("Couldn't move it to the Trash. {first}")
                } else {
                    format!("{} couldn't go to the Trash. {first}", failed.len())
                }
                .into(),
            );
        }
    }

    /// Makes a new folder here, and starts renaming it once it's listed.
    pub(super) fn make_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match new_folder(&self.path) {
            Ok(name) => {
                self.push_undo(Undo::Made(vec![self.path.join(&name)]));
                self.refresh(window, cx);
                self.reselect = Some(name.clone());
                self.pending_rename = Some(name);
            }
            Err(error) => {
                self.message = Some(format!("Couldn't make a folder here: {error}").into());
                cx.notify();
            }
        }
    }

    /// Makes a new file here, from a template or empty, and starts renaming it once listed.
    pub(super) fn make_file(&mut self, template: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        match wayplorer_fs::new_file(&self.path, template.as_deref()) {
            Ok(name) => {
                self.push_undo(Undo::Made(vec![self.path.join(&name)]));
                self.refresh(window, cx);
                self.reselect = Some(name.clone());
                self.pending_rename = Some(name);
            }
            Err(error) => {
                self.message = Some(format!("Couldn't make a file here: {error}").into());
                cx.notify();
            }
        }
    }

    /// Puts a text field over the entry's name; Enter renames it, Escape leaves it.
    pub(super) fn start_rename(&mut self, at: u32, window: &mut Window, cx: &mut Context<Self>) {
        // The icon views have no room to type a name in place: a dialog asks for it.
        if !self.view.is_details() || self.showing_results() {
            return self.rename_in_dialog(at, window, cx);
        }
        let entry = &self.entries[at as usize];
        let name = entry.name.to_string_lossy().into_owned();
        let stem = name_stem(&name, entry.is_folder());
        let field = cx.new(|cx| TextArea::single_line(cx).size(ButtonSize::Small));
        field.update(cx, |field, cx| {
            field.set_text(&name, cx);
            // The name before its extensions is selected, ready to type over.
            field.select_range(0, stem, cx);
            field.focus(window, cx);
        });
        let events = cx.subscribe_in(&field, window, move |this, _, event, window, cx| {
            if let TextAreaEvent::Submitted(text) = event {
                this.finish_rename(at, text.to_string(), window, cx);
            }
        });
        self.renaming = Some((at, field, events));
        cx.notify();
    }

    pub(super) fn finish_rename(&mut self, at: u32, to: String, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        window.focus(&self.focus, cx);
        let Some(entry) = self.entries.get(at as usize) else {
            return;
        };
        let from = entry.name.clone();
        let to = std::ffi::OsString::from(to.trim());
        match rename(&self.path, &from, &to) {
            Ok(()) if from != to => {
                self.push_undo(Undo::Renamed {
                    folder: self.path.clone(),
                    from: from.clone(),
                    to: to.clone(),
                });
                self.refresh(window, cx);
                self.reselect = Some(to);
            }
            Ok(()) => cx.notify(),
            Err(error) => {
                self.message = Some(format!("Couldn't rename it: {error}").into());
                cx.notify();
            }
        }
    }

    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The selection's properties, each in a window of its own; with nothing selected, the
    /// drive's.
    pub(super) fn show_properties(&mut self, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            crate::properties::open(crate::properties::Of::Disk(self.path.clone()), self.settings.zoom, cx);
        }
        for path in paths.into_iter().take(8) {
            crate::properties::open(crate::properties::Of::Item(path), self.settings.zoom, cx);
        }
    }

    /// Shows `path` in a Wayplorer window: the one open as a new tab, else a new one.
    pub(super) fn show_in_wayplorer(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Err(error) = crate::dbus::show_in_explorer(path) {
            self.message = Some(format!("Couldn't show it in Wayplorer: {error}").into());
            cx.notify();
        }
    }

    /// Puts the selection back from the Trash where it came from.
    pub(super) fn put_back_selected(&mut self, cx: &mut Context<Self>) {
        let mut back = Vec::new();
        let mut failed = Vec::new();
        for path in self.selected_paths() {
            match wayplorer_fs::restore_from_trash(&path) {
                Ok(to) => back.push(to),
                Err(error) => failed.push(format!("{}: {error}", display_name(&path))),
            }
        }
        if !back.is_empty() {
            self.message = Some(if back.len() == 1 {
                format!("Put back in {}", back[0].parent().map(display_name).unwrap_or_default())
            } else {
                format!("Put back {} items", back.len())
            }
            .into());
            self.push_undo(Undo::Untrashed(back));
        }
        if let Some(first) = failed.first() {
            self.message = Some(format!("Couldn't put it back. {first}").into());
        }
        self.relist(cx);
    }

    pub(super) fn set_pinned(&mut self, folder: PathBuf, pinned: bool, cx: &mut Context<Self>) {
        self.settings.pinned.retain(|kept| *kept != folder);
        if pinned {
            self.settings.pinned.push(folder);
        }
        self.settings.save();
        cx.notify();
    }

    /// The menu, where it was asked for.
    pub(super) fn menu_view(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (at, target) = self.menu.clone()?;
        let this = cx.entity().downgrade();
        let item = |label: &str, action: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            with_icon(label, MenuItem::new(label.to_string(), move |window, cx| {
                this.update(cx, |this, cx| {
                    this.menu = None;
                    action(this, window, cx);
                    cx.notify();
                })
                .ok();
            }))
        };
        let mut items: Vec<MenuItem> = Vec::new();
        match &target {
            MenuTarget::Place(path, pinned) => {
                let (open, tab, terminal, copy) =
                    (path.clone(), path.clone(), path.clone(), path.clone());
                let place_item = |label: &str, run: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| {
                    let this = this.clone();
                    let run: std::rc::Rc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)> = run.into();
                    with_icon(label, MenuItem::new(label.to_string(), move |window, cx| {
                        let run = run.clone();
                        this.update(cx, |this, cx| {
                            this.menu = None;
                            run(this, window, cx);
                            cx.notify();
                        })
                        .ok();
                    }))
                };
                items.push(place_item("Open", Box::new(move |this, window, cx| this.go(open.clone(), window, cx))));
                items.push(place_item("Open in New Tab", Box::new(move |this, window, cx| this.new_tab(tab.clone(), true, window, cx))));
                items.push(place_item("Open Terminal Here", Box::new(move |this, _, cx| this.terminal_here(terminal.clone(), cx))));
                items.push(place_item("Copy Path", Box::new(move |this, _, cx| this.copy_paths(vec![copy.clone()], cx))));
                if *pinned {
                    let unpin = path.clone();
                    items.push(place_item("Unpin from Sidebar", Box::new(move |this, _, cx| this.set_pinned(unpin.clone(), false, cx))));
                }
                // A drive's properties are the drive's; any other place's, the folder's.
                let of = if self.drives.iter().any(|(drive, _)| drive.path == *path) {
                    crate::properties::Of::Disk(path.clone())
                } else {
                    crate::properties::Of::Item(path.clone())
                };
                items.push(place_item("Properties", Box::new(move |this, _, cx| {
                    crate::properties::open(of.clone(), this.settings.zoom, cx)
                })));
                // A removable drive mounted here: ejecting, formatting, hiding.
                if let Some(volume) = self.volume_at(path).filter(|volume| volume.removable) {
                    items.extend(self.volume_items(volume, &this));
                }
            }
            MenuTarget::Volume(volume) => {
                items.extend(self.volume_items(volume, &this));
            }
            MenuTarget::Result(at) => {
                let at = *at;
                let picking = self.picker.is_some();
                let result_item = |label: &'static str, run: fn(&mut Self, usize, &mut Window, &mut Context<Self>)| {
                    let this = this.clone();
                    with_icon(label, MenuItem::new(label, move |window, cx| {
                        this.update(cx, |this, cx| {
                            this.menu = None;
                            run(this, at, window, cx);
                            cx.notify();
                        })
                        .ok();
                    }))
                };
                if picking {
                    // In a picker: picked, as the app asked; or opened, or shown in Wayplorer.
                    items.push(result_item("Select", |this, at, window, cx| {
                        this.select_result(at);
                        this.accept_pick(window, cx)
                    }));
                    items.push(result_item("Open", |this, at, _, cx| {
                        if let Some(found) = this.search.results.get(at)
                            && let Err(error) = open_with_default_app(&found.path)
                        {
                            this.message = Some(format!("Couldn't open it: {error}").into());
                            cx.notify();
                        }
                    }));
                    items.push(result_item("Show in Wayplorer", |this, at, _, cx| {
                        if let Some(found) = this.search.results.get(at) {
                            let path = found.path.clone();
                            this.show_in_wayplorer(&path, cx);
                        }
                    }));
                } else {
                    items.push(result_item("Open", |this, at, window, cx| this.open_result(at, window, cx)));
                }
                items.push(result_item("Show in Folder", |this, at, window, cx| {
                    this.show_result_in_folder(at, window, cx)
                }));
                items.push(result_item("Copy Path", |this, at, _, cx| {
                    if let Some(found) = this.search.results.get(at) {
                        let path = found.path.clone();
                        this.copy_paths(vec![path], cx);
                    }
                }));
            }
            MenuTarget::Files if self.selected.is_empty() => {
                items.push(item("New Folder", |this, window, cx| this.make_folder(window, cx)));
                items.push(item("New Text File", |this, window, cx| this.make_file(None, window, cx)));
                // A New item for each template, from the templates folder.
                let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                for template in wayplorer_fs::templates(&home).into_iter().take(10) {
                    let name = template
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let this = this.clone();
                    items.push(MenuItem::new(format!("New {name}"), move |window, cx| {
                        let template = template.clone();
                        this.update(cx, |this, cx| {
                            this.menu = None;
                            this.make_file(Some(template), window, cx);
                        })
                        .ok();
                    }).icon(icons::MENU_NEW_FILE));
                }
                if self.clipboard_files(cx).is_some() {
                    items.push(item("Paste", |this, _, cx| {
                        let here = this.path.clone();
                        this.paste_into(here, cx)
                    }));
                }
                if !self.undo.is_empty() {
                    items.push(item("Undo", |this, _, cx| this.undo_last(cx)));
                }
                items.push(item("Open Terminal Here", |this, _, cx| {
                    this.terminal_here(this.path.clone(), cx)
                }));
                items.push(item("Copy Path", |this, _, cx| {
                    this.copy_paths(vec![this.path.clone()], cx)
                }));
                items.push(
                    item(
                        if self.settings.show_hidden {
                            "Hide Hidden Files"
                        } else {
                            "Show Hidden Files"
                        },
                        |this, _, cx| this.set_show_hidden(!this.settings.show_hidden, cx),
                    ),
                );
                items.push(item("Refresh", |this, window, cx| this.refresh(window, cx)));
                items.push(item("Properties", |this, _, cx| {
                    crate::properties::open(crate::properties::Of::Disk(this.path.clone()), this.settings.zoom, cx)
                }));
                if self.path == wayplorer_fs::trash_files() {
                    items.push(item("Empty Trash…", |this, _, cx| this.ask_empty_trash(cx)));
                }
            }
            MenuTarget::Files => {
                let single = self.only_selected();
                let single_folder = single.filter(|entry| entry.is_folder()).is_some();
                // In a picker, picking comes first; then opening it with its app, or showing it
                // in a Wayplorer window (the one open, else a new one).
                if self.picker.is_some() {
                    items.push(item(
                        if self.picking_only_a_folder() { "Open" } else { "Select" },
                        |this, window, cx| this.accept_pick(window, cx),
                    ));
                    if single.is_some_and(|entry| !entry.is_folder()) {
                        items.push(item("Open with Its App", |this, _, cx| {
                            if let Some(path) = this.selected_paths().pop()
                                && let Err(error) = open_with_default_app(&path)
                            {
                                this.message = Some(format!("Couldn't open it: {error}").into());
                                cx.notify();
                            }
                        }));
                    }
                    items.push(item("Show in Wayplorer", |this, _, cx| {
                        if let Some(path) = this.selected_paths().pop() {
                            this.show_in_wayplorer(&path, cx);
                        }
                    }));
                }
                items.push(item("Open", |this, window, cx| {
                    if let Some(&at) = this.selected.first() {
                        this.open(at, window, cx);
                    }
                }));
                // Open with the other apps for this kind of file, the default being Open.
                if let Some(entry) = single.filter(|entry| !entry.is_folder()) {
                    let path = self.path.join(&entry.name);
                    for app in wayplorer_mime::apps_for(&entry.name.to_string_lossy())
                        .into_iter()
                        .skip(1)
                        .take(4)
                    {
                        let this = this.clone();
                        let path = path.clone();
                        let icon = app.icon.as_deref().and_then(wayplorer_mime::icon_path);
                        let item = MenuItem::new(format!("Open with {}", app.name), move |_, cx| {
                            let failed = app.launch(std::slice::from_ref(&path)).err();
                            this.update(cx, |this, cx| {
                                this.menu = None;
                                if let Some(error) = failed {
                                    this.message = Some(format!("Couldn't open it: {error}").into());
                                }
                                cx.notify();
                            })
                            .ok();
                        });
                        items.push(match icon {
                            Some(icon) => item.icon_image(icon),
                            None => item.icon(icons::MENU_APPS),
                        });
                    }
                }
                if single.is_some_and(|entry| !entry.is_folder()) {
                    items.push(item("Open With…", |this, _, cx| this.ask_open_with(cx)));
                }
                if single.is_some_and(|entry| {
                    !entry.is_folder() && !crate::convert::targets(&entry.name.to_string_lossy()).is_empty()
                }) {
                    items.push(item("Convert to…", |this, _, cx| this.ask_convert(cx)));
                }
                if single.is_some_and(|entry| !entry.is_folder() && crate::archive::can_list(&entry.name)) {
                    items.push(item("Extract…", |this, _, cx| this.ask_extract(cx)));
                }
                // One archive alone isn't compressed again; several, or anything else, can be.
                if !single.is_some_and(|entry| !entry.is_folder() && crate::archive::can_list(&entry.name)) {
                    items.push(item("Compress…", |this, window, cx| this.ask_compress(window, cx)));
                }
                if single_folder {
                    items.push(item("Open in New Tab", |this, window, cx| {
                        if let Some(path) = this.selected_paths().pop() {
                            this.new_tab(path, true, window, cx);
                        }
                    }));
                }
                items.push(item("Open Terminal Here", |this, _, cx| {
                    let folder = this
                        .only_selected()
                        .filter(|entry| entry.is_folder())
                        .map(|entry| this.path.join(&entry.name))
                        .unwrap_or_else(|| this.path.clone());
                    this.terminal_here(folder, cx)
                }));
                items.push(item("Cut", |this, _, cx| this.copy_selection(true, cx)));
                items.push(item("Copy", |this, _, cx| this.copy_selection(false, cx)));
                if single_folder && self.clipboard_files(cx).is_some() {
                    items.push(item("Paste into Folder", |this, _, cx| {
                        if let Some(folder) = this.selected_paths().pop() {
                            this.paste_into(folder, cx);
                        }
                    }));
                }
                items.push(item("Duplicate", |this, _, cx| this.duplicate_selection(cx)));
                items.push(item("Copy Path", |this, _, cx| {
                    let paths = this.selected_paths();
                    this.copy_paths(paths, cx)
                }));
                if single.is_some() {
                    items.push(item("Rename", |this, window, cx| {
                        if let Some(&at) = this.selected.first() {
                            this.start_rename(at, window, cx);
                        }
                    }));
                }
                if single_folder {
                    let path = self.selected_paths().pop().unwrap_or_default();
                    let pinned = self.settings.pinned.contains(&path);
                    items.push(item(
                        if pinned {
                            "Unpin from Sidebar"
                        } else {
                            "Pin to Sidebar"
                        },
                        |this, _, cx| {
                            if let Some(path) = this.selected_paths().pop() {
                                let pin = !this.settings.pinned.contains(&path);
                                this.set_pinned(path, pin, cx);
                            }
                        },
                    ));
                }
                items.push(item("Properties", |this, _, cx| this.show_properties(cx)));
                if self.path.starts_with(wayplorer_fs::trash_files()) {
                    items.push(item("Put Back", |this, _, cx| this.put_back_selected(cx)));
                    items.push(item("Delete for Good…", |this, _, cx| this.ask_delete_forever(cx)));
                } else {
                    items.push(item("Move to Trash", |this, window, cx| {
                        this.trash_selected(window, cx)
                    }));
                }
            }
        }
        let close = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.close_menu(cx)).ok();
            }
        };
        Some(
            div()
                .absolute()
                .left(at.x)
                .top(at.y - px(8.))
                .child(
                    Menu::new("context-menu")
                        .placement(MenuPlacement::Below)
                        .align(MenuAlign::Start)
                        // At most two thirds of the window tall, the rest scrolling.
                        .max_height(self.viewport_height * 0.65 - 12.)
                        .items(items)
                        .on_dismiss(close),
                ),
        )
    }
}

/// Where a name's own part ends, before its extensions: `notes` in `notes.tar.gz`. A dot file's
/// leading dot doesn't count, and a folder's whole name is its own.
pub(super) fn name_stem(name: &str, folder: bool) -> usize {
    if folder {
        return name.len();
    }
    let skip = usize::from(name.starts_with('.'));
    name[skip..].find('.').map_or(name.len(), |dot| skip + dot)
}

#[cfg(test)]
mod stem_tests {
    use super::name_stem;

    #[test]
    fn the_name_before_its_extensions() {
        assert_eq!(name_stem("example_name.dot.png", false), "example_name".len());
        assert_eq!(name_stem("notes", false), 5);
        assert_eq!(name_stem(".bashrc", false), 7);
        assert_eq!(name_stem(".config.toml", false), 7);
        assert_eq!(name_stem("v1.2 release", true), 12);
    }
}

/// The icon for a menu item, by what it says.
pub(super) fn menu_icon(label: &str) -> Option<&'static [u8]> {
    Some(match label {
        "Open" | "Open with Its App" => icons::MENU_OPEN,
        "Mount and Open" => icons::MENU_MOUNT,
        "Select" => icons::MENU_SELECT,
        "Show in Wayplorer" | "Show in Folder" => icons::MENU_SHOW,
        "Open With…" => icons::MENU_APPS,
        "Open in New Tab" => icons::MENU_TAB,
        "Open Terminal Here" => icons::MENU_TERMINAL,
        "Compress…" => icons::MENU_COMPRESS,
        "Convert to…" => icons::MENU_CONVERT,
        "Extract…" => icons::MENU_EXTRACT,
        "Cut" => icons::MENU_CUT,
        "Copy" => icons::MENU_COPY,
        "Paste" | "Paste into Folder" => icons::MENU_PASTE,
        "Duplicate" => icons::MENU_DUPLICATE,
        "Copy Path" => icons::MENU_PATH,
        "Rename" => icons::MENU_RENAME,
        "Properties" => icons::MENU_INFO,
        "Pin to Sidebar" | "Unpin from Sidebar" => icons::MENU_PIN,
        "Move to Trash" | "Empty Trash…" => icons::PLACE_TRASH,
        "Delete for Good…" => icons::MENU_DELETE,
        "Put Back" => icons::MENU_PUT_BACK,
        "New Folder" => icons::MENU_NEW_FOLDER,
        "New Text File" => icons::MENU_NEW_FILE,
        "Refresh" => icons::MENU_REFRESH,
        "Undo" => icons::MENU_UNDO,
        "Show Hidden Files" => icons::MENU_EYE,
        "Hide Hidden Files" | "Hide" => icons::MENU_HIDE,
        "Eject" => icons::EJECT,
        "Format…" => icons::MENU_FORMAT,
        _ => return None,
    })
}

/// `item` with the icon for what it says, if there is one.
pub(super) fn with_icon(label: &str, item: MenuItem) -> MenuItem {
    match menu_icon(label) {
        Some(icon) => item.icon(icon),
        None => item,
    }
}
