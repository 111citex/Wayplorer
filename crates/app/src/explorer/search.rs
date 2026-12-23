//! Searching: the box in the toolbar filters the folder shown as you type, and with indexing
//! on, finds names across all your files from the index, best matches first. Filters typed
//! beside the words (`size:>10MB`, `type:image`, … see `wayplorer_search`), or picked from the
//! filter button, narrow either; `content:` looks inside the files under the folder instead.

use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use wayplorer_index::{Found, Index};
use wayplorer_search::{Hit, Kind as FindKind, Query};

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
    /// The selected result, as the preview reads it: its path, and an entry made for it.
    pub(super) result_entry: Option<(PathBuf, Entry)>,
    /// The query, read.
    pub(super) parsed: Query,
    /// For a search inside files: the line each result has the text on, beside `results`.
    pub(super) lines: Vec<SharedString>,
    /// A search inside files, going on or done.
    pub(super) inside: Option<InsideRun>,
    /// Counts the queries, so a search answering an older one is dropped.
    generation: u64,
    /// What's changed in the home folder since the index was built, kept up by inotify, and
    /// whether that's news since the results were last made; how to stop watching.
    live: Arc<Mutex<wayplorer_index::Changes>>,
    live_news: Arc<AtomicBool>,
    live_stop: Option<Arc<AtomicBool>>,
}

