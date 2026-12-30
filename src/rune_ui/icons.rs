//! Connection center glyphs on the same 16-unit grid as Rune Kit.

use rune::Icon;

macro_rules! outline {
    ($path:literal) => {
        concat!(
            r#"<path fill="none" stroke="currentColor" stroke-width="1.2" "#,
            r#"stroke-linecap="round" stroke-linejoin="round" d=""#,
            $path,
            r#""/>"#,
        )
    };
}

// Titlebar artwork is independent of the glyphs reused by lists and toolbars.
pub(super) static NAV_LINK: Icon = Icon {
    name: "xenterm-nav-link",
    view: 16.,
    body: outline!("M6.4 5.2L8.7 2.9A3.1 3.1 0 0 1 13.1 7.3L10.8 9.6M5.2 6.4L2.9 8.7A3.1 3.1 0 0 0 7.3 13.1L9.6 10.8M6 10L10 6"),
};

pub(super) static NAV_CONSOLE: Icon = Icon {
    name: "xenterm-nav-console",
    view: 16.,
    body: outline!("M1.5 1.5H14.5V14.5H1.5ZM4 5L6.8 8L4 11M8.5 11H11.5"),
};

pub(super) static NAV_COMMANDS: Icon = Icon {
    name: "xenterm-nav-commands",
    view: 16.,
    body: outline!("M2.5 1H13.5V15H2.5ZM8.5 1V6.5L10 5L11.5 6.5V1"),
};

pub(super) static TOOLTIP_ARROW: Icon = Icon {
    name: "xenterm-tooltip-arrow",
    view: 16.,
    body: r#"<path fill="currentColor" d="M0 10L7 3Q8 2 9 3L16 10V12H0Z"/>"#,
};

pub(super) static NAV_SESSIONS: Icon = Icon {
    name: "xenterm-nav-sessions",
    view: 16.,
    body: outline!("M4 5.5L8 10.5L12 5.5"),
};

pub(super) static LINK: Icon = Icon {
    name: "xenterm-connections-link",
    view: 16.0,
    body: outline!("M6 5.5L8.5 3C11.5 0 16 4.5 13 7.5L10.5 10M5.5 6L3 8.5C0 11.5 4.5 16 7.5 13L10 10.5M5.8 10.2L10.2 5.8"),
};

pub(super) static TERMINAL: Icon = Icon {
    name: "xenterm-connections-terminal",
    view: 16.0,
    body: outline!("M1.5 1.5H14.5V14.5H1.5ZM4.5 5.5L7 8L4.5 10.5M8.5 10.5H11.5"),
};

pub(super) static BOOK: Icon = Icon {
    name: "xenterm-connections-book",
    view: 16.0,
    body: outline!("M2.5 1.5H13.5V14.5H2.5ZM7.5 1.5V7L9.25 5.5L11 7V1.5"),
};

pub(super) static WRENCH: Icon = Icon {
    name: "xenterm-connections-wrench",
    view: 16.0,
    body: outline!("M11.7 2L8.8 4.9L11.1 7.2L14 4.3C15.3 7.8 12.6 10.6 9.2 9.6L4.4 14.4L1.6 11.6L6.4 6.8C5.4 3.4 8.2 0.7 11.7 2Z"),
};

pub(super) static SETTINGS: Icon = Icon {
    name: "xenterm-connections-settings",
    view: 16.0,
    body: outline!("M6.5 1.5H9.5L10 3.5L11.3 4.3L13.3 3.8L14.7 6.2L13.2 7.3V8.7L14.7 9.8L13.3 12.2L11.3 11.7L10 12.5L9.5 14.5H6.5L6 12.5L4.7 11.7L2.7 12.2L1.3 9.8L2.8 8.7V7.3L1.3 6.2L2.7 3.8L4.7 4.3L6 3.5ZM10.3 8C10.3 11.1 5.7 11.1 5.7 8C5.7 4.9 10.3 4.9 10.3 8Z"),
};

pub(super) static CONTACTS: Icon = Icon {
    name: "xenterm-contacts",
    view: 16.0,
    body: outline!("M1 2H15V14H1ZM3 5H5M3 8H5M3 11H5M12 6C12 8.5 8.5 8.5 8.5 6C8.5 3.5 12 3.5 12 6ZM7.4 11.5C7.9 8.3 12.6 8.3 13.1 11.5"),
};

