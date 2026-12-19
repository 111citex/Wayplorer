//! Icons drawn for Wayplorer, filled with the text color they're given.

macro_rules! icon {
    ($name:ident, $body:literal) => {
        pub const $name: &[u8] = concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#000">"##,
            $body,
            "</svg>"
        )
        .as_bytes();
    };
}

icon!(
    FOLDER,
    r#"<path d="M3 6.5A2.5 2.5 0 0 1 5.5 4h3.8a2 2 0 0 1 1.5.7l1.2 1.3h6.5A2.5 2.5 0 0 1 21 8.5v9a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/>"#
);
icon!(
    BACK,
    r#"<path d="M14.6 5.2a1.1 1.1 0 0 1 0 1.6L9.4 12l5.2 5.2a1.1 1.1 0 1 1-1.6 1.6l-6-6a1.1 1.1 0 0 1 0-1.6l6-6a1.1 1.1 0 0 1 1.6 0z"/>"#
);
icon!(
    FORWARD,
    r#"<path d="M9.4 5.2a1.1 1.1 0 0 0 0 1.6l5.2 5.2-5.2 5.2a1.1 1.1 0 1 0 1.6 1.6l6-6a1.1 1.1 0 0 0 0-1.6l-6-6a1.1 1.1 0 0 0-1.6 0z"/>"#
);
icon!(
    CHEVRON_DOWN,
    r#"<path d="M5.2 9.4a1.1 1.1 0 0 1 1.6 0l5.2 5.2 5.2-5.2a1.1 1.1 0 1 1 1.6 1.6l-6 6a1.1 1.1 0 0 1-1.6 0l-6-6a1.1 1.1 0 0 1 0-1.6z"/>"#
);
icon!(
    UP,
    r#"<path d="M5.2 14.6a1.1 1.1 0 0 0 1.6 0L12 9.4l5.2 5.2a1.1 1.1 0 1 0 1.6-1.6l-6-6a1.1 1.1 0 0 0-1.6 0l-6 6a1.1 1.1 0 0 0 0 1.6z"/>"#
);
icon!(
    REFRESH,
    r#"<path d="M12 4.5a7.5 7.5 0 0 1 6.6 3.9V5.6a1.1 1.1 0 1 1 2.2 0v5.6a1.1 1.1 0 0 1-1.1 1.1h-5.6a1.1 1.1 0 1 1 0-2.2h3a5.3 5.3 0 1 0 .6 4.1 1.1 1.1 0 1 1 2.1.6A7.5 7.5 0 1 1 12 4.5z"/>"#
);
icon!(
    PLUS,
    r#"<rect x="10.9" y="5" width="2.2" height="14" rx="1.1"/><rect x="5" y="10.9" width="14" height="2.2" rx="1.1"/>"#
);
icon!(
    CLOSE,
    r#"<path d="M7.2 5.6 12 10.4l4.8-4.8a1.1 1.1 0 1 1 1.6 1.6L13.6 12l4.8 4.8a1.1 1.1 0 1 1-1.6 1.6L12 13.6l-4.8 4.8a1.1 1.1 0 1 1-1.6-1.6l4.8-4.8-4.8-4.8a1.1 1.1 0 0 1 1.6-1.6z"/>"#
);
// The toast's marks: something went wrong, something to know, something done.
icon!(
    NOTE_PROBLEM,
    r#"<path fill-rule="evenodd" d="M12 2.5a9.5 9.5 0 1 1 0 19 9.5 9.5 0 0 1 0-19zM12 6.6a1.15 1.15 0 0 0-1.15 1.15v4.9a1.15 1.15 0 0 0 2.3 0v-4.9A1.15 1.15 0 0 0 12 6.6zm0 8.7a1.35 1.35 0 1 0 0 2.7 1.35 1.35 0 0 0 0-2.7z"/>"#
);
icon!(
    NOTE_INFO,
    r#"<path fill-rule="evenodd" d="M12 2.5a9.5 9.5 0 1 1 0 19 9.5 9.5 0 0 1 0-19zm0 3.9a1.35 1.35 0 1 0 0 2.7 1.35 1.35 0 0 0 0-2.7zm0 4.1a1.15 1.15 0 0 0-1.15 1.15v4.9a1.15 1.15 0 0 0 2.3 0v-4.9A1.15 1.15 0 0 0 12 10.5z"/>"#
);
icon!(
    NOTE_DONE,
    r#"<path fill-rule="evenodd" d="M12 2.5a9.5 9.5 0 1 1 0 19 9.5 9.5 0 0 1 0-19zm4.4 6.3a1.05 1.05 0 0 0-1.5 0l-4.1 4.1-1.7-1.7a1.05 1.05 0 1 0-1.5 1.5l2.45 2.45a1.05 1.05 0 0 0 1.5 0l4.85-4.85a1.05 1.05 0 0 0 0-1.5z"/>"#
);
icon!(
    FILTER,
    r#"<path d="M4 5.4A1.4 1.4 0 0 1 5.4 4h13.2a1.4 1.4 0 0 1 1.05 2.33L14.4 12.2v5.3a1.4 1.4 0 0 1-.7 1.21l-2.2 1.27a1.2 1.2 0 0 1-1.8-1.04V12.2L4.35 6.33A1.4 1.4 0 0 1 4 5.4z"/>"#
);
icon!(
    VIEW,
    r#"<rect x="4" y="4" width="7" height="7" rx="2"/><rect x="13" y="4" width="7" height="7" rx="2"/><rect x="4" y="13" width="7" height="7" rx="2"/><rect x="13" y="13" width="7" height="7" rx="2"/>"#
);
icon!(
    SORT,
    r#"<path d="M7.6 4.3a1 1 0 0 1 1.4 0l3.4 3.4A1 1 0 0 1 11 9.1L9.3 7.4v11.6a1 1 0 1 1-2 0V7.4L5.6 9.1a1 1 0 0 1-1.4-1.4zM16.7 4a1 1 0 0 1 1 1v11.6l1.7-1.7a1 1 0 0 1 1.4 1.4l-3.4 3.4a1 1 0 0 1-1.4 0l-3.4-3.4a1 1 0 1 1 1.4-1.4l1.7 1.7V5a1 1 0 0 1 1-1z"/>"#
);
icon!(
    COG,
    r#"<path fill-rule="evenodd" d="M10.3 2.6a1 1 0 0 1 1-.8h1.4a1 1 0 0 1 1 .8l.3 1.9 1.3.6 1.6-1.1a1 1 0 0 1 1.3.1l1 1a1 1 0 0 1 .1 1.3l-1.1 1.6.6 1.3 1.9.3a1 1 0 0 1 .8 1v1.4a1 1 0 0 1-.8 1l-1.9.3-.6 1.3 1.1 1.6a1 1 0 0 1-.1 1.3l-1 1a1 1 0 0 1-1.3.1l-1.6-1.1-1.3.6-.3 1.9a1 1 0 0 1-1 .8h-1.4a1 1 0 0 1-1-.8l-.3-1.9-1.3-.6-1.6 1.1a1 1 0 0 1-1.3-.1l-1-1a1 1 0 0 1-.1-1.3l1.1-1.6-.6-1.3-1.9-.3a1 1 0 0 1-.8-1v-1.4a1 1 0 0 1 .8-1l1.9-.3.6-1.3-1.1-1.6a1 1 0 0 1 .1-1.3l1-1a1 1 0 0 1 1.3-.1l1.6 1.1 1.3-.6zM12 8.6a3.4 3.4 0 1 0 0 6.8 3.4 3.4 0 0 0 0-6.8z"/>"#
);

