//! What the search box asks for: words in the name, and filters typed beside them, as in
//! Windows Explorer's search:
//!
//! - `content:some words` finds files with that text inside, with ripgrep's own engine;
//! - `size:>10MB`, `size:<1GB` (sizes in 1024s, like the ones shown);
//! - `modified:today`, `modified:week`, `modified:month`, `modified:year`,
//!   `modified:>2026-01-01`, `modified:<7d` (`h`, `d`, `w`, `mo` and `y` ago);
//! - `type:image`, `type:video`, `type:audio`, `type:document`, `type:archive`, `type:code`,
//!   `type:text`, `type:folder`, `type:file`;
//! - `ext:rs` or `ext:rs,toml`.
//!
//! `>` and `<` are all there is for sizes and dates: two files are hardly ever the same size to
//! the byte, or changed in the same instant.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

use grep_regex::RegexMatcherBuilder;
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};

/// The filters' keys, as typed before the colon. `date` is another name for `modified`, `kind`
/// for `type`.
pub const KEYS: [&str; 7] = ["content", "size", "modified", "date", "type", "kind", "ext"];

/// Bigger or smaller, later or earlier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    Above,
    Below,
}

impl Cmp {
    fn holds<T: PartialOrd>(self, value: T, limit: T) -> bool {
        match self {
            Cmp::Above => value > limit,
            Cmp::Below => value < limit,
        }
    }
}

/// A kind of file, for `type:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Code,
    Text,
}

impl Kind {
    /// Every kind, with the word `type:` takes for it.
    pub const ALL: [(Kind, &'static str); 9] = [
        (Kind::Folder, "folder"),
        (Kind::File, "file"),
        (Kind::Image, "image"),
        (Kind::Video, "video"),
        (Kind::Audio, "audio"),
        (Kind::Document, "document"),
        (Kind::Archive, "archive"),
        (Kind::Code, "code"),
        (Kind::Text, "text"),
    ];

    fn named(word: &str) -> Option<Kind> {
        let word = word.to_lowercase();
        let word = word.trim_end_matches('s');
        Kind::ALL
            .iter()
            .find(|(_, name)| *name == word)
            .map(|(kind, _)| *kind)
            .or(match word {
                "dir" | "directory" => Some(Kind::Folder),
                "picture" | "photo" => Some(Kind::Image),
                "movie" => Some(Kind::Video),
                "music" | "sound" => Some(Kind::Audio),
                "doc" => Some(Kind::Document),
                "zip" => Some(Kind::Archive),
                "source" => Some(Kind::Code),
                _ => None,
            })
    }

    /// Whether a file or folder called `name` is of this kind.
    pub fn holds(self, name: &str, folder: bool) -> bool {
        if self == Kind::Folder || folder {
            return self == Kind::Folder && folder;
        }
        let extension = name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_lowercase())
            .unwrap_or_default();
        let mime = wayplorer_mime::mime_of(name).unwrap_or("");
        match self {
            Kind::Folder => false,
            Kind::File => true,
            Kind::Image => mime.starts_with("image/"),
            Kind::Video => mime.starts_with("video/"),
            Kind::Audio => mime.starts_with("audio/"),
            Kind::Document => {
                mime == "application/pdf"
                    || mime == "application/msword"
                    || mime == "application/rtf"
                    || mime == "application/epub+zip"
                    || mime.starts_with("application/vnd.openxmlformats-officedocument")
                    || mime.starts_with("application/vnd.oasis.opendocument")
                    || mime.starts_with("application/vnd.ms-")
            }
            Kind::Archive => ARCHIVES.contains(&extension.as_str()),
            Kind::Code => CODE.contains(&extension.as_str()),
            Kind::Text => {
                mime.starts_with("text/")
                    || CODE.contains(&extension.as_str())
                    || ["json", "toml", "yaml", "yml", "xml", "ini", "conf", "log", "md"]
                        .contains(&extension.as_str())
            }
        }
    }
}

const ARCHIVES: [&str; 16] = [
    "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "txz", "zst", "tzst", "bz2", "tbz2", "lz",
    "lzma", "jar", "cab",
];

