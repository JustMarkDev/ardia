use super::{Cards, Control, Custom, Pane, Row, When, row};

const COMMAND_BAR_LAYOUTS: Cards = &[("expanded", "Expanded", ""), ("compact", "Compact", "")];

pub(super) const TABS_NEW_TAB_OPENS: Row = row(
    "tabs.newTabOpens",
    Pane::Tabs,
    "New tabs",
    "New tab opens",
    Control::Custom(Custom::NewTabOpens),
)
.says("Command Bar opens over the page when you press ⌘T, like Arc.")
.keys("new tab page command bar cmd t");

pub(super) const TABS_NEW_TAB_URL: Row = row(
    "tabs.newTabUrl",
    Pane::Tabs,
    "New tabs",
    "Custom address",
    Control::Custom(Custom::NewTabUrl),
)
.says("A page to open instead of the New Tab page: a web address or an extension's page. Leave empty for the default, or for the page a New Tab extension sets.")
.keys("custom new tab new tab url home page homepage start page custom url cmd t new tab page address extension chrome-extension speed dial")
.when(When::NewTabPage, "Set New tab opens to New Tab page");

pub(super) const COMMAND_BAR_PLACEMENT: Row = row(
    "appearance.commandBarPlacement",
    Pane::Appearance,
    "Toolbar",
    "⌘L opens the command bar",
    Control::Custom(Custom::CommandBarPlacement),
)
.says("Shows the address over the middle of the page, like Arc.")
.keys("cmd l command l ctrl l command bar command palette centred centered middle floating arc url bar location bar click click address click url");

pub(super) const COMMAND_BAR_ON_CLICK: Row = row(
    "appearance.commandBarOnClick",
    Pane::Appearance,
    "Toolbar",
    "Also center when clicking the address",
    Control::Custom(Custom::CommandBarOnClick),
)
.keys("click address click url centred on click command bar on click")
.when(
    When::CentredCommandBar,
    "Choose In the center for ⌘L and turn off Minimalism mode",
);

pub(super) const APPEARANCE_NEW_TAB_OPENS: Row = Row {
    id: "appearance.newTabOpens",
    pane: Pane::Appearance,
    ..TABS_NEW_TAB_OPENS
};

pub(super) const NEW_TAB_LAYOUT: Row = row(
    "appearance.newTabCommandBar",
    Pane::Appearance,
    "New tabs",
    "Command bar style",
    Control::Cards("newTabCommandBar", COMMAND_BAR_LAYOUTS),
)
.keys("new tab command bar compact expanded search suggestions privacy raycast cmd t")
.when(When::NewTabCommandBar, "Set New tab opens to Command bar");

pub(super) const SHOW_PINNED: Row = row(
    "appearance.commandBarShowPinned",
    Pane::Appearance,
    "New tabs",
    "Show pinned tab suggestions",
    Control::Toggle("commandBarShowPinned"),
)
.says("List pinned tabs before you type in the new tab command bar.")
.keys("command bar pinned tab suggestions before typing privacy compact")
.when(
    When::CompactNewTabCommandBar,
    "Set New tab opens to Command bar and choose Compact",
);
