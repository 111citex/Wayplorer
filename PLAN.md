# Wayplorer: plan

A file explorer **and** file picker for Wayland (Hyprland first), built on waykit. It replaces
Thunar or Nautilus: it's the app that opens folders, the one browsers use for "Show in folder",
and the window apps get when they ask "pick a file".

Items marked *(check)* are unverified and need testing before they're relied on. Items marked
*(suggested)* are open for a decision.

---

## 1. Goals

| Goal | What it means in practice |
|---|---|
| Feels like Windows File Explorer to use | Tabs, address bar you can type in, navigation pane, Details / List / Icons views, preview pane, status bar, search box, right-click menus, the same keyboard shortcuts |
| Looks like waykit | Apple HIG look: G2 corners, glass, the theme's colors. Explorer's *features*, not its looks |
| Fast | 180 fps on a 180 Hz monitor (about 5.6 ms a frame), while scrolling 100,000 files, resizing and typing in search |
| Never freezes | No disk or network call ever runs on the UI thread. A dead network mount shows a spinner, never a hung window |
| Thumbnails | Pictures, videos, PDFs and more, shared with other apps through the freedesktop thumbnail cache |
| Fast search | An optional background index, kept up to date as files change. Off means no daemon at all |
| Video inside it | Play videos in the preview pane, with waykit's video controls |
| Drag and drop | Inside the app, and in and out of other apps |
| Open terminal here | One click or a shortcut, in the folder you're looking at |
| File picker | The system's "Open" / "Save" dialog for every app that uses portals, with file type filters |

Not goals for v1: X11, Windows/macOS, cloud drives, a desktop with icons, being a full archive tool.

---

## 2. How it fits together

One binary, `wayplorer`, run in one of three modes:

```
wayplorer                    the explorer window (or a new tab in the running one)
wayplorer --portal           the file picker backend: a D-Bus service, started by D-Bus on demand
wayplorer --indexer          the background indexer (only when indexing is on)
```

```
                 ┌──────────────────────────────────────────────┐
 apps ──portal──▶│ xdg-desktop-portal  ──▶  wayplorer --portal   │──▶ picker window
                 └──────────────────────────────────────────────┘
 browsers ──"Show in folder" (org.freedesktop.FileManager1)──▶ wayplorer
 xdg-open folder ──(inode/directory → wayplorer.desktop)──▶ wayplorer

 wayplorer ◀──── index (memory-mapped file) ◀──── wayplorer --indexer ◀── inotify
```

The picker and the explorer share the same views, columns, search, thumbnails and sidebar. The
picker is the explorer with a bottom bar ("File name", file type filter, Open/Save, Cancel)
and without the things that don't belong in a dialog (tabs, file operations queue).

### Crates *(suggested)*

```
wayplorer/
  crates/
    fs/          listing, stat, watching, file operations, trash, mounts
    index/       the index format, the crawler, search
    thumbs/      thumbnail cache (freedesktop spec), generators
    mime/        file types (shared-mime-info), icons (icon theme spec), "open with" (.desktop files)
    portal/      the FileChooser backend (D-Bus)
    app/         the UI: windows, tabs, views, panes, settings
```

Keeping the UI out of `fs`, `index`, `thumbs` and `mime` lets each be tested without a window.

### Libraries: the fastest, written in Rust first

The rule: **pure Rust first, chosen by measured speed, not by popularity.** A C or C++
library only where nothing in Rust can do the job, kept behind a feature and run in a separate
process when it parses untrusted files. Every pick below gets benchmarked against its runner-up
on our own test files before it's locked in (results go in `PERF.md`). Licenses must fit
MPL-2.0 (MIT, Apache-2.0, Zlib, BSD, MPL are fine; GPL and AGPL are not).

