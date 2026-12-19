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
    Format {
        volume: crate::udisks::Volume,
        /// Which of `udisks::FORMATS`.
        kind: usize,
        label: Entity<TextArea>,
        advanced: bool,
        /// Overwrite every byte with zeros first.
        zero: bool,
        /// Asked once already: now whether to erase everything.
        sure: bool,
    },
    Convert {
        path: PathBuf,
        targets: Vec<crate::convert::Target>,
        chosen: usize,
    },
    OpenWith {
        path: PathBuf,
        /// The apps for its type, the default first; every app.
        fitting: Vec<wayplorer_mime::DesktopApp>,
        every: Vec<wayplorer_mime::DesktopApp>,
        show_every: bool,
        /// The one picked, by its id.
        chosen: Option<String>,
        /// Make it the default for this type too.
        always: bool,
    },
    Compress {
        paths: Vec<PathBuf>,
        name: Entity<TextArea>,
        password: Entity<TextArea>,
        pack: crate::archive::Pack,
        squeeze: crate::archive::Squeeze,
        advanced: bool,
    },
}

/// Ready-made choices for compressing: a name, a format and how hard to squeeze.
const PRESETS: [(&str, crate::archive::Pack, crate::archive::Squeeze); 3] = [
    ("Quick ZIP", crate::archive::Pack::Zip, crate::archive::Squeeze::Fast),
    ("Balanced ZIP", crate::archive::Pack::Zip, crate::archive::Squeeze::Normal),
    ("Smallest 7z", crate::archive::Pack::SevenZ, crate::archive::Squeeze::Smallest),
];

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

    /// Asks how to compress the selection: a name, a preset, and, folded away, the format,
    /// how hard to squeeze and a password.
    pub(super) fn ask_compress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        let Some(first) = paths.first() else { return };
        let base = if paths.len() == 1 {
            display_name(first).into_owned()
        } else {
            "Archive".to_string()
        };
        let name = cx.new(|cx| TextArea::single_line(cx).size(ButtonSize::Regular));
        name.update(cx, |field, cx| {
            field.set_text(&base, cx);
            field.select_range(0, base.len(), cx);
        });
        let password = cx.new(|cx| {
            TextArea::single_line(cx).size(ButtonSize::Regular).placeholder("No password")
        });
        let _ = window;
        self.dialog = Some(Dialog::Compress {
            paths,
            name,
            password,
            pack: crate::archive::Pack::Zip,
            squeeze: crate::archive::Squeeze::Normal,
            advanced: false,
        });
        cx.notify();
    }

    /// Compresses as the dialog says, off the window's thread.
    fn compress_now(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Compress { paths, name, password, pack, squeeze, .. }) = self.dialog.take() else {
            return;
        };
        let base = name.read(cx).text(cx).trim().to_string();
        let base = if base.is_empty() { "Archive".to_string() } else { base.replace('/', "-") };
        let password = password.read(cx).text(cx);
        let options = crate::archive::PackOptions {
            pack,
            squeeze,
            password: (pack.takes_password() && !password.is_empty()).then_some(password),
        };
        let file = format!("{base}{}", pack.extension());
        let to = self.path.join(wayplorer_fs::free_name(&self.path, std::ffi::OsStr::new(&file)));
        self.message = Some(format!("Compressing into {}…", display_name(&to)).into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let target = to.clone();
            let done = cx
                .background_executor()
                .spawn(async move { crate::archive::compress_with(&paths, &target, &options) })
                .await;
            this.update(cx, |this, cx| {
                match done {
                    Ok(()) => {
                        this.message = None;
                        this.push_undo(Undo::Made(vec![to.clone()]));
                        this.relist(cx);
                        this.keep_selected = to.file_name().map(ToOwned::to_owned).into_iter().collect();
                    }
                    Err(error) => this.message = Some(format!("Couldn't compress it: {error}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks how to format a removable drive: a name, a file system, and, folded away, erasing
    /// every byte. Then asks again, as it erases everything.
    pub(super) fn ask_format(&mut self, volume: crate::udisks::Volume, window: &mut Window, cx: &mut Context<Self>) {
        if !volume.can_format() {
            return;
        }
        let _ = window;
        let label = cx.new(|cx| TextArea::single_line(cx).size(ButtonSize::Regular).placeholder("No name"));
        let name = if volume.name.ends_with(" Volume") { "USB".to_string() } else { volume.name.clone() };
        label.update(cx, |field, cx| {
            field.set_text(&name, cx);
            field.select_range(0, name.len(), cx);
        });
        self.dialog = Some(Dialog::Format { volume, kind: 0, label, advanced: false, zero: false, sure: false });
        cx.notify();
    }

    /// Asks which app opens the selected file, its apps listed first, every app a switch
    /// away, and whether it's always to open files like it. The apps are read off the
    /// window's thread.
    pub(super) fn ask_open_with(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.selected_paths().pop() else { return };
        let name = display_name(&path).into_owned();
        cx.spawn(async move |this, cx| {
            let (fitting, every) = cx
                .background_executor()
                .spawn(async move {
                    let (fitting, every) = (wayplorer_mime::apps_for(&name), wayplorer_mime::all_apps());
                    // Their icons found now, so drawing them never waits on the disk.
                    for app in fitting.iter().chain(&every) {
                        if let Some(icon) = &app.icon {
                            wayplorer_mime::icon_path(icon);
                        }
                    }
                    (fitting, every)
                })
                .await;
            this.update(cx, |this, cx| {
                let chosen = fitting.first().map(|app| app.id.clone());
                let show_every = fitting.is_empty();
                this.dialog = Some(Dialog::OpenWith { path, fitting, every, show_every, chosen, always: false });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_with_now(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::OpenWith { path, fitting, every, chosen, always, .. }) = self.dialog.take() else { return };
        let Some(app) = fitting.iter().chain(&every).find(|app| Some(&app.id) == chosen.as_ref()).cloned() else {
            return;
        };
        if always && let Err(error) = wayplorer_mime::set_default(&display_name(&path), &app.id) {
            self.message = Some(format!("Couldn't make {} the default: {error}", app.name).into());
        }
        if let Err(error) = app.launch(std::slice::from_ref(&path)) {
            self.message = Some(format!("Couldn't open it with {}: {error}", app.name).into());
        }
        cx.notify();
    }

    /// Asks what the selected file is to be converted to.
    pub(super) fn ask_convert(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.selected_paths().pop() else { return };
        let targets = crate::convert::targets(&display_name(&path));
        if !targets.is_empty() {
            self.dialog = Some(Dialog::Convert { path, targets, chosen: 0 });
            cx.notify();
        }
    }

    /// Converts as the dialog says, off the window's thread, selecting what's made.
    fn convert_now(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Convert { path, targets, chosen }) = self.dialog.take() else { return };
        let Some(target) = targets.get(chosen).copied() else { return };
        self.message = Some(format!("Converting {} to {}…", display_name(&path), target.label).into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let converting = path.clone();
            let done = cx
                .background_executor()
                .spawn(async move { crate::convert::convert(&converting, target.extension, None) })
                .await;
            this.update(cx, |this, cx| {
                match done {
                    Ok(made) => {
                        this.message = Some(format!("Made {}", display_name(&made)).into());
                        this.push_undo(Undo::Made(vec![made.clone()]));
                        this.relist(cx);
                        this.keep_selected = made.file_name().map(ToOwned::to_owned).into_iter().collect();
                    }
                    Err(error) => this.message = Some(format!("Couldn't convert it: {error}").into()),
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
            Dialog::Format { volume, kind, label, advanced, zero, sure } if *sure => {
                let _ = (kind, label, advanced, zero);
                Alert::new("format-sure", format!("Erase everything on “{}”?", volume.name))
                    .message("Formatting deletes every file on it, for good. This can't be undone.")
                    .button(AlertButton::new(
                        "Erase and Format",
                        AlertRole::Destructive,
                        act(|this, _, cx| {
                            if let Some(Dialog::Format { volume, kind, label, zero, .. }) = this.dialog.take() {
                                let name = label.read(cx).text(cx).trim().to_string();
                                let kind = crate::udisks::FORMATS[kind.min(crate::udisks::FORMATS.len() - 1)].1;
                                this.format_now(volume, kind, name, zero, cx);
                            }
                        }),
                    ))
                    .button(cancel)
            }
            Dialog::Format { volume, kind, label, advanced, zero, .. } => {
                let theme = cx.theme();
                let secondary = theme.secondary_label;
                let (kind, advanced, zero) = (*kind, *advanced, *zero);
                const INNER: f32 = 304.;
                let heading = |text: &'static str| {
                    div().text_size(px(11.)).font_weight(waykit::FontWeight::SEMIBOLD).text_color(secondary).child(text)
                };
                let this_for = this.clone();
                let mut content = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(heading("Name"))
                    .child(label.clone())
                    .child(heading("File system"))
                    .child(
                        SegmentedControl::new(
                            "format-kind",
                            crate::udisks::FORMATS.map(|(shown, _)| shown).to_vec(),
                            kind,
                        )
                        .size(ButtonSize::Small)
                        .segment_width(INNER / crate::udisks::FORMATS.len() as f32)
                        .label("File system")
                        .on_pick(move |at, _, cx| {
                            this_for
                                .update(cx, |this, cx| {
                                    if let Some(Dialog::Format { kind, .. }) = &mut this.dialog {
                                        *kind = at;
                                    }
                                    cx.notify();
                                })
                                .ok();
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(secondary)
                            .child(match kind {
                                0 => "Works on Windows, macOS, Linux, cameras and TVs. Files of any size.",
                                1 => "Works almost everywhere, older devices too. No file over 4 GB; names up to 11 letters.",
                                2 => "Windows' own. macOS reads it but can't write to it.",
                                _ => "Linux's own, with permissions. Windows and macOS can't read it.",
                            }),
                    )
                    .child(
                        div()
                            .id("format-advanced")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .pt_1()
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
                                if let Some(Dialog::Format { advanced, .. }) = &mut this.dialog {
                                    *advanced = !*advanced;
                                }
                                cx.notify();
                            })),
                    );
                if advanced {
                    let this_for = this.clone();
                    content = content.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .text_size(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child("Overwrite with zeros")
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(secondary)
                                            .child("Slow: what was there can't be brought back by any tool."),
                                    ),
                            )
                            .child(Toggle::new("format-zero", zero).size(ButtonSize::Mini).on_change(move |on, _, cx| {
                                this_for
                                    .update(cx, |this, cx| {
                                        if let Some(Dialog::Format { zero, .. }) = &mut this.dialog {
                                            *zero = on;
                                        }
                                        cx.notify();
                                    })
                                    .ok();
                            })),
                    );
                }
                // At most three quarters of the window, what's past that scrolling.
                let content = div()
                    .relative()
                    .group("format-bar")
                    .child(
                        div()
                            .id("format-scroll")
                            .max_h(px((self.viewport_height * 0.75 - 170.).max(160.)))
                            .overflow_y_scroll()
                            .smooth_scroll()
                            .track_scroll(&self.popover_scroll)
                            .child(content),
                    )
                    .child(super::hover_bar("format-bar", &self.popover_scroll, cx));
                Alert::new("format", format!("Format “{}”", volume.name))
                    .width(340.)
                    .message(format!("{} · {}", format::size(volume.size), if volume.fs_type.is_empty() { "empty" } else { &volume.fs_type }))
                    .content(content)
                    .focus_first(label.read(cx).focus_handle(cx))
                    .button(AlertButton::new(
                        "Format…",
                        AlertRole::Main,
                        act(|this, _, cx| {
                            if let Some(Dialog::Format { sure, .. }) = &mut this.dialog {
                                *sure = true;
                            }
                            cx.notify();
                        }),
                    ))
                    .button(cancel)
            }
            Dialog::Convert { path, targets, chosen } => {
                let theme = cx.theme();
                let (control, hover, accent, on_accent) =
                    (theme.control, theme.control_hover, theme.accent, theme.on_accent);
                let chosen = *chosen;
                let chips = div().flex().flex_wrap().gap_1p5().children(targets.iter().enumerate().map(|(at, target)| {
                    let on = at == chosen;
                    div()
                        .id(("convert-to", at))
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .px_3()
                        .rounded(px(14.))
                        .rounded_smoothing(1.)
                        .cursor_pointer()
                        .text_size(px(12.))
                        .when(on, |this| this.bg(accent).text_color(on_accent))
                        .when(!on, |this| this.bg(control).hover_style(move |style| style.bg(hover)))
                        .child(target.label)
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            if let Some(Dialog::Convert { chosen, .. }) = &mut this.dialog {
                                *chosen = at;
                            }
                            // A double click converts at once.
                            if event.click_count() >= 2 {
                                this.convert_now(cx);
                            }
                            cx.notify();
                        }))
                }));
                Alert::new("convert", format!("Convert “{}”", display_name(path)))
                    .width(340.)
                    .message("To a new file beside it; the original stays as it is.")
                    .content(chips)
                    .button(AlertButton::new("Convert", AlertRole::Main, act(|this, _, cx| this.convert_now(cx))))
                    .button(cancel)
            }
            Dialog::OpenWith { path, fitting, every, show_every, chosen, always } => {
                let theme = cx.theme();
                let (secondary, accent, on_accent, hover) =
                    (theme.secondary_label, theme.accent, theme.on_accent, theme.control_hover);
                let shown: Vec<wayplorer_mime::DesktopApp> =
                    if *show_every { every.clone() } else { fitting.clone() };
                let name = display_name(path).into_owned();
                let extension = name.rsplit_once('.').map(|(_, extension)| format!(".{extension}"));
                let rows = div().flex().flex_col().gap_0p5().children(shown.into_iter().enumerate().map(|(at, app)| {
                    let picked = chosen.as_deref() == Some(app.id.as_str());
                    let id = app.id.clone();
                    div()
                        .id(("open-with", at))
                        .flex()
                        .items_center()
                        .h(px(30.))
                        .px_2()
                        .rounded(px(6.))
                        .rounded_smoothing(1.)
                        .cursor_pointer()
                        .when(picked, |this| this.bg(accent).text_color(on_accent))
                        .when(!picked, |this| this.hover_style(move |style| style.bg(hover)))
                        .gap_2()
                        .child(match app.icon.as_deref().and_then(wayplorer_mime::icon_path) {
                            Some(icon) => img(icon).flex_none().size(px(20.)).into_any_element(),
                            None => div().flex_none().size(px(20.)).into_any_element(),
                        })
                        .child(div().truncate().child(app.name.clone()))
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            if let Some(Dialog::OpenWith { chosen, .. }) = &mut this.dialog {
                                *chosen = Some(id.clone());
                            }
                            // A double click opens with it at once.
                            if event.click_count() >= 2 {
                                this.open_with_now(cx);
                            }
                            cx.notify();
                        }))
                }));
                let toggle_row = |id: &'static str, label: String, on: bool, set: fn(&mut Dialog, bool)| {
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
                            .relative()
                            .group("open-with-bar")
                            .child(
                                div()
                                    .id("open-with-scroll")
                                    .max_h(px((self.viewport_height * 0.75 - 230.).max(140.)))
                                    .overflow_y_scroll()
                                    .smooth_scroll()
                                    .track_scroll(&self.popover_scroll)
                                    .child(rows),
                            )
                            .child(super::hover_bar("open-with-bar", &self.popover_scroll, cx)),
                    )
                    .child(toggle_row("open-with-every", "Show every app".into(), *show_every, |dialog, on| {
                        if let Dialog::OpenWith { show_every, .. } = dialog {
                            *show_every = on;
                        }
                    }))
                    .when_some(extension, |this, extension| {
                        this.child(toggle_row(
                            "open-with-always",
                            format!("Always open {extension} files with it"),
                            *always,
                            |dialog, on| {
                                if let Dialog::OpenWith { always, .. } = dialog {
                                    *always = on;
                                }
                            },
                        ))
                    })
                    .when(fitting.is_empty() && !*show_every, |this| {
                        this.child(div().text_size(px(12.)).text_color(secondary).child("No app says it opens these."))
                    });
                Alert::new("open-with", format!("Open “{name}” With"))
                    .width(340.)
                    .content(content)
                    .button(AlertButton::new("Open", AlertRole::Main, act(|this, _, cx| this.open_with_now(cx))))
                    .button(cancel)
            }
            Dialog::Compress { paths, name, password, pack, squeeze, advanced } => {
                let theme = cx.theme();
                let secondary = theme.secondary_label;
                let (pack, squeeze, advanced) = (*pack, *squeeze, *advanced);
                const INNER: f32 = 304.;
                let heading = |text: &'static str| {
                    div().text_size(px(11.)).font_weight(waykit::FontWeight::SEMIBOLD).text_color(secondary).child(text)
                };
                let set = |change: fn(&mut Dialog, usize)| {
                    let this = this.clone();
                    move |at: usize, _: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| {
                            if let Some(dialog) = &mut this.dialog {
                                change(dialog, at);
                            }
                            cx.notify();
                        })
                        .ok();
                    }
                };
                let preset = PRESETS.iter().position(|(_, p, s)| *p == pack && *s == squeeze);
                let mut content = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(heading("Name"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().flex_1().min_w_0().child(name.clone()))
                            .child(div().flex_none().text_color(secondary).child(pack.extension())),
                    )
                    .child(heading("Preset"))
                    .child(
                        SegmentedControl::new(
                            "compress-preset",
                            PRESETS.map(|(label, ..)| label).to_vec(),
                            preset.unwrap_or(usize::MAX),
                        )
                        .size(ButtonSize::Small)
                        .segment_width(INNER / PRESETS.len() as f32)
                        .label("Preset")
                        .on_pick(set(|dialog, at| {
                            if let Dialog::Compress { pack, squeeze, .. } = dialog {
                                (*pack, *squeeze) = (PRESETS[at].1, PRESETS[at].2);
                            }
                        })),
                    )
                    .child(
                        div()
                            .id("compress-advanced")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .pt_1()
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
                                if let Some(Dialog::Compress { advanced, .. }) = &mut this.dialog {
                                    *advanced = !*advanced;
                                }
                                cx.notify();
                            })),
                    );
                if advanced {
                    use crate::archive::{Pack, Squeeze};
                    content = content
                        .child(heading("Format"))
                        .child(
                            SegmentedControl::new(
                                "compress-format",
                                Pack::ALL.map(Pack::label).to_vec(),
                                Pack::ALL.iter().position(|known| *known == pack).unwrap_or(0),
                            )
                            .size(ButtonSize::Small)
                            .segment_width(INNER / Pack::ALL.len() as f32)
                            .label("Format")
                            .on_pick(set(|dialog, at| {
                                if let Dialog::Compress { pack, .. } = dialog {
                                    *pack = Pack::ALL[at];
                                }
                            })),
                        )
                        .child(heading("Compression"))
                        .child(
                            SegmentedControl::new(
                                "compress-squeeze",
                                Squeeze::ALL.map(Squeeze::label).to_vec(),
                                Squeeze::ALL.iter().position(|known| *known == squeeze).unwrap_or(2),
                            )
                            .size(ButtonSize::Small)
                            .segment_width(INNER / Squeeze::ALL.len() as f32)
                            .label("Compression")
                            .on_pick(set(|dialog, at| {
                                if let Dialog::Compress { squeeze, .. } = dialog {
                                    *squeeze = Squeeze::ALL[at];
                                }
                            })),
                        )
                        .child(heading("Password"))
                        .child(if pack.takes_password() {
                            div().child(password.clone()).into_any_element()
                        } else {
                            div()
                                .text_size(px(12.))
                                .text_color(secondary)
                                .child("TAR.GZ can't be locked: pick ZIP or 7z for a password.")
                                .into_any_element()
                        });
                }
                // At most three quarters of the window, what's past that scrolling.
                let content = div()
                    .relative()
                    .group("compress-bar")
                    .child(
                        div()
                            .id("compress-scroll")
                            .max_h(px((self.viewport_height * 0.75 - 170.).max(160.)))
                            .overflow_y_scroll()
                            .smooth_scroll()
                            .track_scroll(&self.popover_scroll)
                            .child(content),
                    )
                    .child(super::hover_bar("compress-bar", &self.popover_scroll, cx));
                let count = paths.len();
                Alert::new(
                    "compress",
                    if count == 1 {
                        format!("Compress “{}”", display_name(&paths[0]))
                    } else {
                        format!("Compress {count} items")
                    },
                )
                .width(340.)
                .content(content)
                .focus_first(name.read(cx).focus_handle(cx))
                .button(AlertButton::new(
                    "Compress",
                    AlertRole::Main,
                    act(|this, _, cx| this.compress_now(cx)),
                ))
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
