//! Dialogs over the window: deleting for good (Shift + Delete), renaming in the icon views,
//! extracting an archive, and emptying the Trash.

use super::*;
use waykit::components::{Alert, AlertButton, AlertRole};

/// The dialog shown, if any.
pub(super) enum Dialog {
    DeleteForever(Vec<PathBuf>),
    Rename {
        at: u32,
        field: Entity<TextArea>,
        _events: Subscription,
    },
    Extract {
        archive: PathBuf,
        /// Whether the advanced choices are shown.
        advanced: bool,
        /// Extracting here: whether what's there under the same name is replaced.
        replace: bool,
        /// Whether the new folder opens, or what came out is selected, once done.
        open_after: bool,
    },
    EmptyTrash,
}

impl Explorer {
    /// Asks before deleting the selection for good: Shift + Delete, or Delete in the Trash.
    pub(super) fn ask_delete_forever(&mut self, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        if !paths.is_empty() {
            self.dialog = Some(Dialog::DeleteForever(paths));
            cx.notify();
        }
    }

    /// Deletes `paths` for good, off the window's thread.
    fn delete_forever_now(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.message = Some(if paths.len() == 1 {
            format!("Deleting {}…", display_name(&paths[0]))
        } else {
            format!("Deleting {} items…", paths.len())
        }
        .into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let failed: Vec<String> = cx
                .background_executor()
                .spawn(async move {
                    paths
                        .iter()
                        .filter_map(|path| {
                            wayplorer_fs::delete_forever(path)
                                .err()
                                .map(|error| format!("{}: {error}", display_name(path)))
                        })
                        .collect()
                })
                .await;
            this.update(cx, |this, cx| {
                this.message = failed.first().map(|first| {
                    if failed.len() == 1 {
                        format!("Couldn't delete it. {first}").into()
                    } else {
                        format!("Couldn't delete {} items. {first}", failed.len()).into()
                    }
                });
                this.relist(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Renames in a dialog, for the icon views, where names have no room to be typed in place.
    pub(super) fn rename_in_dialog(&mut self, at: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(at as usize) else { return };
        let name = entry.name.to_string_lossy().into_owned();
        let stem = super::menu::name_stem(&name, entry.is_folder());
        let field = cx.new(|cx| TextArea::single_line(cx).size(ButtonSize::Regular));
        field.update(cx, |field, cx| {
            field.set_text(&name, cx);
            field.select_range(0, stem, cx);
        });
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            if let TextAreaEvent::Submitted(_) = event {
                this.submit_rename(window, cx);
            }
        });
        self.dialog = Some(Dialog::Rename { at, field, _events: events });
        cx.notify();
    }

    fn submit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Rename { at, field, .. }) = self.dialog.take() {
            let text = field.read(cx).text(cx);
            self.finish_rename(at, text, window, cx);
        }
    }

    /// Asks where the selected archive's contents go.
    pub(super) fn ask_extract(&mut self, cx: &mut Context<Self>) {
        if let Some(archive) = self.selected_paths().pop() {
            self.dialog = Some(Dialog::Extract {
                archive,
                advanced: false,
                replace: false,
                open_after: false,
            });
            cx.notify();
        }
    }

    /// Takes the archive's contents out, off the window's thread: into a new folder named after
    /// it, or straight here.
    fn extract_now(
        &mut self,
        archive: PathBuf,
        here: bool,
        replace: bool,
        open_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.message = Some(format!("Extracting {}…", display_name(&archive)).into());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    if here {
                        crate::archive::extract_here(&archive, replace)
                    } else {
                        crate::archive::extract_all(&archive).map(|folder| vec![folder])
                    }
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                match done {
                    Ok(made) => {
                        this.message = None;
                        this.push_undo(Undo::Made(made.clone()));
                        if open_after && !here && let Some(folder) = made.first() {
                            this.go(folder.clone(), window, cx);
                        } else {
                            this.relist(cx);
                            this.keep_selected = made
                                .iter()
                                .filter_map(|path| path.file_name().map(ToOwned::to_owned))
                                .collect();
                        }
                    }
                    Err(error) => this.message = Some(format!("Couldn't extract it: {error}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks before emptying the Trash.
    pub(super) fn ask_empty_trash(&mut self, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::EmptyTrash);
        cx.notify();
    }

    fn empty_trash_now(&mut self, cx: &mut Context<Self>) {
        self.message = Some("Emptying the Trash…".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = cx.background_executor().spawn(async { wayplorer_fs::empty_trash() }).await;
            this.update(cx, |this, cx| {
                this.message = Some(match done {
                    Ok(0) => "The Trash was empty".into(),
                    Ok(gone) => format!("Deleted {gone} items from the Trash for good").into(),
                    Err(error) => format!("Couldn't empty the Trash: {error}").into(),
                });
                this.relist(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The dialog, if one is open.
    pub(super) fn dialog_view(&self, cx: &mut Context<Self>) -> Option<Alert> {
        let dialog = self.dialog.as_ref()?;
        let this = cx.entity().downgrade();
        let act = |run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            move |window: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| run(this, window, cx)).ok();
            }
        };
        let cancel = AlertButton::new(
            "Cancel",
            AlertRole::Cancel,
            act(|this, _, cx| {
                this.dialog = None;
                cx.notify();
            }),
        );
        Some(match dialog {
            Dialog::DeleteForever(paths) => Alert::new(
                "delete-forever",
                if paths.len() == 1 {
                    format!("Delete “{}” for good?", display_name(&paths[0]))
                } else {
                    format!("Delete {} items for good?", paths.len())
                },
            )
            .message(if paths.len() == 1 {
                "It won't go to the Trash. This can't be undone."
            } else {
                "They won't go to the Trash. This can't be undone."
            })
            .button(AlertButton::new(
                "Delete",
                AlertRole::Destructive,
                act(|this, _, cx| {
                    if let Some(Dialog::DeleteForever(paths)) = this.dialog.take() {
                        this.delete_forever_now(paths, cx);
                    }
                }),
            ))
            .button(cancel),
            Dialog::Rename { field, .. } => Alert::new("rename", "Rename")
                .width(340.)
                .content(field.clone())
                .focus_first(field.read(cx).focus_handle(cx))
                .button(AlertButton::new(
                    "Rename",
                    AlertRole::Main,
                    act(|this, window, cx| this.submit_rename(window, cx)),
                ))
                .button(cancel),
            Dialog::Extract { archive, advanced, replace, open_after } => {
                let theme = cx.theme();
                let secondary = theme.secondary_label;
                let (advanced, replace, open_after) = (*advanced, *replace, *open_after);
                let toggle_row = |id: &'static str, label: &'static str, on: bool, set: fn(&mut Dialog, bool)| {
                    let this = this.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .text_size(px(12.))
                        .child(label)
                        .child(Toggle::new(id, on).size(ButtonSize::Mini).on_change(move |on, _, cx| {
                            this.update(cx, |this, cx| {
                                if let Some(dialog) = &mut this.dialog {
                                    set(dialog, on);
                                }
                                cx.notify();
                            })
                            .ok();
                        }))
                };
                let content = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("extract-advanced")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(12.))
                            .text_color(secondary)
                            .cursor_pointer()
                            .child(
                                svg()
                                    .data(if advanced { icons::CHEVRON_DOWN } else { icons::FORWARD })
                                    .size(px(10.))
                                    .text_color(secondary),
                            )
                            .child("Advanced")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(Dialog::Extract { advanced, .. }) = &mut this.dialog {
                                    *advanced = !*advanced;
                                }
                                cx.notify();
                            })),
                    )
                    .when(advanced, |this| {
                        this.child(toggle_row(
                            "extract-replace",
                            "Here, replace files with the same name",
                            replace,
                            |dialog, on| {
                                if let Dialog::Extract { replace, .. } = dialog {
                                    *replace = on;
                                }
                            },
                        ))
                        .child(toggle_row(
                            "extract-open",
                            "Open the new folder when done",
                            open_after,
                            |dialog, on| {
                                if let Dialog::Extract { open_after, .. } = dialog {
                                    *open_after = on;
                                }
                            },
                        ))
                    });
                let extract = |here: bool| {
                    let this = this.clone();
                    move |window: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| {
                            if let Some(Dialog::Extract { archive, replace, open_after, .. }) = this.dialog.take() {
                                this.extract_now(archive, here, replace, open_after, window, cx);
                            }
                        })
                        .ok();
                    }
                };
                Alert::new("extract", format!("Extract “{}”", display_name(archive)))
                    .width(320.)
                    .message("Into a new folder named after it, or straight into this folder?")
                    .content(content)
                    .button(AlertButton::new("Into a New Folder", AlertRole::Main, extract(false)))
                    .button(AlertButton::new("Here", AlertRole::Normal, extract(true)))
                    .button(cancel)
            }
            Dialog::EmptyTrash => Alert::new("empty-trash", "Empty the Trash?")
                .message("Everything in it will be deleted for good. This can't be undone.")
                .button(AlertButton::new(
                    "Empty Trash",
                    AlertRole::Destructive,
                    act(|this, _, cx| {
                        this.dialog = None;
                        this.empty_trash_now(cx);
                    }),
                ))
                .button(cancel),
        })
    }
}
