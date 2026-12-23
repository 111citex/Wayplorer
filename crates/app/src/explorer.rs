//! The explorer window: toolbar, sidebar, the folder's items in Details or Icons, and the
//! status bar.

use crate::{
    archive::{self, ArchiveEntry},
    file_icon::{FileKind, file_icon},
    fonts, format,
    history::History,
    icons,
    settings::{Fit, FolderView, PreviewMode, PreviewStyle, Settings, View},
};
use std::{
    cell::Cell as Shared,
    collections::BTreeSet,
    rc::Rc,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use waykit::{
    Pixels, Point,
    ActiveTheme as _, Anchor, App, ClickEvent, Context, DispatchPhase, Entity,
    ExternalDragPayload, FileDragPaths, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, MotionDurationExt as _, MouseButton, MouseDownEvent,
    MouseMoveEvent, NavigationDirection, Render, ScrollStrategy, ScrollWheelEvent, SharedString,
    ScrollHandle, Subscription, Task, UniformListScrollHandle, Window, anchored, canvas,
    components::{
        Button, ButtonSize, ButtonStyle, Menu, MenuAlign, MenuItem, MenuPlacement, ProgressBar,
        SegmentedControl, Spinner, TextArea, TextAreaEvent, Toggle,
    },
    video::{VideoControls, VideoPlayer},
    ObjectFit, deferred, div, ease_in_out, img, point, relative,
    prelude::*,
    px, scrollbar, svg, uniform_list,
};
use wayplorer_fs::{
    Drive, Entry, Field, ListEvent, Listing, Place, RealFs, SortKey, Space, display_name, drives,
    FolderWatch, list, open_with_default_app, resolve_typed_path, sort_order, space, user_folders,
};

mod band;
mod scrub;
mod dialogs;
mod disks;
mod dnd;
mod menu;
mod operations;
mod picker;
mod search;
mod tabs;
mod toast;

use menu::MenuTarget;
use operations::{Asking, Running, Undo};
use picker::PickerState;
use search::SearchState;

/// How tall a row of the Details view is.
const ROW: f32 = 26.;
/// The width inside a toolbar panel, between its padding.
const POPOVER_INNER: f32 = 276.;
/// How long a hover takes to fade in and out, as Apple's controls do.
const HOVER: Duration = Duration::from_millis(64);
/// The least width of the preview panel while it plays a video, so its controls fit.
/// 657 screen pixels at 150% zoom: the width at which the video's controls still fit.
const VIDEO_PREVIEW: f32 = 438.;
/// How narrow and how wide the preview panel may be dragged.
const PREVIEW: (f32, f32) = (220., 720.);
/// How long a folder may say nothing before it's shown as not responding.
const STALL: Duration = Duration::from_secs(3);
/// How often a listing in progress is looked at.
const PUMP_EVERY: Duration = Duration::from_millis(8);
/// How long typed letters keep adding to the name to jump to.
const TYPE_AHEAD: Duration = Duration::from_millis(900);
/// How narrow and how wide the sidebar may be dragged.
const SIDEBAR: (f32, f32) = (150., 420.);
/// When the window is narrow, the Name column keeps at least this, and the others shrink to
/// this before rows are cut at the right.
const MIN_NAME: f32 = 140.;
const MIN_COLUMN: f32 = 40.;
/// How narrow and how wide a column may be dragged.
const COLUMN: (f32, f32) = (56., 480.);
/// The width of the strip between the sidebar and the files that resizes it.
const EDGE: f32 = 5.
;
/// The least time between two sizes when Ctrl + wheel changes them.
const ZOOM_EVERY: Duration = Duration::from_millis(110);
/// The window's zoom steps, as Ctrl + = and Ctrl + − go through them.
const ZOOMS: [f32; 9] = [0.67, 0.8, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2.];

/// Where the folder's listing is at.
#[derive(Clone, PartialEq)]
enum Load {
    Listing,
    NotResponding,
    Ready,
    Failed(SharedString),
}

/// Which toolbar panel is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    View,
    Sort,
    Settings,
    Filter,
}

/// What's being dragged to a new size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Resize {
    Sidebar,
    /// One of the Details view's fixed columns: Date modified, Type, Size.
    Column(usize),
    Preview,
}

/// Moving the keyboard through the items.
#[derive(Clone, Copy)]
enum Move {
    By(isize),
    First,
    Last,
}

/// A Details view's row height, icon size and text size, for its three sizes.
fn row_size(view: View) -> (f32, f32, f32) {
    match view {
        View::DetailsLarge => (36., 26., 14.),
        View::DetailsExtraLarge => (48., 36., 15.),
        _ => (ROW, 18., 13.),
    }
}

/// How big an item of an Icons view is, and its icon.
#[derive(Clone, Copy)]
struct Cell {
    width: f32,
    height: f32,
    icon: f32,
    /// The name beside the icon rather than under it.
    beside: bool,
}

fn cell(view: View) -> Cell {
    match view {
        View::Details | View::DetailsLarge | View::DetailsExtraLarge | View::SmallIcons => Cell {
            width: 230.,
            height: ROW,
            icon: 16.,
            beside: true,
        },
        View::MediumIcons => Cell {
            width: 108.,
            height: 104.,
            icon: 48.,
            beside: false,
        },
        View::LargeIcons => Cell {
            width: 150.,
            height: 150.,
            icon: 96.,
            beside: false,
        },
        View::ExtraLargeIcons => Cell {
            width: 236.,
            height: 244.,
            icon: 180.,
            beside: false,
        },
    }
}

pub struct Explorer {
    path: PathBuf,
    history: History,
    settings: Settings,
    /// The folder's entries, in the order the file system gave them.
    entries: Arc<Vec<Entry>>,
    /// The entries' places, sorted.
    order: Vec<u32>,
    /// What's shown: `order` without hidden files, unless they're shown.
    rows: Vec<u32>,
    sort_keys: Vec<SortKey>,
    view: View,
    /// Items across a line of an Icons view, and their width, as last drawn.
    per_line: usize,
    cell_width: f32,
    /// The preview's zoom and where the zoomed content sits, for the entry it's of.
    preview_zoom: f32,
    preview_offset: (f32, f32),
    /// Where the zoom is easing to, the point it's pinned to (the pointer's place on the stage,
    /// and where that falls on the picture, as fractions), and when it last moved.
    zoom_target: f32,
    zoom_anchor: Option<((f32, f32), (f32, f32))>,
    zoom_tick: Instant,
    /// What's inside the selected file, once read: its text, or an archive's entries.
    preview_text: Option<SharedString>,
    preview_archive: Option<Result<Vec<ArchiveEntry>, SharedString>>,
    /// A PDF's pages, drawn so far, out of how many it has (once known), or why it couldn't be.
    preview_pdf: Option<PdfPreview>,
    /// The archive's folders opened in its preview, by their paths inside it.
    archive_open: std::collections::HashSet<String>,
    _preview_load: Task<()>,
    /// How far the files are scrolled sideways, as far as they can be, and a thumb being
    /// dragged: where it began, and the scroll then.
    side_offset: f32,
    side_max: f32,
    side_drag: Option<(f32, f32)>,
    /// Where the files' area was last drawn: left, top, width, height.
    files_area: Rc<Shared<(f32, f32, f32, f32)>>,
    /// The list's own area (below the column headings), as last drawn.
    items_area: Rc<Shared<(f32, f32, f32, f32)>>,
    /// A box being dragged out to select.
    band: Option<band::Band>,
    /// Pictures' and videos' sizes, frame rates and codecs, for the status bar, by path:
    /// `None` while being read, or when there's nothing to say.
    media_info: std::collections::HashMap<PathBuf, Option<String>>,
    /// The video being scrubbed over in the grid, and which of its pictures shows; each video's
    /// pictures (empty while they're made); where each video's item is, across.
    scrub: Option<(u32, usize)>,
    scrub_frames: std::collections::HashMap<PathBuf, Vec<PathBuf>>,
    scrub_bounds: Rc<std::cell::RefCell<std::collections::HashMap<u32, (f32, f32)>>>,
    /// What the preview shows, by its path.
    preview_for: Option<PathBuf>,
    /// While a zoomed preview is dragged: where the drag began, and the content's place then.
    panning: Option<((f32, f32), (f32, f32))>,
    /// Where the preview's stage was last drawn: left, top, width, height.
    stage: Rc<Shared<(f32, f32, f32, f32)>>,
    /// Selected entries, by their place in `entries`.
    selected: BTreeSet<u32>,
    /// The entry the keyboard is on, and where Shift selections start.
    cursor: Option<u32>,
    anchor: Option<u32>,
    load: Load,
    listing: Option<Listing>,
    /// While the folder shown is listed again (after a change in it): the new listing, built
    /// out of sight, so the old one stays until the new one is whole and sorted, never
    /// flashing empty.
    quiet: Option<Vec<Entry>>,
    /// Goes up with each folder and each sort, so stale results are dropped.
    generation: u64,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Where the search results are scrolled to.
    results_scroll: UniformListScrollHandle,
    /// Where the sidebar, the preview panel, and an archive's or text's preview are scrolled to.
    sidebar_scroll: ScrollHandle,
    popover_scroll: ScrollHandle,
    /// The window's height when last drawn, for how tall a panel may be.
    viewport_height: f32,
    preview_scroll: ScrollHandle,
    inner_scroll: ScrollHandle,
    address: Entity<TextArea>,
    editing_address: bool,
    panel: Option<Panel>,
    /// The panel that just closed by a click outside it, so its own button doesn't reopen it.
    closed: Option<(Panel, Instant)>,
    /// While something is dragged to a new size: what, where the drag began, and its size then.
    resizing: Option<(Resize, f32, f32)>,
    last_zoom: Instant,
    /// Whether the pointer is over the files (the scroll bar included), which shows the bar.
    over_items: bool,
    typed: (String, Instant),
    /// After going up, the folder just left, to select once it's listed.
    reselect: Option<std::ffi::OsString>,
    message: Option<SharedString>,
    /// The message last seen while drawing, to start its clock once.
    message_seen: Option<SharedString>,
    /// The right-click menu: where, and for what.
    menu: Option<(Point<Pixels>, MenuTarget)>,
    /// An entry being renamed, its text field, and what that field says.
    renaming: Option<(u32, Entity<TextArea>, Subscription)>,
    /// A name to start renaming once it's listed (a new folder's).
    pending_rename: Option<std::ffi::OsString>,
    /// Every tab's folder and history; the active one's are `path` and `history` meanwhile.
    tabs: Vec<(PathBuf, History)>,
    active_tab: usize,
    /// A copy or move waiting for an answer about clashing names, and those under way.
    asking: Option<Asking>,
    /// A dialog open over the window.
    dialog: Option<dialogs::Dialog>,
    running: Vec<Running>,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    places: Vec<Place>,
    /// Mounted drives, with their space once it's known.
    drives: Vec<(Drive, Option<Space>)>,
    _pump: Task<()>,
    _sort: Task<()>,
    /// Watches the folder shown, to list it again when other apps change it.
    watch: Option<FolderWatch>,
    _watching: Task<()>,
    path_listed: Option<PathBuf>,
    /// The search box, what's typed in it, and the index.
    search_field: Entity<TextArea>,
    search: SearchState,
    _search_events: Subscription,
    /// Set when this window is a file picker for an app.
    picker: Option<PickerState>,
    /// A folder hovered by a drag, and since when: it opens after a moment.
    spring: Option<(PathBuf, Instant)>,
    /// Names to select again once a folder listed again is in.
    keep_selected: Vec<std::ffi::OsString>,
    /// Thumbnails: made, being made, or failed; those waiting; how many are being made.
    thumbs: std::collections::HashMap<PathBuf, Option<PathBuf>>,
    thumb_queue: std::collections::VecDeque<(PathBuf, wayplorer_thumbs::Size)>,
    thumbs_making: usize,
    _spaces: Task<()>,
    /// Volumes UDisks2 knows of, read again every few seconds.
    volumes: Vec<crate::udisks::Volume>,
    _volumes: Task<()>,
    /// The video in the preview, while one is selected: its file, and its player and controls.
    preview_video: Option<(PathBuf, Entity<VideoControls>)>,
    _address_events: Subscription,
    _address_blur: Subscription,
}