/// Outlined icons, drawn with lines, as the sidebar uses them.
macro_rules! outline {
    ($name:ident, $body:literal) => {
        pub const $name: &[u8] = concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
            $body,
            "</svg>"
        )
        .as_bytes();
    };
}

outline!(
    PLACE_HOME,
    r#"<path d="M4 10.5 12 4l8 6.5"/><path d="M6 9v9.5a1.5 1.5 0 0 0 1.5 1.5H10v-5h4v5h2.5a1.5 1.5 0 0 0 1.5-1.5V9"/>"#
);
outline!(
    PLACE_DESKTOP,
    r#"<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M9 20h6M12 16.5V20"/>"#
);
outline!(
    PLACE_DOWNLOADS,
    r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5v8M8.5 12.5 12 16l3.5-3.5"/>"#
);
outline!(
    PLACE_DOCUMENTS,
    r#"<path d="M14 3.5H7.5a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V8z"/><path d="M14 3.5V8h4.5M9 12.5h6M9 16h4"/>"#
);
outline!(
    PLACE_PICTURES,
    r#"<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><circle cx="9" cy="10" r="1.6"/><path d="m4 17 5-4.5 3.5 3 3-2.5 4.5 4"/>"#
);
outline!(
    PLACE_MUSIC,
    r#"<path d="M9.5 17.5V6l10-2v11.5"/><circle cx="7" cy="17.5" r="2.5"/><circle cx="17" cy="15.5" r="2.5"/>"#
);
outline!(
    PLACE_VIDEOS,
    r#"<rect x="3.5" y="5.5" width="17" height="13" rx="2.5"/><path d="m10 9.2 4.8 2.8-4.8 2.8z"/>"#
);
// A clock, for recent folders.
outline!(
    PLACE_RECENT,
    r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>"#
);
// Eject: a triangle over a bar.
outline!(
    EJECT,
    r#"<path d="M12 5.5 18.5 13h-13z"/><path d="M5.5 17.5h13"/>"#
);
// A bin, for the Trash.
outline!(
    PLACE_TRASH,
    r#"<path d="M4.5 6.5h15M9.5 6.5V5a1.5 1.5 0 0 1 1.5-1.5h2A1.5 1.5 0 0 1 14.5 5v1.5M6.5 6.5l.8 12.1a2 2 0 0 0 2 1.9h5.4a2 2 0 0 0 2-1.9l.8-12.1M10 10.5v6M14 10.5v6"/>"#
);
outline!(
    PLACE_FOLDER,
    r#"<path d="M3.5 7a2 2 0 0 1 2-2h3.7l2 2.2h7.3a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>"#
);
outline!(
    PLACE_DRIVE,
    r##"<rect x="3.5" y="6" width="17" height="12" rx="2.5"/><path d="M3.5 13.5h17"/><circle cx="16.5" cy="15.8" r=".6" fill="#000"/>"##
);
outline!(
    PLACE_NETWORK,
    r#"<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.4 2.4 3.5 5.3 3.5 8.5s-1.1 6.1-3.5 8.5c-2.4-2.4-3.5-5.3-3.5-8.5s1.1-6.1 3.5-8.5z"/>"#
);

