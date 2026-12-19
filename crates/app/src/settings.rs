//! What Wayplorer remembers: settings, the sidebar's width, and each folder's view and sort.
//! Kept in `~/.config/wayplorer/settings.toml`, written whenever something changes.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use wayplorer_fs::{Field, SortKey};

/// How a folder's items are laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    /// Rows with columns.
    #[default]
    Details,
    /// Rows with columns, a size up.
    DetailsLarge,
    /// Rows with columns, two sizes up.
    DetailsExtraLarge,
    /// Small icons beside names, in columns across.
    SmallIcons,
    MediumIcons,
    LargeIcons,
    ExtraLargeIcons,
}

impl View {
    /// Every view, as the View menu lists them.
    pub const ALL: [View; 7] = [
        View::Details,
        View::DetailsLarge,
        View::DetailsExtraLarge,
        View::SmallIcons,
        View::MediumIcons,
        View::LargeIcons,
        View::ExtraLargeIcons,
    ];

    pub fn label(self) -> &'static str {
        match self {
            View::Details => "Details",
            View::DetailsLarge => "Details, large",
            View::DetailsExtraLarge => "Details, extra large",
            View::SmallIcons => "Small icons",
            View::MediumIcons => "Medium icons",
            View::LargeIcons => "Large icons",
            View::ExtraLargeIcons => "Extra large icons",
        }
    }

    /// The sizes Ctrl + wheel goes through: the list grows twice before it becomes a grid.
    /// Small icons are only in the menu.
    const ZOOM: [View; 6] = [
        View::Details,
        View::DetailsLarge,
        View::DetailsExtraLarge,
        View::MediumIcons,
        View::LargeIcons,
        View::ExtraLargeIcons,
    ];

    /// One size up or down, staying within the ends.
    pub fn step(self, by: i32) -> View {
        let at = match self {
            // Between the biggest list and the first grid.
            View::SmallIcons => {
                if by > 0 {
                    2
                } else {
                    3
                }
            }
            view => View::ZOOM.iter().position(|zoom| *zoom == view).unwrap_or(0),
        } as i32;
        View::ZOOM[(at + by).clamp(0, View::ZOOM.len() as i32 - 1) as usize]
    }

    /// Whether it's rows with columns.
    pub fn is_details(self) -> bool {
        matches!(
            self,
            View::Details | View::DetailsLarge | View::DetailsExtraLarge
        )
    }
}

/// What the preview panel holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreviewStyle {
    /// Pictures, videos and files whose content can be shown fill the panel; everything else
    /// (archives included, with what's inside them) gets its details too.
    #[default]
    Automatic,
    /// The content, with its name, kind, size and dates under it.
    WithDetails,
    /// Only the content, filling the panel.
    ContentOnly,
}

impl PreviewStyle {
    pub const ALL: [PreviewStyle; 3] = [
        PreviewStyle::Automatic,
        PreviewStyle::WithDetails,
        PreviewStyle::ContentOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PreviewStyle::Automatic => "Automatic",
            PreviewStyle::WithDetails => "Details",
            PreviewStyle::ContentOnly => "Content",
        }
    }
}

/// What the files do when there isn't room for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    /// Columns shrink, and icons share out the width there is.
    #[default]
    Squeeze,
    /// Everything keeps its size, and the files scroll sideways.
    ScrollSideways,
}

impl Fit {
    pub const ALL: [Fit; 2] = [Fit::Squeeze, Fit::ScrollSideways];

    pub fn label(self) -> &'static str {
        match self {
            Fit::Squeeze => "Squeeze",
            Fit::ScrollSideways => "Scroll sideways",
        }
    }
}

/// When the preview panel on the right shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreviewMode {
    Always,
    /// While something is selected.
    #[default]
    OnSelection,
    Never,
}

impl PreviewMode {
    pub const ALL: [PreviewMode; 3] = [
        PreviewMode::Always,
        PreviewMode::OnSelection,
        PreviewMode::Never,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PreviewMode::Always => "Always",
            PreviewMode::OnSelection => "On selection",
            PreviewMode::Never => "Never",
        }
    }
}

