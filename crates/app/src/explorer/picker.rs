//! The explorer as a file picker, for the portal: the same views, sidebar and preview, with a
//! bar at the bottom for the name (when saving), the app's file types, and Cancel and Open or
//! Save.

use super::*;
use crate::portal::{Pick, PickKind};

/// A picker's own state.
pub(super) struct PickerState {
    pub(super) pick: Pick,
    /// The file name, when saving.
    name: Option<Entity<TextArea>>,
    /// The file type filter picked, out of the app's.
    pub(super) filter: Option<usize>,
    /// Saving over a file asks once: Save again replaces it.
    confirm_replace: bool,
    filter_menu: bool,
    /// Saving: what the file is converted to once the app has written it, if anything.
    convert: Option<crate::convert::Target>,
    convert_menu: bool,
    _name_events: Option<Subscription>,
}

impl Explorer {
    /// A picker window, for a request from an app.
    pub fn new_picker(pick: Pick, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let folder = pick
            .folder
            .clone()
            .filter(|folder| folder.is_dir())
            .unwrap_or(home);
        let mut this = Self::new(folder, window, cx);
        let (name, events) = match &pick.kind {
            PickKind::Save { name } => {
                let field = cx.new(|cx| TextArea::single_line(cx).size(ButtonSize::Small));
                let text = name.clone();
                field.update(cx, |field, cx| {
                    field.set_text(&text, cx);
                    field.focus(window, cx);
                });
                let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
                    match event {
                        TextAreaEvent::Submitted(_) => this.accept_pick(window, cx),
                        TextAreaEvent::Changed => {
                            if let Some(picker) = &mut this.picker {
                                picker.confirm_replace = false;
                            }
                        }
                        TextAreaEvent::Tab { .. } => {}
                    }
                });
                (Some(field), Some(events))
            }
            _ => (None, None),
        };
        window.set_window_title(&pick.title);
        this.picker = Some(PickerState {
            filter: pick.current_filter,
            pick,
            name,
            confirm_replace: false,
            filter_menu: false,
            convert: None,
            convert_menu: false,
            _name_events: events,
        });
        this.refresh_rows();
        this
    }

    /// Whether the picker hides `entry`: files the chosen filter doesn't allow, and files
    /// altogether when folders are being picked. Folders always show.
    pub(super) fn picker_hides(&self, entry: &Entry) -> bool {
        let Some(picker) = &self.picker else {
            return false;
        };
        if entry.is_folder() {
            return false;
        }
        if matches!(picker.pick.kind, PickKind::Open { folders: true, .. }) {
            return true;
        }
        picker
            .filter
            .and_then(|at| picker.pick.filters.get(at))
            .is_some_and(|filter| !filter.allows(&entry.name.to_string_lossy()))
    }

    /// Double-clicking a file in an Open picker picks it.
    pub(super) fn picker_opens(&mut self, at: u32, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(picker) = &self.picker else {
            return false;
        };
        let entry = &self.entries[at as usize];
        if entry.is_folder() || !matches!(picker.pick.kind, PickKind::Open { .. }) {
            return false;
        }
        self.select_only(at);
        self.accept_pick(window, cx);
        true
    }

    /// Answers the app with what's picked, and closes the window.
    pub(super) fn accept_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // While search results show, the one selected is what's picked.
        let selected: Vec<(PathBuf, bool)> = if self.showing_results() {
            self.search
                .result_entry
                .iter()
                .map(|(path, entry)| (path.clone(), entry.is_folder()))
                .collect()
        } else {
            self.selected
                .iter()
                .map(|&at| {
                    let entry = &self.entries[at as usize];
                    (self.path.join(&entry.name), entry.is_folder())
                })
                .collect()
        };
        let here = self.path.clone();
        let Some(picker) = &mut self.picker else {
            return;
        };
        let paths: Vec<PathBuf> = match &picker.pick.kind {
            PickKind::Open { folders: false, multiple } => {
                let files: Vec<PathBuf> = selected
                    .iter()
                    .filter(|(_, folder)| !folder)
                    .map(|(path, _)| path.clone())
                    .collect();
                if files.is_empty() {
                    // Only a folder selected: Open goes into it.
                    if let [(folder, true)] = selected.as_slice() {
                        let folder = folder.clone();
                        return self.go(folder, window, cx);
                    }
                    return;
                }
                if *multiple { files } else { files.into_iter().take(1).collect() }
            }
            PickKind::Open { folders: true, multiple } => {
                let folders: Vec<PathBuf> = selected
                    .iter()
                    .filter(|(_, folder)| *folder)
                    .map(|(path, _)| path.clone())
                    .collect();
                match (folders.is_empty(), *multiple) {
                    (true, _) => vec![here],
                    (false, true) => folders,
                    (false, false) => folders.into_iter().take(1).collect(),
                }
            }
            PickKind::Save { .. } => {
                let name = picker
                    .name
                    .as_ref()
                    .map(|field| field.read(cx).text(cx))
                    .unwrap_or_default();
                let name = name.trim();
                if name.is_empty() || name.contains('/') {
                    self.message = Some("Give the file a name, without a /".into());
                    return cx.notify();
                }
                // Converting: the app writes to a file of its own, made into the one wanted
                // once it's done.
                if let Some(convert) = picker.convert {
                    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
                    let wanted = here.join(format!("{stem}.{}", convert.extension));
                    let Some(written) = save_then_convert(name, wanted) else {
                        self.message = Some("Couldn't make a place to save it to".into());
                        return cx.notify();
                    };
                    let filter = picker.filter;
                    picker.pick.picked(&[written], filter);
                    return window.remove_window();
                }
                let target = here.join(name);
                if target.exists() && !picker.confirm_replace {
                    picker.confirm_replace = true;
                    self.message =
                        Some(format!("“{name}” is already here. Save again to replace it.").into());
                    return cx.notify();
                }
                vec![target]
            }
            PickKind::SaveFiles { names } => names.iter().map(|name| here.join(name)).collect(),
        };
        let filter = picker.filter;
        picker.pick.picked(&paths, filter);
        window.remove_window();
    }

    /// Whether what's selected for picking is a folder alone, which Open goes into rather
    /// than picks.
    pub(super) fn picking_only_a_folder(&self) -> bool {
        if self.showing_results() {
            return self.search.result_entry.as_ref().is_some_and(|(_, entry)| entry.is_folder());
        }
        let mut selected = self.selected.iter();
        matches!(
            (selected.next(), selected.next()),
            (Some(&at), None) if self.entries[at as usize].is_folder()
        )
    }

    pub(super) fn cancel_pick(&mut self, window: &mut Window) {
        if let Some(picker) = &mut self.picker {
            picker.pick.cancel();
            window.remove_window();
        }
    }

    /// The picker's bar: the name, the file types, Cancel and Open or Save.
    pub(super) fn picker_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let picker = self.picker.as_ref()?;
        let theme = cx.theme();
        let accept: String = match picker.pick.kind {
            // Says what pressing it does with what's selected.
            PickKind::Open { folders: true, .. } => "Select Folder".into(),
            PickKind::Open { .. } if self.picking_only_a_folder() => "Open".into(),
            PickKind::Open { .. } => "Select".into(),
            _ => picker.pick.accept_label.clone().unwrap_or_else(|| "Save".into()),
        };
        let filter_name = picker
            .filter
            .and_then(|at| picker.pick.filters.get(at))
            .map(|filter| filter.name.clone());
        let this = cx.entity().downgrade();
        // What the name being saved can be converted to.
        let convert_targets = picker
            .name
            .as_ref()
            .map(|field| crate::convert::targets(&field.read(cx).text(cx)))
            .unwrap_or_default();
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(theme.separator)
                .when_some(picker.name.clone(), |this, field| {
                    this.child(div().text_color(theme.secondary_label).child("Name"))
                        .child(div().w(px(320.)).child(field))
                })
                .when_some(filter_name, |bar, name| {
                    let filters = picker.pick.filters.clone();
                    let picked = picker.filter;
                    bar.child(
                        div()
                            .relative()
                            .child(
                                Button::new("file-types", format!("{name} ▾"))
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(picker) = &mut this.picker {
                                            picker.filter_menu = !picker.filter_menu;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .when(picker.filter_menu, |holder| {
                                let close = {
                                    let this = this.clone();
                                    move |_: &mut Window, cx: &mut App| {
                                        this.update(cx, |this, cx| {
                                            if let Some(picker) = &mut this.picker {
                                                picker.filter_menu = false;
                                            }
                                            cx.notify();
                                        })
                                        .ok();
                                    }
                                };
                                holder.child(
                                    Menu::new("file-types-menu")
                                        .placement(MenuPlacement::Above)
                                        .align(MenuAlign::Start)
                                        .items(filters.into_iter().enumerate().map(|(at, filter)| {
                                            let this = this.clone();
                                            MenuItem::new(filter.name, move |_, cx| {
                                                this.update(cx, |this, cx| {
                                                    if let Some(picker) = &mut this.picker {
                                                        picker.filter = Some(at);
                                                        picker.filter_menu = false;
                                                    }
                                                    this.refresh_rows();
                                                    cx.notify();
                                                })
                                                .ok();
                                            })
                                            .checked(Some(at) == picked)
                                        }))
                                        .on_dismiss(close),
                                )
                            }),
                    )
                })
                // Saving: convert it to another format once the app's written it.
                .when_some(picker.name.clone().filter(|_| !convert_targets.is_empty()), |bar, _| {
                    let label = match picker.convert {
                        Some(target) => format!("Convert to {} ▾", target.label),
                        None => "Don't convert ▾".to_string(),
                    };
                    let chosen = picker.convert;
                    let targets = convert_targets.clone();
                    bar.child(
                        div()
                            .relative()
                            .child(Button::new("convert-to", label).size(ButtonSize::Small).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Some(picker) = &mut this.picker {
                                        picker.convert_menu = !picker.convert_menu;
                                    }
                                    cx.notify();
                                },
                            )))
                            .when(picker.convert_menu, |holder| {
                                let set = |target: Option<crate::convert::Target>| {
                                    let this = this.clone();
                                    move |_: &mut Window, cx: &mut App| {
                                        this.update(cx, |this, cx| {
                                            if let Some(picker) = &mut this.picker {
                                                picker.convert = target;
                                                picker.convert_menu = false;
                                            }
                                            cx.notify();
                                        })
                                        .ok();
                                    }
                                };
                                let close = {
                                    let this = this.clone();
                                    move |_: &mut Window, cx: &mut App| {
                                        this.update(cx, |this, cx| {
                                            if let Some(picker) = &mut this.picker {
                                                picker.convert_menu = false;
                                            }
                                            cx.notify();
                                        })
                                        .ok();
                                    }
                                };
                                let mut items = vec![MenuItem::new("Don't convert", set(None)).checked(chosen.is_none())];
                                items.extend(targets.into_iter().map(|target| {
                                    MenuItem::new(target.label, set(Some(target))).checked(chosen == Some(target))
                                }));
                                holder.child(
                                    Menu::new("convert-menu")
                                        .placement(MenuPlacement::Above)
                                        .align(MenuAlign::Start)
                                        .items(items)
                                        .on_dismiss(close),
                                )
                            }),
                    )
                })
                .child(div().flex_1())
                .child(
                    Button::new("pick-cancel", "Cancel")
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(|this, _, window, _| this.cancel_pick(window))),
                )
                .child(
                    Button::new("pick-accept", accept)
                        .style(ButtonStyle::Prominent)
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(|this, _, window, cx| this.accept_pick(window, cx))),
                ),
        )
    }
}

