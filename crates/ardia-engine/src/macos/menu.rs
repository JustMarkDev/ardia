mod profiles;

pub use profiles::ProfileEntry;
use std::ffi::c_char;

use serde::Serialize;
use serde_json::Value;

use super::{call_json, ensure_bridge_host, ffi};
use crate::error::{EngineError, EngineResult};
use crate::types::Modifiers;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Shortcut {
    pub key: String,
    pub modifiers: u32,
}

impl Shortcut {
    pub fn new(key: &str, modifiers: Modifiers) -> Self {
        Self {
            key: key.to_owned(),
            modifiers: modifiers.chord().0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MenuRole {
    Edit,
    Services,
    Windows,
    Help,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandItem {
    pub title: String,
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arg: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<Shortcut>,
    pub hidden: bool,
    pub alternate: bool,
    pub enabled: bool,
    pub checked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swatch: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StandardItem {
    pub title: String,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<Shortcut>,
    pub hidden: bool,
    pub alternate: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Menu {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<MenuRole>,
    pub hidden: bool,
    pub items: Vec<MenuItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MenuItem {
    Command(CommandItem),
    Standard(StandardItem),
    Submenu(Menu),
    Separator,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MenuBar {
    pub menus: Vec<Menu>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MenuEntry {
    pub id: String,
    pub title: String,
    pub current: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MenuBookmark {
    pub id: String,
    pub title: String,
    pub url: Option<String>,
    pub children: Option<Vec<MenuBookmark>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MenuBookmarks {
    pub recent: Vec<MenuBookmark>,
    pub bar: Vec<MenuBookmark>,
    pub other: Vec<MenuBookmark>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuContext {
    pub app_name: String,
    pub profiles: Vec<ProfileEntry>,
    pub windows: Vec<MenuEntry>,
    pub recently_closed: Vec<MenuEntry>,
    pub recently_closed_groups: Vec<MenuEntry>,
    pub extensions: Vec<MenuEntry>,
    pub bookmarks: MenuBookmarks,
    pub bookmarks_hidden: bool,
    pub show_onboarding: bool,
    pub video_tour: bool,
}

const CMD: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const OPT: Modifiers = Modifiers::OPTION;
const CTRL: Modifiers = Modifiers::CONTROL;
const FN: Modifiers = Modifiers::FUNCTION;

const UP: &str = "\u{F700}";
const DOWN: &str = "\u{F701}";
const LEFT: &str = "\u{F702}";
const RIGHT: &str = "\u{F703}";
const F7: &str = "\u{F70A}";
const F12: &str = "\u{F70F}";
const PAGE_UP: &str = "\u{F72C}";
const PAGE_DOWN: &str = "\u{F72D}";
const BACKSPACE: &str = "\u{8}";
const RETURN: &str = "\u{D}";
const TAB: &str = "\u{9}";

fn command(title: &str, id: &str) -> CommandItem {
    CommandItem {
        title: title.to_owned(),
        command: id.to_owned(),
        arg: None,
        shortcut: None,
        hidden: false,
        alternate: false,
        enabled: true,
        checked: false,
        swatch: None,
    }
}

impl CommandItem {
    fn key(mut self, key: &str, modifiers: Modifiers) -> Self {
        self.shortcut = Some(Shortcut::new(key, modifiers));
        self
    }

    fn arg(mut self, arg: &str) -> Self {
        self.arg = Some(arg.to_owned());
        self
    }

    fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }

    fn alternate(mut self) -> Self {
        self.alternate = true;
        self
    }

    fn checked(mut self, current: bool) -> Self {
        self.checked = current;
        self
    }

    fn item(self) -> MenuItem {
        MenuItem::Command(self)
    }
}

fn standard(title: &str, action: &str) -> StandardItem {
    StandardItem {
        title: title.to_owned(),
        action: action.to_owned(),
        target: None,
        shortcut: None,
        hidden: false,
        alternate: false,
    }
}

impl StandardItem {
    fn key(mut self, key: &str, modifiers: Modifiers) -> Self {
        self.shortcut = Some(Shortcut::new(key, modifiers));
        self
    }

    fn app(mut self) -> Self {
        self.target = Some("app".to_owned());
        self
    }

    fn menu_target(mut self) -> Self {
        self.target = Some("menu".to_owned());
        self
    }

    fn alternate(mut self) -> Self {
        self.alternate = true;
        self
    }

    fn item(self) -> MenuItem {
        MenuItem::Standard(self)
    }
}

fn submenu(title: &str, items: Vec<MenuItem>) -> MenuItem {
    hidden_submenu(title, items, false)
}

fn hidden_submenu(title: &str, items: Vec<MenuItem>, hidden: bool) -> MenuItem {
    MenuItem::Submenu(Menu {
        title: title.to_owned(),
        role: None,
        hidden,
        items,
    })
}

fn menu(title: &str, role: Option<MenuRole>, items: Vec<MenuItem>) -> Menu {
    Menu {
        title: title.to_owned(),
        role,
        hidden: false,
        items,
    }
}

fn header(title: &str) -> MenuItem {
    let mut item = command(title, "noop");
    item.enabled = false;
    item.item()
}

fn sep() -> MenuItem {
    MenuItem::Separator
}

fn entries(list: &[MenuEntry], id: &str) -> Vec<MenuItem> {
    list.iter()
        .map(|entry| {
            command(&entry.title, id)
                .arg(&entry.id)
                .checked(entry.current)
                .item()
        })
        .collect()
}

fn has_group_links(nodes: &[MenuBookmark]) -> bool {
    nodes.iter().any(|node| match &node.children {
        Some(children) => has_group_links(children),
        None => {
            let url = node.url.as_deref().unwrap_or("").to_ascii_lowercase();
            url.starts_with("http://") || url.starts_with("https://")
        }
    })
}

fn bookmark_rows(nodes: &[MenuBookmark], holds_arc_holders: bool) -> Vec<MenuItem> {
    nodes
        .iter()
        .map(|node| match &node.children {
            Some(children) => bookmark_folder(
                &node.title,
                children,
                Some(&node.id),
                holds_arc_holders && node.title.ends_with(" (Arc)"),
                false,
            ),
            None => {
                let title = if node.title.is_empty() {
                    node.url.as_deref().unwrap_or("")
                } else {
                    node.title.as_str()
                };
                command(title, "openBookmark").arg(&node.id).item()
            }
        })
        .collect()
}

fn bookmark_folder(
    title: &str,
    children: &[MenuBookmark],
    id: Option<&str>,
    arc_holder: bool,
    holds_arc_holders: bool,
) -> MenuItem {
    let mut items = bookmark_rows(children, holds_arc_holders);
    if children.is_empty() {
        items.push(header("Empty"));
    }
    if let Some(id) = id.filter(|_| has_group_links(children)) {
        items.push(sep());
        items.push(
            command("Add to Sidebar as Group", "addFolderToSidebar")
                .arg(id)
                .item(),
        );
        let holds_folders = children
            .iter()
            .any(|child| child.children.as_deref().is_some_and(has_group_links));
        if arc_holder && holds_folders {
            items.push(
                command("Restore Arc Folders as Groups", "restoreArcFolders")
                    .arg(id)
                    .item(),
            );
        }
    }
    submenu(title, items)
}

fn bookmark_lists(bookmarks: &MenuBookmarks) -> Vec<MenuItem> {
    let mut items = vec![sep()];
    if !bookmarks.recent.is_empty() {
        items.push(header("Recent Bookmarks"));
        items.extend(bookmark_rows(&bookmarks.recent, false));
        items.push(sep());
    }
    items.push(bookmark_folder(
        "Bookmarks Bar",
        &bookmarks.bar,
        None,
        false,
        true,
    ));
    items.push(bookmark_folder(
        "Other Bookmarks",
        &bookmarks.other,
        None,
        false,
        false,
    ));
    items
}

pub fn dia_menu_bar(context: &MenuContext) -> MenuBar {
    let app = if context.app_name.is_empty() {
        "Ardia"
    } else {
        context.app_name.as_str()
    };
    let many_profiles = context.profiles.len() > 1;
    let app_menu = menu(
        app,
        None,
        vec![
            command(&format!("About {app}"), "about").item(),
            command("Check for Updates…", "checkForUpdates").item(),
            sep(),
            command("Settings…", "openSettings").key(",", CMD).item(),
            command("Import from Another Browser…", "importBrowserData").item(),
            sep(),
            MenuItem::Submenu(menu("Services", Some(MenuRole::Services), Vec::new())),
            sep(),
            standard(&format!("Hide {app}"), "hide:")
                .app()
                .key("h", CMD)
                .item(),
            standard("Hide Others", "hideOtherApplications:")
                .app()
                .key("h", OPT | CMD)
                .item(),
            standard("Show All", "unhideAllApplications:").app().item(),
            sep(),
            command(&format!("Quit {app}"), "quit").key("q", CMD).item(),
        ],
    );
    let file = menu(
        "File",
        None,
        vec![
            command("New Tab", "newTab").key("t", CMD).item(),
            command("New Tab in Group", "newTabInGroup")
                .key("t", OPT | CMD)
                .item(),
            command("New Window", "newWindow").key("n", CMD).item(),
            command("New Incognito Window", "newIncognitoWindow")
                .key("n", SHIFT | CMD)
                .item(),
            command("New Little Ardia Window", "newLittleArdia")
                .key("n", OPT | CMD)
                .item(),
            hidden_submenu(
                "New Little Ardia Window in Profile",
                profiles::entries(&context.profiles, "newLittleArdia"),
                !many_profiles,
            ),
            command(
                "Open Links from Other Apps in Main Window",
                "toggleOpenLinksInLittleArdia",
            )
            .hidden()
            .item(),
            command("Reopen Closed Tab", "reopenClosedTab")
                .key("t", SHIFT | CMD)
                .item(),
            command("Reopen Closed Window", "reopenClosedWindow").item(),
            command("Open File…", "openFile").key("o", CMD).item(),
            sep(),
            command("Open Command Bar", "focusCommandBar")
                .key("l", CMD)
                .item(),
            sep(),
            command("Close Window", "closeWindow")
                .key("w", SHIFT | CMD)
                .item(),
            command("Close Tab", "closeTab").key("w", CMD).item(),
            command("Close All Tabs", "closeAllTabs")
                .key("k", SHIFT | CMD)
                .item(),
            command("Close Duplicate Tabs", "closeDuplicateTabs").item(),
            command("Clean Up Tabs", "cleanUpTabs")
                .key("k", OPT | CMD)
                .item(),
            sep(),
            command("Save Page As…", "savePage").item(),
            command("Install Page as App…", "installPageAsApp").item(),
            submenu(
                "Share",
                vec![command("Share…", "share").key("s", OPT | CMD).item(), sep()],
            ),
            command("Email Page Location", "emailPageLocation")
                .key("i", SHIFT | CMD)
                .hidden()
                .item(),
            command("Print…", "print").key("p", CMD).item(),
            command("Print Using System Dialog…", "printWithSystemDialog")
                .key("p", OPT | CMD)
                .item(),
        ],
    );
    let edit = menu(
        "Edit",
        Some(MenuRole::Edit),
        vec![
            standard("Undo", "undo:").key("z", CMD).item(),
            standard("Redo", "redo:").key("z", SHIFT | CMD).item(),
            sep(),
            standard("Cut", "cut:").key("x", CMD).item(),
            standard("Copy", "copy:").key("c", CMD).item(),
            command("Copy URL", "copyUrl").key("c", SHIFT | CMD).item(),
            command("Copy URL as Markdown", "copyUrlAsMarkdown")
                .key("c", OPT | SHIFT | CMD)
                .item(),
            standard("Paste", "paste:").key("v", CMD).item(),
            standard("Paste and Match Style", "pasteAndMatchStyle:")
                .menu_target()
                .key("v", SHIFT | CMD)
                .item(),
            standard("Delete", "delete:").item(),
            standard("Select All", "selectAll:").key("a", CMD).item(),
            sep(),
            submenu(
                "Find",
                vec![
                    command("Find…", "findInPage").key("f", CMD).item(),
                    command("Find and Replace…", "findAndReplace")
                        .key("f", OPT | CMD)
                        .item(),
                    command("Find Next", "findNext").key("g", CMD).item(),
                    command("Find Previous", "findPrevious")
                        .key("g", SHIFT | CMD)
                        .item(),
                    command("Use Selection for Find", "useSelectionForFind")
                        .key("e", CMD)
                        .item(),
                    command("Jump to Selection", "jumpToSelection")
                        .key("j", CMD)
                        .item(),
                ],
            ),
            command("Capture…", "capture").key("2", SHIFT | CMD).item(),
            command("Capture Visible Page", "captureVisiblePage")
                .key("1", SHIFT | CMD)
                .item(),
            command("Capture Full Page", "captureFullPage").item(),
            submenu(
                "Spelling and Grammar",
                vec![
                    standard("Show Spelling and Grammar", "showGuessPanel:")
                        .key(":", CMD)
                        .item(),
                    standard("Check Document Now", "checkSpelling:")
                        .key(";", CMD)
                        .item(),
                    sep(),
                    standard(
                        "Check Spelling While Typing",
                        "toggleContinuousSpellChecking:",
                    )
                    .item(),
                    standard("Check Grammar With Spelling", "toggleGrammarChecking:").item(),
                    standard(
                        "Correct Spelling Automatically",
                        "toggleAutomaticSpellingCorrection:",
                    )
                    .item(),
                ],
            ),
            submenu(
                "Substitutions",
                vec![
                    standard("Show Substitutions", "orderFrontSubstitutionsPanel:").item(),
                    sep(),
                    standard("Smart Copy/Paste", "toggleSmartInsertDelete:").item(),
                    standard("Smart Quotes", "toggleAutomaticQuoteSubstitution:").item(),
                    standard("Smart Dashes", "toggleAutomaticDashSubstitution:").item(),
                    standard("Smart Links", "toggleAutomaticLinkDetection:").item(),
                    standard("Data Detectors", "toggleAutomaticDataDetection:").item(),
                    standard("Text Replacement", "toggleAutomaticTextReplacement:").item(),
                ],
            ),
            submenu(
                "Transformations",
                vec![
                    standard("Make Upper Case", "uppercaseWord:").item(),
                    standard("Make Lower Case", "lowercaseWord:").item(),
                    standard("Capitalize", "capitalizeWord:").item(),
                ],
            ),
            submenu(
                "Speech",
                vec![
                    standard("Start Speaking", "startSpeaking:").item(),
                    standard("Stop Speaking", "stopSpeaking:").item(),
                ],
            ),
            submenu(
                "AutoFill",
                vec![
                    command("Contact…", "autofill").arg("contact").item(),
                    command("Passwords…", "autofill").arg("passwords").item(),
                    command("Credit Card…", "autofill").arg("creditCard").item(),
                ],
            ),
        ],
    );
    let view = menu(
        "View",
        None,
        vec![
            submenu(
                "Appearance",
                vec![
                    command("Automatic", "setAppearance").arg("auto").item(),
                    command("Light", "setAppearance").arg("light").item(),
                    command("Dark", "setAppearance").arg("dark").item(),
                ],
            ),
            command("Stop", "stop").key(".", CMD).item(),
            command("Refresh", "reload").key("r", CMD).item(),
            command("Force Refresh the Page", "forceReload")
                .key("r", SHIFT | CMD)
                .alternate()
                .item(),
            sep(),
            submenu(
                "Browser Layout",
                vec![
                    command("Sidebar on Left", "setTabLayout")
                        .arg("sidebarLeft")
                        .item(),
                    command("Sidebar on Right", "setTabLayout")
                        .arg("sidebarRight")
                        .item(),
                    command("Top Tab Bar", "setTabLayout").arg("top").item(),
                    command("Show Tabs in Sidebar", "toggleTabLayout")
                        .key("s", SHIFT | CMD)
                        .item(),
                    sep(),
                    command("Show Address Bar in Sidebar", "toggleAddressBar").item(),
                    command("Compact Toolbar", "toggleCompactToolbar").item(),
                    command("Show Full URL", "toggleFullUrl").item(),
                    command("Adaptive Dark Mode", "toggleAdaptiveDarkMode").item(),
                    command(
                        "Adaptive Dark Mode for This Site",
                        "toggleAdaptiveDarkModeForSite",
                    )
                    .item(),
                    sep(),
                    command("Auto-Hide Tabs", "toggleSidebar")
                        .key("s", CMD)
                        .item(),
                    command("Minimalism Mode", "toggleMinimalism")
                        .key("m", CTRL | CMD)
                        .item(),
                    hidden_submenu(
                        "Show Bookmarks Bar",
                        vec![
                            command("Always", "setBookmarksBar").arg("always").item(),
                            command("On New Tab Only", "setBookmarksBar")
                                .arg("newTab")
                                .item(),
                            command("Never", "setBookmarksBar").arg("never").item(),
                            sep(),
                            command("Toggle Bookmarks Bar", "toggleBookmarksBar")
                                .key("b", SHIFT | CMD)
                                .item(),
                        ],
                        context.bookmarks_hidden,
                    ),
                    command("Collapse Pinned Tabs", "togglePinnedFold").item(),
                ],
            ),
            submenu(
                "Split View",
                vec![
                    command("Open Split Pane", "openSplitPane")
                        .key("=", CTRL | SHIFT)
                        .item(),
                    command("Open Split Pane Below", "openSplitPaneBelow")
                        .key("-", CTRL | SHIFT)
                        .item(),
                    command("Focus Next Split Pane", "focusNextPane")
                        .key("]", CTRL | SHIFT)
                        .item(),
                    command("Focus Previous Split Pane", "focusPreviousPane")
                        .key("[", CTRL | SHIFT)
                        .item(),
                    command("Move Split Pane Left", "moveSplitPaneLeft")
                        .key(LEFT, CTRL | OPT)
                        .item(),
                    command("Move Split Pane Right", "moveSplitPaneRight")
                        .key(RIGHT, CTRL | OPT)
                        .item(),
                    command("Move Split Pane Up", "moveSplitPaneUp")
                        .key(UP, CTRL | OPT)
                        .item(),
                    command("Move Split Pane Down", "moveSplitPaneDown")
                        .key(DOWN, CTRL | OPT)
                        .item(),
                ],
            ),
            sep(),
            command("Cast…", "cast").item(),
            command("Open Page in WebKit", "togglePageEngine").item(),
            command("Show Reader", "toggleReader")
                .key("r", OPT | CMD)
                .item(),
            sep(),
            command("Zoom to Actual Size", "zoomReset")
                .key("0", CMD)
                .item(),
            command("Zoom In", "zoomIn").key("+", CMD).item(),
            command("Zoom Out", "zoomOut").key("-", CMD).item(),
            sep(),
            submenu(
                "Hide Elements",
                vec![
                    command("Hide Element…", "hideElement")
                        .key("h", SHIFT | CMD)
                        .item(),
                    command("Hidden Elements on This Site…", "showHiddenElements")
                        .key("u", SHIFT | CMD)
                        .item(),
                ],
            ),
            sep(),
            standard("Enter Full Screen", "toggleFullScreen:")
                .key("f", FN)
                .item(),
            sep(),
            submenu(
                "Developer",
                vec![
                    command("View Source", "viewSource")
                        .key("u", OPT | CMD)
                        .item(),
                    command("Developer Tools", "devTools")
                        .key("i", OPT | CMD)
                        .item(),
                    command("Inspect Elements", "inspectElements")
                        .key("c", OPT | CMD)
                        .item(),
                    command("JavaScript Console", "javaScriptConsole")
                        .key("j", OPT | CMD)
                        .item(),
                    command(
                        "Allow JavaScript from Apple Events",
                        "toggleJavaScriptFromAppleEvents",
                    )
                    .item(),
                    command("Toggle Developer Tools", "toggleDevTools")
                        .key(F12, Modifiers::NONE)
                        .hidden()
                        .item(),
                    command("Caret Browsing", "caretBrowsing")
                        .key(F7, Modifiers::NONE)
                        .hidden()
                        .item(),
                ],
            ),
        ],
    );
    let mut tab_items = vec![
        command("Go Back", "back").key("[", CMD).item(),
        command("Go Forward", "forward").key("]", CMD).item(),
        sep(),
        command("Next Tab", "nextTab").key("]", SHIFT | CMD).item(),
        command("Previous Tab", "previousTab")
            .key("[", SHIFT | CMD)
            .item(),
        command("Move Tab Down", "moveTabDown")
            .key(PAGE_DOWN, CTRL | SHIFT)
            .hidden()
            .item(),
        command("Move Tab Up", "moveTabUp")
            .key(PAGE_UP, CTRL | SHIFT)
            .hidden()
            .item(),
        command("Search Tabs…", "searchTabs")
            .key("a", SHIFT | CMD)
            .item(),
        command("Sort Tabs by Site", "sortTabs")
            .arg("site")
            .hidden()
            .item(),
        command("Sort Tabs by Title", "sortTabs")
            .arg("title")
            .hidden()
            .item(),
        command("Tab Switcher (forward)", "tabSwitcher")
            .arg("forward")
            .key(TAB, CTRL)
            .hidden()
            .item(),
        command("Tab Switcher (backward)", "tabSwitcher")
            .arg("backward")
            .key(TAB, CTRL | SHIFT)
            .hidden()
            .item(),
        command("Back to Pinned URL", "returnToPinnedUrl")
            .key(RETURN, CMD)
            .hidden()
            .item(),
    ];
    for n in 1..=8 {
        let digit = n.to_string();
        tab_items.push(
            command(&format!("Select Tab {n}"), "selectTab")
                .arg(&digit)
                .key(&digit, CMD)
                .hidden()
                .item(),
        );
    }
    tab_items.extend([
        command("Select Last Tab", "selectLastTab")
            .key("9", CMD)
            .hidden()
            .item(),
        sep(),
        command("Move to Top Apps", "togglePin").item(),
        command("Move to Pinned", "togglePinnedRow")
            .key("d", OPT | SHIFT | CMD)
            .item(),
        command("Duplicate", "duplicateTab").item(),
        command("New Group with Tab", "newGroupWithTabs")
            .key("n", CTRL | CMD)
            .item(),
        command("Close Group", "closeTabGroup")
            .key("w", CTRL | CMD)
            .hidden()
            .item(),
        sep(),
        submenu(
            "Move to Profile",
            profiles::entries(&context.profiles, "moveTabToProfile"),
        ),
        submenu("Move to Window", {
            let mut items = entries(&context.windows, "moveTabToWindow");
            if !items.is_empty() {
                items.push(sep());
            }
            items.push(command("New Window", "moveTabToWindow").arg("new").item());
            items
        }),
    ]);
    if !context.bookmarks_hidden {
        tab_items.extend([
            sep(),
            command("Add to Bookmarks…", "bookmarkPage")
                .key("d", CMD)
                .item(),
        ]);
    }
    tab_items.extend([
        sep(),
        command("Rename…", "renameTab").item(),
        command("Change Icon…", "changeTabIcon").item(),
        command("Mute Tab", "toggleMute").item(),
    ]);
    let tabs = menu("Tabs", None, tab_items);
    let bookmarks = menu(
        "Bookmarks",
        None,
        vec![
            command("Bookmark This Page", "bookmarkPage")
                .key("d", CMD)
                .item(),
            command("Bookmark All Tabs…", "bookmarkAllTabs")
                .key("d", SHIFT | CMD)
                .item(),
            command("Manage Bookmarks", "manageBookmarks")
                .key("b", OPT | CMD)
                .item(),
            command("Export Bookmarks…", "exportBookmarks").item(),
        ]
        .into_iter()
        .chain(bookmark_lists(&context.bookmarks))
        .collect(),
    );
    let bookmarks = Menu {
        hidden: context.bookmarks_hidden,
        ..bookmarks
    };
    let mut history_items = vec![
        command("Show History…", "showHistory").key("y", CMD).item(),
        command("Clear Browsing Data…", "clearBrowsingData")
            .key(BACKSPACE, SHIFT | CMD)
            .item(),
        sep(),
        header("Recently Closed"),
    ];
    if context.recently_closed.is_empty() {
        history_items.push(header("Empty"));
    } else {
        history_items.extend(entries(&context.recently_closed, "restoreClosed"));
    }
    if !context.recently_closed_groups.is_empty() {
        history_items.extend([sep(), header("Recently Closed Groups")]);
        history_items.extend(entries(&context.recently_closed_groups, "restoreClosed"));
    }
    history_items.extend([
        sep(),
        command("Clear Recently Closed", "clearRecentlyClosed").item(),
    ]);
    let history = menu("History", None, history_items);
    let mut extension_items = entries(&context.extensions, "openExtension");
    if !extension_items.is_empty() {
        extension_items.push(sep());
    }
    extension_items.extend([
        command("Manage Extensions…", "manageExtensions").item(),
        command("Add Extension…", "addExtension").item(),
        command("Pin Extensions…", "pinExtensions").hidden().item(),
    ]);
    let extensions = menu("Extensions", None, extension_items);
    let mut profile_items: Vec<MenuItem> = context
        .profiles
        .iter()
        .flat_map(|entry| {
            let mut alternate = entry.command("newWindow").key("", OPT).alternate();
            alternate.title.push_str(" ↗");
            [
                entry.command("switchProfile").checked(entry.current).item(),
                alternate.item(),
            ]
        })
        .collect();
    if !profile_items.is_empty() {
        profile_items.push(sep());
    }
    profile_items.extend([
        command("Next Profile", "nextProfile")
            .key(RIGHT, OPT | CMD)
            .item(),
        command("Previous Profile", "previousProfile")
            .key(LEFT, OPT | CMD)
            .item(),
        sep(),
        command("New Profile…", "newProfile").item(),
    ]);
    let window = menu(
        "Window",
        Some(MenuRole::Windows),
        vec![
            standard("Minimize", "performMiniaturize:")
                .key("m", CMD)
                .item(),
            standard("Minimize All", "miniaturizeAll:")
                .app()
                .key("m", OPT | CMD)
                .alternate()
                .item(),
            standard("Zoom", "performZoom:").item(),
            standard("Arrange in Front", "arrangeInFront:").app().item(),
            command("Keep Window on Top", "toggleKeepOnTop").item(),
            sep(),
            command("Downloads", "downloads")
                .key("j", SHIFT | CMD)
                .item(),
            command("Task Manager", "taskManager").item(),
            command("Merge All Windows", "mergeAllWindows").item(),
            sep(),
            hidden_submenu("Profiles", profile_items, !many_profiles),
            command("Show Profiles Menu", "openProfileMenu")
                .key("m", SHIFT | CMD)
                .hidden()
                .item(),
        ],
    );
    let mut help_items = vec![
        command("Report a Problem…", "reportProblem")
            .key("i", OPT | SHIFT | CMD)
            .item(),
        command("Keyboard Shortcuts", "keyboardShortcuts").item(),
        command("Tool Tour", "toolTour").item(),
        if context.video_tour {
            command("Video Tour", "videoTour").item()
        } else {
            command("Video Tour", "videoTour").hidden().item()
        },
        command("Release Notes", "releaseNotes").item(),
        sep(),
        command("Copy Diagnostics", "copyDiagnostics").item(),
        command("Copy Last Freeze", "copyLastFreeze").item(),
    ];
    if context.show_onboarding {
        help_items.extend([sep(), command("Show Onboarding", "showOnboarding").item()]);
    }
    let help = menu("Help", Some(MenuRole::Help), help_items);
    MenuBar {
        menus: vec![
            app_menu, file, edit, view, tabs, bookmarks, history, extensions, window, help,
        ],
    }
}

impl MenuBar {
    pub fn titles(&self) -> Vec<&str> {
        self.menus.iter().map(|menu| menu.title.as_str()).collect()
    }

    pub fn commands(&self) -> Vec<&CommandItem> {
        fn walk<'a>(items: &'a [MenuItem], out: &mut Vec<&'a CommandItem>) {
            for item in items {
                match item {
                    MenuItem::Command(command) => out.push(command),
                    MenuItem::Submenu(menu) => walk(&menu.items, out),
                    MenuItem::Standard(_) | MenuItem::Separator => {}
                }
            }
        }
        let mut out = Vec::new();
        for menu in &self.menus {
            walk(&menu.items, &mut out);
        }
        out
    }

    pub fn shortcut_conflicts(&self) -> Vec<String> {
        fn walk(
            items: &[MenuItem],
            seen: &mut Vec<(Shortcut, String)>,
            conflicts: &mut Vec<String>,
        ) {
            for item in items {
                let (shortcut, action) = match item {
                    MenuItem::Command(c) => (
                        c.shortcut.as_ref(),
                        format!("{}:{}", c.command, c.arg.as_deref().unwrap_or("")),
                    ),
                    MenuItem::Standard(s) => (s.shortcut.as_ref(), s.action.clone()),
                    MenuItem::Submenu(menu) => {
                        walk(&menu.items, seen, conflicts);
                        continue;
                    }
                    MenuItem::Separator => continue,
                };
                let Some(shortcut) = shortcut.filter(|s| !s.key.is_empty()) else {
                    continue;
                };
                match seen.iter().find(|(known, _)| known == shortcut) {
                    Some((_, other)) if other != &action => {
                        conflicts.push(format!("{shortcut:?}: {other} and {action}"))
                    }
                    Some(_) => {}
                    None => seen.push((shortcut.clone(), action)),
                }
            }
        }
        let mut seen = Vec::new();
        let mut conflicts = Vec::new();
        for menu in &self.menus {
            walk(&menu.items, &mut seen, &mut conflicts);
        }
        conflicts
    }

    pub fn to_json(&self) -> EngineResult<Value> {
        serde_json::to_value(self).map_err(|e| EngineError::bad_argument(e.to_string()))
    }

    pub fn install(&self) -> EngineResult<()> {
        ensure_bridge_host()?;
        call_json(
            |json: *const c_char, _| unsafe { ffi::ardia_bridge_menu_install(json) },
            self,
            false,
            || EngineError::NotStarted,
        )
        .map(|_| ())
    }

    pub fn build_and_describe(&self) -> EngineResult<Value> {
        call_json(
            |json: *const c_char, out| unsafe { ffi::ardia_bridge_menu_build_describe(json, out) },
            self,
            false,
            || EngineError::NotStarted,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn context() -> MenuContext {
        MenuContext {
            app_name: "Ardia".into(),
            profiles: vec![
                ProfileEntry {
                    id: "p1".into(),
                    title: "Personal".into(),
                    current: true,
                    swatch: 0x112233,
                },
                ProfileEntry {
                    id: "p2".into(),
                    title: "Work".into(),
                    current: false,
                    swatch: 0x778899,
                },
            ],
            windows: vec![MenuEntry {
                id: "w1".into(),
                title: "GitHub".into(),
                current: false,
            }],
            recently_closed: Vec::new(),
            extensions: vec![MenuEntry {
                id: "ext".into(),
                title: "uBlock".into(),
                current: false,
            }],
            ..MenuContext::default()
        }
    }

    #[test]
    fn bookmark_groups_require_an_http_or_https_page() {
        let bookmark = |url: &str| MenuBookmark {
            url: Some(url.to_owned()),
            ..MenuBookmark::default()
        };
        assert!(!has_group_links(&[bookmark("file:///tmp/held-ui.html")]));
        assert!(!has_group_links(&[bookmark("https:incomplete")]));
        assert!(has_group_links(&[bookmark("HTTPS://example.com/")]));
    }

    #[test]
    fn the_bar_has_dias_ten_menus_in_order() {
        let bar = dia_menu_bar(&context());
        assert_eq!(
            bar.titles(),
            [
                "Ardia",
                "File",
                "Edit",
                "View",
                "Tabs",
                "Bookmarks",
                "History",
                "Extensions",
                "Window",
                "Help"
            ]
        );
        assert_eq!(bar.menus[8].role, Some(MenuRole::Windows));
        assert_eq!(bar.menus[9].role, Some(MenuRole::Help));
        assert!(
            matches!(&bar.menus[0].items[6], MenuItem::Submenu(menu) if menu.role == Some(MenuRole::Services))
        );
    }

    #[test]
    fn only_the_edit_menu_is_left_for_appkit_to_customize() {
        let bar = dia_menu_bar(&context());
        let edits: Vec<&Menu> = bar
            .menus
            .iter()
            .filter(|menu| menu.role == Some(MenuRole::Edit))
            .collect();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].title, "Edit");
        let actions: Vec<&str> = edits[0]
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Standard(standard) => Some(standard.action.as_str()),
                _ => None,
            })
            .collect();
        for action in ["cut:", "copy:", "paste:", "selectAll:"] {
            assert!(actions.contains(&action), "Edit lacks {action}");
        }
        fn appkit_owned(items: &[MenuItem]) -> Vec<String> {
            items
                .iter()
                .flat_map(|item| match item {
                    MenuItem::Standard(standard)
                        if ["orderFrontCharacterPalette:", "startDictation:"]
                            .contains(&standard.action.as_str()) =>
                    {
                        vec![standard.title.clone()]
                    }
                    MenuItem::Submenu(menu) => appkit_owned(&menu.items),
                    _ => Vec::new(),
                })
                .collect()
        }
        for menu in &bar.menus {
            assert_eq!(appkit_owned(&menu.items), Vec::<String>::new());
        }
    }

    #[test]
    fn shortcuts_never_point_two_ways() {
        let bar = dia_menu_bar(&context());
        assert_eq!(bar.shortcut_conflicts(), Vec::<String>::new());
        let commands = bar.commands();
        let find = |id: &str| commands.iter().find(|c| c.command == id).copied().unwrap();
        assert_eq!(find("newTab").shortcut, Some(Shortcut::new("t", CMD)));
        assert_eq!(
            find("newIncognitoWindow").shortcut,
            Some(Shortcut::new("n", SHIFT | CMD))
        );
        assert_eq!(find("quit").shortcut, Some(Shortcut::new("q", CMD)));
        assert!(find("emailPageLocation").hidden);
        assert!(find("forceReload").alternate);
        assert_eq!(
            commands.iter().filter(|c| c.command == "selectTab").count(),
            8
        );
    }

    #[test]
    fn view_browser_layout_shows_the_tab_layout_toggle_with_its_shortcut() {
        let bar = dia_menu_bar(&context());
        let view = &bar.menus[3];
        let layout = view
            .items
            .iter()
            .find_map(|item| match item {
                MenuItem::Submenu(menu) if menu.title == "Browser Layout" => Some(menu),
                _ => None,
            })
            .expect("View has Browser Layout");
        let toggle = layout
            .items
            .iter()
            .find_map(|item| match item {
                MenuItem::Command(command) if command.command == "toggleTabLayout" => Some(command),
                _ => None,
            })
            .expect("Browser Layout has Show Tabs in Sidebar");
        assert_eq!(toggle.title, "Show Tabs in Sidebar");
        assert!(!toggle.hidden);
        assert_eq!(toggle.shortcut, Some(Shortcut::new("s", SHIFT | CMD)));
    }

    #[test]
    fn video_tour_shows_only_when_the_build_has_one() {
        let hidden = |video_tour: bool| {
            let bar = dia_menu_bar(&MenuContext {
                video_tour,
                ..context()
            });
            bar.commands()
                .iter()
                .find(|c| c.command == "videoTour")
                .map(|c| c.hidden)
                .expect("Help lists Video Tour")
        };
        assert!(hidden(false));
        assert!(!hidden(true));
    }

    #[test]
    fn dynamic_lists_fill_their_menus() {
        let bar = dia_menu_bar(&context());
        let commands = bar.commands();
        for profile in context().profiles {
            let rows: Vec<_> = commands
                .iter()
                .filter(|c| c.arg.as_deref() == Some(&profile.id))
                .collect();
            assert_eq!(rows.len(), 4);
            for row in rows {
                assert_eq!(row.swatch, Some(profile.swatch));
            }
        }
        let switches: Vec<_> = commands
            .iter()
            .filter(|c| c.command == "switchProfile")
            .map(|c| (c.title.as_str(), c.checked))
            .collect();
        assert_eq!(switches, [("Personal", true), ("Work", false)]);
        let windows: Vec<_> = commands
            .iter()
            .filter(|c| c.command == "newWindow" && c.alternate)
            .map(|c| (c.title.as_str(), c.arg.as_deref(), c.shortcut.clone()))
            .collect();
        assert_eq!(
            windows,
            [
                (
                    "Personal \u{2197}",
                    Some("p1"),
                    Some(Shortcut::new("", OPT))
                ),
                ("Work \u{2197}", Some("p2"), Some(Shortcut::new("", OPT))),
            ],
            "each profile has its Option alternate that opens a new window, as the old menu bar did"
        );
        assert!(
            commands
                .iter()
                .any(|c| c.command == "moveTabToWindow" && c.arg.as_deref() == Some("w1"))
        );
        assert!(
            commands
                .iter()
                .any(|c| c.command == "moveTabToWindow" && c.arg.as_deref() == Some("new"))
        );
        assert!(
            commands
                .iter()
                .any(|c| c.command == "openExtension" && c.title == "uBlock")
        );
        let single = dia_menu_bar(&MenuContext {
            profiles: vec![context().profiles[0].clone()],
            ..context()
        });
        let profiles = single.menus[8].items.iter().find_map(|item| match item {
            MenuItem::Submenu(menu) if menu.title == "Profiles" => Some(menu),
            _ => None,
        });
        assert!(profiles.unwrap().hidden);
    }

    #[test]
    fn paste_and_match_style_asks_the_page_before_plain_text() {
        let bar = dia_menu_bar(&context()).to_json().unwrap();
        let edit = bar["menus"]
            .as_array()
            .unwrap()
            .iter()
            .find(|menu| menu["title"] == "Edit")
            .unwrap();
        let item = edit["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["title"] == "Paste and Match Style")
            .unwrap();
        assert_eq!(item["action"], "pasteAndMatchStyle:");
        assert_eq!(item["target"], "menu");
    }

    #[test]
    fn specs_serialize_for_the_bridge() {
        let item = command("New Tab", "newTab").key("t", CMD).item();
        assert_eq!(
            serde_json::to_value(&item).unwrap(),
            json!({"kind": "command", "title": "New Tab", "command": "newTab", "key": "t", "modifiers": CMD.0, "hidden": false, "alternate": false, "enabled": true, "checked": false})
        );
        let hide = standard("Hide Ardia", "hide:").app().key("h", CMD).item();
        assert_eq!(
            serde_json::to_value(&hide).unwrap(),
            json!({"kind": "standard", "title": "Hide Ardia", "action": "hide:", "target": "app", "key": "h", "modifiers": CMD.0, "hidden": false, "alternate": false})
        );
        assert_eq!(
            serde_json::to_value(sep()).unwrap(),
            json!({"kind": "separator"})
        );
        let bar = dia_menu_bar(&context()).to_json().unwrap();
        assert_eq!(bar["menus"].as_array().unwrap().len(), 10);
    }
}