/// One sort chip, as it's written down: `name`, `-size` (a minus for descending)…
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SortSetting(String);

impl From<SortKey> for SortSetting {
    fn from(key: SortKey) -> Self {
        let name = match key.field {
            Field::FoldersFirst => "folders-first",
            Field::Type => "type",
            Field::Size => "size",
            Field::Modified => "modified",
            Field::Name => "name",
        };
        SortSetting(format!("{}{name}", if key.descending { "-" } else { "" }))
    }
}

impl SortSetting {
    fn key(&self) -> Option<SortKey> {
        let (descending, name) = match self.0.strip_prefix('-') {
            Some(name) => (true, name),
            None => (false, self.0.as_str()),
        };
        let field = match name {
            "folders-first" => Field::FoldersFirst,
            "type" => Field::Type,
            "size" => Field::Size,
            "modified" => Field::Modified,
            "name" => Field::Name,
            _ => return None,
        };
        Some(SortKey { field, descending })
    }
}

/// A drive hidden from the sidebar: what it's remembered by, and its name, to show in
/// settings for bringing it back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HiddenDrive {
    pub id: String,
    pub name: String,
}

/// A folder's own view and sort.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderView {
    pub view: View,
    pub sort: Vec<SortSetting>,
}

impl Default for FolderView {
    fn default() -> Self {
        Self {
            view: View::Details,
            sort: vec![
                SortKey::ascending(Field::FoldersFirst).into(),
                SortKey::ascending(Field::Name).into(),
            ],
        }
    }
}

impl FolderView {
    pub fn sort_keys(&self) -> Vec<SortKey> {
        self.sort.iter().filter_map(SortSetting::key).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub show_hidden: bool,
    /// One click opens, instead of selecting.
    pub single_click_opens: bool,
    /// Each folder keeps its own view and sort.
    pub remember_views: bool,
    pub sidebar_width: f32,
    /// The Details view's Date modified, Type and Size columns, in pixels.
    pub columns: [f32; 3],
    /// The whole window's zoom, as Ctrl + = and Ctrl + − set it.
    pub zoom: f32,
    /// When the preview panel shows, and how wide it is.
    pub preview: PreviewMode,
    pub preview_width: f32,
    pub preview_style: PreviewStyle,
    /// What the files do when the window is too narrow for them.
    pub fit: Fit,
    /// Folders pinned to the sidebar.
    pub pinned: Vec<PathBuf>,
    /// The folders last visited, latest first, for the sidebar's Recent.
    pub recent: Vec<PathBuf>,
    /// Thumbnails in the Details views too, in place of the small file icons.
    pub thumbs_in_details: bool,
    /// Searching looks through every folder inside the one shown, not only in it.
    pub deep_search: bool,
    /// Lines found inside files wrap, up to three, instead of being cut short.
    pub wrap_results: bool,
    /// Drives from UDisks2 hidden from the sidebar.
    pub hidden_drives: Vec<HiddenDrive>,
    /// Whether file pickers show the preview panel.
    pub picker_preview: bool,
    /// Keeps an index of all the user's files, for searching them all.
    pub indexing: bool,
    /// The terminal "Open Terminal Here" runs, if not the system's.
    pub terminal: Option<String>,
    /// For folders without their own.
    pub default_view: FolderView,
    /// By path.
    pub folders: BTreeMap<String, FolderView>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_hidden: false,
            single_click_opens: false,
            remember_views: true,
            sidebar_width: 210.,
            columns: [170., 130., 90.],
            zoom: 1.,
            preview: PreviewMode::default(),
            preview_width: 320.,
            preview_style: PreviewStyle::default(),
            fit: Fit::default(),
            pinned: Vec::new(),
            recent: Vec::new(),
            thumbs_in_details: false,
            deep_search: true,
            wrap_results: false,
            hidden_drives: Vec::new(),
            picker_preview: true,
            indexing: false,
            terminal: None,
            default_view: FolderView::default(),
            folders: BTreeMap::new(),
        }
    }
}

