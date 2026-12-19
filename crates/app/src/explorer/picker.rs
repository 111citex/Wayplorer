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