pub(super) static PREFERENCES: Icon = Icon {
    name: "xenterm-preferences",
    view: 16.0,
    body: outline!("M4.5 2H11.5L15 8L11.5 14H4.5L1 8ZM10.2 8C10.2 10.9 5.8 10.9 5.8 8C5.8 5.1 10.2 5.1 10.2 8Z"),
};

pub(super) static REFRESH: Icon = Icon {
    name: "xenterm-connections-refresh",
    view: 16.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round" d="M13 5.6C10.8 1.2 2.5 1.8 2.5 8C2.5 14.3 11 15 13.1 10M13 2.8V5.6H10.25"/>"#,
};

pub(super) static COLLAPSE: Icon = Icon {
    name: "xenterm-connections-collapse",
    view: 16.0,
    body: outline!("M2 2.5H14M2 13.5H14M8 6H14M8 10H14M5 5.5L2 8L5 10.5"),
};

pub(super) static EXPAND: Icon = Icon {
    name: "xenterm-connections-expand",
    view: 16.0,
    body: outline!("M2 2.5H14M2 13.5H14M8 6H14M8 10H14M2 5.5L5 8L2 10.5"),
};

pub(super) static IMPORT: Icon = Icon {
    name: "xenterm-connections-import",
    view: 16.0,
    body: outline!("M2 9.5V13.5H14V9.5M8 1.5V10M5 7L8 10L11 7"),
};

pub(super) static EXPORT: Icon = Icon {
    name: "xenterm-connections-export",
    view: 16.0,
    body: outline!("M2 9.5V13.5H14V9.5M8 10V1.5M5 4.5L8 1.5L11 4.5"),
};

pub(super) static KEY: Icon = Icon {
    name: "xenterm-connections-key",
    view: 16.0,
    body: outline!("M9.5 10.5C9.5 15.8 1.5 15.8 1.5 10.5C1.5 5.2 9.5 5.2 9.5 10.5ZM8.3 7.7L14.5 1.5M11 5L13 7M13 3L14.5 4.5"),
};

pub(super) static LOCAL: Icon = Icon {
    name: "xenterm-connections-local",
    view: 16.0,
    body: outline!("M8 12C7 11 3.5 8 3.5 5.8C3.5 0 12.5 0 12.5 5.8C12.5 8 9 11 8 12ZM9.3 5.8C9.3 7.5 6.7 7.5 6.7 5.8C6.7 4.1 9.3 4.1 9.3 5.8ZM4 10.8C-3 15.5 19 15.5 12 10.8"),
};

pub(super) static CLOUD: Icon = Icon {
    name: "xenterm-connections-cloud",
    view: 16.0,
    body: outline!("M4.5 12.5C0.4 12.5 0 6.5 4 6C5 0.7 12 1.6 12 6.8C15.8 7 15.8 12.5 12 12.5Z"),
};

pub(super) static MORE: Icon = Icon {
    name: "xenterm-connections-more",
    view: 16.0,
    body: concat!(
        r#"<circle cx="8" cy="3" r="1.3" fill="currentColor"/>"#,
        r#"<circle cx="8" cy="8" r="1.3" fill="currentColor"/>"#,
        r#"<circle cx="8" cy="13" r="1.3" fill="currentColor"/>"#,
    ),
};

pub(super) static GRIP: Icon = Icon {
    name: "xenterm-connections-grip",
    view: 16.0,
    body: concat!(
        r#"<circle cx="5" cy="3" r="1.1" fill="currentColor"/><circle cx="11" cy="3" r="1.1" fill="currentColor"/>"#,
        r#"<circle cx="5" cy="8" r="1.1" fill="currentColor"/><circle cx="11" cy="8" r="1.1" fill="currentColor"/>"#,
        r#"<circle cx="5" cy="13" r="1.1" fill="currentColor"/><circle cx="11" cy="13" r="1.1" fill="currentColor"/>"#,
    ),
};

pub(super) static SORT: Icon = Icon {
    name: "xenterm-connections-sort",
    view: 16.0,
    body: r#"<path fill="currentColor" d="M4 6L8 1.5L12 6ZM4 10H12L8 14.5Z"/>"#,
};

pub(super) static DISCONNECTED: Icon = Icon {
    name: "xenterm-connections-disconnected",
    view: 16.0,
    body: outline!(
        "M7.5 4.5L9 3C12 0 16 4 13 7L11.5 8.5M4.5 7.5L3 9C0 12 4 16 7 13L8.5 11.5M2 2L14 14"
    ),
};

