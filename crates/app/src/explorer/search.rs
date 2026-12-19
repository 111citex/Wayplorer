//! Searching: the box in the toolbar filters the folder shown as you type, and with indexing
//! on, finds names across all your files from the index, best matches first.

use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use wayplorer_index::{Found, Index};

/// The most results shown from the index.
const MOST: usize = 500;

/// The index, and its building.
#[derive(Default)]
pub(super) struct SearchState {
    pub(super) query: String,
    pub(super) results: Vec<Found>,
    pub(super) index: Option<Arc<Index>>,
    /// While it's being built: how many entries it has found so far, and how to stop it.
    building: Option<(Arc<AtomicUsize>, Arc<AtomicBool>)>,
    pub(super) selected_result: Option<usize>,
}

impl Explorer {
    pub(super) fn make_search_field(window: &mut Window, cx: &mut Context<Self>) -> (Entity<TextArea>, Subscription) {
        let field = cx.new(|cx| {
            TextArea::single_line(cx)
                .placeholder("Search")
                // As tall as the path beside it.
                .size(ButtonSize::Regular)
        });
        let events = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            match event {
                TextAreaEvent::Changed => {
                    let query = field.read(cx).text(cx);
                    this.set_query(query, cx);
                }
                // Enter goes to the first result.
                TextAreaEvent::Submitted(_) => {
                    if !this.search.results.is_empty() {
                        this.search.selected_result = Some(0);
                        this.open_result(0, window, cx);
                    } else {
                        window.focus(&this.focus, cx);
                    }
                }
                TextAreaEvent::Tab { .. } => {}
            }
        });
        (field, events)
    }

    pub(super) fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search.query = query;
        self.search.selected_result = None;
        self.search.results = match (&self.search.index, self.settings.indexing) {
            (Some(index), true) if !self.search.query.trim().is_empty() => {
                index.search(&self.search.query, MOST)
            }
            _ => Vec::new(),
        };
        self.refresh_rows();
        cx.notify();
    }

    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_field.update(cx, |field, cx| field.clear(cx));
        self.set_query(String::new(), cx);
        window.focus(&self.focus, cx);
    }

    /// Whether the folder's entry passes the search box.
    pub(super) fn search_hides(&self, entry: &Entry) -> bool {
        let query = self.search.query.trim();
        !query.is_empty()
            && !entry
                .name
                .to_string_lossy()
                .to_lowercase()
                .contains(&query.to_lowercase())
    }

    /// Whether the index's results are shown, instead of the folder.
    pub(super) fn showing_results(&self) -> bool {
        self.settings.indexing && !self.search.query.trim().is_empty() && self.search.index.is_some()
    }

    /// Loads the kept index, then builds it again in the background, when indexing is on.
    pub(super) fn start_indexing(&mut self, cx: &mut Context<Self>) {
        if !self.settings.indexing || self.search.building.is_some() {
            return;
        }
        let counted = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        self.search.building = Some((counted.clone(), stop.clone()));
        let hidden = self.settings.show_hidden;
        let roots = vec![std::env::home_dir().unwrap_or_else(|| "/".into())];
        cx.spawn(async move |this, cx| {
            // What was kept last time, right away.
            let kept = cx
                .background_executor()
                .spawn(async move { Index::load(&Index::file()).ok() })
                .await;
            if let Some(kept) = kept {
                this.update(cx, |this, cx| {
                    this.search.index = Some(Arc::new(kept));
                    let query = this.search.query.clone();
                    this.set_query(query, cx);
                })
                .ok();
            }
            // Then built again, and kept for next time.
            let fresh = {
                let (counted, stop) = (counted.clone(), stop.clone());
                cx.background_executor()
                    .spawn(async move {
                        let index = Index::build(&roots, hidden, &stop, &counted);
                        if !stop.load(Ordering::Relaxed) {
                            index.save(&Index::file()).ok();
                        }
                        index
                    })
                    .await
            };
            this.update(cx, |this, cx| {
                this.search.building = None;
                if !stop.load(Ordering::Relaxed) {
                    this.search.index = Some(Arc::new(fresh));
                    let query = this.search.query.clone();
                    this.set_query(query, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        // The count shows while it builds.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let going = this
                    .update(cx, |this, cx| {
                        cx.notify();
                        this.search.building.is_some()
                    })
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn set_indexing(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.indexing = on;
        self.settings.save();
        if on {
            self.start_indexing(cx);
        } else {
            if let Some((_, stop)) = self.search.building.take() {
                stop.store(true, Ordering::Relaxed);
            }
            self.search.index = None;
            self.search.results.clear();
            std::fs::remove_file(Index::file()).ok();
        }
        cx.notify();
    }

    /// The status of indexing, for the status bar.
    pub(super) fn indexing_status(&self) -> Option<String> {
        let (counted, _) = self.search.building.as_ref()?;
        Some(format!("Indexing… {} found", counted.load(Ordering::Relaxed)))
    }

    /// Opens a result: a folder in this window, a file in its default app.
    pub(super) fn open_result(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.search.results.get(at).cloned() else {
            return;
        };
        if found.folder {
            self.clear_search(window, cx);
            self.go(found.path, window, cx);
        } else if let Err(error) = open_with_default_app(&found.path) {
            self.message = Some(format!("Couldn't open it: {error}").into());
            cx.notify();
        }
    }

    /// The index's results: name, and the folder it's in.
    pub(super) fn results_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (accent, on_accent, hover, secondary) = (
            theme.accent,
            theme.on_accent,
            theme.control_hover,
            theme.secondary_label,
        );
        let mut page = theme.label;
        page.alpha = 0.2;
        let count = self.search.results.len();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .text_size(px(12.))
                    .text_color(secondary)
                    .child(if count == 0 {
                        format!("Nothing called “{}” in your files", self.search.query.trim())
                    } else if count >= MOST {
                        format!("The best {MOST} for “{}” in your files", self.search.query.trim())
                    } else {
                        format!("{count} found in your files")
                    }),
            )
            .child(
                uniform_list(
                    "results",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|at| {
                                let found = this.search.results.get(at)?;
                                let selected = this.search.selected_result == Some(at);
                                let name = found
                                    .path
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                let folder = found
                                    .path
                                    .parent()
                                    .map(|folder| folder.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                Some(
                                    div()
                                        .id(("result", at))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .w_full()
                                        .h(px(30.))
                                        .px_2()
                                        .rounded(px(6.))
                                        .rounded_smoothing(1.)
                                        .when(selected, |this| this.bg(accent).text_color(on_accent))
                                        .when(!selected, |this| this.hover_style(move |style| style.bg(hover)))
                                        .child(if found.folder {
                                            svg()
                                                .data(icons::FOLDER)
                                                .flex_none()
                                                .size(px(18.))
                                                .text_color(if selected { on_accent } else { accent })
                                                .into_any_element()
                                        } else {
                                            file_icon(
                                                std::ffi::OsStr::new(&name),
                                                18.,
                                                page,
                                                selected.then_some(on_accent),
                                            )
                                        })
                                        .child(div().flex_none().max_w(px(320.)).truncate().child(name))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(12.))
                                                .text_color(if selected { on_accent } else { secondary })
                                                .child(folder),
                                        )
                                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                            this.search.selected_result = Some(at);
                                            if event.click_count() >= 2 {
                                                this.open_result(at, window, cx);
                                            }
                                            cx.notify();
                                        })),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .smooth_scroll()
                .flex_1()
                .px_1(),
            )
    }
}