/// A search inside files: under which folder, how to stop it, how many files it's looked in,
/// what it's found so far, and whether it's done.
pub(super) struct InsideRun {
    folder: PathBuf,
    /// Whether it looks at names through every folder in it, not inside files.
    names_only: bool,
    stop: Arc<AtomicBool>,
    looked: Arc<AtomicUsize>,
    found: Arc<Mutex<Vec<Hit>>>,
    done: Arc<AtomicBool>,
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
                        this.select_result(0);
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
        self.search.parsed = Query::parse(&self.search.query);
        self.search.selected_result = None;
        self.search.result_entry = None;
        self.search.generation += 1;
        if let Some(run) = self.search.inside.take() {
            run.stop.store(true, Ordering::Relaxed);
        }
        self.search.results.clear();
        self.search.lines.clear();
        let parsed = self.search.parsed.clone();
        let wanted = !parsed.words.trim().is_empty() || parsed.has_filters();
        if parsed.content.is_some() {
            self.search_inside(false, cx);
        } else if self.settings.deep_search && wanted {
            self.search_inside(true, cx);
        } else if let (Some(index), true) = (self.search.index.clone(), self.settings.indexing)
            && wanted
        {
            let live = self.search.live.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
            if parsed.has_filters() {
                // Filters may need each file's size or date: off the window's thread.
                let generation = self.search.generation;
                cx.spawn(async move |this, cx| {
                    let found = cx
                        .background_executor()
                        .spawn(async move {
                            let keep = |found: &Found| {
                                !live.is_gone(&found.path) && parsed.matches_path(&found.path, found.folder)
                            };
                            // What's new first, then what the index has.
                            let mut found: Vec<Found> =
                                live.added_matching(&parsed.words, keep).cloned().collect();
                            found.extend(index.search_where(&parsed.words, MOST, keep));
                            found.truncate(MOST);
                            found
                        })
                        .await;
                    this.update(cx, |this, cx| {
                        if this.search.generation == generation {
                            this.search.results = found;
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            } else {
                let mut found: Vec<Found> = live.added_matching(&parsed.words, |_| true).cloned().collect();
                found.extend(index.search_where(&parsed.words, MOST, |found| !live.is_gone(&found.path)));
                found.truncate(MOST);
                self.search.results = found;
            }
        }
        self.refresh_rows();
        cx.notify();
    }

    /// Sets the search box's text, as if typed.
    pub(super) fn set_search_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search_field.update(cx, |field, cx| field.set_text(&text, cx));
        self.set_query(text, cx);
        self.search_field.update(cx, |field, cx| field.focus(window, cx));
    }

    /// Looks through everything under the folder, a moment after the typing stops, showing
    /// what's found as it's found: inside files for the `content:` text, or, with
    /// `names_only`, at names and details, through every folder in it.
    fn search_inside(&mut self, names_only: bool, cx: &mut Context<Self>) {
        let run = InsideRun {
            folder: self.path.clone(),
            names_only,
            stop: Arc::new(AtomicBool::new(false)),
            looked: Arc::new(AtomicUsize::new(0)),
            found: Arc::new(Mutex::new(Vec::new())),
            done: Arc::new(AtomicBool::new(false)),
        };
        let (stop, looked, found, done) =
            (run.stop.clone(), run.looked.clone(), run.found.clone(), run.done.clone());
        self.search.inside = Some(run);
        let (query, root, hidden) =
            (self.search.parsed.clone(), self.path.clone(), self.settings.show_hidden);
        let generation = self.search.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            if stop.load(Ordering::Relaxed) {
                return;
            }
            {
                let (stop, done) = (stop.clone(), done.clone());
                std::thread::spawn(move || {
                    if names_only {
                        wayplorer_search::search_names(&root, &query, hidden, &stop, &looked, &found);
                    } else {
                        wayplorer_search::search_contents(&root, &query, hidden, &stop, &looked, &found)
                            .ok();
                    }
                    done.store(true, Ordering::Relaxed);
                });
            }
            // What's found shows as it comes.
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let going = this
                    .update(cx, |this, cx| {
                        if this.search.generation != generation {
                            return false;
                        }
                        let finished = done.load(Ordering::Relaxed);
                        if let Some(run) = &this.search.inside {
                            let hits = run.found.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                            for hit in &hits[this.search.results.len().min(hits.len())..] {
                                this.search.results.push(Found { path: hit.path.clone(), folder: hit.folder });
                                if !run.names_only {
                                    this.search.lines.push(hit.line.clone().into());
                                }
                            }
                        }
                        cx.notify();
                        !finished
                    })
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_field.update(cx, |field, cx| field.clear(cx));
        self.set_query(String::new(), cx);
        window.focus(&self.focus, cx);
    }

    /// Whether the folder's entry fails the search box: its words and filters.
    pub(super) fn search_hides(&self, entry: &Entry) -> bool {
        let query = &self.search.parsed;
        !query.is_empty()
            && !query.matches(
                &entry.name.to_string_lossy(),
                entry.is_folder(),
                entry
                    .meta
                    .as_ref()
                    .map(|meta| (meta.size, meta.modified.unwrap_or(std::time::UNIX_EPOCH))),
            )
    }

    /// Whether results are shown, instead of the folder: from inside files, or from the index.
    pub(super) fn showing_results(&self) -> bool {
        let query = &self.search.parsed;
        self.search.inside.is_some()
            || (self.settings.indexing
                && self.search.index.is_some()
                && (!query.words.trim().is_empty() || query.has_filters()))
    }

    /// Keeps the index up to date: inotify on every folder in it, the changes kept beside it,
    /// and the results made again when something changes while they show.
    fn watch_index(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.search.index.clone() else { return };
        if let Some(stop) = self.search.live_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.search.live_stop = Some(stop.clone());
        let (live, news) = (self.search.live.clone(), self.search.live_news.clone());
        let root = std::env::home_dir().unwrap_or_else(|| "/".into());
        let hidden = self.settings.show_hidden;
        wayplorer_index::watch(&index, root, hidden, stop.clone(), move |changes| {
            live.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).apply(changes);
            news.store(true, Ordering::Relaxed);
        })
        .ok();
        let news = self.search.live_news.clone();
        cx.spawn(async move |this, cx| {
            while !stop.load(Ordering::Relaxed) {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                if !news.swap(false, Ordering::Relaxed) {
                    continue;
                }
                let going = this.update(cx, |this, cx| {
                    // Results from the index showing: made again with what changed.
                    if this.search.inside.is_none() && this.showing_results() {
                        let (query, selected) = (this.search.query.clone(), this.search.selected_result);
                        this.set_query(query, cx);
                        if let Some(at) = selected.filter(|at| *at < this.search.results.len()) {
                            this.select_result(at);
                        }
                    }
                });
                if going.is_err() {
                    break;
                }
            }
        })
        .detach();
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
                    // The fresh index has what had changed; watched from it now.
                    *this.search.live.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                        Default::default();
                    this.watch_index(cx);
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
            if let Some(stop) = self.search.live_stop.take() {
                stop.store(true, Ordering::Relaxed);
            }
            self.search.index = None;
            self.search.results.clear();
            std::fs::remove_file(Index::file()).ok();
        }
        cx.notify();
    }

    /// The status of searching inside files, or else of indexing, for the status bar.
    pub(super) fn indexing_status(&self) -> Option<String> {
        if let Some(run) = &self.search.inside
            && !run.done.load(Ordering::Relaxed)
        {
            let looked = run.looked.load(Ordering::Relaxed);
            return Some(if run.names_only {
                format!("Searching… {looked} looked at")
            } else {
                format!("Looking inside files… {looked} so far")
            });
        }
        let (counted, _) = self.search.building.as_ref()?;
        Some(format!("Indexing… {} found", counted.load(Ordering::Relaxed)))
    }

    /// Goes to the folder a result is in, with it selected.
    pub(super) fn show_result_in_folder(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.search.results.get(at).cloned() else { return };
        let Some(folder) = found.path.parent().map(Path::to_path_buf) else { return };
        self.clear_search(window, cx);
        self.go(folder, window, cx);
        self.keep_selected = found.path.file_name().map(ToOwned::to_owned).into_iter().collect();
        self.reselect = found.path.file_name().map(ToOwned::to_owned);
    }

    /// Selects a result, for the preview to show it.
    pub(super) fn select_result(&mut self, at: usize) {
        self.search.selected_result = Some(at);
        self.search.result_entry = self
            .search
            .results
            .get(at)
            .and_then(|found| Some((found.path.clone(), entry_at(&found.path)?)));
    }

    /// Opens a result: a folder in this window, a file in its default app.
    pub(super) fn open_result(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.search.results.get(at).cloned() else {
            return;
        };
        // In a picker, a file is picked, as a double click on one in a folder does.
        if self.picker.is_some() && !found.folder {
            self.select_result(at);
            return self.accept_pick(window, cx);
        }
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
        let folder_color = theme.readable(theme.accent);
        let mut page = theme.label;
        page.alpha = 0.2;
        let count = self.search.results.len();
        let deep = self.search.inside.as_ref().filter(|run| run.names_only).map(|run| {
            (run.done.load(Ordering::Relaxed), display_name(&run.folder).into_owned())
        });
        let inside = self.search.inside.as_ref().filter(|run| !run.names_only).map(|run| {
            (
                run.done.load(Ordering::Relaxed),
                display_name(&run.folder).into_owned(),
                self.search.parsed.content.clone().unwrap_or_default(),
            )
        });
        let wrap = self.settings.wrap_results;
        let row_height = match (inside.is_some(), wrap) {
            (true, true) => 80.,
            (true, false) => 44.,
            (false, _) => 30.,
        };
        // What was asked for, to mark where it is in each result.
        let words = self.search.parsed.words.trim().to_string();
        let text = self.search.parsed.content.clone().unwrap_or_default();
        let mut mark = accent;
        mark.alpha = 0.4;
        let mark = waykit::HighlightStyle {
            background_color: Some(waykit::rgba_to_hsla(mark)),
            font_weight: Some(waykit::FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let showing_lines = inside.is_some();
        let asked = self.search.query.trim().to_string();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_1p5()
                    .text_size(px(12.))
                    .text_color(secondary)
                    .child(match (&deep, &inside) {
                        (Some((false, folder)), _) => {
                            format!("Searching {folder} and every folder in it… {count} found")
                        }
                        (Some((true, folder)), _) if count == 0 => {
                            format!("Nothing for “{asked}” in {folder} or the folders in it")
                        }
                        (Some((true, folder)), _) if count >= wayplorer_search::MOST_HITS => {
                            format!("The first {count} found in {folder} and the folders in it")
                        }
                        (Some((true, folder)), _) => {
                            format!("{count} found in {folder} and the folders in it")
                        }
                        (None, inside) => match inside {
                        Some((false, folder, text)) => {
                            format!("Looking inside the files in {folder} for “{text}”… {count} found")
                        }
                        Some((true, folder, text)) if count == 0 => {
                            format!("No file in {folder} has “{text}” in it")
                        }
                        Some((true, folder, text)) if count >= wayplorer_search::MOST_HITS => {
                            format!("The first {count} files in {folder} with “{text}” in them")
                        }
                        Some((true, folder, text)) => {
                            format!("{count} files in {folder} have “{text}” in them")
                        }
                        None if count == 0 => format!("Nothing for “{asked}” in your files"),
                        None if count >= MOST => format!("The best {MOST} for “{asked}” in your files"),
                        None => format!("{count} found in your files"),
                        },
                    })
                    // Long lines found inside files: cut short, or wrapped.
                    .when(showing_lines, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_none()
                                .child("Wrap lines")
                                .child(Toggle::new("wrap-results", wrap).size(ButtonSize::Mini).on_change({
                                    let this = cx.entity().downgrade();
                                    move |on, _, cx| {
                                        this.update(cx, |this, cx| {
                                            this.settings.wrap_results = on;
                                            this.settings.save();
                                            cx.notify();
                                        })
                                        .ok();
                                    }
                                })),
                        )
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
                                let line = this.search.lines.get(at).cloned();
                                Some(
                                    div()
                                        .id(("result", at))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .w_full()
                                        .h(px(row_height))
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
                                                .text_color(if selected { on_accent } else { folder_color })
                                                .into_any_element()
                                        } else {
                                            file_icon(
                                                std::ffi::OsStr::new(&name),
                                                18.,
                                                page,
                                                selected.then_some(on_accent),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .max_w(px(320.))
                                                                .truncate()
                                                                .child(marked(name, &words, mark)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(12.))
                                                                .text_color(if selected { on_accent } else { secondary })
                                                                .child(folder),
                                                        ),
                                                )
                                                // The line the text is on, from a search inside files.
                                                .children(line.map(|line| {
                                                    div()
                                                        .when(!wrap, |this| this.truncate())
                                                        .when(wrap, |this| this.line_clamp(3))
                                                        .child(marked(line, &text, mark))
                                                        .font_family("Noto Sans Mono")
                                                        .text_size(px(11.5))
                                                        .text_color(if selected { on_accent } else { secondary })
                                                })),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                                this.select_result(at);
                                                this.open_menu(event.position, None, MenuTarget::Result(at), cx);
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                            this.select_result(at);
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
                .track_scroll(&self.results_scroll)
                .flex_1()
                .px_1(),
            )
    }
}

impl Explorer {
    /// The filter button's panel: what to look for inside files, and chips for dates, sizes,
    /// kinds and the folder's own extensions. Each chip types its filter into the search box,
    /// or takes it out, so what's asked is always there to read and change.
    pub(super) fn filter_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use wayplorer_search::{toggled, toggled_in_list, value_of, with_value, without_filters};
        let theme = cx.theme();
        let (control, hover, accent, on_accent, secondary) = (
            theme.control,
            theme.control_hover,
            theme.accent,
            theme.on_accent,
            theme.secondary_label,
        );
        let text = self.search.query.clone();
        let parsed = &self.search.parsed;
        let chip = |id: String, label: String, on: bool, next: String| {
            div()
                .id(SharedString::from(id))
                .flex()
                .items_center()
                .h(px(24.))
                .px_2p5()
                .rounded(px(12.))
                .rounded_smoothing(1.)
                .cursor_pointer()
                .text_size(px(12.))
                .when(on, |this| this.bg(accent).text_color(on_accent))
                .when(!on, |this| {
                    this.bg(control)
                        .hover_style(move |style| style.bg(hover))
                        .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                })
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_search_text(next.clone(), window, cx)
                }))
        };
        let heading = |title: &'static str| {
            div()
                .text_size(px(11.))
                .font_weight(waykit::FontWeight::SEMIBOLD)
                .text_color(secondary)
                .child(title)
        };
        let chips = || div().flex().flex_wrap().gap_1p5();

        let inside = value_of(&text, "content").is_some();
        let dates = [("Today", "today"), ("This week", "week"), ("This month", "month"), ("This year", "year")];
        let sizes = [
            ("> 1 MB", ">1MB"),
            ("> 100 MB", ">100MB"),
            ("> 1 GB", ">1GB"),
            ("< 100 KB", "<100KB"),
            ("< 1 MB", "<1MB"),
        ];
        // The folder's most common extensions.
        let mut counts: std::collections::HashMap<String, usize> = Default::default();
        for entry in self.entries.iter() {
            if !entry.is_folder()
                && let Some((_, extension)) = entry.name.to_string_lossy().rsplit_once('.')
                && !extension.is_empty()
                && extension.len() <= 8
            {
                *counts.entry(extension.to_lowercase()).or_default() += 1;
            }
        }
        let mut extensions: Vec<(String, usize)> = counts.into_iter().collect();
        extensions.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        extensions.truncate(10);
        let filtered = parsed.has_filters() || inside;

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(div().font_weight(waykit::FontWeight::SEMIBOLD).child("Search filters"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child("Look inside files")
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(secondary)
                                    .child("In this folder and the ones in it"),
                            ),
                    )
                    .child(Toggle::new("look-inside", inside).size(ButtonSize::Mini).on_change({
                        let this = cx.entity().downgrade();
                        let text = text.clone();
                        move |on, window, cx| {
                            let next = with_value(&text, "content", on.then_some(""));
                            this.update(cx, |this, cx| this.set_search_text(next, window, cx)).ok();
                        }
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child("Deep recursive")
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(secondary)
                                    .child("Every folder inside this one, to the end"),
                            ),
                    )
                    .child(Toggle::new("deep-search", self.settings.deep_search).size(ButtonSize::Mini).on_change({
                        let this = cx.entity().downgrade();
                        move |on, _, cx| {
                            this.update(cx, |this, cx| {
                                this.settings.deep_search = on;
                                this.settings.save();
                                let query = this.search.query.clone();
                                this.set_query(query, cx);
                            })
                            .ok();
                        }
                    })),
            )
            .child(heading("Modified"))
            .child(chips().children(dates.into_iter().map(|(label, value)| {
                chip(
                    format!("date-{value}"),
                    label.into(),
                    wayplorer_search::has_value(&text, "modified", value),
                    toggled(&text, "modified", value),
                )
            })))
            .child(heading("Size"))
            .child(chips().children(sizes.into_iter().map(|(label, value)| {
                chip(
                    format!("size-{value}"),
                    label.into(),
                    wayplorer_search::has_value(&text, "size", value),
                    toggled(&text, "size", value),
                )
            })))
            .child(heading("Kind"))
            .child(chips().children(FindKind::ALL.into_iter().map(|(kind, name)| {
                let mut label = name.to_string();
                label[..1].make_ascii_uppercase();
                chip(
                    format!("kind-{name}"),
                    label,
                    parsed.kinds.contains(&kind),
                    toggled_in_list(&text, "type", name),
                )
            })))
            .when(!extensions.is_empty(), |this| {
                this.child(heading("Extension")).child(chips().children(extensions.into_iter().map(
                    |(extension, _)| {
                        chip(
                            format!("ext-{extension}"),
                            format!(".{extension}"),
                            parsed.extensions.contains(&extension),
                            toggled_in_list(&text, "ext", &extension),
                        )
                    },
                )))
            })
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(secondary)
                    .child(
                        "Or type them: content:some words, size:>10MB, modified:>2026-01-01, \
                         modified:<7d, type:code, ext:rs",
                    ),
            )
            .when(filtered, |this| {
                let words = without_filters(&text);
                this.child(
                    Button::new("clear-filters", "Clear filters")
                        .size(ButtonSize::Small)
                        .full_width(true)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_search_text(words.clone(), window, cx)
                        })),
                )
            })
    }
}