const CODE: [&str; 44] = [
    "rs", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "cs", "java", "kt", "kts", "go", "py", "rb",
    "php", "js", "mjs", "cjs", "ts", "tsx", "jsx", "swift", "m", "mm", "zig", "lua", "sh", "bash",
    "zsh", "fish", "pl", "r", "scala", "hs", "ml", "ex", "exs", "dart", "vue", "svelte", "css",
    "scss", "html",
];

/// A search, as typed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// What the name must have in it, ignoring case: everything that isn't a filter.
    pub words: String,
    /// Text the file must have inside it.
    pub content: Option<String>,
    pub sizes: Vec<(Cmp, u64)>,
    pub modified: Vec<(Cmp, SystemTime)>,
    /// Any one of these kinds.
    pub kinds: Vec<Kind>,
    /// Any one of these extensions, lowercase and without the dot.
    pub extensions: Vec<String>,
}

/// A piece of the search box's text: a filter's key and its value, or words.
#[derive(Clone, Debug, PartialEq)]
struct Token {
    key: Option<&'static str>,
    value: String,
}

/// Where a known `key:` starts at `at`, if one does: at the start of the text or after a space.
fn key_at(text: &str, at: usize) -> Option<&'static str> {
    if at > 0 && !text[..at].ends_with(char::is_whitespace) {
        return None;
    }
    let rest = &text[at..];
    KEYS.into_iter().find(|key| {
        rest.len() > key.len()
            && rest[..key.len()].eq_ignore_ascii_case(key)
            && rest[key.len()..].starts_with(':')
    })
}

/// The text as tokens. A filter's value runs to the next space, except `content:`'s, which runs
/// to the next filter, so it can hold spaces; quotes keep spaces in any value.
fn tokens(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut words = String::new();
    let mut at = 0;
    while at < text.len() {
        let Some(key) = key_at(text, at) else {
            let next = text[at..].chars().next().map_or(1, char::len_utf8);
            words.push_str(&text[at..at + next]);
            at += next;
            continue;
        };
        if !words.trim().is_empty() {
            tokens.push(Token { key: None, value: words.trim().to_string() });
        }
        words.clear();
        at += key.len() + 1;
        let rest = &text[at..];
        let (value, used) = if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"').unwrap_or(quoted.len());
            (quoted[..end].to_string(), (end + 2).min(rest.len()))
        } else if key == "content" {
            let end = (0..rest.len())
                .filter(|at| rest.is_char_boundary(*at))
                .find(|&inner| inner > 0 && key_at(rest, inner).is_some())
                .unwrap_or(rest.len());
            (rest[..end].trim().to_string(), end)
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            (rest[..end].to_string(), end)
        };
        tokens.push(Token { key: Some(key), value });
        at += used;
    }
    if !words.trim().is_empty() {
        tokens.push(Token { key: None, value: words.trim().to_string() });
    }
    tokens
}