impl Explorer {
    /// A window showing `path`, with the entry called `select` selected once it's listed.
    pub fn new_selecting(
        path: PathBuf,
        select: Option<std::ffi::OsString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(path, window, cx);
        this.reselect = select;
        this
    }

    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The same height as the path it replaces, and as the search beside it.
        let address = cx.new(|cx| TextArea::single_line(cx).size(ButtonSize::Regular));
        let address_events = cx.subscribe_in(&address, window, Self::on_address_event);
        // Escape, or a click anywhere else, leaves the typed path for the styled one.
        let address_focus = address.read(cx).focus_handle(cx);
        let address_blur = cx.on_blur(&address_focus, window, |this, window, cx| {
            if this.editing_address {
                this.editing_address = false;
                // The keys come back to the files, unless something else took them.
                if window.focused(cx).is_none() {
                    window.focus(&this.focus, cx);
                }
                cx.notify();
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let settings = Settings::load();
        if settings.zoom != 1. {
            window.set_zoom(settings.zoom, cx);
        }
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let (search_field, search_events) = Self::make_search_field(window, cx);
        let mut this = Self {
            path: path.clone(),
            history: History::default(),
            settings,
            entries: Arc::default(),
            order: Vec::new(),
            rows: Vec::new(),
            sort_keys: Vec::new(),
            view: View::Details,
            per_line: 1,
            cell_width: 100.,
            preview_zoom: 1.,
            preview_offset: (0., 0.),
            zoom_target: 1.,
            zoom_anchor: None,
            zoom_tick: Instant::now(),
            preview_text: None,
            preview_archive: None,
            preview_pdf: None,
            archive_open: Default::default(),
            _preview_load: Task::ready(()),
            side_offset: 0.,
            side_max: 0.,
            side_drag: None,
            files_area: Rc::default(),
            items_area: Rc::default(),
            band: None,
            media_info: Default::default(),
            scrub: None,
            scrub_frames: Default::default(),
            scrub_bounds: Rc::default(),
            preview_for: None,
            panning: None,
            stage: Rc::default(),
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            load: Load::Listing,
            listing: None,
            generation: 0,
            focus,
            scroll: UniformListScrollHandle::new(),
            results_scroll: UniformListScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            popover_scroll: ScrollHandle::new(),
            viewport_height: 800.,
            preview_scroll: ScrollHandle::new(),
            inner_scroll: ScrollHandle::new(),
            address,
            editing_address: false,
            panel: None,
            closed: None,
            resizing: None,
            last_zoom: Instant::now(),
            over_items: false,
            typed: (String::new(), Instant::now()),
            reselect: None,
            message: None,
            message_seen: None,
            menu: None,
            renaming: None,
            pending_rename: None,
            tabs: vec![(path.clone(), History::default())],
            active_tab: 0,
            asking: None,
            dialog: None,
            running: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            places: user_folders(&home),
            drives: Vec::new(),
            _pump: Task::ready(()),
            _sort: Task::ready(()),
            watch: None,
            quiet: None,
            _watching: Task::ready(()),
            path_listed: None,
            keep_selected: Vec::new(),
            spring: None,
            search_field,
            search: SearchState::default(),
            _search_events: search_events,
            picker: None,
            thumbs: Default::default(),
            thumb_queue: Default::default(),
            thumbs_making: 0,
            _spaces: Task::ready(()),
            volumes: Vec::new(),
            _volumes: Task::ready(()),
            preview_video: None,
            _address_events: address_events,
            _address_blur: address_blur,
        };
        this.load(path, window, cx);
        this.read_drives(cx);
        this.watch_volumes(cx);
        this.start_indexing(cx);
        this
    }

    // --- Going places ---

    /// Shows `path`, remembering where it came from.
    fn go(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if path != self.path {
            self.history.left(&self.path);
        }
        self.load(path, window, cx);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.history.back(&self.path) {
            self.load(to, window, cx);
        }
    }

    fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.history.forward(&self.path) {
            self.load(to, window, cx);
        }
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.path.parent().map(Path::to_path_buf) {
            let from = self.path.file_name().map(ToOwned::to_owned);
            self.go(parent, window, cx);
            // The folder just left is selected in its parent, as in Explorer.
            self.reselect = from;
        }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(self.path.clone(), window, cx);
    }

    /// Lists `path` without touching history, in the view and sort it keeps.
    fn load(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_none() {
            window.set_window_title(&format!("{} — Wayplorer", display_name(&path)));
        }
        self.relist_path(path, cx);
    }

    /// Keeps `path` first among the folders last visited.
    fn remember_recent(&mut self, path: &Path) {
        // The Trash has its own place in the sidebar.
        let in_trash = wayplorer_fs::trash_files().parent().is_some_and(|trash| path.starts_with(trash));
        if self.picker.is_some() || in_trash {
            return;
        }
        let recent = &mut self.settings.recent;
        if recent.first().is_some_and(|first| first == path) {
            return;
        }
        recent.retain(|known| known != path);
        recent.insert(0, path.to_path_buf());
        recent.truncate(12);
        self.settings.save();
    }

    /// The last three folders visited that aren't already in the sidebar, for its Recent.
    fn recent_folders(&self) -> Vec<PathBuf> {
        self.settings
            .recent
            .iter()
            .filter(|path| {
                !wayplorer_fs::trash_files().parent().is_some_and(|trash| path.starts_with(trash))
                    && path.as_os_str() != "/"
                    && !self.places.iter().any(|place| place.path == **path)
                    && !self.settings.pinned.contains(path)
                    && !self.drives.iter().any(|(drive, _)| drive.path == **path)
                    && path.is_dir()
            })
            .take(3)
            .cloned()
            .collect()
    }

    /// Lists `path` (again), in the view and sort it keeps, without touching history.
    fn relist_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let same_folder = self.watch.is_some() && self.path_listed.as_deref() == Some(path.as_path());
        // The same folder again, shown whole: listed out of sight, then swapped in.
        if same_folder && self.load == Load::Ready && !self.entries.is_empty() {
            self.generation += 1;
            self.quiet = Some(Vec::new());
            self.listing = Some(list(path, Arc::new(RealFs)));
            self._sort = Task::ready(());
            self._pump = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(PUMP_EVERY).await;
                    let going = this.update(cx, |this, cx| this.pump(cx)).unwrap_or(false);
                    if !going {
                        break;
                    }
                }
            });
            return;
        }
        self.quiet = None;
        let kept = self.settings.folder_view(&path);
        self.view = kept.view;
        self.sort_keys = kept.sort_keys();
        self.path = path.clone();
        self.generation += 1;
        self.entries = Arc::default();
        self.order.clear();
        self.rows.clear();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.reselect = None;
        self.message = None;
        self.load = Load::Listing;
        self.editing_address = false;
        self.renaming = None;
        self.menu = None;
        self.listing = Some(list(path.clone(), Arc::new(RealFs)));
        if !same_folder {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            self.keep_selected.clear();
            self.thumb_queue.clear();
            if !self.search.query.is_empty() {
                self.search_field.update(cx, |field, cx| field.clear(cx));
                self.set_query(String::new(), cx);
            }
            if self.thumbs.len() > 4_000 {
                self.thumbs.clear();
            }
            self.watch = FolderWatch::new(&path).ok();
            self.remember_recent(&path);
            self.path_listed = Some(path);
            self._watching = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let going = this.update(cx, |this, cx| {
                        let changed = this.watch.as_mut().is_some_and(FolderWatch::changed);
                        // Not while a name is being typed, or a listing is under way.
                        if changed && this.renaming.is_none() && this.listing.is_none() {
                            this.relist(cx);
                        }
                    });
                    if going.is_err() {
                        break;
                    }
                }
            });
        }
        self._sort = Task::ready(());
        self._pump = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PUMP_EVERY).await;
                let going = this.update(cx, |this, cx| this.pump(cx)).unwrap_or(false);
                if !going {
                    break;
                }
            }
        });
        cx.notify();
    }

    /// Takes in what the listing found since last time. Whether it's still going.
    fn pump(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(listing) = &mut self.listing else {
            return false;
        };
        let events = listing.poll();
        if self.quiet.is_some() {
            return self.pump_quietly(events, cx);
        }
        let stalled = listing.is_stalled(STALL);
        let mut changed = false;
        let mut sort = false;
        let mut finished = false;
        for event in events {
            changed = true;
            match event {
                ListEvent::Names(names) => {
                    let entries = Arc::make_mut(&mut self.entries);
                    let first = entries.len() as u32;
                    entries.extend(names);
                    self.order.extend(first..entries.len() as u32);
                }
                ListEvent::NamesDone => {
                    // Sorted at once by what's known; again when sizes and dates are in.
                    sort = !self
                        .sort_keys
                        .iter()
                        .any(|key| matches!(key.field, Field::Size | Field::Modified));
                }
                ListEvent::Stats(stats) => {
                    let entries = Arc::make_mut(&mut self.entries);
                    for (at, meta) in stats {
                        entries[at].meta = Some(meta);
                    }
                }
                ListEvent::Done => {
                    sort = true;
                    finished = true;
                    self.load = Load::Ready;
                    if !self.keep_selected.is_empty() {
                        let keep = std::mem::take(&mut self.keep_selected);
                        self.selected = self
                            .entries
                            .iter()
                            .enumerate()
                            .filter(|(_, entry)| keep.contains(&entry.name))
                            .map(|(at, _)| at as u32)
                            .collect();
                        self.cursor = self.selected.first().copied();
                        self.anchor = self.cursor;
                    }
                }
                ListEvent::Failed(error) => {
                    finished = true;
                    self.load = Load::Failed(error.to_string().into());
                }
            }
        }
        if !finished {
            let load = if stalled {
                Load::NotResponding
            } else {
                Load::Listing
            };
            if self.load != load {
                self.load = load;
                changed = true;
            }
        }
        if changed {
            self.refresh_rows();
            cx.notify();
        }
        if sort {
            self.sort(cx);
        }
        if finished {
            self.listing = None;
        }
        !finished
    }

    /// Takes in a listing of the folder shown, out of sight; when it's whole, sorts it off the
    /// window's thread and swaps it in, keeping the selection by name. Whether it's still going.
    fn pump_quietly(&mut self, events: Vec<ListEvent>, cx: &mut Context<Self>) -> bool {
        let Some(quiet) = &mut self.quiet else { return false };
        let mut finished = false;
        for event in events {
            match event {
                ListEvent::Names(names) => quiet.extend(names),
                ListEvent::NamesDone => {}
                ListEvent::Stats(stats) => {
                    for (at, meta) in stats {
                        if let Some(entry) = quiet.get_mut(at) {
                            entry.meta = Some(meta);
                        }
                    }
                }
                ListEvent::Done => finished = true,
                // The folder went away or can't be read now: say so, as a full listing would.
                ListEvent::Failed(error) => {
                    self.quiet = None;
                    self.listing = None;
                    self.load = Load::Failed(error.to_string().into());
                    self.entries = Arc::default();
                    self.order.clear();
                    self.selected.clear();
                    self.refresh_rows();
                    cx.notify();
                    return false;
                }
            }
        }
        if !finished {
            return true;
        }
        self.listing = None;
        let entries = Arc::new(self.quiet.take().unwrap_or_default());
        let keep: Vec<std::ffi::OsString> = if self.keep_selected.is_empty() {
            self.selected
                .iter()
                .filter_map(|&at| self.entries.get(at as usize).map(|entry| entry.name.clone()))
                .collect()
        } else {
            std::mem::take(&mut self.keep_selected)
        };
        let cursor = self
            .cursor
            .and_then(|at| self.entries.get(at as usize).map(|entry| entry.name.clone()));
        self.generation += 1;
        let generation = self.generation;
        let keys = self.sort_keys.clone();
        self._sort = cx.spawn(async move |this, cx| {
            let sorting = entries.clone();
            let order = cx
                .background_executor()
                .spawn(async move { sort_order(&sorting, &keys, false) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let at_name = |name: &std::ffi::OsString| {
                    entries.iter().position(|entry| entry.name == *name).map(|at| at as u32)
                };
                this.selected = keep.iter().filter_map(at_name).collect();
                this.cursor = cursor.as_ref().and_then(at_name).or(this.selected.first().copied());
                this.anchor = this.cursor;
                this.entries = entries;
                this.order = order;
                this.refresh_rows();
                cx.notify();
            })
            .ok();
        });
        false
    }

    /// Sorts on a thread of the background pool, so a big folder never holds up a frame.
    fn sort(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let entries = self.entries.clone();
        let keys = self.sort_keys.clone();
        self._sort = cx.spawn(async move |this, cx| {
            let order = cx
                .background_executor()
                .spawn(async move { sort_order(&entries, &keys, false) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                // Names that came in while it sorted go after, until the next sort.
                let sorted = order.len() as u32;
                this.order = order;
                this.order.extend(sorted..this.entries.len() as u32);
                this.refresh_rows();
                cx.notify();
            })
            .ok();
        });
    }

    fn refresh_rows(&mut self) {
        let show_hidden = self.settings.show_hidden;
        let rows: Vec<u32> = self
            .order
            .iter()
            .copied()
            .filter(|&at| {
                let entry = &self.entries[at as usize];
                (show_hidden || !entry.hidden)
                    && !self.picker_hides(entry)
                    && !self.search_hides(entry)
            })
            .collect();
        self.rows = rows;
        let entries = &self.entries;
        if let Some(name) = &self.reselect
            && let Some(at) = self
                .rows
                .iter()
                .copied()
                .find(|&at| &entries[at as usize].name == name)
        {
            self.reselect = None;
            self.select_only(at);
            self.reveal(at);
        }
    }

    // --- Remembering ---

    /// Keeps this folder's view and sort, for the next time it's opened.
    fn remember_view(&mut self) {
        let kept = FolderView {
            view: self.view,
            sort: self.sort_keys.iter().map(|key| (*key).into()).collect(),
        };
        self.settings.set_folder_view(&self.path, kept);
        self.settings.save();
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        self.view = view;
        self.remember_view();
        if let Some(at) = self.cursor {
            self.reveal(at);
        }
        cx.notify();
    }

    /// The folder's items one size bigger or smaller, as Ctrl + wheel does.
    fn zoom_items(&mut self, by: i32, cx: &mut Context<Self>) {
        if self.last_zoom.elapsed() < ZOOM_EVERY {
            return;
        }
        self.last_zoom = Instant::now();
        self.set_view(self.view.step(by), cx);
    }

    /// The whole window one step bigger or smaller, or back to its size (`by` 0), as
    /// Ctrl + =, Ctrl + − and Ctrl + 0 do.
    fn zoom_window(&mut self, by: i32, window: &mut Window, cx: &mut Context<Self>) {
        let now = ZOOMS
            .iter()
            .position(|zoom| (zoom - self.settings.zoom).abs() < 0.01)
            .unwrap_or(3) as i32;
        let zoom = if by == 0 {
            1.
        } else {
            ZOOMS[(now + by).clamp(0, ZOOMS.len() as i32 - 1) as usize]
        };
        self.settings.zoom = zoom;
        self.settings.save();
        window.set_zoom(zoom, cx);
        cx.notify();
    }

    fn set_show_hidden(&mut self, show: bool, cx: &mut Context<Self>) {
        self.settings.show_hidden = show;
        self.settings.save();
        // A search going through folders skips hidden ones only while they're hidden: again.
        if self.search.inside.is_some() {
            let query = self.search.query.clone();
            self.set_query(query, cx);
        }
        self.refresh_rows();
        cx.notify();
    }

    // --- Selection ---

    fn row_of(&self, at: u32) -> Option<usize> {
        self.rows.iter().position(|&row| row == at)
    }

    fn select_only(&mut self, at: u32) {
        self.selected.clear();
        self.selected.insert(at);
        self.cursor = Some(at);
        self.anchor = Some(at);
    }

    /// Selects from the anchor to `at`, as Shift does.
    fn select_range(&mut self, at: u32) {
        let anchor = self.anchor.unwrap_or(at);
        let (Some(a), Some(b)) = (self.row_of(anchor), self.row_of(at)) else {
            return self.select_only(at);
        };
        self.selected = self.rows[a.min(b)..=a.max(b)].iter().copied().collect();
        self.cursor = Some(at);
    }

    /// Scrolls so the entry at `at` is in view.
    fn reveal(&self, at: u32) {
        if let Some(row) = self.row_of(at) {
            let line = match self.view {
                view if view.is_details() => row,
                _ => row / self.per_line.max(1),
            };
            self.scroll.scroll_to_item(line, ScrollStrategy::Nearest);
        }
    }

    /// Moves the keyboard by `by` items (or to an end), selecting as it goes.
    fn move_cursor(&mut self, to: Move, extend: bool) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let now = self.cursor.and_then(|at| self.row_of(at));
        let row = match (to, now) {
            (Move::By(_), None) => 0,
            (Move::By(by), Some(now)) => (now as isize + by).clamp(0, last as isize) as usize,
            (Move::First, _) => 0,
            (Move::Last, _) => last,
        };
        let at = self.rows[row];
        if extend {
            self.select_range(at);
        } else {
            self.select_only(at);
        }
        self.reveal(at);
    }

    /// The selected entries' total size, when they're all files with known sizes.
    fn selected_size(&self) -> Option<u64> {
        self.selected
            .iter()
            .map(|&at| {
                let entry = &self.entries[at as usize];
                entry
                    .meta
                    .filter(|_| !entry.is_folder())
                    .map(|meta| meta.size)
            })
            .sum()
    }

    /// An item was clicked: selects it, or opens it on a double click (or a single one, when
    /// the setting says so).
    fn clicked(&mut self, at: u32, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The click is the item's, not the empty space's around it.
        cx.stop_propagation();
        // A box dragged out and let go over an item: not a click on it.
        if self.band.take().is_some_and(|band| band.moved) {
            cx.notify();
            return;
        }
        window.focus(&self.focus, cx);
        let keys = event.modifiers();
        let plain = !keys.shift && !keys.control;
        if event.click_count() >= 2 || (plain && self.settings.single_click_opens) {
            self.open(at, window, cx);
            return;
        }
        if keys.shift {
            self.select_range(at);
        } else if keys.control {
            if !self.selected.remove(&at) {
                self.selected.insert(at);
            }
            self.cursor = Some(at);
            self.anchor = Some(at);
        } else {
            self.select_only(at);
        }
        cx.notify();
    }

    // --- Opening ---

    /// Opens a folder in this window, or a file in its default app.
    fn open(&mut self, at: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker_opens(at, window, cx) {
            return;
        }
        let entry = &self.entries[at as usize];
        let path = self.path.join(&entry.name);
        if entry.is_folder() {
            self.go(path, window, cx);
        } else if let Err(error) = open_with_default_app(&path) {
            self.message = Some(format!("Couldn't open it: {error}").into());
            cx.notify();
        }
    }

    // --- Drives ---

    /// Lists the mounted drives, then asks each for its space on a thread of its own: a network
    /// drive that doesn't answer just never shows its space.
    fn read_drives(&mut self, cx: &mut Context<Self>) {
        self.drives = drives()
            .unwrap_or_default()
            .into_iter()
            .map(|drive| (drive, None))
            .collect();
        let (send, found) = std::sync::mpsc::channel();
        for (at, (drive, _)) in self.drives.iter().enumerate() {
            let (send, path) = (send.clone(), drive.path.clone());
            std::thread::Builder::new()
                .name("wayplorer-space".into())
                .spawn(move || {
                    if let Ok(space) = space(&path) {
                        send.send((at, space)).ok();
                    }
                })
                .ok();
        }
        drop(send);
        self._spaces = cx.spawn(async move |this, cx| {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(30) {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut arrived = Vec::new();
                let mut all_in = false;
                loop {
                    match found.try_recv() {
                        Ok(space) => arrived.push(space),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            all_in = true;
                            break;
                        }
                    }
                }
                if !arrived.is_empty() {
                    let updated = this.update(cx, |this, cx| {
                        for (at, space) in arrived {
                            if let Some(drive) = this.drives.get_mut(at) {
                                drive.1 = Some(space);
                            }
                        }
                        cx.notify();
                    });
                    if updated.is_err() {
                        return;
                    }
                }
                if all_in {
                    return;
                }
            }
        });
    }

    // --- The address bar ---

    fn edit_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_address = true;
        let text = self.path.to_string_lossy().into_owned();
        self.address.update(cx, |address, cx| {
            address.set_text(&text, cx);
            address.focus(window, cx);
        });
        cx.notify();
    }

    fn stop_editing_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_address = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_address_event(
        &mut self,
        _: &Entity<TextArea>,
        event: &TextAreaEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TextAreaEvent::Submitted(text) = event else {
            return;
        };
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let to = resolve_typed_path(text, &self.path, &home, |name| std::env::var(name).ok());
        self.stop_editing_address(window, cx);
        if to.is_dir() {
            self.go(to, window, cx);
        } else if to.exists() {
            if let Err(error) = open_with_default_app(&to) {
                self.message = Some(format!("Couldn't open it: {error}").into());
            }
        } else {
            self.message = Some(format!("Can't find \"{}\"", to.display()).into());
        }
        cx.notify();
    }

    // --- Sorting ---

    fn set_sort_keys(&mut self, keys: Vec<SortKey>, cx: &mut Context<Self>) {
        self.sort_keys = keys;
        self.remember_view();
        self.sort(cx);
        cx.notify();
    }

    /// A column header was clicked: its field goes first, or turns around if it's first.
    fn sort_by_column(&mut self, field: Field, cx: &mut Context<Self>) {
        let mut keys = self.sort_keys.clone();
        match keys.iter().position(|key| key.field == field) {
            Some(0) => keys[0].descending = !keys[0].descending,
            Some(at) => {
                let key = keys.remove(at);
                keys.insert(0, key);
            }
            None => keys.insert(0, SortKey::ascending(field)),
        }
        self.set_sort_keys(keys, cx);
    }

    // --- Toolbar panels ---

    /// Opens `panel`, or closes it if it's open (or was just closed by this very click).
    fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let just_closed = self.closed.take().is_some_and(|(closed, at)| {
            closed == panel && at.elapsed() < Duration::from_millis(300)
        });
        self.panel = if self.panel == Some(panel) || just_closed {
            None
        } else {
            Some(panel)
        };
        cx.notify();
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.panel.take() {
            self.closed = Some((panel, Instant::now()));
        }
        cx.notify();
    }

    // --- Resizing ---

    fn start_resize(&mut self, what: Resize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let size = match what {
            Resize::Sidebar => self.settings.sidebar_width,
            Resize::Column(at) => self.settings.columns[at],
            Resize::Preview => self.preview_width(),
        };
        self.resizing = Some((what, f32::from(event.position.x), size));
        cx.stop_propagation();
        cx.notify();
    }

    fn on_resize_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((what, from, size)) = self.resizing else {
            return;
        };
        let moved = f32::from(event.position.x) - from;
        match what {
            Resize::Sidebar => {
                self.settings.sidebar_width = (size + moved).clamp(SIDEBAR.0, SIDEBAR.1);
            }
            // The preview hangs from the right too.
            Resize::Preview => {
                self.settings.preview_width = (size - moved).clamp(PREVIEW.0, PREVIEW.1);
            }
            // Columns hang from the right, so dragging their left edge left widens them.
            Resize::Column(at) => {
                self.settings.columns[at] = (size - moved).clamp(COLUMN.0, COLUMN.1);
            }
        }
        cx.notify();
    }

    // --- Keys ---

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        // Anywhere in the window.
        match key {
            "l" if keys.control => return self.edit_address(window, cx),
            "f" if keys.control => {
                return self.search_field.update(cx, |field, cx| field.focus(window, cx));
            }
            "escape" if !self.search.query.is_empty() && self.renaming.is_none() => {
                return self.clear_search(window, cx);
            }
            "d" if keys.alt => return self.edit_address(window, cx),
            "h" if keys.control => return self.set_show_hidden(!self.settings.show_hidden, cx),
            "p" if keys.alt => {
                let mode = if self.settings.preview == PreviewMode::Never {
                    PreviewMode::OnSelection
                } else {
                    PreviewMode::Never
                };
                return self.set_preview_mode(mode, cx);
            }
            "=" | "+" if keys.control => return self.zoom_window(1, window, cx),
            "-" if keys.control => return self.zoom_window(-1, window, cx),
            "0" if keys.control => return self.zoom_window(0, window, cx),
            "escape" if self.renaming.is_some() => return self.cancel_rename(window, cx),
            "escape" if self.menu.is_some() => return self.close_menu(cx),
            "escape" if self.editing_address => return self.stop_editing_address(window, cx),
            "escape" if self.picker.is_some() && self.panel.is_none() => {
                return self.cancel_pick(window);
            }
            "t" if keys.control && !keys.shift => {
                let path = self.path.clone();
                return self.new_tab(path, true, window, cx);
            }
            "w" if keys.control => return self.close_tab(self.active_tab, window, cx),
            "tab" if keys.control => {
                let count = self.tabs.len();
                let to = if keys.shift {
                    (self.active_tab + count - 1) % count
                } else {
                    (self.active_tab + 1) % count
                };
                return self.switch_tab(to, window, cx);
            }
            "n" if keys.control && keys.shift => return self.make_folder(window, cx),
            "z" if keys.control && keys.shift && self.focus.is_focused(window) => {
                return self.redo_last(cx);
            }
            "z" if keys.control && self.focus.is_focused(window) => return self.undo_last(cx),
            "y" if keys.control && self.focus.is_focused(window) => return self.redo_last(cx),
            "c" if keys.control && self.focus.is_focused(window) => {
                return self.copy_selection(false, cx);
            }
            "x" if keys.control && self.focus.is_focused(window) => {
                return self.copy_selection(true, cx);
            }
            "v" if keys.control && self.focus.is_focused(window) => {
                let here = self.path.clone();
                return self.paste_into(here, cx);
            }
            "d" if keys.control && self.focus.is_focused(window) => {
                return self.duplicate_selection(cx);
            }
            "t" if keys.control && keys.alt => {
                let path = self.path.clone();
                return self.terminal_here(path, cx);
            }
            "f4" => {
                let path = self.path.clone();
                return self.terminal_here(path, cx);
            }
            "escape" if self.panel.is_some() => return self.close_panel(cx),
            _ => {}
        }
        // Only while the items have the keyboard, so typing in the address bar isn't taken.
        if !self.focus.is_focused(window) {
            return;
        }
        let grid = !self.view.is_details();
        let line = if grid { self.per_line as isize } else { 1 };
        let page = if grid { line * 4 } else { 20 };
        match key {
            "left" if keys.alt => self.back(window, cx),
            "right" if keys.alt => self.forward(window, cx),
            "up" if keys.alt => self.up(window, cx),
            "backspace" => self.up(window, cx),
            "f5" => self.refresh(window, cx),
            "enter" if keys.alt => self.show_properties(cx),
            "f2" => {
                if let Some(at) = self.cursor.filter(|at| self.selected.contains(at)) {
                    self.start_rename(at, window, cx);
                }
            }
            // Shift + Delete deletes for good, after asking; so does Delete in the Trash.
            "delete" if keys.shift || self.path.starts_with(wayplorer_fs::trash_files()) => {
                self.ask_delete_forever(cx)
            }
            "delete" => self.trash_selected(window, cx),
            "up" => self.move_cursor(Move::By(-line), keys.shift),
            "down" => self.move_cursor(Move::By(line), keys.shift),
            "left" if grid => self.move_cursor(Move::By(-1), keys.shift),
            "right" if grid => self.move_cursor(Move::By(1), keys.shift),
            "pageup" => self.move_cursor(Move::By(-page), keys.shift),
            "pagedown" => self.move_cursor(Move::By(page), keys.shift),
            "home" => self.move_cursor(Move::First, keys.shift),
            "end" => self.move_cursor(Move::Last, keys.shift),
            "a" if keys.control => self.selected = self.rows.iter().copied().collect(),
            "enter" => {
                if let Some(at) = self.cursor {
                    self.open(at, window, cx);
                }
            }
            _ => {
                // Letters jump to the first name starting with what's typed. Other keys (Tab
                // among them) are left alone.
                let Some(typed) = event.keystroke.key_char.as_ref().filter(|typed| {
                    !keys.control
                        && !keys.alt
                        && !keys.platform
                        && !typed.chars().any(char::is_control)
                        && !typed.chars().all(char::is_whitespace)
                }) else {
                    return;
                };
                if self.typed.1.elapsed() > TYPE_AHEAD {
                    self.typed.0.clear();
                }
                self.typed.0.push_str(&typed.to_lowercase());
                self.typed.1 = Instant::now();
                let wanted = self.typed.0.clone();
                // The same letter again and again goes through every name starting with it,
                // from the one after the selection, round to the top: as in Explorer. A
                // longer prefix looks from the selection itself.
                let mut letters = wanted.chars();
                let first = letters.next();
                let repeated = first.is_some_and(|first| letters.all(|letter| letter == first));
                let (prefix, from_next) = match first {
                    Some(first) if repeated => (first.to_string(), true),
                    _ => (wanted.clone(), false),
                };
                let count = self.rows.len();
                let start = self
                    .cursor
                    .and_then(|at| self.row_of(at))
                    .map_or(0, |row| if from_next { row + 1 } else { row });
                let name_of = |at: u32| self.entries[at as usize].name.to_string_lossy().to_lowercase();
                let order = (0..count).map(|step| self.rows[(start + step) % count.max(1)]);
                // The first name starting with all that's typed; failing that, the one whose
                // start matches the most of it.
                let found = order.clone().find(|&at| name_of(at).starts_with(&prefix)).or_else(|| {
                    let matching = |at: u32| {
                        name_of(at).chars().zip(prefix.chars()).take_while(|(a, b)| a == b).count()
                    };
                    let best = order.clone().map(matching).max().filter(|most| *most > 0)?;
                    order.clone().find(|&at| matching(at) == best)
                });
                if let Some(at) = found {
                    self.select_only(at);
                    self.reveal(at);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    // --- Drawing: toolbar ---

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = |id: &'static str, icon, label: &'static str, enabled: bool| {
            Button::icon_only(id, icon, label)
                .style(ButtonStyle::Plain)
                .size(ButtonSize::Small)
                .disabled(!enabled)
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1p5()
            .child(
                nav("back", icons::BACK, "Back", self.history.can_go_back())
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
            .child(
                nav("forward", icons::FORWARD, "Forward", self.history.can_go_forward())
                    .on_click(cx.listener(|this, _, window, cx| this.forward(window, cx))),
            )
            .child(
                nav("up", icons::UP, "Up", self.path.parent().is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.up(window, cx))),
            )
            .child(
                nav("refresh", icons::REFRESH, "Refresh", true)
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .mx_1()
                    .when(self.editing_address, |this| this.child(self.address.clone()))
                    .when(!self.editing_address, |this| this.child(self.breadcrumbs(cx))),
            )
            .child(div().w(px(220.)).flex_none().child(self.search_field.clone()))
            .child(self.panel_button(Panel::Filter, icons::FILTER, "Search filters", cx))
            .child(self.panel_button(Panel::View, icons::VIEW, "View", cx))
            .child(self.panel_button(Panel::Sort, icons::SORT, "Sort", cx))
            .child(self.panel_button(Panel::Settings, icons::COG, "Settings", cx))
    }

    /// The path as clickable pieces; clicking beside them types a path instead.
    fn breadcrumbs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let mut pieces: Vec<(SharedString, PathBuf)> = self
            .path
            .ancestors()
            .map(|ancestor| {
                (
                    display_name(ancestor).into_owned().into(),
                    ancestor.to_path_buf(),
                )
            })
            .collect();
        pieces.reverse();
        let last = pieces.len().saturating_sub(1);
        let hover = theme.control_hover;
        div()
            .id("breadcrumbs")
            .flex()
            .items_center()
            // As tall as the search beside it.
            .h(px(24.))
            .px_1p5()
            .rounded(px(12.))
            .rounded_smoothing(1.)
            .bg(theme.raised)
            .border_1()
            .border_color(theme.separator)
            .overflow_x_hidden()
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.edit_address(window, cx)))
            .children(pieces.into_iter().enumerate().map(|(index, (name, path))| {
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .when(index > 1, |this| {
                        this.child(div().px_0p5().text_color(theme.tertiary_label).child("›"))
                    })
                    .child(
                        div()
                            .id(("crumb", index))
                            // Each piece takes drops, and opens when held over with a drag.
                            .map(|element| self.drop_target(element, path.clone(), true, true, cx))
                            .px_1p5()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .when(index == last, |this| {
                                this.font_weight(waykit::FontWeight::SEMIBOLD)
                            })
                            .bg(clear(hover))
.hover_style(move |style| style.bg(hover))
.transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                            .child(name)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.go(path.clone(), window, cx);
                            })),
                    )
            }))
    }

    /// A toolbar button that opens one of the panels below it.
    fn panel_button(
        &self,
        panel: Panel,
        icon: &'static [u8],
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = match panel {
            Panel::View => "view-button",
            Panel::Sort => "sort-button",
            Panel::Settings => "settings-button",
            Panel::Filter => "filter-button",
        };
        // A filter in use shows as a dot on its button.
        let marked = panel == Panel::Filter
            && (self.search.parsed.has_filters() || self.search.parsed.content.is_some());
        let accent = cx.theme().accent;
        let open = self.panel == Some(panel);
        div()
            .relative()
            .child(
                Button::icon_only(id, icon, label)
                    .style(ButtonStyle::Plain)
                    .size(ButtonSize::Small)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_panel(panel, cx))),
            )
            .when(marked, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(accent),
                )
            })
            .when(open, |this| {
                this.child(match panel {
                    Panel::View => self.view_menu(cx).into_any_element(),
                    Panel::Sort => {
                        let content = self.sort_panel(cx).into_any_element();
                        self.popover(content, cx).into_any_element()
                    }
                    Panel::Settings => {
                        let content = self.settings_panel(cx).into_any_element();
                        self.popover(content, cx).into_any_element()
                    }
                    Panel::Filter => {
                        let content = self.filter_panel(cx).into_any_element();
                        self.popover(content, cx).into_any_element()
                    }
                })
            })
    }

    fn view_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        let close = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.close_panel(cx)).ok();
            }
        };
        let now = self.view;
        Menu::new("view-menu")
            .title("View")
            .placement(MenuPlacement::Below)
            .align(MenuAlign::End)
            .items(View::ALL.into_iter().map(|view| {
                let this = this.clone();
                MenuItem::new(view.label(), move |_, cx| {
                    this.update(cx, |this, cx| {
                        this.panel = None;
                        this.set_view(view, cx);
                    })
                    .ok();
                })
                .checked(view == now)
            }))
            .on_dismiss(close)
    }

    /// A panel under a toolbar button, like a menu, closed by a click outside it.
    fn popover(&self, content: waykit::AnyElement, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let this = cx.entity().downgrade();
        // At most three quarters of the window's height; past that, what's in it scrolls.
        let inner = div()
            .id("popover-scroll")
            .max_h(px(self.viewport_height * 0.75))
            .overflow_y_scroll()
            .smooth_scroll()
            .track_scroll(&self.popover_scroll)
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(content);
        let panel = div()
            .id("popover")
            .relative()
            .group("popover-bar")
            .w(px(POPOVER_INNER + 24.))
            .rounded(px(14.))
            .rounded_smoothing(1.)
            .bg(theme.glass)
            .backdrop_blur(px(30.))
            .border_1()
            .border_color(theme.separator)
            .shadow_lg()
            .occlude()
            .text_size(px(13.))
            .on_mouse_down_out(move |_, _, cx| {
                this.update(cx, |this, cx| this.close_panel(cx)).ok();
            })
            .child(inner)
            .child(hover_bar("popover-bar", &self.popover_scroll, cx));
        div().absolute().bottom_0().right_0().child(
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(8.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .priority(2_000),
        )
    }

    /// The sort chips: each key with its direction, in the order they apply.
    fn sort_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let missing: Vec<Field> = Field::ALL
            .into_iter()
            .filter(|field| !self.sort_keys.iter().any(|key| key.field == *field))
            .collect();
        let (control, hover, active, dropping) = (
            theme.control,
            theme.control_hover,
            theme.control_active,
            theme.selection,
        );
        let secondary = theme.secondary_label;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(waykit::FontWeight::SEMIBOLD)
                    .child("Sort by"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .text_size(px(12.))
                    .children(self.sort_keys.iter().enumerate().map(|(at, key)| {
                        let key = *key;
                        div()
                            .id(("chip", at))
                            .flex()
                            .items_center()
                            .gap_1()
                            .h(px(26.))
                            .pl_2p5()
                            .pr_1()
                            .rounded(px(13.))
                            .rounded_smoothing(1.)
                            .bg(control)
                            .bg(clear(hover))
.hover_style(move |style| style.bg(hover))
.transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                            .cursor_pointer()
                            .child(format!(
                                "{} {}",
                                key.field.label(),
                                if key.descending { "↓" } else { "↑" }
                            ))
                            // Clicking turns it around.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut keys = this.sort_keys.clone();
                                keys[at].descending = !keys[at].descending;
                                this.set_sort_keys(keys, cx);
                            }))
                            // Dragged onto another chip, it takes that chip's place.
                            .on_drag(ChipDrag(at, key.field.label()), |drag, at, _, cx| {
                                drag_chip(drag.1.into(), at, cx)
                            })
                            .on_drag_over::<ChipDrag>(move |style, _, _, _| style.bg(dropping))
                            .on_drop(cx.listener(move |this, drag: &ChipDrag, _, cx| {
                                let mut keys = this.sort_keys.clone();
                                let key = keys.remove(drag.0);
                                keys.insert(at.min(keys.len()), key);
                                this.set_sort_keys(keys, cx);
                            }))
                            .child(
                                div()
                                    .id(("remove-chip", at))
                                    .rounded_full()
                                    .p_0p5()
                                    .hover_style(move |style| style.bg(active))
                                    .child(
                                        svg()
                                            .data(icons::CLOSE)
                                            .size(px(10.))
                                            .text_color(secondary),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let mut keys = this.sort_keys.clone();
                                        keys.remove(at);
                                        this.set_sort_keys(keys, cx);
                                    })),
                            )
                    })),
            )
            .when(!missing.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .text_size(px(12.))
                        .text_color(secondary)
                        .children(missing.into_iter().map(|field| {
                            div()
                                .id(SharedString::from(format!("add-{}", field.label())))
                                .flex()
                                .items_center()
                                .gap_1()
                                .h(px(24.))
                                .px_2()
                                .rounded(px(12.))
                                .rounded_smoothing(1.)
                                .border_1()
                                .border_color(control)
                                .bg(clear(hover))
.hover_style(move |style| style.bg(hover))
.transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                                .cursor_pointer()
                                .child(
                                    svg()
                                        .data(icons::PLUS)
                                        .size(px(10.))
                                        .text_color(secondary),
                                )
                                .child(field.label())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut keys = this.sort_keys.clone();
                                    keys.push(SortKey::ascending(field));
                                    this.set_sort_keys(keys, cx);
                                }))
                        })),
                )
            })
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(secondary)
                    .child("Keys apply in turn. Click one to flip it, drag it to reorder."),
            )
    }

    fn settings_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let this = cx.entity().downgrade();
        let row = |id: &'static str,
                   label: &'static str,
                   on: bool,
                   set: fn(&mut Self, bool, &mut Context<Self>)| {
            let this = this.clone();
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(label)
                .child(
                    Toggle::new(id, on)
                        .size(ButtonSize::Mini)
                        .on_change(move |on, _, cx| {
                            this.update(cx, |this, cx| set(this, on, cx)).ok();
                        }),
                )
        };
        let choice = |id: &'static str,
                      label: &'static str,
                      choices: Vec<&'static str>,
                      picked: usize,
                      set: fn(&mut Self, usize, &mut Context<Self>)| {
            let this = this.clone();
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(label)
                .child(
                    SegmentedControl::new(id, choices.clone(), picked)
                        .size(ButtonSize::Small)
                        // The panel's width, shared out, so it never runs past the edge.
                        .segment_width((POPOVER_INNER - 12.) / choices.len().max(1) as f32)
                        .label(label)
                        .on_pick(move |at, _, cx| {
                            this.update(cx, |this, cx| set(this, at, cx)).ok();
                        }),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .font_weight(waykit::FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(row(
                "show-hidden",
                "Show hidden files",
                self.settings.show_hidden,
                |this, on, cx| this.set_show_hidden(on, cx),
            ))
            .child(choice(
                "preview-mode",
                "Preview panel",
                PreviewMode::ALL.map(PreviewMode::label).to_vec(),
                PreviewMode::ALL
                    .iter()
                    .position(|mode| *mode == self.settings.preview)
                    .unwrap_or(1),
                |this, at, cx| this.set_preview_mode(PreviewMode::ALL[at], cx),
            ))
            .child(choice(
                "preview-style",
                "Preview shows",
                PreviewStyle::ALL.map(PreviewStyle::label).to_vec(),
                PreviewStyle::ALL
                    .iter()
                    .position(|style| *style == self.settings.preview_style)
                    .unwrap_or(0),
                |this, at, cx| {
                    this.settings.preview_style = PreviewStyle::ALL[at];
                    this.settings.save();
                    cx.notify();
                },
            ))
            .child(choice(
                "fit",
                "When files don't fit",
                Fit::ALL.map(Fit::label).to_vec(),
                Fit::ALL
                    .iter()
                    .position(|fit| *fit == self.settings.fit)
                    .unwrap_or(0),
                |this, at, cx| {
                    this.settings.fit = Fit::ALL[at];
                    this.settings.save();
                    cx.notify();
                },
            ))
            .child(row(
                "indexing",
                "Search all my files (keeps an index)",
                self.settings.indexing,
                |this, on, cx| this.set_indexing(on, cx),
            ))
            .child(row(
                "picker-preview",
                "Preview panel in file pickers",
                self.settings.picker_preview,
                |this, on, cx| {
                    this.settings.picker_preview = on;
                    this.settings.save();
                    cx.notify();
                },
            ))
            .child(row(
                "thumbs-in-details",
                "Thumbnails in Details too",
                self.settings.thumbs_in_details,
                |this, on, cx| {
                    this.settings.thumbs_in_details = on;
                    this.settings.save();
                    cx.notify();
                },
            ))
            .child(row(
                "single-click",
                "Open with a single click",
                self.settings.single_click_opens,
                |this, on, cx| {
                    this.settings.single_click_opens = on;
                    this.settings.save();
                    cx.notify();
                },
            ))
            .child(row(
                "remember-views",
                "Each folder keeps its own view",
                self.settings.remember_views,
                |this, on, cx| {
                    this.settings.remember_views = on;
                    this.settings.save();
                    cx.notify();
                },
            ))
            // Drives hidden from the sidebar, each to be shown again.
            .when(!self.settings.hidden_drives.is_empty(), |this| {
                this.child(
                    div()
                        .text_size(px(11.))
                        .font_weight(waykit::FontWeight::SEMIBOLD)
                        .text_color(theme.secondary_label)
                        .child("Hidden drives"),
                )
                .children(self.settings.hidden_drives.iter().map(|hidden| {
                    let id = hidden.id.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(div().min_w_0().truncate().child(hidden.name.clone()))
                        .child(
                            Button::new(SharedString::from(format!("unhide-{id}")), "Show")
                                .size(ButtonSize::Mini)
                                .on_click(cx.listener(move |this, _, _, cx| this.unhide_volume(&id, cx))),
                        )
                }))
            })
            .child(
                Button::new("make-picker", "Use Wayplorer as the file picker")
                    .size(ButtonSize::Small)
                    .full_width(true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let made = std::env::current_exe()
                            .and_then(|executable| crate::portal::make_default(&executable));
                        this.message = Some(match made {
                            Ok(()) => "Apps that ask the portal for files get Wayplorer now".into(),
                            Err(error) => format!("Couldn't set the file picker: {error}").into(),
                        });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("make-default", "Make Wayplorer the default file manager")
                    .size(ButtonSize::Small)
                    .full_width(true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let made = std::env::current_exe()
                            .and_then(|executable| crate::dbus::make_default(&executable));
                        this.message = Some(match made {
                            Ok(()) => "Wayplorer opens folders and “Show in folder” now".into(),
                            Err(error) => format!("Couldn't make it the default: {error}").into(),
                        });
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.secondary_label)
                    .child(
                        "Ctrl + H shows hidden files. Ctrl + wheel changes the icon size, \
                         Ctrl + = and Ctrl + − zoom the window.",
                    ),
            )
    }

    // --- Drawing: sidebar ---

    /// Quick access and the drives, as in Explorer's navigation pane.
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let recent = self.recent_folders();
        let theme = cx.theme();
        let separator = theme.separator;
        let heading = |text: &'static str| {
            div()
                .px_2()
                .pt_3()
                .pb_1()
                .text_size(px(11.))
                .font_weight(waykit::FontWeight::SEMIBOLD)
                .text_color(theme.secondary_label)
                .child(text)
        };
        let (active, hover, accent, secondary) = (
            theme.control_active,
            theme.control_hover,
            theme.readable(theme.accent),
            theme.secondary_label,
        );
        // One hover and click target for everything about a place, its space bar included.
        let item = |id: (&'static str, usize), path: PathBuf, here: bool, pinned: bool| {
            let (menu_path, tab_path, drop_path) = (path.clone(), path.clone(), path.clone());
            div()
                .id(id)
                .map(|element| self.drop_target(element, drop_path, true, true, cx))
                .flex()
                .flex_col()
                .px_2()
                .py_1()
                .rounded(px(7.))
                .rounded_smoothing(1.)
                .when(here, |this| this.bg(active))
                .when(!here, |this| this.bg(clear(hover))
.hover_style(move |style| style.bg(hover))
.transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go(path.clone(), window, cx)
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let target = MenuTarget::Place(menu_path.clone(), pinned);
                        this.open_menu(event.position, None, target, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        this.new_tab(tab_path.clone(), false, window, cx)
                    }),
                )
        };
        let label = |icon: &'static [u8], name: SharedString| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(20.))
                .child(
                    svg()
                        .data(icon)
                        .flex_none()
                        .size(px(16.))
                        .text_color(accent),
                )
                .child(div().truncate().child(name))
        };
        div()
            .id("sidebar")
            .flex_none()
            .w(px(self.settings.sidebar_width))
            .h_full()
            .overflow_y_scroll()
            .smooth_scroll()
            .track_scroll(&self.sidebar_scroll)
            .px_2()
            .pb_2()
            .child(heading("Quick access"))
            .children(self.places.iter().enumerate().map(|(at, place)| {
                let icon = match (at, place.name.as_str()) {
                    (0, _) => icons::PLACE_HOME,
                    (_, "Desktop") => icons::PLACE_DESKTOP,
                    (_, "Downloads") => icons::PLACE_DOWNLOADS,
                    (_, "Documents") => icons::PLACE_DOCUMENTS,
                    (_, "Pictures") => icons::PLACE_PICTURES,
                    (_, "Music") => icons::PLACE_MUSIC,
                    (_, "Videos") => icons::PLACE_VIDEOS,
                    _ => icons::PLACE_FOLDER,
                };
                item(("place", at), place.path.clone(), place.path == self.path, false)
                    .child(label(icon, place.name.clone().into()))
            }))
            .child({
                let trash = wayplorer_fs::trash_files();
                let here = self.path == trash;
                item(("trash", 0), trash, here, false).child(label(icons::PLACE_TRASH, "Trash".into()))
            })
            // A thin line before what's remembered.
            .when(!recent.is_empty(), |this| {
                this.child(div().mx_2().mt_2().h(px(1.)).bg(separator))
            })
            .when(!self.settings.pinned.is_empty(), |this| this.child(heading("Pinned")))
            .children(self.settings.pinned.iter().enumerate().map(|(at, path)| {
                item(("pinned", at), path.clone(), *path == self.path, true)
                    .child(label(icons::PLACE_FOLDER, display_name(path).into_owned().into()))
            }))
            .when(!recent.is_empty(), |this| this.child(heading("Recent")))
            .children(recent.into_iter().enumerate().map(|(at, path)| {
                let here = path == self.path;
                let name = display_name(&path).into_owned();
                item(("recent", at), path, here, false).child(label(icons::PLACE_RECENT, name.into()))
            }))
            .when(!self.drives.is_empty(), |this| this.child(heading("Drives")))
            .children(self.drives.iter().enumerate().filter(|(_, (drive, _))| !self.mounted_hidden(&drive.path)).map(|(at, (drive, space))| {
                let icon = if drive.network {
                    icons::PLACE_NETWORK
                } else {
                    icons::PLACE_DRIVE
                };
                // A removable drive can be ejected from here.
                let eject = self.volume_at(&drive.path).filter(|volume| volume.removable).cloned();
                item(("drive", at), drive.path.clone(), drive.path == self.path, false)
                    .gap(px(7.))
                    // Drives are cards, kept apart a little so two lit ones never touch.
                    .when(at > 0, |this| this.mt(px(6.)))
                    .relative()
                    .child(label(icon, drive.name.clone().into()))
                    .when_some(eject, |this, volume| {
                        this.child(
                            div()
                                .id(("eject", at))
                                .absolute()
                                .top(px(5.))
                                .right(px(5.))
                                .p_1()
                                .rounded_full()
                                .bg(clear(hover))
                                .hover_style(move |style| style.bg(hover))
                                .child(svg().data(icons::EJECT).size(px(13.)).text_color(secondary))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.eject_volume(volume.clone(), window, cx);
                                })),
                        )
                    })
                    .when_some(*space, |this, space| {
                        let used = 1. - space.free as f32 / space.total.max(1) as f32;
                        this.child(
                            div()
                                .pl(px(24.))
                                .flex()
                                .flex_col()
                                .gap(px(5.))
                                .child(ProgressBar::new(("space", at), used))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(secondary)
                                        .child(format!(
                                            "{} free of {}",
                                            format::size(space.free),
                                            format::size(space.total)
                                        )),
                                ),
                        )
                    })
            }))
            // Drives that aren't mounted: a click mounts and opens one.
            .children(self.unmounted_volumes().into_iter().enumerate().map(|(at, volume)| {
                let (mount, menu) = (volume.clone(), volume.clone());
                div()
                    .id(("volume", at))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .mt(px(6.))
                    .px_2()
                    .py_1()
                    .rounded(px(7.))
                    .rounded_smoothing(1.)
                    .bg(clear(hover))
                    .hover_style(move |style| style.bg(hover))
                    .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                    .cursor_pointer()
                    .child(label(icons::PLACE_DRIVE, volume.name.clone().into()))
                    .child(
                        div()
                            .pl(px(24.))
                            .text_size(px(11.))
                            .text_color(secondary)
                            .child(format!("Not mounted · {}", format::size(volume.size))),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.mount_volume(mount.clone(), window, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_menu(event.position, None, MenuTarget::Volume(menu.clone()), cx);
                        }),
                    )
            }))
    }

    /// The strip between the sidebar and the files, dragged to resize the sidebar.
    fn sidebar_edge(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let accent = theme.accent;
        let dragging = self.resizing.is_some_and(|(what, ..)| what == Resize::Sidebar);
        div()
            .id("sidebar-edge")
            .flex_none()
            .w(px(EDGE))
            .h_full()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .group("edge")
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .bg(if dragging { accent } else { clear(accent) })
                    .group_hover_style("edge", move |style| style.bg(accent))
                    .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.start_resize(Resize::Sidebar, event, cx)
                }),
            )
    }

    // --- The preview panel ---

    fn set_preview_mode(&mut self, mode: PreviewMode, cx: &mut Context<Self>) {
        self.settings.preview = mode;
        self.settings.save();
        cx.notify();
    }

    /// The preview's width: the one it was given, but never so narrow, while a video shows,
    /// that the video's controls stop fitting.
    fn preview_width(&self) -> f32 {
        if self.preview_video.is_some() {
            self.settings.preview_width.max(VIDEO_PREVIEW)
        } else {
            self.settings.preview_width
        }
    }

    fn preview_shown(&self) -> bool {
        if self.picker.is_some() && !self.settings.picker_preview {
            return false;
        }
        match self.settings.preview {
            PreviewMode::Always => true,
            PreviewMode::OnSelection => {
                if self.showing_results() {
                    self.search.result_entry.is_some()
                } else {
                    !self.selected.is_empty()
                }
            }
            PreviewMode::Never => false,
        }
    }

    /// What the preview shows: the selected search result while results show, else the one
    /// selected item, when exactly one is. Its path, and its entry.
    fn previewing(&self) -> Option<(PathBuf, &Entry)> {
        if self.showing_results() {
            return self.search.result_entry.as_ref().map(|(path, entry)| (path.clone(), entry));
        }
        self.only_selected().map(|entry| (self.path.join(&entry.name), entry))
    }

    /// The one selected file, when exactly one is.
    fn only_selected(&self) -> Option<&Entry> {
        let mut selected = self.selected.iter();
        let at = *selected.next()?;
        selected.next().is_none().then(|| &self.entries[at as usize])
    }

    /// Reads the selected picture's or video's size (and a video's frame rate and codec) for
    /// the status bar, once, off the window's thread.
    fn read_media_info(&mut self, cx: &mut Context<Self>) {
        let Some((path, entry)) = self.previewing() else { return };
        let kind = FileKind::of(&entry.name);
        if entry.is_folder() || !matches!(kind, FileKind::Image | FileKind::Video) || self.media_info.contains_key(&path) {
            return;
        }
        self.media_info.insert(path.clone(), None);
        let video = kind == FileKind::Video;
        cx.spawn(async move |this, cx| {
            let reading = path.clone();
            let info = cx
                .background_executor()
                .spawn(async move { crate::media::describe(&reading, video) })
                .await;
            this.update(cx, |this, cx| {
                this.media_info.insert(path, info);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Makes a player for the selected video, keeps it while it stays selected, and lets go of
    /// it (stopping it) when something else is.
    fn update_preview_video(&mut self, cx: &mut Context<Self>) {
        let showing = self.previewing().map(|(path, entry)| (path, entry.clone()));
        let key = showing.as_ref().map(|(path, _)| path.clone());
        if self.preview_for != key {
            self.preview_for = key;
            self.preview_zoom = 1.;
            self.zoom_target = 1.;
            self.zoom_anchor = None;
            self.preview_offset = (0., 0.);
            self.panning = None;
            self.load_preview_content(showing, cx);
        }
        let wanted = self
            .preview_shown()
            .then(|| self.previewing())
            .flatten()
            .filter(|(_, entry)| !entry.is_folder() && FileKind::of(&entry.name) == FileKind::Video)
            .map(|(path, entry)| (path, entry.name.clone()));
        match wanted {
            Some((path, _)) if self.preview_video.as_ref().is_some_and(|(now, _)| *now == path) => {}
            Some((path, name)) => {
                let source = path.to_string_lossy().into_owned();
                let player = cx.new(|cx| VideoPlayer::new(source, cx));
                let controls = cx.new(|cx| {
                    let mut controls = VideoControls::new(player, cx);
                    controls.set_title(Some(name.to_string_lossy().into_owned()), cx);
                    controls
                });
                self.preview_video = Some((path, controls));
            }
            None => self.preview_video = None,
        }
    }

    /// Reads what's inside the selected file, off the window's thread: the start of a text
    /// file, or an archive's list of entries.
    fn load_preview_content(&mut self, showing: Option<(PathBuf, Entry)>, cx: &mut Context<Self>) {
        self.preview_text = None;
        self.preview_archive = None;
        if let Some(pdf) = self.preview_pdf.take() {
            pdf.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self._preview_load = Task::ready(());
        let Some((path, entry)) = showing else { return };
        if entry.is_folder() {
            return;
        }
        let at = path.clone();
        let size = entry.meta.map_or(0, |meta| meta.size);
        if is_pdf(&entry.name) {
            self.load_pdf(at, path, cx);
        } else if archive::can_list(&entry.name) {
            self._preview_load = cx.spawn(async move |this, cx| {
                let listed = cx
                    .background_executor()
                    .spawn(async move { archive::list(&path).map(archive::as_tree) })
                    .await
                    .map_err(|error| SharedString::from(error.to_string()));
                this.update(cx, |this, cx| {
                    if this.preview_for.as_ref() == Some(&at) {
                        // Only the outermost folders open at first: usually the one the
                        // archive was made from.
                        this.archive_open = listed
                            .as_ref()
                            .map(|entries| {
                                entries
                                    .iter()
                                    .filter(|entry| entry.folder && !entry.name.trim_end_matches('/').contains('/'))
                                    .map(|entry| entry.name.trim_end_matches('/').to_string())
                                    .collect()
                            })
                            .unwrap_or_default();
                        this.preview_archive = Some(listed);
                        cx.notify();
                    }
                })
                .ok();
            });
        } else if matches!(
            FileKind::of(&entry.name),
            FileKind::Code | FileKind::Text | FileKind::Diff
        ) && size < 16 * 1024 * 1024
        {
            self._preview_load = cx.spawn(async move |this, cx| {
                let text = cx
                    .background_executor()
                    .spawn(async move { read_text_start(&path) })
                    .await;
                this.update(cx, |this, cx| {
                    if this.preview_for.as_ref() == Some(&at) {
                        this.preview_text = text.map(SharedString::from);
                        cx.notify();
                    }
                })
                .ok();
            });
        }
    }

    /// Draws the PDF's pages off the window's thread, showing each as it's done, about twice
    /// the panel's width for a sharp page on any screen.
    fn load_pdf(&mut self, at: PathBuf, path: PathBuf, cx: &mut Context<Self>) {
        let preview = PdfPreview {
            pages: Vec::new(),
            count: None,
            failed: None,
            stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        let stop = preview.stop.clone();
        self.preview_pdf = Some(preview);
        let width = (self.preview_width() * 2.).clamp(600., 1600.) as u32;
        let pages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let done: Arc<std::sync::Mutex<Option<Result<usize, String>>>> = Arc::default();
        {
            let (pages, done) = (pages.clone(), done.clone());
            std::thread::spawn(move || {
                let result = wayplorer_thumbs::pdf::render_pages(&path, width, &stop, &pages)
                    .map_err(|error| error.to_string());
                *done.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result);
            });
        }
        self._preview_load = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let finished = done.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                let drawn = pages.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                let going = this
                    .update(cx, |this, cx| {
                        if this.preview_for.as_ref() != Some(&at) {
                            return false;
                        }
                        let Some(pdf) = &mut this.preview_pdf else { return false };
                        if drawn.len() != pdf.pages.len() {
                            pdf.pages = drawn;
                            cx.notify();
                        }
                        match finished {
                            Some(Ok(count)) => pdf.count = Some(count),
                            Some(Err(error)) => pdf.failed = Some(error.into()),
                            None => return true,
                        }
                        cx.notify();
                        false
                    })
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        });
    }

    /// A PDF's pages, one under another, white on the panel, as they're drawn.
    fn pdf_view(&self, cx: &Context<Self>) -> waykit::AnyElement {
        let theme = cx.theme();
        let secondary = theme.secondary_label;
        let Some(pdf) = &self.preview_pdf else { return div().into_any_element() };
        if let Some(error) = pdf.failed.clone().filter(|_| pdf.pages.is_empty()) {
            return div()
                .p_3()
                .text_size(px(12.))
                .text_color(secondary)
                .child(format!("Couldn't show this PDF: {error}"))
                .into_any_element();
        }
        if pdf.pages.is_empty() {
            return Spinner::new("pdf-loading").into_any_element();
        }
        let more = pdf.count.map_or(0, |count| count.saturating_sub(pdf.pages.len()));
        // The panel's padding (16 each side) and the list's (12 each side).
        let page_width = (self.preview_width() - 56.).max(40.);
        let list = div()
            .id("pdf-preview")
            .size_full()
            .overflow_y_scroll()
            .smooth_scroll()
            .track_scroll(&self.inner_scroll)
            .p_3()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            // Each page exactly its own shape, so pages sit an even gap apart.
            .children(pdf.pages.iter().map(|page| {
                // A box exactly the page's shape, the panel's width less its padding, and the
                // page fitted inside it whole.
                img(page.file.clone())
                    .flex_none()
                    .w(px(page_width))
                    .h(px(page_width / page.ratio.max(0.01)))
                    .object_fit(ObjectFit::Contain)
                    .rounded(px(3.))
            }))
            .when(pdf.count.is_none(), |this| {
                this.child(Spinner::new("pdf-more").size(ButtonSize::Small))
            })
            .when(more > 0 && pdf.count.is_some(), |this| {
                this.child(
                    div()
                        .text_size(px(12.))
                        .text_color(secondary)
                        .child(format!("…and {more} more pages")),
                )
            });
        div()
            .relative()
            .size_full()
            .group("inner-bar")
            .child(list)
            .child(hover_bar("inner-bar", &self.inner_scroll, cx))
            .into_any_element()
    }

    /// Whether the preview shows only the content, with no details under it.
    fn content_only(&self) -> bool {
        match self.settings.preview_style {
            PreviewStyle::ContentOnly => true,
            PreviewStyle::WithDetails => false,
            PreviewStyle::Automatic => self.previewing().is_some_and(|(_, entry)| {
                !entry.is_folder()
                    && (self.preview_video.is_some()
                        || is_picture(&entry.name)
                        || is_pdf(&entry.name)
                        || self.preview_text.is_some())
            }),
        }
    }

    /// An archive's entries, each draggable out to other apps (taken out as it leaves).
    fn archive_view(&self, archive_path: PathBuf, cx: &Context<Self>) -> waykit::AnyElement {
        let theme = cx.theme();
        let (secondary, hover) = (theme.secondary_label, theme.control_hover);
        let mut page = theme.label;
        page.alpha = 0.2;
        let entries = match &self.preview_archive {
            Some(Ok(entries)) => entries,
            Some(Err(error)) => {
                return div()
                    .p_3()
                    .text_color(secondary)
                    .child(format!("Couldn't look inside it: {error}"))
                    .into_any_element();
            }
            None => return Spinner::new("archive-loading").into_any_element(),
        };
        const SHOWN: usize = 1_000;
        let more = entries.len().saturating_sub(SHOWN);
        let list = div()
            .id("archive-preview")
            .size_full()
            .overflow_y_scroll()
            .smooth_scroll()
            .track_scroll(&self.inner_scroll)
            .p_1()
            .text_size(px(12.))
            .children(
                entries
                    .iter()
                    .enumerate()
                    // Shown while every folder it's in is open.
                    .filter(|(_, entry)| {
                        archive::parents_of(&entry.name).all(|folder| self.archive_open.contains(folder))
                    })
                    .take(SHOWN)
                    .map(|(at, entry)| {
                let trimmed = entry.name.trim_end_matches('/');
                let depth = trimmed.matches('/').count() as f32;
                let open = entry.folder && self.archive_open.contains(trimmed);
                let folder_key = trimmed.to_string();
                let short: SharedString =
                    trimmed.rsplit('/').next().unwrap_or(trimmed).to_string().into();
                let drag = ArchiveDrag {
                    archive: archive_path.clone(),
                    name: entry.name.clone(),
                    label: short.clone(),
                };
                div()
                    .id(("archived", at))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(24.))
                    .pl(px(6. + depth * 14.))
                    .pr_2()
                    .rounded(px(6.))
                    .rounded_smoothing(1.)
                    .hover_style(move |style| style.bg(hover))
                    // A folder's arrow, turned down while it's open; a file keeps its place.
                    .child(
                        div()
                            .flex_none()
                            .w(px(10.))
                            .when(entry.folder, |this| {
                                this.child(
                                    svg()
                                        .data(if open { icons::CHEVRON_DOWN } else { icons::FORWARD })
                                        .size(px(10.))
                                        .text_color(secondary),
                                )
                            }),
                    )
                    .when(entry.folder, |this| {
                        this.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            if !this.archive_open.remove(&folder_key) {
                                this.archive_open.insert(folder_key.clone());
                            }
                            cx.notify();
                        }))
                    })
                    .child(if entry.folder {
                        svg()
                            .data(icons::FOLDER)
                            .flex_none()
                            .size(px(15.))
                            .text_color(theme.readable(theme.accent))
                            .into_any_element()
                    } else {
                        file_icon(std::ffi::OsStr::new(short.as_ref()), 16., page, None)
                    })
                    .child(div().flex_1().min_w_0().truncate().child(short))
                    .when(!entry.folder, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_color(secondary)
                                .child(format::size(entry.size)),
                        )
                        .cursor_grab()
                        .on_drag(drag, |drag, at, _, cx| drag_chip(drag.label.clone(), at, cx))
                        .external_drag_payload(|drag: &ArchiveDrag, _, _| {
                            let path = archive::extract(&drag.archive, &drag.name).ok()?;
                            Some(ExternalDragPayload::Files(FileDragPaths::new([(path, false)])))
                        })
                    })
            }))
            .when(more > 0 || entries.len() >= archive::MOST, |this| {
                this.child(
                    div()
                        .p_2()
                        .text_color(secondary)
                        .child(format!("…and {more} more")),
                )
            });
        div()
            .relative()
            .size_full()
            .group("inner-bar")
            .child(list)
            .child(hover_bar("inner-bar", &self.inner_scroll, cx))
            .into_any_element()
    }

    /// The start of a text file, in a fixed-width font.
    fn text_view(&self, text: SharedString, cx: &Context<Self>) -> waykit::AnyElement {
        let view = div()
            .id("text-preview")
            .size_full()
            // Its text can be selected and copied.
            .text_selectable(true)
            .overflow_y_scroll()
            .smooth_scroll()
            .track_scroll(&self.inner_scroll)
            .p_3()
            .font_family("Noto Sans Mono")
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(cx.theme().label)
            .child(text);
        div()
            .relative()
            .size_full()
            .group("inner-bar")
            .child(view)
            .child(hover_bar("inner-bar", &self.inner_scroll, cx))
            .into_any_element()
    }

    /// The strip on the preview's left edge, dragged to resize it.
    fn preview_edge(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let accent = cx.theme().accent;
        let dragging = self.resizing.is_some_and(|(what, ..)| what == Resize::Preview);
        div()
            .id("preview-edge")
            .flex_none()
            .w(px(EDGE))
            .h_full()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .group("preview-edge")
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .bg(if dragging { accent } else { clear(accent) })
                    .group_hover_style("preview-edge", move |style| style.bg(accent))
                    .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.start_resize(Resize::Preview, event, cx)
                }),
            )
    }

    /// Zooms the preview by the wheel's `amount`, toward the point under the pointer at `at`.
    /// The zoom eases there over a few frames (see `step_zoom`), that point pinned under the
    /// pointer all the way, so nothing slides sideways.
    fn zoom_preview(&mut self, at: (f32, f32), amount: f32, cx: &mut Context<Self>) {
        let (left, top, width, height) = self.stage.get();
        let pointer = (at.0 - left, at.1 - top);
        let target = (self.zoom_target * (amount * 0.0035).exp()).clamp(1., 16.);
        if (target - self.zoom_target).abs() < 0.0001 {
            return;
        }
        self.pin_zoom(pointer, width, height);
        self.zoom_target = target;
        cx.notify();
    }

    /// Pins the zoom to `pointer` on the stage: the part of the picture under it now stays
    /// under it while the zoom changes.
    fn pin_zoom(&mut self, pointer: (f32, f32), width: f32, height: f32) {
        let (x, y) = self.preview_offset;
        let zoom = self.preview_zoom;
        let fraction = (
            (pointer.0 - x) / (width * zoom).max(1.),
            (pointer.1 - y) / (height * zoom).max(1.),
        );
        self.zoom_anchor = Some((pointer, fraction));
        self.zoom_tick = Instant::now();
    }

    /// Eases the shown zoom toward its target, once a frame while it's on its way.
    fn step_zoom(&mut self, window: &mut Window) {
        let Some((pointer, fraction)) = self.zoom_anchor else {
            return;
        };
        let elapsed = self.zoom_tick.elapsed().as_secs_f32();
        self.zoom_tick = Instant::now();
        // About 70 ms to cover most of the way, whatever the frame rate.
        let share = 1. - (-elapsed / 0.07).exp();
        let mut zoom = self.preview_zoom + (self.zoom_target - self.preview_zoom) * share;
        let done = (self.zoom_target - zoom).abs() < 0.0005;
        if done {
            zoom = self.zoom_target;
            self.zoom_anchor = None;
        } else {
            window.request_animation_frame();
        }
        self.preview_zoom = zoom;
        let (.., width, height) = self.stage.get();
        self.preview_offset = self.clamp_offset((
            pointer.0 - fraction.0 * width * zoom,
            pointer.1 - fraction.1 * height * zoom,
        ));
    }

    /// Keeps zoomed content covering the stage, never pulled off its edges.
    fn clamp_offset(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let (.., width, height) = self.stage.get();
        let zoom = self.preview_zoom;
        (
            x.clamp(width - width * zoom, 0.),
            y.clamp(height - height * zoom, 0.),
        )
    }

    /// A picture, zoomed with the wheel where the pointer is, dragged around once zoomed, and
    /// put back with a double click.
    fn picture_stage(&self, path: PathBuf, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (x, y) = self.preview_offset;
        let zoom = self.preview_zoom;
        let this = cx.entity().downgrade();
        let stage = self.stage.clone();
        div()
            .id("picture-stage")
            .relative()
            .size_full()
            .overflow_hidden()
            .when(zoom > 1., |this| this.cursor_grab())
            .child(
                img(path)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(relative(zoom))
                    .h(relative(zoom))
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        stage.set((
                            f32::from(bounds.origin.x),
                            f32::from(bounds.origin.y),
                            f32::from(bounds.size.width),
                            f32::from(bounds.size.height),
                        ));
                        window.on_mouse_event(move |event: &ScrollWheelEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture
                                && !event.modifiers.control
                                && bounds.contains(&event.position)
                            {
                                let amount = f32::from(event.delta.pixel_delta(px(20.)).y);
                                let at = (f32::from(event.position.x), f32::from(event.position.y));
                                this.update(cx, |this, cx| this.zoom_preview(at, amount, cx))
                                    .ok();
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count >= 2 {
                        // Eases back to fitting, from the middle.
                        let (.., width, height) = this.stage.get();
                        this.pin_zoom((width / 2., height / 2.), width, height);
                        this.zoom_target = 1.;
                    } else if this.preview_zoom > 1. {
                        let at = (f32::from(event.position.x), f32::from(event.position.y));
                        // Dragging takes over from any zoom on its way.
                        this.zoom_target = this.preview_zoom;
                        this.zoom_anchor = None;
                        this.panning = Some((at, this.preview_offset));
                    }
                    cx.notify();
                }),
            )
    }

    /// What's selected, big: a picture shows itself (and zooms), a video plays, other files show
    /// their icon. With details, its name, kind, size and dates follow. With nothing selected,
    /// the folder itself.
    fn preview_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let width = self.preview_width();
        let only_content = self.content_only();
        let stage = width - 32.;
        let (secondary, raised, accent) = (
            theme.secondary_label,
            theme.raised,
            theme.readable(theme.accent),
        );
        let mut page = theme.label;
        page.alpha = 0.2;
        let detail = |name: &'static str, value: String| {
            div()
                .flex()
                .justify_between()
                .gap_3()
                .text_size(px(12.))
                .child(div().flex_none().text_color(secondary).child(name))
                .child(div().min_w_0().truncate().text_right().text_selectable(true).child(value))
        };
        let title = |text: String| {
            div()
                .text_size(px(15.))
                .font_weight(waykit::FontWeight::SEMIBOLD)
                .text_selectable(true)
                .child(text)
        };
        // Where the content goes: the whole panel when it's content only.
        let frame = |content: waykit::AnyElement| {
            div()
                .w_full()
                .when(only_content, |this| this.flex_1().min_h_0())
                .when(!only_content, |this| this.flex_none().h(px(stage * 0.75)))
                .rounded(px(10.))
                .rounded_smoothing(1.)
                .overflow_hidden()
                .bg(raised)
                .flex()
                .items_center()
                .justify_center()
                .child(content)
        };
        let panel = div()
            .id("preview")
            .flex_none()
            .w(px(width))
            .h_full()
            .when(!only_content, |this| {
                this.overflow_y_scroll().smooth_scroll().track_scroll(&self.preview_scroll)
            })
            .p_4()
            .flex()
            .flex_col()
            .gap_3();
        let big = (stage * 0.55).min(160.);
        // While results show, the one selected stands in for the selection.
        let selected: Vec<(u32, &Entry)> = if self.showing_results() {
            self.search.result_entry.iter().map(|(_, entry)| (u32::MAX, entry)).collect()
        } else {
            self.selected.iter().map(|&at| (at, &self.entries[at as usize])).collect()
        };
        let shown_path = self.previewing().map(|(path, _)| path);
        match selected.as_slice() {
            [] => {
                let count = self.rows.len();
                panel
                    .child(frame(
                        svg()
                            .data(icons::FOLDER)
                            .size(px(big))
                            .text_color(accent)
                            .into_any_element(),
                    ))
                    .when(!only_content, |this| {
                        this.child(title(display_name(&self.path).into_owned()))
                            .child(detail(
                                "Items",
                                if count == 1 {
                                    "1 item".into()
                                } else {
                                    format!("{count} items")
                                },
                            ))
                            .child(detail("Where", self.path.to_string_lossy().into_owned()))
                    })
            }
            [(_, entry)] => {
                let path = shown_path.clone().unwrap_or_else(|| self.path.join(&entry.name));
                let kind = FileKind::of(&entry.name);
                let content = if let Some((_, controls)) = &self.preview_video {
                    div().size_full().child(controls.clone()).into_any_element()
                } else if entry.is_folder() {
                    svg()
                        .data(icons::FOLDER)
                        .size(px(big))
                        .text_color(accent)
                        .into_any_element()
                } else if kind == FileKind::Image && is_picture(&entry.name) {
                    self.picture_stage(path.clone(), cx).into_any_element()
                } else if let Some(text) = self.preview_text.clone() {
                    self.text_view(text, cx)
                } else if self.preview_archive.is_some() {
                    self.archive_view(path.clone(), cx)
                } else if self.preview_pdf.is_some() {
                    self.pdf_view(cx)
                } else {
                    file_icon(&entry.name, big, page, None)
                };
                let meta = entry.meta;
                panel.child(frame(content)).when(!only_content, |this| {
                    this.child(title(entry.name.to_string_lossy().into_owned()))
                        .child(detail("Kind", format::kind(entry)))
                        .when_some(meta.filter(|_| !entry.is_folder()), |this, meta| {
                            this.child(detail("Size", format::size(meta.size)))
                        })
                        .when_some(meta.and_then(|meta| meta.modified), |this, modified| {
                            this.child(detail("Modified", format::date(modified)))
                        })
                        .child(detail(
                            "Where",
                            path.parent().unwrap_or(&self.path).to_string_lossy().into_owned(),
                        ))
                })
            }
            many => {
                let size: u64 = many
                    .iter()
                    .filter(|(_, entry)| !entry.is_folder())
                    .filter_map(|(_, entry)| entry.meta.map(|meta| meta.size))
                    .sum();
                let folders = many.iter().filter(|(_, entry)| entry.is_folder()).count();
                panel
                    .child(frame(file_icon(std::ffi::OsStr::new(""), big, page, None)))
                    .child(title(format!("{} items", many.len())))
                    .when(!only_content, |this| {
                        this.when(folders > 0, |this| {
                            this.child(detail("Folders", folders.to_string()))
                        })
                        .child(detail("Size of the files", format::size(size)))
                    })
            }
        }
    }

    // --- Thumbnails ---

    /// The thumbnail of `path` for `pixels` on screen, if it's made; else it's asked for, and
    /// the file's icon shows meanwhile.
    fn thumb_for(&mut self, path: PathBuf, pixels: f32, cx: &mut Context<Self>) -> Option<PathBuf> {
        if let Some(known) = self.thumbs.get(&path) {
            return known.clone();
        }
        let size = wayplorer_thumbs::Size::for_pixels(pixels);
        // Kept already, and still matching: no need to wait.
        if let Some(kept) = wayplorer_thumbs::cached(&path, size) {
            self.thumbs.insert(path, Some(kept.clone()));
            return Some(kept);
        }
        self.thumbs.insert(path.clone(), None);
        if !wayplorer_thumbs::failed_before(&path) {
            self.thumb_queue.push_back((path, size));
            self.make_thumbs(cx);
        }
        None
    }

    /// Makes waiting thumbnails, a few at a time, off the window's thread.
    fn make_thumbs(&mut self, cx: &mut Context<Self>) {
        const AT_ONCE: usize = 4;
        while self.thumbs_making < AT_ONCE {
            let Some((path, size)) = self.thumb_queue.pop_front() else {
                return;
            };
            self.thumbs_making += 1;
            cx.spawn(async move |this, cx| {
                let source = path.clone();
                let made = cx
                    .background_executor()
                    .spawn(async move { wayplorer_thumbs::thumbnail(&source, size).ok() })
                    .await;
                this.update(cx, |this, cx| {
                    this.thumbs_making -= 1;
                    this.thumbs.insert(path, made);
                    this.make_thumbs(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    // --- Drawing: the items ---

    /// The Details view's column titles. Clicking one sorts by it; the thin lines between
    /// them are dragged to resize the columns.
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let first = self.sort_keys.first().copied();
        let (label, line, accent) = (theme.label, theme.separator, theme.accent);
        let widths = self.settings.columns;
        let resizing = self.resizing.map(|(what, ..)| what);
        let title = |id: &'static str, text: &'static str, field: Field, cx: &Context<Self>| {
            let arrow = match first {
                Some(key) if key.field == field => {
                    if key.descending {
                        " ↓"
                    } else {
                        " ↑"
                    }
                }
                _ => "",
            };
            div()
                .id(id)
                .min_w_0()
                .px_2()
                .truncate()
                .cursor_pointer()
                .hover_style(move |style| style.text_color(label))
                .child(format!("{text}{arrow}"))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by_column(field, cx)))
        };
        // A short rounded line on a column's left edge, wider and in the accent color while
        // it's hovered or dragged.
        let divider = |at: usize, cx: &Context<Self>| {
            let group: SharedString = format!("divider-{at}").into();
            let dragging = resizing == Some(Resize::Column(at));
            div()
                .id(("divider", at))
                .absolute()
                .left(px(-5.))
                .top_0()
                .bottom_0()
                .w(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_col_resize()
                .group(group.clone())
                .child(
                    div()
                        .w(px(if dragging { 2. } else { 1. }))
                        .h(px(14.))
                        .rounded_full()
                        .bg(if dragging { accent } else { line })
                        .group_hover_style(group, move |style| style.bg(accent).w(px(2.))),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.start_resize(Resize::Column(at), event, cx)
                    }),
                )
        };
        let column = |at: usize, id, text, field, cx: &Context<Self>| {
            div()
                .relative()
                .flex_shrink(1.)
                .min_w(px(MIN_COLUMN))
                .w(px(widths[at]))
                .h_full()
                .flex()
                .items_center()
                .when(at == 2, |this| this.justify_end())
                .child(title(id, text, field, cx))
                .child(divider(at, cx))
        };
        div()
            .flex()
            .items_center()
            .h(px(28.))
            .px_1()
            .border_b_1()
            .border_color(theme.separator)
            .text_size(px(12.))
            .text_color(theme.secondary_label)
            .child(
                div()
                    .flex_1()
                    .min_w(px(MIN_NAME))
                    .pl(px(26.))
                    .child(title("col-name", "Name", Field::Name, cx)),
            )
            .child(column(0, "col-date", "Date modified", Field::Modified, cx))
            .child(column(1, "col-type", "Type", Field::Type, cx))
            .child(column(2, "col-size", "Size", Field::Size, cx))
    }

    /// What's shown instead of items: listing, empty, not responding, or failed.
    fn empty(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.rows.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (message, spinner): (SharedString, bool) = match &self.load {
            Load::Listing => ("".into(), true),
            Load::NotResponding => (
                "This folder isn't responding. It may be a disconnected drive.".into(),
                true,
            ),
            Load::Ready if self.entries.is_empty() => ("This folder is empty.".into(), false),
            Load::Ready => ("Only hidden files are here. Ctrl+H shows them.".into(), false),
            Load::Failed(error) => (format!("Couldn't open this folder: {error}").into(), false),
        };
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(theme.secondary_label)
                .when(spinner, |this| this.child(Spinner::new("listing")))
                .child(message)
                .when(self.load == Load::NotResponding, |this| {
                    this.child(
                        Button::new("retry", "Try again").on_click(
                            cx.listener(|this, _, window, cx| this.refresh(window, cx)),
                        ),
                    )
                }),
        )
    }

    fn details(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (accent, on_accent, hover) = (theme.accent, theme.on_accent, theme.control_hover);
        let folder_color = theme.readable(theme.accent);
        let (secondary_color, label_color) = (theme.secondary_label, theme.label);
        let widths = self.settings.columns;
        let (row_height, icon_size, text_size) = row_size(self.view);
        let mut page = theme.label;
        page.alpha = 0.2;
        uniform_list(
            "rows",
            self.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|row| {
                        let at = *this.rows.get(row)?;
                        // With the setting on, pictures and videos show their thumbnails here too.
                        let thumb = if this.settings.thumbs_in_details {
                            let entry = &this.entries[at as usize];
                            (!entry.is_folder() && wayplorer_thumbs::can_thumbnail(&entry.name))
                                .then(|| this.path.join(&entry.name))
                        } else {
                            None
                        }
                        .and_then(|path| this.thumb_for(path, icon_size * 2., cx));
                        let entry = &this.entries[at as usize];
                        let folder = entry.is_folder();
                        let selected = this.selected.contains(&at);
                        let meta = entry.meta;
                        // The selected row is the accent color, with its text on it.
                        let (label, secondary, icon) = if selected {
                            (on_accent, on_accent, on_accent)
                        } else if folder {
                            (label_color, secondary_color, folder_color)
                        } else {
                            (label_color, secondary_color, secondary_color)
                        };
                        // A fixed column's cell: cut short with "…" when it's narrow.
                        let cell = |at: usize, text: String| {
                            div()
                                .flex_shrink(1.)
                                .w(px(widths[at]))
                                .min_w(px(MIN_COLUMN))
                                .px_2()
                                .truncate()
                                .when(at == 2, |this| this.text_right())
                                .text_color(secondary)
                                .child(text)
                        };
                        Some(
                            div()
                                .id(("row", at as usize))
                                .flex()
                                .items_center()
                                .w_full()
                                .overflow_hidden()
                                .h(px(row_height))
                                .text_size(px(text_size))
                                .rounded(px(6.))
                                .rounded_smoothing(1.)
                                .when(selected, |this| this.bg(accent))
// An instant hover on the files: a fade felt heavy here.
.when(!selected, |this| this.hover_style(move |style| style.bg(hover)))
                                
                                .when(entry.hidden, |this| this.opacity(0.6))
                                .on_click(cx.listener(
                                    move |this, event: &ClickEvent, window, cx| {
                                        this.clicked(at, event, window, cx)
                                    },
                                ))
.on_mouse_down(
    MouseButton::Right,
    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        window.focus(&this.focus, cx);
        this.open_menu(event.position, Some(at), MenuTarget::Files, cx);
    }),
)
.on_mouse_down(
    MouseButton::Middle,
    cx.listener(move |this, _, window, cx| {
        let entry = &this.entries[at as usize];
        if entry.is_folder() {
            let path = this.path.join(&entry.name);
            this.new_tab(path, false, window, cx);
        }
    }),
)
.map(|element| this.dnd_item(element, at, cx))
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w(px(MIN_NAME))
                                        .overflow_hidden()
                                        .pl_2()
                                        .child(if folder {
                                            svg()
                                                .data(icons::FOLDER)
                                                .flex_none()
                                                .size(px(icon_size))
                                                .text_color(icon)
                                                .into_any_element()
                                        } else if let Some(thumb) = thumb {
                                            img(thumb)
                                                .flex_none()
                                                .size(px(icon_size))
                                                .object_fit(ObjectFit::Contain)
                                                .rounded(px(3.))
                                                .into_any_element()
                                        } else {
                                            file_icon(
                                                &entry.name,
                                                icon_size,
                                                page,
                                                selected.then_some(on_accent),
                                            )
                                        })
                                        .child(
                                            match this
                                                .renaming
                                                .as_ref()
                                                .filter(|(renamed, ..)| *renamed == at)
                                            {
                                                Some((_, field, _)) => div()
                                                    .flex_1()
                                                    .child(field.clone())
                                                    .into_any_element(),
                                                None => div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(label)
                                                    .child(SharedString::from(
                                                        entry.name.to_string_lossy().into_owned(),
                                                    ))
                                                    .into_any_element(),
                                            },
                                        ),
                                )
                                .child(cell(
                                    0,
                                    meta.and_then(|meta| meta.modified)
                                        .map(format::date)
                                        .unwrap_or_default(),
                                ))
                                .child(cell(1, format::kind(entry)))
                                .child(cell(
                                    2,
                                    match meta {
                                        Some(meta) if !folder => format::size(meta.size),
                                        _ => String::new(),
                                    },
                                )),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .smooth_scroll()
        .size_full()
        .px_1()
        .py_1()
    }

    /// The Icons views: items in lines across, as many as fit; long names wrap under big icons.
    fn icons(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (accent, on_accent, hover) = (theme.accent, theme.on_accent, theme.control_hover);
        let folder_color = theme.readable(theme.accent);
        let (secondary_color, label_color) = (theme.secondary_label, theme.label);
        let per_line = self.per_line.max(1);
        let lines = self.rows.len().div_ceil(per_line);
        let size = cell(self.view);
        let item_width = self.cell_width;
        let preview = matches!(
            self.view,
            View::MediumIcons | View::LargeIcons | View::ExtraLargeIcons
        );
        let mut page = theme.label;
        page.alpha = 0.2;
        uniform_list(
            "lines",
            lines,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let pixels = size.icon * window.scale_factor();
                range
                    .map(|line| {
                        let first = line * per_line;
                        let last = (first + per_line).min(this.rows.len());
                        div()
                            .id(("line", line))
                            .flex()
                            .w_full()
                            .h(px(size.height + 4.))
                            .children((first..last).map(|row| {
                                let at = this.rows[row];
                                // From Medium icons up, pictures show their thumbnails.
                                let thumb = if preview {
                                    let entry = &this.entries[at as usize];
                                    (!entry.is_folder()
                                        && wayplorer_thumbs::can_thumbnail(&entry.name))
                                    .then(|| this.path.join(&entry.name))
                                } else {
                                    None
                                }
                                .and_then(|path| this.thumb_for(path, pixels, cx));
                                let entry = &this.entries[at as usize];
                                let folder = entry.is_folder();
                                // A video's thumbnail scrubs through it under the pointer.
                                let video = preview && !folder && FileKind::of(&entry.name) == FileKind::Video;
                                let thumb = this
                                    .scrub
                                    .filter(|(on, _)| *on == at)
                                    .and_then(|(_, frame)| {
                                        this.scrub_frames.get(&this.path.join(&entry.name))?.get(frame).cloned()
                                    })
                                    .or(thumb);
                                let selected = this.selected.contains(&at);
                                let (label, icon) = if selected {
                                    (on_accent, on_accent)
                                } else if folder {
                                    (label_color, folder_color)
                                } else {
                                    (label_color, secondary_color)
                                };
                                // Under the icon, a long name breaks before its extension.
                                let name = SharedString::from(if size.beside {
                                    entry.name.to_string_lossy().into_owned()
                                } else {
                                    crate::media::wrappable(&entry.name.to_string_lossy(), folder)
                                });
                                div()
                                    .id(("item", at as usize))
                                    .flex_none()
                                    .w(px(item_width - 4.))
                                    .h(px(size.height))
                                    .m(px(2.))
                                    .px_1p5()
                                    .rounded(px(8.))
                                    .rounded_smoothing(1.)
                                    .when(selected, |this| this.bg(accent))
// An instant hover on the files: a fade felt heavy here.
.when(!selected, |this| this.hover_style(move |style| style.bg(hover)))
                                    
                                    .when(entry.hidden, |this| this.opacity(0.6))
                                    .when(video, |element| this.scrubbing(element, at, cx))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, window, cx| {
                                            this.clicked(at, event, window, cx)
                                        },
                                    ))
.on_mouse_down(
    MouseButton::Right,
    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        window.focus(&this.focus, cx);
        this.open_menu(event.position, Some(at), MenuTarget::Files, cx);
    }),
)
.on_mouse_down(
    MouseButton::Middle,
    cx.listener(move |this, _, window, cx| {
        let entry = &this.entries[at as usize];
        if entry.is_folder() {
            let path = this.path.join(&entry.name);
            this.new_tab(path, false, window, cx);
        }
    }),
)
.map(|element| this.dnd_item(element, at, cx))
                                    .flex()
                                    .when(size.beside, |this| this.items_center().gap_2())
                                    .when(!size.beside, |this| {
                                        this.flex_col().items_center().gap_1().pt_1p5()
                                    })
                                    .child(
                                        // From Medium icons up, pictures show themselves.
                                        match thumb {
                                            Some(path) => img(path)
                                                .flex_none()
                                                .size(px(size.icon))
                                                .rounded(px(6.))
                                                .object_fit(ObjectFit::Contain)
                                                .into_any_element(),
                                            None if folder => svg()
                                                .data(icons::FOLDER)
                                                .flex_none()
                                                .size(px(size.icon))
                                                .text_color(icon)
                                                .into_any_element(),
                                            None => file_icon(
                                                &entry.name,
                                                size.icon,
                                                page,
                                                selected.then_some(on_accent),
                                            ),
                                        },
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_color(label)
                                            .when(size.beside, |this| this.truncate())
                                            .when(!size.beside, |this| {
                                                this.w_full()
                                                    .text_center()
                                                    .text_size(px(12.))
                                                    .line_clamp(2)
                                            })
                                            .child(name),
                                    )
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .smooth_scroll()
        .size_full()
        .px_1()
        .py_1()
    }

    /// The scroll bar: hidden until the pointer is over the items, then it fades in. It stays
    /// while the pointer is on the bar itself, and while its thumb is dragged.
    fn scroll_bar(&self, below_header: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        // The results' own scroll while they show, else the folder's.
        let handle = if self.showing_results() {
            self.results_scroll.0.borrow().base_handle.clone()
        } else {
            self.scroll.0.borrow().base_handle.clone()
        };
        div()
            .absolute()
            .top(px(if below_header { 32. } else { 4. }))
            .bottom(px(if self.side_max > 0.5 { 14. } else { 4. }))
            .right(px(2.))
            .opacity(if self.over_items { 1. } else { 0. })
            .transitions(|transitions| {
                transitions.opacity(Duration::from_millis(220).with_easing(ease_in_out))
            })
            .child(
                scrollbar("files-bar", &handle)
                    .colors(theme.scroll_thumb, theme.scroll_thumb_active),
            )
    }

    /// The sideways scroll bar, along the bottom: fades in like the other one, and its thumb
    /// can be dragged.
    fn side_bar(&self, needs: f32, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let track = (width - 16.).max(1.);
        let thumb = (track * width / needs.max(1.)).clamp(24_f32.min(track), track);
        let at = (track - thumb) * self.side_offset / self.side_max.max(1.);
        let held = self.side_drag.is_some();
        let bright = theme.scroll_thumb_active;
        div()
            .absolute()
            .left(px(4.))
            .right(px(12.))
            .bottom(px(3.))
            .h(px(8.))
            .opacity(if self.over_items || held { 1. } else { 0. })
            .transitions(|transitions| {
                transitions.opacity(Duration::from_millis(220).with_easing(ease_in_out))
            })
            .child(
                div()
                    .id("side-thumb")
                    .absolute()
                    .top_0()
                    .left(px(at))
                    .w(px(thumb))
                    .h_full()
                    .rounded_full()
                    .bg(if held {
                        theme.scroll_thumb_active
                    } else {
                        theme.scroll_thumb
                    })
                    // Brighter under the pointer, as the vertical one is.
                    .hover_style(move |style| style.bg(bright))
                    .transitions(|transitions| {
                        transitions.bg(Duration::from_millis(150).with_easing(ease_in_out))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.side_drag = Some((f32::from(event.position.x), this.side_offset));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
    }

    /// Watches the pointer over the items, whatever is on top of them: Ctrl + wheel changes
    /// their size (taken before the list scrolls), and being over them shows the scroll bar.
    fn pointer_watcher(&self, sideways: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        let area = self.files_area.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let (.., old_width, _) = area.get();
                area.set((
                    f32::from(bounds.origin.x),
                    f32::from(bounds.origin.y),
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                ));
                // How far the files go sideways is worked out from this width while drawing:
                // when it changes (the first frame, a resize, the preview opening), draw again.
                if (old_width - f32::from(bounds.size.width)).abs() > 0.5 {
                    window.refresh();
                }
                let watched = this.clone();
                let sideways_watch = this.clone();
                // Shift + wheel, or a sideways swipe, moves the files sideways. The plain
                // wheel stays with the list, up and down.
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, _, cx| {
                    if !sideways
                        || phase != DispatchPhase::Capture
                        || event.modifiers.control
                        || !bounds.contains(&event.position)
                    {
                        return;
                    }
                    let delta = event.delta.pixel_delta(px(20.));
                    let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                    let by = if event.modifiers.shift {
                        if dx != 0. { dx } else { dy }
                    } else if dx.abs() > dy.abs() {
                        dx
                    } else {
                        return;
                    };
                    sideways_watch
                        .update(cx, |this, cx| {
                            this.side_offset = (this.side_offset - by).clamp(0., this.side_max);
                            cx.notify();
                        })
                        .ok();
                    cx.stop_propagation();
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let inside = bounds.contains(&event.position);
                    watched
                        .update(cx, |this, cx| {
                            // A thumb being dragged keeps the bar, even outside.
                            let over = inside || (this.over_items && event.pressed_button.is_some());
                            if this.over_items != over {
                                this.over_items = over;
                                cx.notify();
                            }
                        })
                        .ok();
                });
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && event.modifiers.control
                        && bounds.contains(&event.position)
                    {
                        let up = event.delta.pixel_delta(px(20.)).y > px(0.);
                        this.update(cx, |this, cx| {
                            this.zoom_items(if up { 1 } else { -1 }, cx)
                        })
                        .ok();
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let hidden = self.order.len() - self.rows.len();
        let mut text = match self.rows.len() {
            1 => "1 item".to_string(),
            n => format!("{n} items"),
        };
        if hidden > 0 {
            text.push_str(&format!(" ({hidden} hidden)"));
        }
        if !self.selected.is_empty() {
            text.push_str(&format!("  ·  {} selected", self.selected.len()));
            if let Some(size) = self.selected_size().filter(|size| *size > 0) {
                text.push_str(&format!(" ({})", format::size(size)));
            }
        }
        // The selected picture's or video's size: 3440 × 1440, 1080p60 · AV1.
        let media = self
            .previewing()
            .and_then(|(path, _)| self.media_info.get(&path).cloned().flatten());
        let zoom = self.settings.zoom;
        let running = self.running_view(cx);
        let indexing = self.indexing_status();
        div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(26.))
            .px_3()
            .border_t_1()
            .border_color(theme.separator)
            .text_size(px(12.))
            .text_color(theme.secondary_label)
            .child(text)
            .when(
                matches!(self.load, Load::Listing) && !self.rows.is_empty(),
                |this| this.child(Spinner::new("still-listing").size(ButtonSize::Mini)),
            )
            .child(div().flex_1())
            .children(running)
            .children(indexing)
            .children(media)
            .when((zoom - 1.).abs() > 0.01, |this| {
                this.child(format!("{:.0}%", zoom * 100.))
            })
            .child(self.view.label())
    }
}

/// A scroll bar shown while the pointer is over its area: waykit's.
fn hover_bar(group: &'static str, handle: &ScrollHandle, cx: &Context<Explorer>) -> impl IntoElement + use<> {
    waykit::components::hover_scrollbar(group, handle, cx)
}

/// A sort chip being dragged: its place, and what it says.
#[derive(Clone)]
struct ChipDrag(usize, &'static str);

/// What a drag shows: its label in a chip held at the pointer, which is where the engine
/// draws a drag's view, wherever the item was taken hold of.
struct DragChip {
    label: SharedString,
    grabbed_at: waykit::Point<waykit::Pixels>,
}

fn drag_chip(
    label: SharedString,
    grabbed_at: waykit::Point<waykit::Pixels>,
    cx: &mut App,
) -> Entity<DragChip> {
    cx.new(|_| DragChip { label, grabbed_at })
}

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // A point at the pointer, and the chip centered on it with the pointer's tip just inside
        // its bottom edge, as if holding it: readable, and what's under it stays in sight.
        let chip = div()
            .absolute()
            .left(px(-200.))
            .w(px(400.))
            .bottom(px(-4.))
            .flex()
            .justify_center()
            .child(
                div()
                    .px_2p5()
                    .py_1()
                    .rounded(px(10.))
                    .rounded_smoothing(1.)
                    .bg(theme.accent)
                    .text_color(theme.on_accent)
                    .text_size(px(12.))
                    .shadow_md()
                    .truncate()
                    .max_w(px(360.))
                    .child(self.label.clone()),
            );
        // The engine holds a drag's view at the pointer.
        let _ = self.grabbed_at;
        div().child(div().relative().size_0().child(chip))
    }
}

impl Focusable for Explorer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        waykit::theme_window(window, cx);
        // A new folder is renamed as soon as it's listed.
        if let Some(name) = self.pending_rename.clone()
            && let Some(at) = self
                .rows
                .iter()
                .copied()
                .find(|&at| self.entries[at as usize].name == name)
        {
            self.pending_rename = None;
            self.start_rename(at, window, cx);
        }
        self.update_preview_video(cx);
        self.read_media_info(cx);
        self.step_zoom(window);
        self.time_message(cx);
        self.viewport_height = f32::from(window.viewport_size().height);
        let preview_shown = self.preview_shown();
        // Results always fit the width: they never scroll sideways.
        let sideways = self.settings.fit == Fit::ScrollSideways && !self.showing_results();

        // How many items fit across a line of an Icons view, beside the sidebar and preview.
        let preview_room = if preview_shown {
            self.preview_width() + EDGE
        } else {
            0.
        };
        let beside =
            f32::from(window.viewport_size().width) - self.settings.sidebar_width - EDGE - 18. - preview_room;
        // Scrolling sideways, the files are laid out as if the preview weren't there, and go on
        // under it: opening the preview never squeezes or rewraps them.
        let lay_out_in = if sideways { beside + preview_room } else { beside };
        let item = cell(self.view).width;
        let per_line_before = self.per_line;
        self.per_line = ((lay_out_in / item).floor() as usize).max(1);
        // The grid rewrapped (the preview opened or closed, the window changed): the selected
        // item is scrolled to the middle, so it's never lost from sight.
        if self.per_line != per_line_before
            && !self.view.is_details()
            && let Some(row) = self.cursor.and_then(|at| self.row_of(at))
        {
            self.scroll.scroll_to_item(row / self.per_line, ScrollStrategy::Center);
        }
        // Squeezed, the items share out the whole width; otherwise they keep theirs.
        self.cell_width = if sideways {
            item
        } else {
            (beside / self.per_line as f32).min(item * 1.6).max(item.min(beside))
        };
        // The width the files need before they scroll sideways.
        let needs = if self.view.is_details() {
            let columns = MIN_NAME + self.settings.columns.iter().sum::<f32>() + 40.;
            if sideways { columns.max(lay_out_in) } else { columns }
        } else if sideways {
            self.per_line as f32 * item + 12.
        } else {
            item + 12.
        };

        // How far the files can go sideways, from the area's width last drawn.
        let (.., area_width, _) = self.files_area.get();
        // Not before the area has been measured, on the first frame.
        self.side_max = if sideways && area_width > 0. {
            (needs - area_width).max(0.)
        } else {
            0.
        };
        self.side_offset = self.side_offset.clamp(0., self.side_max);
        let side_offset = self.side_offset;
        let side_bar = (self.side_max > 0.5).then(|| self.side_bar(needs, area_width, cx));

        let results = self.showing_results();
        let items = match self.empty(cx) {
            _ if results => self.results_view(cx).into_any_element(),
            Some(empty) => empty.into_any_element(),
            None if self.view.is_details() => self.details(cx).into_any_element(),
            None => self.icons(cx).into_any_element(),
        };
        let dragging = self.resizing.is_some()
            || self.panning.is_some()
            || self.side_drag.is_some()
            || self.band.is_some();
        let details = self.view.is_details() && !self.rows.is_empty() && !results;
        let header = details.then(|| self.header(cx));
        let preview = preview_shown.then(|| {
            div()
                .flex()
                .h_full()
                .child(self.preview_edge(cx))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .h_full()
                        .group("preview-bar")
                        .child(self.preview_panel(cx))
                        .child(hover_bar("preview-bar", &self.preview_scroll, cx)),
                )
        });
        let theme = cx.theme();
        let (window_color, content, label) = (theme.window, theme.content, theme.label);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(window_color)
            .text_color(label)
            .text_size(px(13.))
            // The system's fonts: SF Pro, with Noto Sans Arabic for Arabic.
            .font(fonts::ui())
            .when(self.resizing.is_some(), |this| this.cursor_col_resize())
            .when(self.panning.is_some(), |this| this.cursor_grabbing())
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| this.back(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| this.forward(window, cx)),
            )
            .when(dragging, |this| {
                this.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    // The button let go outside the window, where its release never reaches
                    // us: the drag ends as the pointer comes back without it.
                    if event.pressed_button != Some(MouseButton::Left) {
                        if this.resizing.take().is_some() {
                            this.settings.save();
                        }
                        this.panning = None;
                        this.side_drag = None;
                        this.band = None;
                        cx.notify();
                        return;
                    }
                    if this.band.is_some() {
                        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                        this.band_move(x, y, cx);
                    } else if let Some((from, start)) = this.side_drag {
                        let (.., width, _) = this.files_area.get();
                        let track = (width - 16.).max(1.);
                        let moved = f32::from(event.position.x) - from;
                        this.side_offset = (start + moved * (this.side_max + width) / track)
                            .clamp(0., this.side_max);
                        cx.notify();
                    } else if let Some((from, (x, y))) = this.panning {
                        let moved = (
                            f32::from(event.position.x) - from.0,
                            f32::from(event.position.y) - from.1,
                        );
                        this.preview_offset = this.clamp_offset((x + moved.0, y + moved.1));
                        cx.notify();
                    } else {
                        this.on_resize_move(event, cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.resizing.take().is_some() {
                            this.settings.save();
                        }
                        this.panning = None;
                        this.side_drag = None;
                        // A box let go outside the list ends here; inside, its click ends it.
                        if this.band.as_ref().is_some_and(|band| !band.moved) {
                            this.band = None;
                        }
                        cx.notify();
                    }),
                )
            })
            .child(self.toolbar(cx))
            .children(self.tab_bar(cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .h_full()
                            .group("sidebar-bar")
                            .child(self.sidebar(cx))
                            .child(hover_bar("sidebar-bar", &self.sidebar_scroll, cx)),
                    )
                    .child(self.sidebar_edge(cx))
                    .child(
                        div()
                            .id("files")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .bg(content)
                            .relative()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .when(sideways, |this| {
                                        this.min_w(px(needs))
                                            .relative()
                                            .left(px(-side_offset))
                                    })
                                    .children(header)
                                    .child(
                                        div()
                                            .id("items")
                                            .map(|element| {
                                                self.drop_target(element, self.path.clone(), false, false, cx)
                                            })
                                            .track_focus(&self.focus)
                                            // A click on empty space lets go of the selection.
                                            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                                                let keys = event.modifiers();
                                                // The end of a box dragged out isn't a click.
                                                if this.band.take().is_some_and(|band| band.moved) {
                                                    cx.notify();
                                                    return;
                                                }
                                                if !keys.control && !keys.shift && !this.selected.is_empty() {
                                                    this.selected.clear();
                                                    this.cursor = None;
                                                    this.anchor = None;
                                                    cx.notify();
                                                }
                                            }))
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(
                                                    |this, event: &MouseDownEvent, window, cx| {
                                                        window.focus(&this.focus, cx);
                                                        this.open_menu(
                                                            event.position,
                                                            None,
                                                            MenuTarget::Files,
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            )
                                            // On empty space, a press starts a box to select with.
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                                    this.band_down(event, cx)
                                                }),
                                            )
                                            .relative()
                                            .flex_1()
                                            .min_h_0()
                                            .child(items)
                                            .children(self.band_view(cx))
                                            .child({
                                                let area = self.items_area.clone();
                                                canvas(
                                                    |_, _, _| (),
                                                    move |bounds, (), _, _| {
                                                        area.set((
                                                            f32::from(bounds.origin.x),
                                                            f32::from(bounds.origin.y),
                                                            f32::from(bounds.size.width),
                                                            f32::from(bounds.size.height),
                                                        ));
                                                    },
                                                )
                                                .absolute()
                                                .inset_0()
                                            }),
                                    ),
                            )
                            .child(self.scroll_bar(details, cx))
                            .children(side_bar)
                            .child(self.pointer_watcher(sideways, cx)),
                    )
                    .children(preview),
            )
            .children(self.picker_bar(cx))
            .child(self.status_bar(cx))
            .children(self.toast(cx))
            .children(self.menu_view(cx))
            .children(self.asking_view(cx))
            .children(self.dialog_view(cx))
    }
}