| Job | Pick (pure Rust unless said) | Runner-up to benchmark against | Notes |
|---|---|---|---|
| UI | waykit | | |
| D-Bus (portal, FileManager1, UDisks2) | `zbus` | | |
| Watching files | `inotify` crate, directly | `notify` | Direct, to control watch limits and batching |
| Walking folders in parallel | `jwalk` | own walker on `rayon` + `rustix` `getdents` | |
| `stat`, copies, renames | `rustix` (`statx`, `copy_file_range`, `renameat2`) | | |
| JPEG thumbnails | `zune-jpeg` | `jpeg-decoder` | Decode at reduced size where it can *(check zune's DCT scaling)* |
| PNG | `zune-png` | `png` | `png` got much faster lately *(check both)* |
| WebP | `image-webp` | | |
| GIF | `gif` | | First frame for thumbnails |
| AVIF | `rav1d` (Rust port of dav1d, already used by alhazen) | | Shares alhazen's decoder |
| HEIC / HEIF | `libheif-rs` (C, `libheif`) | | No Rust decoder exists *(check)*; separate process, optional |
| Camera RAW (CR2, NEF, ARW, DNG…) | the JPEG preview embedded in the file, read with `nom-exif` | `rawler` *(check license)* | The embedded preview is far faster than decoding RAW |
| EXIF (orientation, dates, camera) | `nom-exif` | `kamadak-exif` | Rotates thumbnails the right way |
| SVG | `resvg` | | |
| Scaling pictures | `fast_image_resize` (SIMD) | `image`'s resize | Many times faster *(check on our files)* |
| Thumbnail PNGs for the cache | `png` with fast compression settings | `zune-png` | Cache writes must be cheap |
| **PDF thumbnails and preview** | **`hayro`** (pure Rust PDF renderer) | `pdfium-render` (C++, PDFium) as a fallback for PDFs `hayro` can't draw | `hayro` is young *(check: speed and coverage on 50 real PDFs)* |
| Video thumbnails, preview, playback | alhazen (ours) | | Zero-copy where the GPU allows |
| Audio covers and tags | `lofty` | | |
| Fonts (preview "Aa" thumbnails) | `skrifa` + the engine's text | | |
| Text and code preview, highlighting | `syntect` with `fancy-regex` (no C) | `tree-sitter` (C grammars) | Only the visible part is highlighted |
| Markdown preview | `pulldown-cmark` | | |
| Office files (docx, xlsx, odt) | the `.thumbnailer` the system has, if any | | No Rust renderer; later, maybe text-only preview |
| File type by content | own `shared-mime-info` parser + `infer` for magic bytes | `tree_magic_mini` | |
| Icons by type | own icon theme lookup (cached) | `freedesktop-icons` | |
| `.desktop` files, Open with | `freedesktop-desktop-entry` | | |
| Search ranking (fuzzy) | `nucleo` (Helix's matcher, MPL-2.0) | `frizbee`, `fuzzy-matcher` | |
| Index | own format, `memmap2`, `memchr`/`memmem` | `fst` | See section 5 |
| Archives: zip / tar / gzip / zstd / 7z | `zip`, `tar`, `flate2` on `zlib-rs`, `zstd` (C) or `ruzstd` (Rust, decode only), `sevenz-rust2` | | RAR: `unrar` (C, unfree license): only if the system's `unrar` is installed, as a process |
| Checksums | `blake3`, `sha2`, `md-5` | | MD5 is also the thumbnail cache's naming |
| Portal tests | `ashpd` | | Client side, tests only |

---|---|
| UI | waykit (and its engine) |
| D-Bus (portal, FileManager1, UDisks2) | `zbus` |
| Watching files | `inotify` (direct, not `notify`, to control the limits) |
| Walking folders fast in parallel | `jwalk` or our own on `rayon` |
| Pictures | `image`, plus `resvg` for SVG |
| Video thumbnails and playback | alhazen (already in waykit) |
| PDF thumbnails | `pdfium-render` (needs the PDFium library) or calling `pdftoppm` *(decide)* |
| File types | own parser of `/usr/share/mime` (small, and keeps us in control) |
| Icon theme lookup | `freedesktop-icons` or our own |
| `.desktop` files | `freedesktop-desktop-entry` |
| Fast copies | `rustix` (`copy_file_range`, `statx`, `renameat2`) |

---

## 3. The window

### Layout (Explorer's, in waykit's style)

```
┌──────────────────────────────────────────────────────────────────────────┐
│ ◀ ▶ ▲ ⟳   [ Home › Projects › waykit          ]   [ 🔍 Search waykit   ] │  toolbar
│ [ Tab 1 ][ Tab 2 ][ + ]                                                   │  tabs
├────────────┬───────────────────────────────────────────┬─────────────────┤
│ ★ Pinned   │ Name            Date modified  Type  Size │                 │
│   Home     │ 📁 src          18 Dec 14:02   Folder      │   preview pane  │
│   Desktop  │ 📁 examples     18 Dec 13:55   Folder      │  (picture, video│
│   Downloads│ 📄 README.md    19 Dec 09:10   Markdown 8K │   text, PDF,    │
│ 💾 Drives  │ ...                                        │   details)      │
│ 🌐 Network │                                            │                 │
├────────────┴───────────────────────────────────────────┴─────────────────┤
│ 128 items · 3 selected (2.4 MB)                         ☰ ▦ ▤  (views)   │  status bar
└──────────────────────────────────────────────────────────────────────────┘
```

- **Toolbar:** back, forward, up, refresh; **address bar** that shows the path as clickable
  pieces (a waykit path bar) and turns into a text field on click or Ctrl+L, with completion
  as you type; **search box** for the current folder (and below it, with the index on).
- **Tabs:** Ctrl+T, Ctrl+W, Ctrl+Tab, middle-click a folder to open it in a new tab, drag a tab
  out to make a new window. Tabs come back after a restart *(suggested, toggle)*.
- **Navigation pane:** Pinned (Quick access), Home folders, Drives (UDisks2), Network, Trash.
  Drag a folder in to pin it. A drive shows its free space and an eject button.
- **Views:** Details (columns), List, Icons in small / medium / large / extra large, Tiles.
  Ctrl + mouse wheel moves through icon sizes, like Explorer. Each folder can remember its own
  view, sort and column widths *(suggested: per folder, with a "use for all folders" button)*.
- **Preview pane:** Alt+P. Pictures, videos (playing, with controls), audio, text and code
  (with highlighting *(suggested, later)*), PDF first page, and a details list for the rest.
- **Details pane** *(suggested)*: Alt+Shift+P, like Explorer's: size, dates, permissions,
  owner, picture size, video length, and so on.
- **Status bar:** item count, what's selected and its size, view buttons.

### Clicking (decided)

- **Single click selects, and shows it in the preview pane** (when the pane is open): a
  picture, a playing video, a PDF page, text. Moving the selection with the arrow keys
  previews as it goes, with a short delay so fast scrolling doesn't start a hundred decoders.
- **Double click (or Enter) opens:** folders go in, files open in their default app.
- **Space:** a large quick-look preview over the window, like macOS (Space or Esc closes it,
  arrows move to the next file).
- Middle click: open in a new tab. Right click: the menu.
- A setting allows single click to open, for those who want it.

### Sorting (from the original idea notes)

Sort by several keys at once with draggable **sort chips**, each with its own direction. Keys
that tie go first (folders first › type › size › name), since names are unique in a folder
and anything after name never applies. Clicking a column header in Details sets it as the
first key, like Explorer. Natural order for names ("file2" before "file10"), and a toggle for
case.

### Selection and keyboard (Explorer's, so muscle memory works)

| Keys | Does |
|---|---|
| Arrows, Home, End, Page Up/Down | Move |
| Shift + those | Select a range |
| Ctrl + those, Ctrl + Space | Move without selecting, toggle one |
| Typing letters | Jump to the first name starting with them |
| Enter | Open |
| Backspace / Alt+Up | Up a folder |
| Alt+Left / Alt+Right, mouse back/forward buttons | Back / forward |
| F2 | Rename (the name without its extension is selected first) |
| Delete / Shift+Delete | To the Trash / delete for good (asks first) |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy, cut, paste files |
| Ctrl+Z / Ctrl+Y | Undo / redo the last file operation |
| Ctrl+Shift+N | New folder |
| Ctrl+A | Select all |
| Ctrl+F, Ctrl+E | Search |
| Ctrl+L, Alt+D | Address bar |
| Ctrl+H | Show hidden files |
| Alt+Enter | Properties |
| F4 or Ctrl+Alt+T *(decide)* | Open terminal here |

Rubber-band selection with the mouse in every view, which scrolls the view near the edges.

### Right-click menu

Open, Open with › (apps for that file type, then "Choose another app"), Open in new tab, Open
terminal here, Cut, Copy, Paste, Copy path, Rename, Move to Trash, Compress / Extract
*(later)*, Pin to sidebar, Properties. On empty space: View ›, Sort by ›, New › (Folder, Text
file, from `~/Templates`), Paste, Open terminal here, Properties.

---

## 4. Listing folders fast

The UI never waits for the disk.

1. **List on a thread pool.** `getdents` through `read_dir`, then `statx` for each entry in
   parallel (`statx` with only the fields shown: type, size, times, mode). Entries arrive in
   batches; the view shows what's there and fills in the rest.
2. **First paint fast.** Names first, so a 100,000-file folder shows names within a frame or
   two; sizes, dates and icons fill in after. Sort runs once everything is in, on the thread
   pool, and the view keeps the selection and the scroll position across it.
3. **Virtual lists.** Only visible rows are built (waykit's list keeps rows while scrolling).
   Target: scrolling a 100,000-file folder at 180 fps.
4. **Cache.** Folders seen lately stay in memory, so Back is instant; a watch tells us when
   they change.
5. **Dead mounts.** Every listing has a timeout and can be cancelled. A mount that doesn't
   answer shows "Not responding", with retry, instead of a frozen window. Network mounts are
   never stat'ed on the UI thread, not even for the sidebar.
6. **Watching the open folder.** inotify on the folders on screen: new, removed and renamed
   files show up live, batched so a folder getting thousands of new files doesn't redraw
   thousands of times.

Tests: listing `/usr/lib` (thousands of files) and a generated folder of 100,000 files; time to
first row and time to sorted; a fake mount that never answers must not block a frame.

---

## 5. Fast indexing and search

Indexing is **optional, with a toggle** (from the original idea notes). Off means no indexer runs at all, and search
walks the current folder live instead.

### The index

- **What:** every file and folder under chosen roots (default: Home; never `/proc`, `/sys`,
  network mounts unless asked). Excludes: caches, `node_modules`, `target`, `.git` contents
  *(suggested defaults, editable)*.
- **Format:** one memory-mapped file in `~/.cache/wayplorer/index/`. Rows of (parent id,
  name, size, modified time, kind), names in one string table. The explorer opens it read-only
  and searches it without copying it into memory.
- **Search:** a trigram index over names for substring search, so "wayk" finds every name with
  "wayk" in it at once, ranked by: exact name, starts with, word starts, in the name, in the
  path. Results come in while typing, in under 10 ms for a million files *(target, check)*.
  Filters in the search box: `ext:mp4`, `size:>1G`, `modified:today`, `kind:video`,
  `folder:`. *(Content search, inside files: later, separate, off by default.)*

### Keeping it up to date

- **First crawl:** in parallel, at low priority (`nice`, `ioprio` idle), pausing while on
  battery *(suggested)*. A million files should take well under a minute on an SSD *(check)*.
- **Changes:** inotify on every indexed folder. One watch per folder, so a big home folder
  needs many watches: the limit is `fs.inotify.max_user_watches` *(check the default on Arch;
  recent systemd raises it)*. When the limit is hit, say so in settings and fall back to a
  re-scan of the folders that couldn't be watched, every few minutes.
- **fanotify** reports changes for a whole filesystem with far fewer watches, but needs root
  for that mode *(check unprivileged fanotify on current kernels)*. Not for v1.
- **After a reboot:** compare folder modified times with the index and re-scan only folders
  that changed, instead of crawling everything again.
- **The indexer process:** started by the explorer (or a systemd user unit when "keep the index
  up to date while Wayplorer is closed" is on). It writes a new index file and swaps it in, so
  the explorer never reads a half-written one.

---

## 6. Thumbnails

Follow the **freedesktop thumbnail spec**, so thumbnails are shared with other file managers
and apps, and theirs with us:

- Cache: `~/.cache/thumbnails/{normal,large,x-large,xx-large}/` (128, 256, 512, 1024 px),
  named by the MD5 of the file's URI, PNG, with `Thumb::URI` and `Thumb::MTime` in the PNG's
  text chunks. A thumbnail whose MTime doesn't match the file is stale and made again.
- Failures go in `~/.cache/thumbnails/fail/wayplorer/`, so a broken file isn't retried on
  every visit.
- Files in `~/.cache` or the Trash aren't thumbnailed.

### Generators, in order

1. **Our own, in-process, on a thread pool:**
   - pictures: `zune-jpeg`, `zune-png`, `image-webp`, `gif`, AVIF through `rav1d`, SVG
     through `resvg`, camera RAW through its embedded preview, HEIC through `libheif` in a
     separate process *(optional)*; scaled with `fast_image_resize`, rotated by EXIF
     (section 2's table)
   - videos: alhazen, a frame about 10% in (skipping black intros), with a small play badge
     and the length
   - audio: the embedded cover art (`lofty`)
   - PDF: the first page with `hayro`, PDFium as the fallback for files it can't draw
   - fonts: "Aa" in the font itself
2. **External thumbnailers** for everything else: the `.thumbnailer` files in
   `/usr/share/thumbnailers/` (fonts, office files, and whatever the user installed), run as
   separate processes with a timeout.

### Scheduling

Thumbnails for visible items first, then the next screen in the scroll direction, then the
rest of the folder. Leaving a folder cancels its pending ones. Decoded thumbnails stay in an
in-memory cache (by size budget) and go to the GPU once, through the engine's image atlas.

Tests: a folder of 5,000 photos scrolls at full frame rate while thumbnails stream in; a
corrupt file doesn't stall the queue; thumbnails made by Nautilus are picked up.

---

## 7. Video playback inside it

- **Preview pane:** selecting a video plays it there (muted by default, *suggested*) with
  waykit's compact video controls. Space plays and pauses while the list has focus.
- **Hover scrubbing** *(suggested)*: in Icons view, moving the pointer across a video thumbnail
  shows frames across its length (alhazen previews, already in waykit).
- **Full window:** Enter or double click opens the video in waykit's cinema look inside
  Wayplorer, or in the user's default player *(setting)*.
- Zero-copy GPU drawing where the decoder supports it (already in waykit).
- Only one video plays at a time; leaving the folder stops it and frees the decoder.

---

## 8. File operations

All copies, moves, deletes and extracts go through one **operations queue**, on its own
threads:

- **Progress** in a small panel (and a toast when done): speed, time left, pause, cancel.
- **Conflicts:** a sheet like Explorer's: Replace, Skip, Keep both (adds " (2)"), Compare
  (sizes and dates, with thumbnails), and "Do this for all".
- **Fast paths:** a move on the same filesystem is a `rename`; a copy uses `copy_file_range`
  (which can reflink on Btrfs and XFS: instant copies). Times and permissions are kept.
- **Safety:** copies go to a temporary name and are renamed into place when complete, so a
  cancelled copy never leaves half a file under the real name.
- **Undo / redo** (Ctrl+Z / Ctrl+Y) for rename, move, copy (undo = to the Trash), new folder,
  and move to Trash.
- **Trash:** the freedesktop Trash spec (`~/.local/share/Trash/{files,info}`, and
  `.Trash-$UID` on other drives), so it's the same Trash as other apps. Restore puts files
  back where they were.
- **Clipboard:** Ctrl+C on files offers `text/uri-list` (and `x-special/gnome-copied-files`,
  which Nautilus and Thunar read for copy vs. cut *(check)*), so copy here, paste there works
  between file managers.
- **Permissions:** a file we can't write gets a clear message. Admin actions *(later)* through
  `pkexec` / polkit, never by running the app as root.

Tests: copying 10,000 small files and one 20 GB file; cancelling halfway leaves no partial
file; undo after a move puts everything back; Trash entries are readable by `gio trash --list`.

---

## 9. Drag and drop

### Dropping into Wayplorer (from other apps, or from itself)

**Where you can drop, and what happens:**

| Drop on | Does |
|---|---|
| Empty space in a folder's view | Into that folder |
| A folder in the view | Into that folder (it highlights while hovered) |
| A file in the view | Nothing, unless it's an app or a script *(later: "open with")* or an archive *(later: add to it)* |
| A tab | Into that tab's folder; hovering a second switches to the tab |
| A piece of the address bar | Into that parent folder |
| A sidebar entry (pinned folder, drive) | Into it |
| The sidebar's empty space, a folder | Pins it (doesn't move it) |
| Trash in the sidebar | To the Trash |
| A drive in the sidebar | Copy onto that drive |
| The picker window | Picks the dropped file (the file is "chosen", not copied) |

**Spring-loaded folders:** hovering a drag over a folder, tab or sidebar entry for about a
second opens it, so you can drag deep into a tree. Dragging near the top or bottom edge
scrolls the view.

**Copy or move:** from the same drive, move; from another drive, copy (Explorer's rule). Hold
Ctrl to copy, Shift to move, Ctrl+Shift for a link *(suggested)*. The pointer shows a badge
(+, arrow, link) and a count. Other apps are told which one happened, so a "move" from another
file manager removes their copy only when we finished.

**What can be dropped in:**

| What's dragged | Becomes |
|---|---|
| Files and folders (`text/uri-list`) | Copied or moved in, through the operations queue (progress, conflicts, undo) |
| A picture from a browser (`image/png`, `image/jpeg`…) | A new picture file, named from the page or "Image 2026-12-19 …" |
| A link from a browser (`text/x-moz-url`, `text/uri-list` with `https://`) | A `.desktop` link file *(or downloads the file, a setting)* |
| Selected text (`text/plain`) | A new text file, "Dropped text.txt" |
| Remote files from apps that only offer `XdndDirectSave` / downloads | Not on Wayland *(check)* |

**What the engine needs first (waykit work, found by reading it):**

- It receives only `text/uri-list` drops today, and accepts every drop as a **copy**. To do the
  table above, it needs: offering the drop's MIME types to the app, reading any of them, and
  agreeing copy / move / ask with the other app (`wl_data_offer.set_actions` with the
  preferred action following Ctrl / Shift).
- waykit's planned `accept_dragging(IN / OUT / BOTH)` on elements, with hover targets inside
  a view (folder rows), not just the whole window.

### Dragging out of Wayplorer

- Files go out as `text/uri-list` (the engine already starts Wayland drags), plus
  `x-special/gnome-copied-files` for file managers that read it *(check)*.
- A drag picture: the thumbnail, or a small stack with a count for several files.
- Dropped into a browser's upload box, a chat app or an editor: they get the files. Dropped
  into another file manager: it copies or moves, and Wayplorer refreshes if files left.
- A tab dragged out of the tab bar makes a new window; dropped on another window's tab bar, it
  joins it.

Risk *(check first, from the original idea notes)*: drags in and out under Hyprland: test with Firefox,
Chromium, Discord / Vesktop, Thunar / Nautilus and a GTK app before building on it (a spike
early in milestone 2).

---

## 10. Open terminal here (and other integrations)

### Terminal

1. If `xdg-terminal-exec` is installed, run it with the folder as the working directory: the
   freedesktop way to run "the user's terminal".
2. Else `$TERMINAL`.
3. Else the first of `ghostty`, `kitty`, `foot`, `alacritty`, `wezterm`, `konsole`,
   `gnome-terminal` that exists.

Always start it with its working directory set to the folder (every terminal starts its
shell there), plus the terminal's own flag where it has one. The terminal command can be set
in settings. Available from the right-click menu, the toolbar *(toggle)*, and a shortcut.

### Becoming the system's file manager (instead of Thunar or Nautilus)

- **`wayplorer.desktop`** with `MimeType=inode/directory;`, and a settings button that runs
  the equivalent of `xdg-mime default wayplorer.desktop inode/directory`. Then `xdg-open
  ~/Downloads`, and every app that opens folders, open Wayplorer.
- **`org.freedesktop.FileManager1`** on the session bus, with `ShowFolders`, `ShowItems`
  (open the folder with the file selected: browsers' "Show in folder") and
  `ShowItemProperties`. D-Bus starts Wayplorer for it through a `.service` file.
- **One instance:** a second `wayplorer` call opens a new tab or window in the running one,
  over D-Bus, so windows open instantly.

### Open with

From the `.desktop` files in `XDG_DATA_DIRS` and `~/.local/share/applications`, matched by
MIME type, with defaults from `mimeapps.list`. "Choose another app" lists everything, with
"always use this" writing `mimeapps.list`.

### Drives and network

- **Drives:** UDisks2 over D-Bus: list, mount (with LUKS unlock), unmount, eject, free space.
- **Network** *(later)*: SMB / SFTP through the user's existing FUSE mounts first (`sshfs`,
  `gvfs` FUSE paths if present); our own protocol support only if needed.

---

## 11. The file picker (xdg-desktop-portal backend)

This is how Wayplorer becomes the "Open" / "Save" dialog of other apps.

### How portals pick a backend

Apps call `org.freedesktop.portal.FileChooser` on `xdg-desktop-portal`, which forwards the
call to a backend implementing `org.freedesktop.impl.portal.FileChooser`. Which backend is
chosen comes from `portals.conf` files:

- `~/.config/xdg-desktop-portal/hyprland-portals.conf` (for the Hyprland session), or
  `portals.conf` for every session.
- On this PC now: `org.freedesktop.impl.portal.FileChooser=hyprland`, but
  xdg-desktop-portal-hyprland doesn't implement FileChooser (its `.portal` file lists only
  Screenshot, ScreenCast, GlobalShortcuts and InputCapture), so that line points at nothing.

### What we install

- `/usr/share/xdg-desktop-portal/portals/wayplorer.portal`:
  ```
  [portal]
  DBusName=org.freedesktop.impl.portal.desktop.wayplorer
  Interfaces=org.freedesktop.impl.portal.FileChooser;
  ```
- A D-Bus service file, so D-Bus starts `wayplorer --portal` on the first request.
- The user (or our settings button) sets, in `hyprland-portals.conf`:
  ```
  [preferred]
  default=hyprland;gtk
  org.freedesktop.impl.portal.FileChooser=wayplorer
  ```
  then restarts `xdg-desktop-portal`. Settings shows whether it's active, and can undo it.

### The interface (as in xdg-desktop-portal 1.22's `impl` XML)

Three methods, each with `handle` (an object path to export a `Request` on, so the app can
cancel), `app_id`, `parent_window`, `title` and an `options` dict; each returns a response
code (0 done, 1 cancelled, 2 other) and a `results` dict.

| Method | Options we handle | Returns |
|---|---|---|
| `OpenFile` | `accept_label`, `modal`, `multiple`, `directory` (pick folders), `filters` (named lists of globs / MIME types), `current_filter`, `choices` (extra combo boxes and checkboxes the app adds), `current_folder` | `uris` (`file://` only), `choices`, `current_filter`, `writable` |
| `SaveFile` | the above plus `current_name` (suggested file name), `current_file` (saving over an existing file) | `uris`, `choices`, `current_filter` |
| `SaveFiles` | `files` (several names to save into one chosen folder) | `uris` |

### The picker window

- Same views, sidebar, search, thumbnails and preview as the explorer, so it's fast and
  familiar. Opens in the last folder used by that `app_id` *(suggested)*, else `current_folder`.
- Bottom bar: file name field (Save, with the name selected without its extension), the
  app's **filters** as a pop-up button ("Images (*.png, *.jpg)"), the app's **choices** as
  pop-up buttons and checkboxes, then Cancel and the `accept_label` button.
- Filters hide non-matching files (folders always show). Typing a path or `~/...` in the name
  field goes there.
- Save asks before replacing a file, and adds the filter's extension when the name has none
  *(suggested)*.
- Double click or Enter opens; in `multiple` mode, selection then Open.
- **Being a proper dialog of the app:** `parent_window` is `wayland:<handle>` from
  xdg-foreign. Importing it (`zxdg_importer_v2`) and setting the app's window as our parent
  keeps the picker on top of it and centered on it. Hyprland support for xdg-foreign v2 and
  `xdg-dialog-v1` (modal hint) *(check)*; without it, the picker opens as a normal floating
  window, with a Hyprland window rule as the fallback (`windowrulev2 = float, class:wayplorer-picker`).
- Opens fast: the portal process stays alive for a while after a request *(suggested: 5
  minutes)*, so the next dialog appears instantly.

### Which apps will use it

Any app using the portal: Flatpak apps, GTK 4 apps, Qt apps with the portal platform theme,
Electron apps, and browsers when told to *(check each)*:

- Firefox: `widget.use-xdg-desktop-portal.file-picker = 1` in `about:config`
- Chromium / Chrome: uses the portal when the GTK version is new enough, or with
  `--xdg-portal-required-version=4` *(check the current flag)*
- GTK 3 apps outside Flatpak: `GTK_USE_PORTAL=1` *(check: newer GTK reads it differently)*

Settings has a "Test the picker" button that opens one through the portal, so the user can
check the setup works.

Tests: a small test client using `ashpd` (the client-side portal crate) calls OpenFile and
SaveFile with filters, choices, `multiple` and `directory`, and checks the results, run against
`wayplorer --portal` on a private session bus.

---

## 12. Settings

Everything is a toggle (from the original idea notes). Grouped like this *(suggested)*:

- **General:** open new windows in (Home / last folder), restore tabs, single or double click
  to open, show hidden files, show file extensions, confirm before deleting.
- **Views:** default view, icon sizes, folder-specific views, sort defaults, date format.
- **Preview:** preview pane on by default, play videos muted, hover scrubbing.
- **Search and indexing:** indexing on/off, folders indexed and excluded, keep the index up to
  date while closed, rebuild.
- **Thumbnails:** on/off, max file size, network folders yes/no, clear the cache.
- **Integrations:** default file manager (on/off), default file picker (on/off), terminal
  command, "Open with" defaults.
- **Theme:** follows waykit (system colors or a custom theme).

Stored in `~/.config/wayplorer/settings.toml`, watched, so editing the file applies live.

---

## 13. Everything else a full explorer needs

The sections above are the big pieces. This is the rest, so nothing a power user expects is
missing. Each line has the milestone it lands in (section 16).

**Navigating**
- Dual pane / split view, side by side, F3 to toggle *(M9)*
- Breadcrumb pieces have a drop-down of sibling folders, like Explorer's › arrows *(M2)*
- Back / forward with a history list on right click; touchpad swipe back and forward
  *(M2, swipe: check Hyprland gestures)*
- Recent files (`recently-used.xbel`, shared with GTK apps) and Recent folders *(M2)*
- GTK bookmarks (`~/.config/gtk-3.0/bookmarks`) read and kept in step with pins *(M2)*
- Go to: type a path anywhere in the address bar, with `~`, environment variables and tab
  completion *(M1)*
- Open a folder as admin *(later, through polkit)*

**Viewing**
- Group by (type, date: "Today, Yesterday, Earlier this week", size, kind), collapsible *(M2)*
- Choose and reorder columns; extra columns: dimensions, length, bitrate, camera, permissions,
  owner, Git status *(M9)*
- Filter box for the current folder, live, separate from search (Ctrl+Shift+F) *(M2)*
- Folder sizes computed in the background on demand, cached *(M9)*
- Disk usage view of a folder, as a treemap or sorted bars *(later)*
- Git badges (modified, new, ignored) in repositories, read with `gix` *(later)*
- Hidden files: dot files and names listed in a folder's `.hidden` file *(M1)*
- Checkboxes on items for touch and mouse-only multi-select *(setting, M2)*

**Files**
- Batch rename: find and replace, numbering, case, with a live preview of the new names *(M9)*
- Properties window: general, permissions (owner, group, mode, recursive apply), checksums,
  "open with" default, media details *(M9)*
- Symlinks: shown with a badge, "show original", making links, broken links marked *(M3)*
- Compare two files or folders *(later)*
- Compress and extract: zip, tar.*, 7z; open archives like folders (read-only) *(M9)*
- Send to: email, Bluetooth, KDE Connect / phone *(later)*
- Templates in `~/Templates` for New › *(M3)*
- Duplicate (Ctrl+D) *(M3)*

**Devices and places**
- Drives: mount, unlock LUKS, eject, safely remove, format *(later)* (UDisks2) *(M2)*
- Phones over MTP *(later, check Rust options)*
- Network: SMB and SFTP through the user's FUSE mounts first; "Connect to server" *(later)*
- Free space bars for drives in the sidebar *(M2)*

**Text and languages**
- Names that aren't valid UTF-8 shown with replacement marks but still opened, renamed and
  copied by their real bytes (Linux allows any bytes) *(M1, important)*
- Right-to-left names (Arabic, Hebrew) and mixed names drawn right (waykit's text) *(M1)*
- Very long names and paths, names with newlines *(M1, tests)*
- The app translated *(later)*; dates and sizes in the user's locale *(M1)*

**Access and comfort**
- Fully usable with the keyboard alone; focus always visible *(every milestone)*
- Screen readers: rows say name, type, size and selected state (waykit's screen reader
  support) *(M2)*
- Zoom with Ctrl +/−/0 (waykit) *(M1)*
- Command palette (Ctrl+Shift+P) for every action *(M9)*
- Multiple windows on several monitors, each remembering its size *(M2)*
- Session restore: windows, tabs and folders after a restart or crash *(M2)*

**Robustness**
- A file operation interrupted by a crash or power loss: the queue is journaled and offers to
  finish or clean up on the next start *(M3)*
- Running out of space halfway through a copy: stop, explain, keep what's done *(M3)*
- Files changing while being copied *(M3, tests)*
- Read-only drives, permission errors, files vanishing mid-listing: clear messages, no crash
  *(every milestone)*

### What this plan still doesn't cover

- A desktop with icons, cloud drives (Google Drive, OneDrive), a built-in file sync. Out of
  scope.
- Tags / colored labels on files (extended attributes): useful, but nothing else on Linux
  reads them the same way *(decide)*.
- Content search inside files: later, separate, off by default.
- Plugins / custom actions (like Thunar's custom actions): *(decide; likely "run this command
  on the selection" entries in settings)*.

## 14. Build settings for speed

Release builds are what's measured and shipped (`PERF.md` numbers always come from them).

```toml
[profile.release]
opt-level = 3
lto = "fat"            # inlining across crates, waykit and the engine included
codegen-units = 1      # slower to build, faster to run
debug = false
strip = true
incremental = false

# Release speed with symbols, for perf and the waykit inspector.
[profile.profiling]
inherits = "release"
debug = "line-tables-only"
strip = false

# Fast to build while working, but the heavy decoders still optimized.
[profile.dev.package."*"]
opt-level = 2
```

- **CPU features:** local builds use `-C target-cpu=native` (in `.cargo/config.toml`, not in
  `Cargo.toml`, so it never leaks into shared builds). Packages built for others target
  `x86-64-v3` (AVX2, any CPU from about 2015 on) *(decide: v2 for older PCs?)*.
- **Linker:** `mold` (already installed), through `clang`, for fast links.
- **`panic = "abort"`:** smaller and a little faster, but only if nothing relies on catching
  panics (thumbnail decoders might) *(check before turning it on)*.
- **Allocator:** benchmark the system allocator against `mimalloc` on listing, thumbnailing
  and search; keep whichever wins clearly *(check)*.
- **PGO** (profile-guided optimization) with `cargo-pgo`, trained on browsing a big folder,
  scrolling thumbnails and searching: typically 10 to 20% faster *(later, check)*.
- Every setting is kept only if a benchmark in `PERF.md` shows it helps.

## 15. Performance budget

| Thing | Target |
|---|---|
| Window open (from D-Bus, warm) | under 100 ms to first frame |
| Picker open (portal, warm) | under 150 ms |
| Folder of 1,000 files | first rows in one frame, all sorted in under 50 ms |
| Folder of 100,000 files | first rows in under 100 ms, scroll at 180 fps |
| Search with the index on | results while typing, under 10 ms for a million files *(check)* |
| Memory, idle, one window | under 100 MB *(check what's realistic with the GPU atlas)* |
| A dead network mount | never a missed frame |

waykit's performance inspector (Ctrl+Shift+I) is on in development builds; each milestone
records its numbers in `PERF.md`, always from release builds.

---

## 16. Milestones

Each one ends usable, and "done when" is how it's checked.

1. **Browse.** One window, Details view, listing on threads, open files with the default app,
   back/forward/up, address bar, hidden files, sorting with chips.
   *Done when:* `/usr/lib` and a 100,000-file folder scroll at full frame rate; a dead mount
   doesn't freeze anything.
2. **Explorer basics.** Tabs, navigation pane with pinned folders and drives (UDisks2), List
   and Icons views, selection with mouse and keyboard, right-click menus, status bar, F2
   rename, open terminal here.
3. **File operations.** The operations queue, copy / move / Trash / delete, conflicts, undo,
   clipboard between file managers, new folder and templates.
   *Done when:* the operations tests in section 8 pass.
4. **Thumbnails and preview.** Freedesktop cache, our generators, external thumbnailers,
   preview pane with pictures, text, PDF and **video playback**, hover scrubbing.
5. **Drag and drop.** First the engine work (receiving any MIME type, copy / move agreed with
   the other app, drop targets inside views), then: drops on folders, tabs, address bar,
   sidebar and Trash, spring-loaded folders, pictures / links / text dropped in, drags out.
   *Done when:* files go both ways with Firefox, Chromium, Discord, Nautilus / Thunar and a
   GTK app under Hyprland, Shift-drag from Nautilus moves, and a picture dragged from Firefox
   becomes a file.
6. **Default file manager.** `.desktop` file, `inode/directory`, `org.freedesktop.FileManager1`,
   single instance. *Done when:* "Show in folder" in Firefox and Chromium opens Wayplorer with
   the file selected.
7. **File picker.** The portal backend, picker window, filters and choices, xdg-foreign
   parenting, settings to switch it on. *Done when:* the `ashpd` tests pass and Firefox, a GTK 4
   app, a Qt app and a Flatpak app all show Wayplorer as their Open and Save dialog.
8. **Index and search.** The indexer, the index format, live updates, search filters, the
   toggle. *Done when:* a million-file test tree is searchable while typing and a rename shows
   in results within a second.
9. **Polish.** Properties window, Open with chooser, per-folder views, settings window,
   compress/extract *(maybe)*, network locations *(maybe)*.

Order note: milestones 6 and 7 can come right after 4 if the picker matters more than
search; the picker only needs milestones 1, 2 and 4.

---

## 17. Risks

| Risk | What we do |
|---|---|
| Drag out to other apps on Hyprland misbehaves | Test first (milestone 5's check, early as a spike) |
| Apps that don't use the portal for their picker | Document the switches per app; nothing more can be done from our side |
| xdg-foreign / dialog parenting not in Hyprland | Fall back to floating windows with a window rule |
| inotify watch limit on big home folders | Show it, fall back to periodic re-scans, offer to raise the limit (with instructions) |
| Thumbnailing untrusted files (crafted images, PDFs) | External thumbnailers in separate processes with timeouts; our decoders on threads that can't take the app down *(check: separate process for all decoding?)* |
| Network mounts hanging syscalls | Everything off the UI thread with timeouts; network mounts not indexed or thumbnailed by default |
| Video decoders differ per GPU | alhazen's fallbacks; zero-copy only where it works |

---

## 18. Decisions to make

- [ ] Explorer-like layout with Apple-style looks (this plan), or a closer copy of Explorer's
      look?
- [x] Double click opens; single click selects and previews in the preview pane (decided
      2026-12-19)
- [x] Libraries: pure Rust first, picked by benchmark; PDF with `hayro`, PDFium only as a
      fallback (decided 2026-12-19)
- [ ] Terminal shortcut: F4, Ctrl+Alt+T, or none by default
- [ ] Picker remembers the last folder per app, or always starts where the app asks
- [ ] Content search (inside files): later, or never
- [ ] Network locations: rely on existing FUSE mounts, or build SMB/SFTP in