// A file's page, and the glyphs that say what kind of file it is.
icon!(
    PAGE,
    r#"<path d="M6 2h8.2a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V20a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z"/>"#
);
icon!(
    KIND_IMAGE,
    r#"<circle cx="8" cy="8" r="2.4"/><path d="M2 20l6.5-7.5 4.5 5 3-3.5L22 20z"/>"#
);
icon!(KIND_VIDEO, r#"<path d="M7 4.5v15l12.5-7.5z"/>"#);
icon!(
    KIND_AUDIO,
    r#"<path d="M9 5.2 20 3v12.2a3.3 3.3 0 1 1-2-3V7.3l-7 1.4v8.5a3.3 3.3 0 1 1-2-3z"/>"#
);
icon!(
    KIND_ARCHIVE,
    r#"<rect x="10" y="1" width="4" height="2.6" rx=".6"/><rect x="10" y="5" width="4" height="2.6" rx=".6"/><rect x="10" y="9" width="4" height="2.6" rx=".6"/><path d="M9 13h6l.8 6a2 2 0 0 1-2 2.3h-3.6a2 2 0 0 1-2-2.3z"/>"#
);
icon!(
    KIND_CODE,
    r#"<path d="M8.4 5.6a1.3 1.3 0 0 1 0 1.8L3.8 12l4.6 4.6a1.3 1.3 0 1 1-1.8 1.8L1.1 12.9a1.3 1.3 0 0 1 0-1.8l5.5-5.5a1.3 1.3 0 0 1 1.8 0zm7.2 0a1.3 1.3 0 0 1 1.8 0l5.5 5.5a1.3 1.3 0 0 1 0 1.8l-5.5 5.5a1.3 1.3 0 1 1-1.8-1.8l4.6-4.6-4.6-4.6a1.3 1.3 0 0 1 0-1.8z"/>"#
);
icon!(
    KIND_TEXT,
    r#"<rect x="2" y="4" width="20" height="2.6" rx="1.3"/><rect x="2" y="9" width="20" height="2.6" rx="1.3"/><rect x="2" y="14" width="20" height="2.6" rx="1.3"/><rect x="2" y="19" width="12" height="2.6" rx="1.3"/>"#
);
icon!(
    KIND_DIFF,
    r#"<rect x="10.6" y="1.5" width="2.8" height="11" rx="1.4"/><rect x="6.5" y="5.6" width="11" height="2.8" rx="1.4"/><rect x="6.5" y="17" width="11" height="2.8" rx="1.4"/>"#
);
icon!(
    KIND_SHEET,
    r#"<path fill-rule="evenodd" d="M4 3h16a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zm0 5v4h7V8zm9 0v4h7V8zm-9 6v5h7v-5zm9 0v5h7v-5z"/>"#
);
icon!(
    KIND_SLIDES,
    r#"<rect x="3" y="12" width="4" height="9" rx="1"/><rect x="10" y="7" width="4" height="14" rx="1"/><rect x="17" y="3" width="4" height="18" rx="1"/>"#
);
icon!(
    KIND_FONT,
    r#"<path d="M10.2 3h3.6l7 18h-3.4l-1.7-4.6H8.3L6.6 21H3.2zM9.4 13.6h5.2L12 6.5z"/>"#
);
icon!(
    KIND_DISC,
    r#"<path fill-rule="evenodd" d="M12 1.5a10.5 10.5 0 1 1 0 21 10.5 10.5 0 0 1 0-21zm0 7.8a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4z"/>"#
);

// Menu icons: outlined, as the sidebar's, one for each kind of thing a menu does.
outline!(MENU_OPEN, r#"<path d="M14 4.5h5.5V10M19.5 4.5 11 13M17 14v4a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 5 18V9a1.5 1.5 0 0 1 1.5-1.5h4"/>"#);
outline!(MENU_SELECT, r#"<circle cx="12" cy="12" r="8.5"/><path d="m8.5 12.2 2.4 2.4 4.6-4.8"/>"#);
outline!(MENU_SHOW, r#"<path d="M3.5 7a2 2 0 0 1 2-2h3.7l2 2.2h7.3a2 2 0 0 1 2 2V11"/><path d="M3.5 7v10a2 2 0 0 0 2 2H11"/><circle cx="16.5" cy="16" r="3"/><path d="m18.7 18.2 2 2"/>"#);
outline!(MENU_APPS, r#"<rect x="4.5" y="4.5" width="6" height="6" rx="1.5"/><rect x="13.5" y="4.5" width="6" height="6" rx="1.5"/><rect x="4.5" y="13.5" width="6" height="6" rx="1.5"/><rect x="13.5" y="13.5" width="6" height="6" rx="1.5"/>"#);
outline!(MENU_COMPRESS, r#"<rect x="4" y="4.5" width="16" height="4.5" rx="1.2"/><path d="M5.5 9v8.5a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V9M10 12.5h4"/>"#);
outline!(MENU_EXTRACT, r#"<rect x="4" y="4.5" width="16" height="4.5" rx="1.2"/><path d="M5.5 9v8.5a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V9M12 11.5v5M9.8 14.3 12 16.5l2.2-2.2"/>"#);
outline!(MENU_TERMINAL, r#"<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><path d="m7.5 10 2.5 2-2.5 2M12.5 15h4"/>"#);
outline!(MENU_CUT, r#"<circle cx="7" cy="17" r="2.5"/><circle cx="17" cy="17" r="2.5"/><path d="M8.8 15.2 17 5M15.2 15.2 7 5"/>"#);
outline!(MENU_COPY, r#"<rect x="8.5" y="8.5" width="11" height="11" rx="2"/><path d="M15.5 8.5V6.5a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2"/>"#);
outline!(MENU_PASTE, r#"<rect x="5.5" y="5.5" width="13" height="15" rx="2"/><path d="M9 5.5V4.8a1.3 1.3 0 0 1 1.3-1.3h3.4A1.3 1.3 0 0 1 15 4.8v.7"/><path d="M9 11h6M9 14.5h4"/>"#);
outline!(MENU_DUPLICATE, r#"<rect x="8.5" y="8.5" width="11" height="11" rx="2"/><path d="M15.5 8.5V6.5a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2M14 11.5v5M11.5 14h5"/>"#);
outline!(MENU_PATH, r#"<path d="M10 14a4 4 0 0 0 5.7 0l2.8-2.8a4 4 0 0 0-5.7-5.7L11.5 6.8"/><path d="M14 10a4 4 0 0 0-5.7 0l-2.8 2.8a4 4 0 0 0 5.7 5.7l1.3-1.3"/>"#);
outline!(MENU_RENAME, r#"<path d="M14.5 5.5 18.5 9.5 9 19H5v-4z"/><path d="m12.5 7.5 4 4"/>"#);
outline!(MENU_INFO, r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5"/><circle cx="12" cy="8" r=".6" fill="#000"/>"##);
outline!(MENU_PIN, r#"<path d="M9 4.5h6l-1 5 3 3v1.5H7V12.5l3-3z"/><path d="M12 14v5.5"/>"#);
outline!(MENU_NEW_FOLDER, r#"<path d="M3.5 7a2 2 0 0 1 2-2h3.7l2 2.2h7.3a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/><path d="M12 10.5v5M9.5 13h5"/>"#);
outline!(MENU_NEW_FILE, r#"<path d="M6.5 3.5h7l4 4V19a1.5 1.5 0 0 1-1.5 1.5H6.5A1.5 1.5 0 0 1 5 19V5a1.5 1.5 0 0 1 1.5-1.5z"/><path d="M13.5 3.5v4h4M11 11v6M8 14h6"/>"#);
outline!(MENU_REFRESH, r#"<path d="M19 12a7 7 0 1 1-2-5M19 5v4h-4"/>"#);
outline!(MENU_UNDO, r#"<path d="M9 7.5 5 11.5l4 4"/><path d="M5 11.5h9.5a4.5 4.5 0 0 1 0 9H12"/>"#);
outline!(MENU_EYE, r#"<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="3"/>"#);
outline!(MENU_HIDE, r#"<path d="M10 5.7A9 9 0 0 1 12 5.5c6 0 9.5 6.5 9.5 6.5a16 16 0 0 1-2.7 3.4M6.6 6.9A15 15 0 0 0 2.5 12S6 18.5 12 18.5a9 9 0 0 0 4.8-1.4M4 4l16 16M9.9 9.9a3 3 0 0 0 4.2 4.2"/>"#);
outline!(MENU_PUT_BACK, r#"<path d="M9.5 6.5 6 10l3.5 3.5"/><path d="M6 10h8.5a4.5 4.5 0 0 1 0 9H10"/>"#);
outline!(MENU_DELETE, r#"<path d="M4.5 6.5h15M9.5 6.5V5a1.5 1.5 0 0 1 1.5-1.5h2A1.5 1.5 0 0 1 14.5 5v1.5M6.5 6.5l.8 12.1a2 2 0 0 0 2 1.9h5.4a2 2 0 0 0 2-1.9l.8-12.1M10 11l4 4M14 11l-4 4"/>"#);
outline!(MENU_TAB, r#"<rect x="3.5" y="5.5" width="17" height="13" rx="2"/><path d="M3.5 9.5h17M9.5 5.5v4"/>"#);
outline!(MENU_FORMAT, r#"<rect x="3.5" y="12" width="17" height="7" rx="2"/><path d="M7 15.5h.01M6 12l2-6.5h8l2 6.5"/>"#);
outline!(MENU_CONVERT, r#"<path d="M4.5 9h13l-3.5-3.5M19.5 15h-13l3.5 3.5"/>"#);
outline!(MENU_MOUNT, r#"<rect x="3.5" y="13" width="17" height="6.5" rx="2"/><path d="M7 16.3h.01M12 3.5v7M9 7.5l3 3 3-3"/>"#);
