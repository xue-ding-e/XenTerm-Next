use super::*;
use theme::TOOL;

#[derive(Clone, Copy, Debug)]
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
            Home => (t("主目录", "Home directory"), &HOME, false, false),
            Back => (
                t("后退", "Back"),
                &glyphs::CHEVRON_LEFT,
                false,
                !view.browser.can_go_back(),
            ),
            Forward => (
                t("前进", "Forward"),
                &glyphs::CHEVRON_RIGHT,
                false,
                !view.browser.can_go_forward(),
            ),
            Parent => (
                t("上级目录", "Parent directory"),
                &icons::ARROW_UP,
                false,
                view.directory() == "/",
            ),
            Refresh => (t("刷新", "Refresh"), &icons::REFRESH, false, false),
            Hidden if ui.hide_dotfiles => (
                t("显示隐藏文件", "Show hidden files"),
                &glyphs::EYE_OFF,
                true,
                false,
            ),
            Hidden => (t("隐藏点文件", "Hide dotfiles"), &glyphs::EYE, false, false),
            Search => (
                t("搜索", "Search files"),
                &glyphs::SEARCH,
                ui.searching,
                false,
            ),
            Upload => (
                t("上传文件", "Upload files"),
                &icons::UPLOAD,
                false,
                offline,
            ),
            View => (
                if ui.list {
                    t("树形视图", "Tree view")
                } else {
                    t("列表视图", "List view")
                },
                &LIST,
                ui.list,
                false,
            ),
            Folder => (
                t("新建文件夹", "New folder"),
                &glyphs::FOLDER,
                false,
                offline,
            ),
            File => (t("新建文件", "New file"), &glyphs::PLUS, false, offline),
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

pub(super) fn tool(
    label: &'static str,
    glyph: &'static Icon,
    active: bool,
) -> rune_kit::IconButton {
    theme::icon_tool(label, glyph)
        .side(TOOL)
        .skin_with(move |b| {
            if active {
                b.fill(theme::selected())
                    .icon(Color::srgb(0x78e8a7))
                    .ring(Some((1., theme::accent())))
            } else {
                b.fill(Color::srgb(0x2b2e31))
                    .icon(theme::ink())
                    .ring(Some((1., edge())))
            }
        })
}

fn tool_layout(width: f32, overflow: Option<usize>) -> (usize, f32) {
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
    let visible = overflow.unwrap_or(full).min(capacity);
    let count = (visible + 1).min(full) as f32;
    let gap = ((available - TOOL * count) / (count - 1.).max(1.)).clamp(3., 6.);
    (visible, gap)
}

#[test]
fn tools_fit_fractional_widths_and_keep_more_while_open() {
    assert_eq!(TOOL, 24.);
    assert_eq!(tool_layout(294.75, None).0, 8);
    assert_eq!(tool_layout(295., None).0, ACTIONS.len());
    assert_eq!(tool_layout(340., Some(8)).0, 8);
    for quarter_points in 100..=1600 {
        let width = quarter_points as f32 / 4.;
        for open in [None, Some(8)] {
            let (visible, gap) = tool_layout(width, open);
            let buttons = ACTIONS.iter().filter(|(_, rank)| *rank <= visible).count();
            assert_eq!(buttons, visible);
            let slots = (buttons + 1).min(ACTIONS.len()) as f32;
            assert!((3.0..=6.0).contains(&gap));
            assert!(slots * TOOL + (slots - 1.) * gap <= width - 0.99);
        }
    }
}

pub(super) fn bar(view: &SftpTabState, kit: &Kit, tab: &str, width: f32) -> El {
    let (visible, gap) = tool_layout(width, view.ui.overflow);
    let mut tools = row().key("sftp-tools").w_full().h(44.).center_y().gap(gap);
    for (action, rank) in ACTIONS {
        if rank > visible {
            continue;
        }
        let (label, glyph, active, disabled) = action.appearance(view);
        let button = tool(label, glyph, active).disabled(disabled);
        tools = tools.child(
            button
                .on_press(move |s: &mut State, tx: &mut rune::Tx| action.run(s, tx))
                .build(kit)
                .key(format!("sftp-tool-{action:?}")),
        );
    }
    if visible < ACTIONS.len() {
        let open = view.ui.overflow.is_some();
        let more = tool(
            t("更多文件操作", "More file actions"),
            &icons::MORE,
            open || view.ui.hide_dotfiles,
        );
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
    tools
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
        .min_width(if is_en() { 180. } else { 144. })
        .padding(4.)
        .surface_fill(Color::srgb(0x303030))
        .border_color(edge())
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