/// A PDF's pages being drawn for the preview.
struct PdfPreview {
    pages: Vec<wayplorer_thumbs::pdf::PdfPage>,
    count: Option<usize>,
    failed: Option<SharedString>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

/// Whether a file is a PDF, by its extension.
fn is_pdf(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().to_lowercase().ends_with(".pdf")
}

/// Whether a file is a picture the image loader can show, by its extension.
fn is_picture(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "ico"]
        .iter()
        .any(|extension| {
            name.strip_suffix(extension)
                .is_some_and(|stem| stem.ends_with('.'))
        })
}

/// `color` with no opacity: where a fade to or from it starts, so only the opacity changes on
/// the way and it never passes through black, as a fade from "no color" would.
fn clear(mut color: waykit::Rgba) -> waykit::Rgba {
    color.alpha = 0.;
    color
}

/// A file being dragged out of an archive: taken out of it when the drag leaves the window.
#[derive(Clone)]
struct ArchiveDrag {
    archive: PathBuf,
    name: String,
    label: SharedString,
}


/// The start of a text file, up to 64 KB, or `None` if it looks binary (it has NUL bytes).
fn read_text_start(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut start = Vec::with_capacity(64 * 1024);
    std::fs::File::open(path)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut start)
        .ok()?;
    if start.contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(&start).into_owned())
}
