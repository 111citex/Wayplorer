# Wayplorer

A fast file explorer and file picker for Wayland, built with [waykit](https://github.com/waycollection/waykit),
in Rust. It looks and feels like a Mac, works like Windows Explorer, and replaces Nautilus or
Thunar as both your file manager and the file picker every app opens (through the desktop
portal), on Hyprland and other Wayland desktops.

> **Status:** in active development. It's used daily by its author, but expect rough edges.
> Bug reports are welcome.

---

## Contents

- [Features](#features)
- [Install](#install)
- [Making it your file manager and file picker](#making-it-your-file-manager-and-file-picker)
- [Keys](#keys)
- [Searching](#searching)
- [Settings](#settings)
- [Building from source](#building-from-source)
- [How it's built](#how-its-built)
- [Licenses](#licenses)

---

## Features

### Browsing
- **Views:** Details (three sizes), and Small, Medium, Large and Extra Large icons. Each folder
  can keep its own view and sort.
- **Ctrl + wheel** changes the icon size, smoothly; **Ctrl + = / − / 0** zooms the whole window.
- **Sorting by several keys at once**, as chips you can reorder and flip: name (natural order,
  so `2` comes before `10`), size, date, type, folders first.
- **Tabs**, back and forward, up, a path bar you can click or type into (`~`, `$VARS`, relative
  paths), and hidden files on **Ctrl + H**.
- **Sidebar:** Quick access (your user folders and the Trash), pinned folders, your last three
  folders, and every drive with its free space.
- **Fast:** folders are listed on threads, names first, so a folder of 100,000 files shows at
  once, and a drive that doesn't answer never freezes the window. Only the rows on screen are
  drawn.
- **Live:** what other apps do in the open folder shows straight away, without the view
  flashing.
- **Selection:** click, Shift and Ctrl clicks, a box dragged from empty space (rubber band),
  and type-to-jump: type a name and it's selected, any case; type the same letter again to go
  through every name starting with it.

### Preview
- A panel beside the files (always, on selection, or never) showing:
  - pictures, which you can zoom to the pointer and pan;
  - **videos, playing in place**, decoded by the GPU and drawn without copying the frames;
  - **PDF pages**, drawn in pure Rust;
  - text, which you can select;
  - **what's inside archives** (ZIP, 7z, TAR in all its compressions, RAR), as a tree you can
    drag files out of.
- Thumbnails shared with other apps through the freedesktop cache; move the pointer across a
  video's thumbnail to scrub through it.

### Files
- **Cut, copy and paste** through the system clipboard, so it works with other file managers;
  duplicate; drag and drop between folders, tabs, the sidebar and the path bar, and to and
  from other apps (pictures, links and text dropped in become files).
- Copies run in the background with progress and a stop button, and a stopped copy never
  leaves half a file. Names that clash ask to keep both, replace or skip.
- **Undo and redo** (Ctrl + Z, Ctrl + Y) for renames, moves, copies, new folders and the Trash.
- **The Trash**, shared with other apps: put things back, delete them for good (Shift + Delete
  asks first), empty it.
- **Rename** in place (F2) with the name before its extensions selected, or in a dialog in the
  icon views.
- **New folder, new text file, and new files from your Templates folder.**
- **Compress** to ZIP, 7z or TAR.GZ, with presets, compression levels and AES-256 passwords;
  **extract** into a new folder or straight here.
- **Open With** any app, and make it the default.
- **Properties** in a window of their own: a file's, a folder's (what it holds, counted live),
  or a drive's.
- **Open a terminal here** (F4).

### Drives
- Mounts, unmounts and ejects drives through UDisks2; drives that aren't mounted show in the
  sidebar, a click away.
- **Formats USB drives** (exFAT, FAT32, NTFS, ext4), asking twice. Internal drives can never be
  formatted from Wayplorer, whatever they report.
- Drives can be hidden from the sidebar, and shown again from settings.

### Search
- Filters the folder as you type, searches every folder inside it to the end ("Deep
  recursive"), or, with indexing on, every file in your home folder, kept up to date as files
  change. See [Searching](#searching).

### The file picker
- Every app that asks the desktop portal for a file gets Wayplorer: opening one or many files,
  folders, saving, with the app's file types to choose from, search, preview and everything
  else above. It opens as the asking app's dialog, over its window.

---

## Install

### Arch Linux (AUR)

```sh
yay -S wayplorer-git    # or paru, or your AUR helper
```

Or by hand:

```sh
git clone https://aur.archlinux.org/wayplorer-git.git
cd wayplorer-git
makepkg -si
```

This installs everything Wayplorer uses: UDisks2 and the tools to format drives, the desktop
portal, ffmpegthumbnailer, unrar, and Noto fonts for Arabic and other scripts. Hardware video
decoding uses `libva` (AMD, Intel) or `nvidia-utils` (NVIDIA) if they're installed.

### Other distributions

Build it from source (below), then install the files in `data/` as the
[PKGBUILD](packaging/arch/PKGBUILD) does.

---

## Making it your file manager and file picker

Open **Settings** (the cog, top right):

- **Make Wayplorer the default file manager** opens folders in Wayplorer, and makes other apps'
  "Show in folder" use it.
- **Use Wayplorer as the file picker** makes it the Open and Save dialog of every app that asks
  the desktop portal (browsers, Electron and Flatpak apps, GTK and Qt apps set to use it). It
  adds `org.freedesktop.impl.portal.FileChooser=wayplorer` to your
  `~/.config/xdg-desktop-portal/hyprland-portals.conf`, keeping the rest, and restarts the
  portal.

### Hyprland

The picker and Properties windows have their own app ids, `wayplorer-picker` and
`wayplorer-properties`, to float them:

```lua
hl.window_rule({
    match = { class = "^(wayplorer-picker)$" },
    float = true,
    center = true,
    size = { 1280, 720 },
})
hl.window_rule({
    match = { class = "^(wayplorer-properties)$" },
    float = true,
    center = true,
})
```

Or, in `hyprland.conf`:

```ini
windowrule = float, class:^(wayplorer-picker)$
windowrule = center, class:^(wayplorer-picker)$
windowrule = size 1280 720, class:^(wayplorer-picker)$
windowrule = float, class:^(wayplorer-properties)$
windowrule = center, class:^(wayplorer-properties)$
```

---

## Keys

| Keys | What they do |
|---|---|
| Enter, double click | Open |
| Backspace, Alt + Up | Up a folder |
| Alt + Left / Right | Back / forward |
| Ctrl + L, Alt + D | Type a path |
| Ctrl + F | Search |
| Ctrl + T / W / Tab | New tab / close tab / next tab |
| Ctrl + C / X / V | Copy / cut / paste |
| Ctrl + D | Duplicate |
| Ctrl + Z / Y | Undo / redo |
| Ctrl + A | Select all |
| Ctrl + Shift + N | New folder |
| F2 | Rename |
| F4, Ctrl + Alt + T | Open a terminal here |
| F5 | Refresh |
| Delete | Move to the Trash (delete for good, after asking, inside it) |
| Shift + Delete | Delete for good, after asking |
| Alt + Enter | Properties |
| Ctrl + H | Show or hide hidden files |
| Alt + P | Show or hide the preview |
| Ctrl + wheel | Icon size |
| Ctrl + = / − / 0 | Zoom the window |
| Letters | Jump to the name starting with them |
| Escape | Clear the search; leave the path you're typing; close a menu |
| Middle click a folder | Open it in a new tab |

---

## Searching

Type in the search box (**Ctrl + F**). Beside the words, filters narrow what's found:

| Filter | Example | Finds |
|---|---|---|
| `content:` | `content:fn main` | Files with that text inside, any case. What's typed after it belongs to it. |
| `size:` | `size:>10MB`, `size:<1GB` | By size, in 1024s. Only `>` and `<`: no two files are the same size to the byte. |
| `modified:` | `modified:today`, `week`, `month`, `year`, `>2026-01-01`, `<7d` | By when they changed. `h`, `d`, `w`, `mo`, `y` count back from now. |
| `type:` | `type:image`, `type:video,audio` | `folder`, `file`, `image`, `video`, `audio`, `document`, `archive`, `code`, `text`. |
| `ext:` | `ext:rs`, `ext:png,jpg` | By extension. |

The **filter button** beside the search box sets these with a click.

- **Deep recursive** (on by default) searches every folder inside the one shown, to the end,
  on every core, as `fd` does.
- **`content:`** looks inside files with ripgrep's own engine, run inside the app; on a folder
  of 55,000 files it's faster than running `rg` itself. Matches are marked, with the line
  they're on.
- **With indexing on** (settings), and Deep recursive off, names are found across your whole
  home folder from an index: 73,000 entries are indexed in under 100 ms and searched in under a
  millisecond, and it follows renames and new files as they happen.

Right-click a result to open it, or show it in its folder.

---

## Settings

The cog, top right:

- Show hidden files; open with a single click; each folder keeping its own view.
- The preview: always, on selection or never; showing details or the content only; in file
  pickers or not.
- When the files don't fit: squeeze them, or scroll sideways.
- Thumbnails in the Details views too.
- Search all your files (keeps an index).
- Drives you've hidden, to show again.
- Making Wayplorer the default file manager and the file picker.

Settings are kept in `~/.config/wayplorer/settings.toml`.

### Colors

Wayplorer is black. To change that, make `~/.config/waykit/theme.toml`:

```toml
theme = "gtk"        # or "qt", "black", "gray", "white"
accent = "#5fe3d6"   # optional
```

Wayemail, Wayplorer, Wayview and Waydrop all use it, and open windows change with it. What else can
be in it is in [waykit's README](https://github.com/waycollection/waykit#colors).

---

## Building from source

You need Rust (stable), `clang` and `mold`. Wayplorer builds against waykit, which Cargo
expects beside it:

```sh
git clone https://github.com/waycollection/waykit.git
git clone https://github.com/waycollection/Wayplorer.git
cd Wayplorer
cargo build --release
./target/release/wayplorer
```

`.cargo/config.toml` builds for your own CPU (`target-cpu=native`) and links with `mold`. The
release profile uses fat LTO and one codegen unit, so it takes a while; debug builds optimize
the dependencies (waykit included), so they're smooth too.

`cargo test --workspace` runs the tests.

---

## How it's built

| Crate | What it does |
|---|---|
| `wayplorer` (`crates/app`) | The window, the views, the picker, D-Bus, archives, drives |
| `wayplorer-fs` | Listing folders on threads, sorting, file operations, the Trash, watching folders |
| `wayplorer-thumbs` | Thumbnails (pictures in Rust; the system's thumbnailers for the rest), PDF pages, video frames |
| `wayplorer-mime` | File types from shared-mime-info, desktop entries, default apps, app icons |
| `wayplorer-index` | The search index, and keeping it up to date |
| `wayplorer-search` | Search filters, and searching names and contents with ripgrep's crates |

Libraries, picked for speed and for being Rust:

- **waykit**: the UI, on its own engine.
- **hayro**: PDF pages.
- **ripgrep's crates** (`ignore`, `grep-searcher`): searching.
- **zip**, **sevenz-rust2**, **tar**, **flate2**: archives.
- **zbus**: D-Bus (the portal, FileManager1, UDisks2).
- **inotify**: watching folders.
- **image**: thumbnails.

---

## Licenses

Wayplorer is under the [Mozilla Public License 2.0](LICENSE), as is
[waykit](https://github.com/waycollection/waykit), the UI toolkit it's built with. waykit's engine,
a modified [gpui-ce](https://github.com/gpui-ce/gpui-ce), is under the Apache License 2.0. See
[NOTICE](NOTICE).