/// `text` as typed back: the tokens with a space between.
fn untokens(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| match token.key {
            None => token.value.clone(),
            Some(key) if token.value.contains(' ') && key != "content" => {
                format!("{key}:\"{}\"", token.value)
            }
            Some(key) => format!("{key}:{}", token.value),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn same_key(a: &str, b: &str) -> bool {
    fn canonical(key: &str) -> &str {
        match key {
            "date" => "modified",
            "kind" => "type",
            other => other,
        }
    }
    canonical(a) == canonical(b)
}

/// The value typed for `key`, if any.
pub fn value_of(text: &str, key: &str) -> Option<String> {
    tokens(text)
        .into_iter()
        .find(|token| token.key.is_some_and(|known| same_key(known, key)))
        .map(|token| token.value)
}

/// `text` with `key` set to `value` (in place of what it had), or taken out with `None`. For
/// sizes and dates, the bigger-than and smaller-than limits are kept apart, so both can be set.
pub fn with_value(text: &str, key: &'static str, value: Option<&str>) -> String {
    let side = |value: &str| value.chars().next().filter(|first| *first == '>' || *first == '<');
    let mut tokens = tokens(text);
    let ranged = same_key(key, "size") || same_key(key, "modified");
    tokens.retain(|token| {
        let Some(known) = token.key else { return true };
        if !same_key(known, key) {
            return true;
        }
        // A size or date on the other side stays.
        ranged && value.and_then(side).is_some() && side(&token.value) != value.and_then(side)
    });
    if let Some(value) = value {
        // Content goes last, as what's typed after it belongs to it.
        let token = Token { key: Some(key), value: value.to_string() };
        match tokens.iter().position(|token| token.key == Some("content")) {
            Some(at) if key != "content" => tokens.insert(at, token),
            _ => tokens.push(token),
        }
    }
    let mut text = untokens(&tokens);
    if value == Some("") && key == "content" {
        text.push(' ');
    }
    text
}

/// Whether `key` is set to `value` (any case), among its values.
pub fn has_value(text: &str, key: &str, value: &str) -> bool {
    tokens(text).iter().any(|token| {
        token.key.is_some_and(|known| same_key(known, key)) && token.value.eq_ignore_ascii_case(value)
    })
}

/// `text` with `key:value` taken out if it's there, or set if it isn't.
pub fn toggled(text: &str, key: &'static str, value: &str) -> String {
    if has_value(text, key, value) {
        let mut tokens = tokens(text);
        tokens.retain(|token| {
            !(token.key.is_some_and(|known| same_key(known, key)) && token.value.eq_ignore_ascii_case(value))
        });
        untokens(&tokens)
    } else {
        with_value(text, key, Some(value))
    }
}

/// `text` with `item` added to or taken from `key`'s list of values (`type:image,video`).
pub fn toggled_in_list(text: &str, key: &'static str, item: &str) -> String {
    let mut items: Vec<String> = value_of(text, key)
        .map(|value| value.split(',').map(str::to_string).filter(|item| !item.is_empty()).collect())
        .unwrap_or_default();
    match items.iter().position(|known| known.eq_ignore_ascii_case(item)) {
        Some(at) => {
            items.remove(at);
        }
        None => items.push(item.to_string()),
    }
    let joined = items.join(",");
    with_value(text, key, (!joined.is_empty()).then_some(joined.as_str()))
}

/// `text` with every filter taken out, leaving the words.
pub fn without_filters(text: &str) -> String {
    let mut tokens = tokens(text);
    tokens.retain(|token| token.key.is_none());
    untokens(&tokens)
}

/// A size such as `10MB`, `1.5 GB`, `500k` or `2048`, in bytes, in 1024s.
fn size_of(text: &str) -> Option<u64> {
    let text = text.trim().to_lowercase();
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().ok()?;
    let scale: u64 = match unit.trim().trim_end_matches("ib").trim_end_matches('b') {
        "" | "byte" | "bytes" => 1,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        "t" => 1 << 40,
        _ => return None,
    };
    Some((number * scale as f64) as u64)
}

/// When a date filter means: a date (`2026-01-01`, local midnight), or a time ago (`7d`).
fn time_of(text: &str, now: SystemTime) -> Option<SystemTime> {
    let text = text.trim().to_lowercase();
    if let Ok(date) = text.parse::<jiff::civil::Date>() {
        let zoned = date.to_zoned(jiff::tz::TimeZone::system()).ok()?;
        return Some(SystemTime::from(zoned.timestamp()));
    }
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: u64 = number.parse().ok()?;
    let hours = match unit {
        "h" | "hour" | "hours" => 1,
        "d" | "day" | "days" => 24,
        "w" | "week" | "weeks" => 24 * 7,
        "mo" | "month" | "months" => 24 * 30,
        "y" | "year" | "years" => 24 * 365,
        _ => return None,
    };
    now.checked_sub(Duration::from_secs(number * hours * 3600))
}

/// The start of today, local time.
fn today(now: SystemTime) -> Option<SystemTime> {
    let zoned = jiff::Timestamp::try_from(now)
        .ok()?
        .to_zoned(jiff::tz::TimeZone::system());
    let start = zoned.start_of_day().ok()?;
    Some(SystemTime::from(start.timestamp()))
}

impl Query {
    pub fn parse(text: &str) -> Query {
        Query::parse_at(text, SystemTime::now())
    }

    fn parse_at(text: &str, now: SystemTime) -> Query {
        let mut query = Query::default();
        let mut words = Vec::new();
        for token in tokens(text) {
            let value = token.value.trim();
            match token.key {
                None => words.push(token.value.clone()),
                Some("content") => {
                    query.content = Some(value.to_string()).filter(|value| !value.is_empty())
                }
                Some("size") => {
                    let (cmp, rest) = split_cmp(value);
                    if let Some(size) = size_of(rest) {
                        query.sizes.push((cmp.unwrap_or(Cmp::Above), size));
                    }
                }
                Some("modified" | "date") => match value.to_lowercase().as_str() {
                    lower @ ("week" | "month" | "year") => {
                        let ago = if lower == "month" { "1mo" } else if lower == "week" { "1w" } else { "1y" };
                        query.modified.extend(time_of(ago, now).map(|at| (Cmp::Above, at)));
                    }
                    "today" => query.modified.extend(today(now).map(|at| (Cmp::Above, at))),
                    "yesterday" => {
                        if let Some(start) = today(now) {
                            query.modified.push((Cmp::Below, start));
                            if let Some(before) = start.checked_sub(Duration::from_secs(86_400)) {
                                query.modified.push((Cmp::Above, before));
                            }
                        }
                    }
                    _ => {
                        let (cmp, rest) = split_cmp(value);
                        if let Some(at) = time_of(rest, now) {
                            // A bare time ago means since then.
                            query.modified.push((cmp.unwrap_or(Cmp::Above), at));
                        }
                    }
                },
                Some("type" | "kind") => {
                    query.kinds.extend(value.split(',').filter_map(Kind::named));
                }
                Some("ext") => query.extensions.extend(
                    value
                        .split(',')
                        .map(|extension| extension.trim().trim_start_matches("*.").trim_start_matches('.').to_lowercase())
                        .filter(|extension| !extension.is_empty()),
                ),
                Some(_) => {}
            }
        }
        query.words = words.join(" ");
        query
    }

    /// Whether it asks for nothing at all.
    pub fn is_empty(&self) -> bool {
        self.words.trim().is_empty() && self.content.is_none() && !self.has_filters()
    }

    /// Whether it filters by size, date, type or extension.
    pub fn has_filters(&self) -> bool {
        !self.sizes.is_empty()
            || !self.modified.is_empty()
            || !self.kinds.is_empty()
            || !self.extensions.is_empty()
    }

    /// Whether it needs a file's size or date to tell.
    pub fn needs_details(&self) -> bool {
        !self.sizes.is_empty() || !self.modified.is_empty()
    }

    /// Whether a name has the words in it, ignoring case.
    pub fn name_matches(&self, name: &str) -> bool {
        let words = self.words.trim();
        words.is_empty() || name.to_lowercase().contains(&words.to_lowercase())
    }

    /// Whether an entry passes everything but `content:`: its name, kind and extension, and,
    /// when given, its size and date. A folder has no size to compare; one asked for by size
    /// never passes.
    pub fn matches(&self, name: &str, folder: bool, details: Option<(u64, SystemTime)>) -> bool {
        if !self.name_matches(name) {
            return false;
        }
        if !self.kinds.is_empty() && !self.kinds.iter().any(|kind| kind.holds(name, folder)) {
            return false;
        }
        if !self.extensions.is_empty() {
            let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_lowercase());
            if folder || !extension.is_some_and(|extension| self.extensions.contains(&extension)) {
                return false;
            }
        }
        if self.content.is_some() && folder {
            return false;
        }
        if self.needs_details() {
            let Some((size, modified)) = details else { return false };
            if !self.sizes.is_empty() && folder {
                return false;
            }
            if !self.sizes.iter().all(|(cmp, limit)| cmp.holds(size, *limit)) {
                return false;
            }
            if !self.modified.iter().all(|(cmp, limit)| cmp.holds(modified, *limit)) {
                return false;
            }
        }
        true
    }

    /// Whether the file at `path` passes everything but `content:`, reading its details only
    /// when needed.
    pub fn matches_path(&self, path: &Path, folder: bool) -> bool {
        let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
        let details = if self.needs_details() {
            std::fs::metadata(path)
                .ok()
                .map(|meta| (meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
        } else {
            None
        };
        self.matches(&name, folder, details)
    }
}

/// A leading `>`, `>=`, `<` or `<=`, and the rest.
fn split_cmp(value: &str) -> (Option<Cmp>, &str) {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('>') {
        (Some(Cmp::Above), rest.trim_start_matches('='))
    } else if let Some(rest) = value.strip_prefix('<') {
        (Some(Cmp::Below), rest.trim_start_matches('='))
    } else {
        (None, value)
    }
}

/// A file found with the text inside it, and the first line that has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    /// The line the text is on, searching inside files; empty searching names.
    pub line: String,
    pub folder: bool,
}

/// Stops at a file's first match, keeping its line.
struct First(Option<String>);

impl Sink for First {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> Result<bool, io::Error> {
        let line = String::from_utf8_lossy(found.bytes());
        // Tabs as spaces, and no control characters (a log's color codes) to show as boxes.
        let line: String = line
            .trim()
            .chars()
            .filter_map(|c| match c {
                '\t' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .take(300)
            .collect();
        self.0 = Some(line);
        Ok(false)
    }
}

/// The most files a content search lists.
pub const MOST_HITS: usize = 2_000;

/// Finds the files under `root` that pass `query`, with its `content:` text inside them (any
/// case, as plain text), on every core: ripgrep's walker and searcher, skipping binary files
/// and, unless `hidden`, hidden ones. Each file found goes to `found` as soon as it is.
/// `looked` counts the files searched; setting `stop` ends it early, as do `MOST_HITS`.
pub fn search_contents(
    root: &Path,
    query: &Query,
    hidden: bool,
    stop: &AtomicBool,
    looked: &AtomicUsize,
    found: &Mutex<Vec<Hit>>,
) -> io::Result<()> {
    let Some(text) = query.content.as_deref() else { return Ok(()) };
    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(true)
        .fixed_strings(true)
        .build(text)
        .map_err(io::Error::other)?;
    let walker = ignore::WalkBuilder::new(root)
        .hidden(!hidden)
        .ignore(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .parents(false)
        .follow_links(false)
        // A thread for each core, as ripgrep does (on its own the walker takes only a few).
        .threads(std::thread::available_parallelism().map_or(4, |cores| cores.get().min(16)))
        .filter_entry(|entry| entry.file_name() != ".git")
        .build_parallel();
    walker.run(|| {
        let matcher = matcher.clone();
        let mut searcher = SearcherBuilder::new()
            .binary_detection(BinaryDetection::quit(b'\x00'))
            .line_number(false)
            .build();
        Box::new(move |entry| {
            if stop.load(Ordering::Relaxed) {
                return ignore::WalkState::Quit;
            }
            let Ok(entry) = entry else { return ignore::WalkState::Continue };
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                return ignore::WalkState::Continue;
            }
            let path = entry.path();
            if !query.matches_path(path, false) {
                return ignore::WalkState::Continue;
            }
            looked.fetch_add(1, Ordering::Relaxed);
            let mut first = First(None);
            if searcher.search_path(&matcher, path, &mut first).is_ok()
                && let Some(line) = first.0
            {
                let mut hits = found.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                hits.push(Hit { path: path.to_path_buf(), line, folder: false });
                if hits.len() >= MOST_HITS {
                    stop.store(true, Ordering::Relaxed);
                    return ignore::WalkState::Quit;
                }
            }
            ignore::WalkState::Continue
        })
    });
    Ok(())
}

/// Finds what's under `root`, at any depth, whose name and details pass `query` (all but
/// `content:`), on every core with ripgrep's walker, as `fd` does: unless `hidden`, hidden
/// files and what's in hidden folders are left out. Each goes to `found` as soon as it's found;
/// `looked` counts what's been looked at; `stop` ends it early, as do `MOST_HITS`.
pub fn search_names(
    root: &Path,
    query: &Query,
    hidden: bool,
    stop: &AtomicBool,
    looked: &AtomicUsize,
    found: &Mutex<Vec<Hit>>,
) {
    let walker = ignore::WalkBuilder::new(root)
        .hidden(!hidden)
        .ignore(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .parents(false)
        .follow_links(false)
        .threads(std::thread::available_parallelism().map_or(4, |cores| cores.get().min(16)))
        .build_parallel();
    walker.run(|| {
        Box::new(move |entry| {
            if stop.load(Ordering::Relaxed) {
                return ignore::WalkState::Quit;
            }
            let Ok(entry) = entry else { return ignore::WalkState::Continue };
            // The folder searched isn't one of its own results.
            if entry.depth() == 0 {
                return ignore::WalkState::Continue;
            }
            looked.fetch_add(1, Ordering::Relaxed);
            let folder = entry.file_type().is_some_and(|kind| kind.is_dir());
            let name = entry.file_name().to_string_lossy();
            // The name first, as it's free; the details only for those it passes.
            if !query.name_matches(&name) || !query.matches_path(entry.path(), folder) {
                return ignore::WalkState::Continue;
            }
            let mut hits = found.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            hits.push(Hit { path: entry.path().to_path_buf(), line: String::new(), folder });
            if hits.len() >= MOST_HITS {
                stop.store(true, Ordering::Relaxed);
                return ignore::WalkState::Quit;
            }
            ignore::WalkState::Continue
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_are_read_from_the_text() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(100 * 86_400);
        let query = Query::parse_at(
            "notes size:>10MB size:<1gb type:image,video ext:.PNG content:hello world",
            now,
        );
        assert_eq!(query.words, "notes");
        assert_eq!(query.content.as_deref(), Some("hello world"));
        assert_eq!(query.sizes, vec![(Cmp::Above, 10 << 20), (Cmp::Below, 1 << 30)]);
        assert_eq!(query.kinds, vec![Kind::Image, Kind::Video]);
        assert_eq!(query.extensions, vec!["png"]);
        let query = Query::parse_at("modified:<7d", now);
        assert_eq!(
            query.modified,
            vec![(Cmp::Below, now - Duration::from_secs(7 * 86_400))]
        );
        // Not a filter: no space before it, or not a known key.
        assert_eq!(Query::parse("a:b xcontent:y").words, "a:b xcontent:y");
    }

    #[test]
    fn content_runs_to_the_next_filter() {
        let query = Query::parse("content:fn main() size:>1kb");
        assert_eq!(query.content.as_deref(), Some("fn main()"));
        assert_eq!(query.sizes, vec![(Cmp::Above, 1024)]);
        assert_eq!(Query::parse("content:\"a b\" c").words, "c");
    }

    #[test]
    fn values_are_set_and_taken_out() {
        let text = with_value("notes", "size", Some(">10MB"));
        assert_eq!(text, "notes size:>10MB");
        let text = with_value(&text, "size", Some("<1GB"));
        assert_eq!(text, "notes size:>10MB size:<1GB");
        let text = with_value(&text, "size", Some(">1MB"));
        assert_eq!(text, "notes size:<1GB size:>1MB");
        assert_eq!(with_value(&text, "size", None), "notes");
        // Filters go before content, which keeps what's typed after it.
        let text = with_value("content:hello", "type", Some("code"));
        assert_eq!(text, "type:code content:hello");
        assert_eq!(value_of(&text, "kind").as_deref(), Some("code"));
    }

    #[test]
    fn chips_toggle() {
        let text = toggled("cat", "modified", "week");
        assert_eq!(text, "cat modified:week");
        assert_eq!(toggled(&text, "modified", "week"), "cat");
        let text = toggled_in_list("cat", "type", "image");
        let text = toggled_in_list(&text, "type", "video");
        assert_eq!(text, "cat type:image,video");
        assert_eq!(toggled_in_list(&text, "type", "image"), "cat type:video");
        assert_eq!(without_filters("a size:>1MB b"), "a b");
    }

    #[test]
    fn entries_pass_or_fail() {
        let now = SystemTime::now();
        let query = Query::parse("type:image size:>1kb");
        assert!(query.matches("cat.PNG", false, Some((4096, now))));
        assert!(!query.matches("cat.png", false, Some((10, now))));
        assert!(!query.matches("cat.rs", false, Some((4096, now))));
        assert!(!query.matches("pictures", true, Some((4096, now))));
        assert!(Query::parse("type:folder").matches("src", true, None));
        assert!(Query::parse("ext:rs,toml").matches("Cargo.toml", false, None));
        assert!(Query::parse("type:code").matches("main.rs", false, None));
        assert!(Query::parse("type:archive").matches("a.tar.gz", false, None));
    }

    #[test]
    fn names_are_found_at_any_depth() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join("a/b/report")).unwrap();
        std::fs::write(folder.path().join("a/b/Report.pdf"), "x").unwrap();
        std::fs::write(folder.path().join("a/notes.txt"), "x").unwrap();
        std::fs::create_dir_all(folder.path().join(".hidden")).unwrap();
        std::fs::write(folder.path().join(".hidden/report.md"), "x").unwrap();
        let (stop, looked) = (AtomicBool::new(false), AtomicUsize::new(0));
        let found = Mutex::new(Vec::new());
        search_names(folder.path(), &Query::parse("report"), false, &stop, &looked, &found);
        let mut names: Vec<_> = found
            .into_inner()
            .unwrap()
            .into_iter()
            .map(|hit| (hit.path.strip_prefix(folder.path()).unwrap().to_path_buf(), hit.folder))
            .collect();
        names.sort();
        assert_eq!(
            names,
            [(PathBuf::from("a/b/Report.pdf"), false), (PathBuf::from("a/b/report"), true)]
        );
        // Kinds narrow it.
        let found = Mutex::new(Vec::new());
        search_names(folder.path(), &Query::parse("report type:folder"), false, &stop, &looked, &found);
        assert_eq!(found.into_inner().unwrap().len(), 1);
    }

    #[test]
    fn contents_are_found() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("deep")).unwrap();
        std::fs::write(folder.path().join("deep/a.txt"), "one\nThe Needle here\n").unwrap();
        std::fs::write(folder.path().join("b.rs"), "fn needle() {}\n").unwrap();
        std::fs::write(folder.path().join("c.txt"), "nothing\n").unwrap();
        std::fs::write(folder.path().join("d.bin"), b"needle\x00\x01").unwrap();
        let found = Mutex::new(Vec::new());
        let (stop, looked) = (AtomicBool::new(false), AtomicUsize::new(0));
        let query = Query::parse("content:needle");
        search_contents(folder.path(), &query, false, &stop, &looked, &found).unwrap();
        let mut hits = found.into_inner().unwrap();
        hits.sort_by(|a, b| a.path.cmp(&b.path));
        let names: Vec<_> = hits
            .iter()
            .map(|hit| hit.path.strip_prefix(folder.path()).unwrap().to_path_buf())
            .collect();
        assert_eq!(names, [PathBuf::from("b.rs"), PathBuf::from("deep/a.txt")]);
        assert_eq!(hits[1].line, "The Needle here");
        // With a filter, only those files are searched.
        let found = Mutex::new(Vec::new());
        let query = Query::parse("ext:rs content:needle");
        search_contents(folder.path(), &query, false, &stop, &looked, &found).unwrap();
        assert_eq!(found.into_inner().unwrap().len(), 1);
    }
}

/// How fast a search inside files is on a real folder: `cargo test -p wayplorer-search --
/// --ignored --nocapture`, with `WAYPLORER_SEARCH_IN` naming the folder.
#[cfg(test)]
#[test]
#[ignore]
fn measure_search_inside() {
    let root = std::env::var_os("WAYPLORER_SEARCH_IN").map(PathBuf::from).unwrap_or_else(|| ".".into());
    let found = Mutex::new(Vec::new());
    let (stop, looked) = (AtomicBool::new(false), AtomicUsize::new(0));
    let start = std::time::Instant::now();
    search_contents(&root, &Query::parse("content:fn main"), false, &stop, &looked, &found).unwrap();
    println!(
        "{} files looked in, {} found, in {:?}",
        looked.load(Ordering::Relaxed),
        found.into_inner().unwrap().len(),
        start.elapsed()
    );
}