/// A place for an app to save `name` to, in the session's runtime folder, and a thread that
/// waits for the app to finish writing it there, converts it into `wanted` (numbered if that's
/// taken) and removes it. Says the place.
fn save_then_convert(name: &str, wanted: PathBuf) -> Option<PathBuf> {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let folder = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("wayplorer/saving")
        .join(format!(
            "{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&folder).ok()?;
    let written = folder.join(name);
    let waiting = written.clone();
    std::thread::Builder::new()
        .name("wayplorer-save-convert".into())
        .spawn(move || {
            // Done when it's there and hasn't grown for a second, the app's own partial files
            // gone; given up on after half an hour.
            let mut last = None;
            let mut still = 0;
            for _ in 0..3600 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let partial = std::fs::read_dir(&folder).map_or(false, |entries| {
                    entries.flatten().any(|entry| entry.path() != waiting)
                });
                let size = std::fs::metadata(&waiting).ok().map(|meta| meta.len());
                if size.is_some() && size == last && !partial {
                    still += 1;
                    if still >= 2 {
                        break;
                    }
                } else {
                    still = 0;
                }
                last = size;
            }
            if waiting.exists() {
                let folder_wanted = wanted.parent().unwrap_or(std::path::Path::new("/"));
                let free = folder_wanted.join(wayplorer_fs::free_name(
                    folder_wanted,
                    wanted.file_name().unwrap_or_default(),
                ));
                if crate::convert::convert_to(&waiting, &free).is_err() {
                    // Kept as it was written rather than lost.
                    let kept = folder_wanted.join(wayplorer_fs::free_name(
                        folder_wanted,
                        waiting.file_name().unwrap_or_default(),
                    ));
                    std::fs::copy(&waiting, kept).ok();
                }
            }
            std::fs::remove_dir_all(&folder).ok();
        })
        .ok()?;
    Some(written)
}

#[cfg(test)]
mod tests {
    #[test]
    fn saving_converts_once_written() {
        if std::process::Command::new("magick").arg("-version").output().is_err() {
            return;
        }
        let place = tempfile::tempdir().unwrap();
        let wanted = place.path().join("shot.webp");
        let written = super::save_then_convert("shot.png", wanted.clone()).unwrap();
        // The app writes its PNG there.
        std::process::Command::new("magick")
            .args(["-size", "40x30", "xc:red"])
            .arg(&written)
            .status()
            .unwrap();
        for _ in 0..40 {
            if wanted.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(wanted.exists(), "converted into the folder chosen");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!written.exists(), "the app's own file is cleaned up");
    }
}