impl Settings {
    fn file() -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".config")))?;
        Some(config.join("wayplorer").join("settings.toml"))
    }

    /// What was saved, or the defaults when nothing was (or it can't be read).
    pub fn load() -> Self {
        let Some(text) = Self::file().and_then(|file| std::fs::read_to_string(file).ok()) else {
            return Self::default();
        };
        toml::from_str(&text).unwrap_or_else(|error| {
            eprintln!("wayplorer: settings.toml couldn't be read, so defaults are used: {error}");
            Self::default()
        })
    }

    /// Writes them down on a thread of its own, through a temporary file, so a crash halfway
    /// never leaves a broken file.
    pub fn save(&self) {
        let (Some(file), Ok(text)) = (Self::file(), toml::to_string_pretty(self)) else {
            return;
        };
        std::thread::spawn(move || {
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder).ok();
            }
            let temporary = file.with_extension("toml.new");
            if std::fs::write(&temporary, text).is_ok() {
                std::fs::rename(&temporary, &file).ok();
            }
        });
    }

    /// The view and sort for `folder`.
    pub fn folder_view(&self, folder: &Path) -> FolderView {
        if self.remember_views
            && let Some(view) = self.folders.get(&*folder.to_string_lossy())
        {
            return view.clone();
        }
        self.default_view.clone()
    }

    /// Remembers `view` for `folder`, or as the default when folders don't keep their own.
    pub fn set_folder_view(&mut self, folder: &Path, view: FolderView) {
        if self.remember_views {
            self.folders.insert(folder.to_string_lossy().into_owned(), view);
        } else {
            self.default_view = view;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_back_what_was_written() {
        let mut settings = Settings::default();
        settings.show_hidden = true;
        settings.sidebar_width = 260.;
        settings.set_folder_view(
            Path::new("/home/me/Pictures"),
            FolderView {
                view: View::LargeIcons,
                sort: vec![SortKey {
                    field: Field::Modified,
                    descending: true,
                }
                .into()],
            },
        );
        let text = toml::to_string_pretty(&settings).unwrap();
        let read: Settings = toml::from_str(&text).unwrap();
        assert_eq!(read, settings);
        let pictures = read.folder_view(Path::new("/home/me/Pictures"));
        assert_eq!(pictures.view, View::LargeIcons);
        assert_eq!(
            pictures.sort_keys(),
            [SortKey {
                field: Field::Modified,
                descending: true
            }]
        );
        assert_eq!(read.folder_view(Path::new("/elsewhere")), FolderView::default());
    }

    #[test]
    fn missing_and_unknown_parts_fall_back() {
        let read: Settings = toml::from_str("show_hidden = true\nsomething_new = 3\n").unwrap();
        assert!(read.show_hidden);
        assert_eq!(read.sidebar_width, 210.);
        let view = FolderView {
            view: View::Details,
            sort: vec![SortSetting("bogus".into()), SortSetting("-name".into())],
        };
        assert_eq!(
            view.sort_keys(),
            [SortKey {
                field: Field::Name,
                descending: true
            }]
        );
    }

    #[test]
    fn sizes_step_within_the_ends() {
        // The list grows twice before it becomes a grid.
        assert_eq!(View::Details.step(1), View::DetailsLarge);
        assert_eq!(View::DetailsLarge.step(1), View::DetailsExtraLarge);
        assert_eq!(View::DetailsExtraLarge.step(1), View::MediumIcons);
        assert_eq!(View::Details.step(-1), View::Details);
        assert_eq!(View::ExtraLargeIcons.step(1), View::ExtraLargeIcons);
        assert_eq!(View::SmallIcons.step(1), View::MediumIcons);
        assert_eq!(View::SmallIcons.step(-1), View::DetailsExtraLarge);
    }
}