pub(super) static SERVER: Icon = Icon {
    name: "xenterm-connections-server",
    view: 16.0,
    body: outline!("M1.5 2.5H14.5V13.5H1.5ZM1.5 8H14.5M4 5.25H5.5M4 10.75H5.5"),
};

pub(super) static MONITOR: Icon = Icon {
    name: "xenterm-connections-monitor",
    view: 16.0,
    body: outline!("M1.5 2.5H14.5V11.5H1.5ZM8 11.5V14.5M5 14.5H11"),
};

pub(super) static SERIAL: Icon = Icon {
    name: "xenterm-connections-serial",
    view: 16.0,
    body: outline!("M1.5 4H14.5L13 12H3ZM5 7H5.4M7.8 7H8.2M10.6 7H11M6.4 9.5H6.8M9.2 9.5H9.6"),
};

pub(super) static NETWORK: Icon = Icon {
    name: "xenterm-connections-network",
    view: 16.0,
    body: outline!("M6 1.5H10V5.5H6ZM8 5.5V8H3.5V10.5M8 8H12.5V10.5M1.5 10.5H5.5V14.5H1.5ZM10.5 10.5H14.5V14.5H10.5Z"),
};

pub(super) static USER: Icon = Icon {
    name: "xenterm-connections-user",
    view: 16.0,
    body: outline!("M11 5C11 9 5 9 5 5C5 1 11 1 11 5ZM2.5 14C3 8.5 13 8.5 13.5 14"),
};

pub(super) static UPLOAD: Icon = Icon {
    name: "xenterm-connections-upload",
    view: 16.0,
    body: outline!("M2.5 13.5H13.5M8 10.5V2M4.5 5.5L8 2L11.5 5.5"),
};

pub(super) static DOWNLOAD: Icon = Icon {
    name: "xenterm-connections-download",
    view: 16.0,
    body: outline!("M2.5 13.5H13.5M8 2V10.5M4.5 7L8 10.5L11.5 7"),
};

pub(super) static EDIT: Icon = Icon {
    name: "xenterm-connections-edit",
    view: 16.0,
    body: outline!("M2 14L2.8 10.2L11.5 1.5L14.5 4.5L5.8 13.2ZM9.5 3.5L12.5 6.5"),
};

pub(super) static TRASH: Icon = Icon {
    name: "xenterm-connections-trash",
    view: 16.0,
    body: outline!("M2 4H14M6 4V1.5H10V4M3.5 4L4 14H12L12.5 4M6.5 7V11M9.5 7V11"),
};

pub(super) static ARROW_UP: Icon = Icon {
    name: "xenterm-connections-arrow-up",
    view: 16.0,
    body: outline!("M8 14V2M3 7L8 2L13 7"),
};

pub(super) static SPLIT: Icon = Icon {
    name: "xenterm-connections-split",
    view: 16.0,
    body: outline!("M1.5 2.5H14.5V13.5H1.5ZM8 2.5V13.5"),
};

pub(super) static SPLIT_DOWN: Icon = Icon {
    name: "xenterm-split-down",
    view: 16.0,
    body: outline!("M1.5 2.5H14.5V13.5H1.5ZM1.5 8H14.5"),
};

pub(super) static ENLARGE_PANE: Icon = Icon {
    name: "xenterm-enlarge-pane",
    view: 16.,
    body: outline!("M2 6V2H6M10 2H14V6M14 10V14H10M6 14H2V10"),
};

pub(super) static RESTORE_PANES: Icon = Icon {
    name: "xenterm-restore-panes",
    view: 16.,
    body: outline!("M6 2V6H2M14 6H10V2M10 14V10H14M2 10H6V14"),
};

pub(super) static SEND: Icon = Icon {
    name: "xenterm-connections-send",
    view: 16.0,
    body: outline!("M1.5 6.5L14.5 1.5L9.5 14.5L7 9ZM7 9L14.5 1.5"),
};

pub(super) static ACTIVITY: Icon = Icon {
    name: "xenterm-connections-activity",
    view: 16.0,
    body: outline!("M1 8H4.5L7 2L10 14L12 8H15"),
};

pub(super) static TUNNEL: Icon = Icon {
    name: "xenterm-connections-tunnel",
    view: 16.0,
    body: outline!(
        "M1.5 14V8C1.5 -0.5 14.5 -0.5 14.5 8V14H11V8C11 4 5 4 5 8V14ZM8 10V11M8 13.5V14.5"
    ),
};
