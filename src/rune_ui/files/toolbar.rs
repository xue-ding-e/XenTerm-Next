use super::*;
use theme::TOOL;

#[derive(Clone, Copy)]
enum Action {
    Home,
    Back,
    Forward,
    Parent,
    Refresh,
    Hidden,
    Search,
    Upload,
    View,
    Folder,
    File,
}

// Keep display order independent of which actions survive a narrower dock.
use Action::*;
const ACTIONS: [(Action, usize); 11] = [
    (Home, 4),
    (Back, 10),
    (Forward, 11),
    (Parent, 2),
    (Refresh, 3),
    (Hidden, 9),
    (Search, 6),
    (Upload, 5),
    (View, 7),
    (Folder, 8),
    (File, 1),
];

impl Action {
    fn appearance(self, view: &SftpTabState) -> (&'static str, &'static Icon, bool, bool) {
        let ui = &view.ui;
        let offline = view.path.is_empty();
        match self {
            Home => ("主目录", &HOME, false, false),
            Back => (
                "后退",
                &glyphs::CHEVRON_LEFT,
                false,
                !view.browser.can_go_back(),
            ),
            Forward => (
                "前进",
                &glyphs::CHEVRON_RIGHT,
                false,
                !view.browser.can_go_forward(),
            ),
            Parent => ("上级目录", &icons::ARROW_UP, false, view.directory() == "/"),
            Refresh => ("刷新", &icons::REFRESH, false, false),
            Hidden if ui.hide_dotfiles => ("显示隐藏文件", &glyphs::EYE_OFF, true, false),
            Hidden => ("隐藏点文件", &glyphs::EYE, false, false),
            Search => ("搜索", &glyphs::SEARCH, ui.searching, false),
            Upload => ("上传文件", &icons::UPLOAD, false, offline),
            View => (
                if ui.list {
                    "树形视图"
                } else {
                    "列表视图"
                },
                &LIST,
                ui.list,
                false,
            ),
            Folder => ("新建文件夹", &glyphs::FOLDER, false, offline),
            File => ("新建文件", &glyphs::PLUS, false, offline),
        }
    }

    fn run(self, s: &mut State, tx: &mut rune::Tx) {
        let Some(v) = s.active_sftp_view_mut() else {
            return;
        };
        v.ui.overflow = None;
        v.ui.menu = None;
        v.ui.columns_open = false;
        if self.appearance(v).3 {
            return;
        }
        match self {
            Home => s.files_navigate(Destination::Home),
            Parent => s.files_navigate(Destination::Parent),
            Back | Forward => s.files_navigate(Destination::History(matches!(self, Forward))),
            Refresh => s.refresh_sftp(),
            Hidden => v.ui.hide_dotfiles = !v.ui.hide_dotfiles,
            Search => {
                v.ui.searching = !v.ui.searching;
                v.ui.collapsed = false;
                if v.ui.searching {
                    if let Some(tab) = &s.selected {
                        tx.focus_in(format!("sftp-search-{tab}"), "input", true);
                    }
                }
            }
            Upload => {
                if let Some(paths) = rfd::FileDialog::new().pick_files() {
                    s.upload_sftp_files(&paths);
                }
            }
            View => v.ui.list = !v.ui.list,
            Folder => s.request_file_action(FileAction::NewFolder, None),
            File => s.request_file_action(FileAction::NewFile, None),
        }
    }
}

fn key(tab: &str) -> String {
    format!("sftp-overflow-{tab}")
}

pub(super) fn bar(view: &SftpTabState, kit: &Kit, tab: &str, width: f32) -> El {
    // Leave a point for fractional scale snapping. Reserve a complete slot for More.
    let available = (width - 1.).max(0.);
    let slots = ((available + 3.) / (TOOL + 3.)).floor() as usize;
    let full = ACTIONS.len();
    let capacity = if slots >= full {
        full
    } else {
        // Keep Hidden in the menu too, even when both history actions are disabled.
        slots.saturating_sub(1).min(8)
    };
    let visible = view.ui.overflow.unwrap_or(full).min(capacity);
    let count = (visible + 1).min(full) as f32;
    let gap = ((available - TOOL * count) / (count - 1.).max(1.)).clamp(3., 6.);
    let mut tools = row().key("sftp-tools").w_full().h(44.).center_y().gap(gap);
    for (action, rank) in ACTIONS {
        if rank > visible {
            continue;
        }
        let (label, glyph, active, disabled) = action.appearance(view);
        let mut button = theme::icon_tool(label, glyph).side(TOOL).disabled(disabled);
        if active {
            button = button.skin_with(|b| b.fill(theme::selected()).icon(theme::accent()));
        }
        tools = tools.child(
            button
                .on_press(move |s: &mut State, tx: &mut rune::Tx| action.run(s, tx))
                .build(kit),
        );
    }
    if visible < full {
        let open = view.ui.overflow.is_some();
        let mut more = theme::icon_tool("更多文件操作", &icons::MORE).side(TOOL);
        if open || view.ui.hide_dotfiles {
            more = more.skin_with(|b| b.fill(theme::selected()).icon(theme::accent()));
        }
        let trigger = more
            .on_press(move |s: &mut State| {
                if let Some(v) = s.active_sftp_view_mut() {
                    v.ui.menu = None;
                    v.ui.columns_open = false;
                    v.ui.overflow = (!open).then_some(visible);
                }
            })
            .build(kit);
        tools = tools.child(
            Menu::new(key(tab))
                .open(open)
                .trigger(trigger)
                .build_trigger(kit),
        );
    }
    tools.child(theme::rule())
}

pub(super) fn overlay(
    view: &SftpTabState,
    kit: &Kit,
    tab: &str,
    visible: usize,
    layer: &mut Vec<El>,
) {
    let id = tab.to_owned();
    let mut menu = Menu::new(key(tab))
        .open(true)
        .placement(rune_kit::Placement::BottomEnd)
        .min_width(144.)
        .padding(4.)
        .surface_fill(Color::srgb(0x303030))
        .border_color(Color::srgb(0x444444))
        .on_close(move |s: &mut State| {
            if let Some(v) = s.sftp_views.get_mut(&id) {
                v.ui.overflow = None;
            }
        });
    for (action, rank) in ACTIONS {
        if rank <= visible {
            continue;
        }
        let (label, glyph, _, disabled) = action.appearance(view);
        menu = menu.item(
            MenuItem::new(label)
                .icon(glyph)
                .aria_disabled(disabled)
                .on_select_tx(move |s: &mut State, tx| action.run(s, tx)),
        );
    }
    menu.build_overlay(kit, layer);
}