/// An entry for a file found anywhere, as a listing would make it, for the preview.
fn entry_at(path: &Path) -> Option<Entry> {
    let name = path.file_name()?.to_owned();
    let meta = std::fs::metadata(path).ok()?;
    let kind = if meta.is_dir() { wayplorer_fs::Kind::Folder } else { wayplorer_fs::Kind::File };
    Some(Entry {
        hidden: name.to_string_lossy().starts_with('.'),
        name,
        kind,
        meta: Some(wayplorer_fs::Meta {
            kind,
            is_folder: meta.is_dir(),
            size: meta.len(),
            modified: meta.modified().ok(),
        }),
    })
}

/// `text` with every place `needle` is in it (any case) marked with `mark`.
fn marked(text: impl Into<SharedString>, needle: &str, mark: waykit::HighlightStyle) -> waykit::StyledText {
    let text: SharedString = text.into();
    let needle = needle.to_lowercase();
    let lower = text.to_lowercase();
    // Lowercasing that changes lengths would put the marks off: none then.
    if needle.is_empty() || lower.len() != text.len() {
        return waykit::StyledText::new(text);
    }
    let marks: Vec<_> = lower
        .match_indices(&needle)
        .map(|(at, found)| (at..at + found.len(), mark))
        .collect();
    waykit::StyledText::new(text).with_highlights(marks)
}
