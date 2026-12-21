use gpui::TestAppContext;
use gpui::accesskit::Role;

use super::a11y_scenes::{self as scenes, Node};
use super::a11y_scenes_browser as browser;
use super::a11y_scenes_onboarding as onboarding;
use super::a11y_scenes_settings as settings;
use crate::settings::rows::Pane;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Scene {
    Sidebar,
    Away,
    Peek,
    TileLetters,
    Strip,
    Engine,
    Ntp,
    NtpPersonalize,
    General,
    Tabs,
    Appearance,
    Profiles,
    Shortcuts,
    Advanced,
    Sites,
    WebkitLimits,
    RecoveryKit,
    LiveFolders,
    SharedFolder,
    HoverCard,
    Player,
    PlayerLive,
    SharePicker,
    SiteControls,
    Bookmarks,
    BookmarksFolder,
    Report,
    IconPicker,
    NtpExtras,
    ControlPill,
    NewTabNotice,
    DeveloperBar,
    OnboardingIntro,
    OnboardingSetupCode,
    OnboardingChecks,
    OnboardingChoices,
    OnboardingButtons,
    SharePermission,
    ReleaseNotes,
    ProfileDots,
    ShortcutsHovered,
    AutomationsFull,
    AppearanceFull,
    ToolbarSettings,
    SearchSettings,
    GeneralFull,
    PluginsFull,
    PluginDetail,
    ProfilesFull,
    SelectedPill,
    Frozen,
    LoadingPill,
    TelemetryAsk,
}

#[derive(Clone, Copy, Debug)]
enum Said {
    Exactly(&'static str),
    Starting(&'static str),
    Ending(&'static str),
}

impl Said {
    fn matches(self, label: &str) -> bool {
        match self {
            Said::Exactly(text) => label == text,
            Said::Starting(text) => label.starts_with(text),
            Said::Ending(text) => label.ends_with(text),
        }
    }
}

struct Old {
    file: &'static str,
    expr: &'static str,
    scene: Scene,
    role: Role,
    said: Said,
}

const fn old(file: &'static str, expr: &'static str, scene: Scene, role: Role, said: Said) -> Old {
    Old {
        file,
        expr,
        scene,
        role,
        said,
    }
}

use Said::{Ending, Exactly, Starting};
use Scene as S;

const OLD: &[Old] = &[
    old(
        "bookmarks/BarItem.tsx",
        "{title || tooltip}",
        S::Bookmarks,
        Role::Button,
        Exactly("Alpha"),
    ),
    old(
        "bookmarks/FolderMenu.tsx",
        "{node.title || (node.kind === \"url\" ? node.url : \"\")}",
        S::BookmarksFolder,
        Role::MenuItem,
        Exactly("Inside"),
    ),
    old(
        "iconPicker/IconGrid.tsx",
        "{label}",
        S::IconPicker,
        Role::Button,
        Exactly("grinning face"),
    ),
    old(
        "littleArdia/SmallChrome.tsx",
        "{label}",
        S::Peek,
        Role::Group,
        Exactly("Peek: peek.example"),
    ),
    old(
        "media/SharePicker.tsx",
        "{card.title}",
        S::SharePicker,
        Role::RadioButton,
        Exactly("Entire Screen"),
    ),
    old(
        "media/SidebarPlayer.tsx",
        "\"Live\"",
        S::PlayerLive,
        Role::Group,
        Exactly("Live"),
    ),
    old(
        "media/SidebarPlayer.tsx",
        "{`${left} left`}",
        S::Player,
        Role::Button,
        Ending(" left"),
    ),
    old(
        "ntp/CheckInBanner.tsx",
        "{`${CHECK_IN_COPY.title} ${CHECK_IN_COPY.action}`}",
        S::NtpExtras,
        Role::Button,
        Exactly("How are you liking Ardia? Leave us feedback"),
    ),
    old(
        "ntp/Personalize.tsx",
        "\"Close Personalize\"",
        S::NtpPersonalize,
        Role::Button,
        Exactly("Close Personalize"),
    ),
    old(
        "ntp/Personalize.tsx",
        "\"Personalize\"",
        S::Ntp,
        Role::Button,
        Exactly("Personalize"),
    ),
    old(
        "ntp/Postcard.tsx",
        "\"What's new in Ardia\"",
        S::NtpExtras,
        Role::Button,
        Exactly("What's new in Ardia"),
    ),
    old(
        "ntp/Postcard.tsx",
        "{text}",
        S::NtpExtras,
        Role::Button,
        Exactly("Latest Release Notes"),
    ),
    old(
        "omnibox/GoButton.tsx",
        "{label}",
        S::Ntp,
        Role::Button,
        Exactly("Go"),
    ),
    old(
        "onboarding/Personalize.tsx",
        "\"Tab layout\"",
        S::NtpPersonalize,
        Role::RadioGroup,
        Exactly("Tab layout"),
    ),
    old(
        "peek/PeekMark.tsx",
        "\"Has a Peek open\"",
        S::Peek,
        Role::Group,
        Exactly("Has a Peek open"),
    ),
    old(
        "peek/PeekOverlay.tsx",
        "\"Close Peek\"",
        S::Peek,
        Role::Button,
        Exactly("Close Peek"),
    ),
    old(
        "report/AttachedRow.tsx",
        "{`Attached: ${summary}. Preview`}",
        S::Report,
        Role::Button,
        Starting("Attached: "),
    ),
    old(
        "report/ReportSheet.tsx",
        "{`${counter.count} of ${counter.max} characters`}",
        S::Report,
        Role::Label,
        Exactly("0 of 67 characters"),
    ),
    old(
        "settings/Form.tsx",
        "{setting(anchor).title}",
        S::ToolbarSettings,
        Role::Switch,
        Exactly("Show full address"),
    ),
    old(
        "settings/PictureChoice.tsx",
        "{accessibilityLabel ?? title}",
        S::Tabs,
        Role::RadioButton,
        Exactly("Vertical sidebar"),
    ),
    old(
        "settings/ShortcutField.tsx",
        "{text ? `Shortcut ${text}` : \"No shortcut\"}",
        S::Shortcuts,
        Role::Button,
        Exactly("New Tab, Shortcut ⌘T"),
    ),
    old(
        "settings/ThemeControls.tsx",
        "\"Direction\"",
        S::Profiles,
        Role::Slider,
        Exactly("Direction"),
    ),
    old(
        "settings/ThemeEditor.tsx",
        "\"Theme color\"",
        S::Profiles,
        Role::RadioGroup,
        Exactly("Theme color"),
    ),
    old(
        "settings/ThemeEditor.tsx",
        "{name}",
        S::Profiles,
        Role::RadioButton,
        Exactly("Plum"),
    ),
    old(
        "settings/panes/Advanced.tsx",
        "\"Let programs control Ardia\"",
        S::Advanced,
        Role::Switch,
        Exactly("Let programs control Ardia"),
    ),
    old(
        "settings/panes/Appearance.tsx",
        "\"Higher contrast sidebar text\"",
        S::Appearance,
        Role::Switch,
        Exactly("Higher contrast sidebar text"),
    ),
    old(
        "settings/panes/General.tsx",
        "\"Separate folder for each profile\"",
        S::General,
        Role::Switch,
        Exactly("Separate folder for each profile"),
    ),
    old(
        "settings/panes/InterfaceSize.tsx",
        "\"Interface size\"",
        S::Appearance,
        Role::Button,
        Exactly("Interface size"),
    ),
    old(
        "settings/panes/PreloadPagesRow.tsx",
        "{setting(\"profiles.preloadPages\").title}",
        S::Profiles,
        Role::Switch,
        Exactly("Preload pages"),
    ),
    old(
        "settings/panes/ProfileSearch.tsx",
        "{setting(\"profiles.searchEngine\").title}",
        S::SearchSettings,
        Role::Button,
        Exactly("Search engine"),
    ),
    old(
        "settings/panes/ProfileSwitcher.tsx",
        "{profile.name}",
        S::Profiles,
        Role::Tab,
        Exactly("Personal"),
    ),
    old(
        "settings/panes/Profiles.tsx",
        "{setting(\"profiles.defaultProfile\").title}",
        S::Profiles,
        Role::Button,
        Exactly("Default profile"),
    ),
    old(
        "settings/panes/ShareDiagnostics.tsx",
        "{SHARING_COPY.toggle}",
        S::General,
        Role::Switch,
        Exactly(crate::settings::data::SHARING_TOGGLE),
    ),
    old(
        "settings/panes/SiteSettings.tsx",
        "\"Block autoplay on every site\"",
        S::Sites,
        Role::Switch,
        Exactly("Block autoplay on every site"),
    ),
    old(
        "settings/panes/SiteSettings.tsx",
        "\"Block requests to send notifications\"",
        S::Sites,
        Role::Switch,
        Exactly("Block requests to send notifications"),
    ),
    old(
        "settings/panes/SyncSheets.tsx",
        "\"Recovery kit preview\"",
        S::RecoveryKit,
        Role::Group,
        Exactly("Recovery kit preview"),
    ),
    old(
        "settings/panes/Tabs.tsx",
        "\"Badges\"",
        S::Tabs,
        Role::Switch,
        Exactly("Unread badges"),
    ),
    old(
        "settings/panes/WebKitLimitsSheet.tsx",
        "{`${limit.label}. ${limit.detail}.`}",
        S::WebkitLimits,
        Role::Group,
        Exactly("Passkeys. No passkeys or security keys."),
    ),
    old(
        "sidebar/AwayTitle.tsx",
        "{away.renamed ? `${away.page}, away from its pinned page` : `${away.pinned ?? \"Pinned tab\"}, now on ${away.page}`}",
        S::Away,
        Role::Group,
        Exactly("Home Page, away from its pinned page"),
    ),
    old(
        "sidebar/ClearDivider.tsx",
        "{label}",
        S::Away,
        Role::Button,
        Exactly("Collapse Pinned Tabs"),
    ),
    old(
        "sidebar/ClearDivider.tsx",
        "{label}",
        S::Sidebar,
        Role::Button,
        Exactly("Clear unpinned tabs"),
    ),
    old(
        "sidebar/LiveFolderBlock.tsx",
        "{errorText(status.error.kind, status.error.source)}",
        S::LiveFolders,
        Role::Button,
        Exactly("Sign back in to GitHub"),
    ),
    old(
        "sidebar/LiveFolderRows.tsx",
        "{collapsed ? \"Expand pull request stack\" : \"Collapse pull request stack\"}",
        S::LiveFolders,
        Role::Button,
        Exactly("Collapse pull request stack"),
    ),
    old(
        "sidebar/LiveItemRow.tsx",
        "\"Back to Pinned URL\"",
        S::LiveFolders,
        Role::Button,
        Exactly("Back to Pinned URL"),
    ),
    old(
        "sidebar/RowCloseButton.tsx",
        "{label}",
        S::HoverCard,
        Role::Button,
        Starting("Close Tab"),
    ),
    old(
        "sidebar/SharedFolderMark.tsx",
        "{SPOKEN[mark]}",
        S::SharedFolder,
        Role::Image,
        Exactly("Shared folder"),
    ),
    old(
        "sidebar/TabCardSummary.tsx",
        "\"Web content has been discarded\"",
        S::HoverCard,
        Role::Group,
        Exactly("Web content has been discarded"),
    ),
    old(
        "sidebar/TabIcon.tsx",
        "{`Opens in ${ENGINE_NAMES[mark]}`}",
        S::Engine,
        Role::Group,
        Exactly("Opens in WebKit"),
    ),
    old(
        "sidebar/TabRow.tsx",
        "\"Back to Pinned URL\"",
        S::Away,
        Role::Button,
        Exactly("Back to Pinned URL"),
    ),
    old(
        "sidebar/TabRow.tsx",
        "{tooltip}",
        S::Sidebar,
        Role::Button,
        Exactly("Mute Tab"),
    ),
    old(
        "sidebar/TileFace.tsx",
        "{title}",
        S::Sidebar,
        Role::Button,
        Exactly("Tile Page"),
    ),
    old(
        "sidebar/TileLetters.tsx",
        "\"Cancel\"",
        S::TileLetters,
        Role::Button,
        Exactly("Cancel"),
    ),
    old(
        "site/SiteControlsParts.tsx",
        "{`${title}: ${value}`}",
        S::SiteControls,
        Role::Button,
        Exactly("Camera: Allowed"),
    ),
    old(
        "site/SiteControlsParts.tsx",
        "{label ?? title}",
        S::SiteControls,
        Role::Button,
        Exactly("Local Page"),
    ),
    old(
        "site/SiteControlsParts.tsx",
        "{label}",
        S::SiteControls,
        Role::Button,
        Exactly("Copy Clean Link"),
    ),
    old(
        "site/SiteControlsParts.tsx",
        "{label}",
        S::SiteControls,
        Role::Button,
        Exactly("Find on Page"),
    ),
    old(
        "site/SiteControlsParts.tsx",
        "{label}",
        S::SiteControls,
        Role::Button,
        Exactly("More Site Controls"),
    ),
    old(
        "site/SiteControlsParts.tsx",
        "{name}",
        S::SiteControls,
        Role::Button,
        Exactly("Add Extension"),
    ),
    old(
        "tabstrip/StripOverflow.tsx",
        "{`${hidden} tabs out of view`}",
        S::Strip,
        Role::Button,
        Ending(" tabs out of view"),
    ),
    old(
        "toolbar/DeveloperBar.tsx",
        "\"Edit Address\"",
        S::DeveloperBar,
        Role::Button,
        Exactly("Edit Address"),
    ),
    old(
        "ui/Button.tsx",
        "{tooltip}",
        S::Sidebar,
        Role::Button,
        Exactly("Hide Tabs (⌘S)"),
    ),
    old(
        "ui/Button.tsx",
        "{tooltip}",
        S::Sidebar,
        Role::Button,
        Exactly("Open and recently closed tabs"),
    ),
    old(
        "ui/ButtonKinds.tsx",
        "{label ?? tooltip}",
        S::NtpPersonalize,
        Role::Button,
        Exactly("Dictate"),
    ),
    old(
        "ui/ButtonKinds.tsx",
        "{label ?? tooltip}",
        S::Peek,
        Role::Button,
        Exactly("Open as Tab (⌘O)"),
    ),
    old(
        "ui/ButtonKinds.tsx",
        "{title}",
        S::General,
        Role::Button,
        Exactly("Turn On"),
    ),
    old(
        "ui/ButtonKinds.tsx",
        "{title}",
        S::General,
        Role::Button,
        Exactly("Redo Setup…"),
    ),
    old(
        "ui/Switch.tsx",
        "{accessibilityLabel}",
        S::General,
        Role::Switch,
        Exactly("Ask where to save each file"),
    ),
    old(
        "ui/Switch.tsx",
        "{accessibilityLabel}",
        S::Tabs,
        Role::Switch,
        Exactly("Show tab hover menu"),
    ),
    old(
        "ui/Switch.tsx",
        "{accessibilityLabel}",
        S::Advanced,
        Role::Switch,
        Exactly("Zoom pages with ⌘-scroll"),
    ),
    old(
        "window/ControlPill.tsx",
        "{controlLineText(line)}",
        S::ControlPill,
        Role::Alert,
        Exactly("A program is controlling Ardia"),
    ),
    old(
        "window/NewTabNotice.tsx",
        "\"New tab opened. Go to the new tab.\"",
        S::NewTabNotice,
        Role::Button,
        Exactly("New tab opened. Go to the new tab."),
    ),
    old(
        "ui/Field.tsx",
        "{ accessibilityLabel, accessibilityValue",
        S::Appearance,
        Role::Button,
        Exactly("Sidebar text size"),
    ),
    old(
        "ui/Button.tsx",
        "accessibilityLabel: label",
        S::Advanced,
        Role::Button,
        Exactly("Open Chromium Settings"),
    ),
    old(
        "onboarding/Buttons.tsx",
        "{title}",
        S::OnboardingButtons,
        Role::Button,
        Exactly("Continue"),
    ),
    old(
        "onboarding/Intro.tsx",
        "{WORDMARK}",
        S::OnboardingIntro,
        Role::Group,
        Exactly("Ardia"),
    ),
    old(
        "onboarding/OptionCard.tsx",
        "{title}",
        S::OnboardingChecks,
        Role::CheckBox,
        Exactly("⌘Z reopens closed tabs"),
    ),
    old(
        "onboarding/OptionCard.tsx",
        "{title}",
        S::OnboardingChoices,
        Role::RadioButton,
        Exactly("Light"),
    ),
    old(
        "onboarding/OptionCard.tsx",
        "{title}",
        S::OnboardingChoices,
        Role::RadioButton,
        Exactly("Framed"),
    ),
    old(
        "onboarding/Parts.tsx",
        "{title}",
        S::OnboardingChoices,
        Role::RadioGroup,
        Exactly("Peek a link with"),
    ),
    old(
        "onboarding/Parts.tsx",
        "{title}",
        S::OnboardingChoices,
        Role::RadioButton,
        Exactly("⌥-click"),
    ),
    old(
        "onboarding/Parts.tsx",
        "{title}",
        S::OnboardingChoices,
        Role::CheckBox,
        Exactly("Gmail"),
    ),
    old(
        "onboarding/PrivacyStep.tsx",
        "\"Search engine\"",
        S::OnboardingChoices,
        Role::RadioGroup,
        Exactly("Search engine"),
    ),
    old(
        "onboarding/SetupCodeStep.tsx",
        "\"Setup code\"",
        S::OnboardingSetupCode,
        Role::TextInput,
        Exactly("Setup code"),
    ),
    old(
        "media/SharePicker.tsx",
        "\"Open System Settings\"",
        S::SharePermission,
        Role::Button,
        Exactly("Open System Settings"),
    ),
    old(
        "ntp/Postcard.tsx",
        "\"Close release notes\"",
        S::ReleaseNotes,
        Role::Button,
        Exactly("Close release notes"),
    ),
    old(
        "profiles/ProfileDots.tsx",
        "{name}",
        S::ProfileDots,
        Role::Button,
        Exactly("Work"),
    ),
    old(
        "settings/ShortcutField.tsx",
        "{label}",
        S::ShortcutsHovered,
        Role::Button,
        Exactly("Remove Shortcut"),
    ),
    old(
        "settings/panes/AirTrafficSheet.tsx",
        "\"Tab group\"",
        S::AutomationsFull,
        Role::Button,
        Exactly("Tab group"),
    ),
    old(
        "settings/panes/Appearance.tsx",
        "{label}",
        S::AppearanceFull,
        Role::RadioButton,
        Exactly("Midnight, painted"),
    ),
    old(
        "settings/panes/Appearance.tsx",
        "{setting(\"appearance.commandBarOnClick\").title}",
        S::ToolbarSettings,
        Role::Switch,
        Exactly("Also center when clicking the address"),
    ),
    old(
        "settings/panes/CalendarSection.tsx",
        "\"Show calendar preview\"",
        S::AutomationsFull,
        Role::Switch,
        Exactly("Show calendar preview"),
    ),
    old(
        "settings/panes/CalendarSection.tsx",
        "\"Countdown to next meeting\"",
        S::AutomationsFull,
        Role::Button,
        Exactly("Countdown to next meeting"),
    ),
    old(
        "settings/panes/CalendarSection.tsx",
        "\"Group tabs for meetings\"",
        S::AutomationsFull,
        Role::Switch,
        Exactly("Group tabs for meetings"),
    ),
    old(
        "settings/panes/General.tsx",
        "{`Open ${APP} at login`}",
        S::GeneralFull,
        Role::Switch,
        Exactly("Open Ardia at login"),
    ),
    old(
        "settings/panes/LinkRoutingSection.tsx",
        "\"Use this rule\"",
        S::AutomationsFull,
        Role::Switch,
        Exactly("Use this rule"),
    ),
    old(
        "settings/panes/LiveFoldersSection.tsx",
        "{title}",
        S::AutomationsFull,
        Role::Switch,
        Exactly("Group stacked pull requests"),
    ),
    old(
        "settings/panes/Plugins.tsx",
        "{`Turn on ${m?.title ?? name}`}",
        S::PluginsFull,
        Role::Switch,
        Exactly("Demo"),
    ),
    old(
        "settings/panes/Plugins.tsx",
        "{`Turn on ${m?.title ?? name}`}",
        S::PluginDetail,
        Role::Switch,
        Exactly("Demo"),
    ),
    old(
        "settings/panes/Profiles.tsx",
        "\"Sync All Open Tabs\"",
        S::ProfilesFull,
        Role::Switch,
        Exactly("Sync All Open Tabs"),
    ),
    old(
        "settings/panes/Profiles.tsx",
        "{`Share Top Apps in ${profile.name}`}",
        S::ProfilesFull,
        Role::Switch,
        Exactly("Share Top Apps in Personal"),
    ),
    old(
        "settings/panes/Profiles.tsx",
        "{setting(\"profiles.syncThisProfile\").title}",
        S::ProfilesFull,
        Role::Switch,
        Exactly("Sync this profile"),
    ),
    old(
        "settings/panes/UpdatesSection.tsx",
        "{setting(\"general.autoUpdate\").title}",
        S::GeneralFull,
        Role::Switch,
        Exactly(crate::settings::rows::AUTO_UPDATE_TITLE),
    ),
    old(
        "sidebar/SelectedRowPill.tsx",
        "{side === \"below\" ? \"Scroll down to the selected tab\" : \"Scroll up to the selected tab\"}",
        S::SelectedPill,
        Role::Button,
        Starting("Scroll "),
    ),
    old(
        "ui/Segmented.tsx",
        "{option.title}",
        S::GeneralFull,
        Role::RadioButton,
        Exactly("Stable"),
    ),
    old(
        "window/FrozenPage.tsx",
        "\"Bring this tab to this window\"",
        S::Frozen,
        Role::Button,
        Exactly("Bring this tab to this window"),
    ),
    old(
        "window/LoadingPill.tsx",
        "\"Loading page\"",
        S::LoadingPill,
        Role::ProgressIndicator,
        Exactly("Loading page"),
    ),
];

const EXTRA: &[(Scene, Role, &str)] = &[
    (S::TelemetryAsk, Role::Link, "What's Sent"),
    (S::TelemetryAsk, Role::Button, "Dismiss"),
    (S::Appearance, Role::Switch, "Adaptive Dark Mode"),
    (
        S::SiteControls,
        Role::Button,
        "Customize address bar: Copy Link",
    ),
];

fn render(scene: Scene, cx: &mut TestAppContext) -> Vec<Node> {
    match scene {
        S::Sidebar => scenes::sidebar(cx),
        S::Away => scenes::away(cx),
        S::Peek => scenes::peek(cx),
        S::TileLetters => scenes::tile_letters(cx),
        S::Strip => scenes::strip(cx),
        S::Engine => scenes::engine(cx),
        S::Ntp => scenes::new_tab_page(cx, false),
        S::NtpPersonalize => scenes::new_tab_page(cx, true),
        S::General => scenes::pane(cx, Pane::General, |_| {}),
        S::Tabs => scenes::pane(cx, Pane::Tabs, |_| {}),
        S::Appearance => scenes::pane(cx, Pane::Appearance, |_| {}),
        S::Profiles => {
            let (_, handle) = scenes::settings_window(cx, |_| {});
            let window = handle.into();
            gpui::VisualTestContext::from_window(window, cx)
                .simulate_resize(gpui::size(gpui::px(900.), gpui::px(1000.)));
            scenes::click(cx, window, "settings-pane:Profiles");
            let mut nodes = scenes::tree(cx, window);
            let mut visual = gpui::VisualTestContext::from_window(window, cx);
            super::settings_profiles::open_color_controls(&mut visual);
            scenes::click(cx, window, "theme-finish");
            nodes.extend(scenes::tree(cx, window));
            nodes
        }
        S::Shortcuts => scenes::pane(cx, Pane::Shortcuts, |_| {}),
        S::Advanced => scenes::pane(cx, Pane::Advanced, |_| {}),
        S::Sites => scenes::subpage(cx, "settings:sub:open:sites"),
        S::WebkitLimits => scenes::webkit_limits(cx),
        S::RecoveryKit => scenes::recovery_kit(cx),
        S::LiveFolders => scenes::live_folders(cx),
        S::SharedFolder => scenes::shared_folder(cx),
        S::HoverCard => scenes::hover_card(cx),
        S::Player => scenes::player(cx, false),
        S::PlayerLive => scenes::player(cx, true),
        S::SharePicker => scenes::share_picker(cx),
        S::SiteControls => scenes::site_controls(cx),
        S::Bookmarks => scenes::bookmarks(cx, false),
        S::BookmarksFolder => scenes::bookmarks(cx, true),
        S::Report => scenes::report(cx),
        S::IconPicker => scenes::icon_picker(cx),
        S::NtpExtras => scenes::ntp_extras(cx, false),
        S::ControlPill => scenes::control_pill(cx),
        S::NewTabNotice => scenes::new_tab_notice(cx),
        S::DeveloperBar => scenes::developer_bar(cx),
        S::OnboardingIntro => onboarding::intro(cx),
        S::OnboardingSetupCode => onboarding::setup_code_entry(cx),
        S::OnboardingChecks => onboarding::option_checks(cx),
        S::OnboardingChoices => onboarding::option_radios_and_segments(cx),
        S::OnboardingButtons => onboarding::primary_and_back(cx),
        S::SharePermission => browser::share_permission(cx),
        S::ReleaseNotes => browser::release_notes_open(cx),
        S::ProfileDots => browser::profile_dots(cx),
        S::ShortcutsHovered => settings::shortcuts_hovered(cx),
        S::AutomationsFull => settings::automations_full(cx),
        S::AppearanceFull => settings::appearance_full(cx),
        S::ToolbarSettings => settings::toolbar(cx),
        S::SearchSettings => scenes::subpage(cx, "settings:reveal:general.searchEngine"),
        S::GeneralFull => settings::general_full(cx),
        S::PluginsFull => settings::plugins_full(cx),
        S::PluginDetail => settings::plugin_detail(cx),
        S::ProfilesFull => settings::profiles_full(cx),
        S::SelectedPill => browser::selected_pill(cx),
        S::Frozen => browser::frozen_page(cx),
        S::LoadingPill => browser::loading_pill(cx),
        S::TelemetryAsk => browser::telemetry_ask(cx),
    }
}

fn names_mac_keys(said: &Said) -> bool {
    format!("{said:?}").contains(['⌘', '⌥', '⌃'])
}

fn check(scene: Scene, cx: &mut TestAppContext) {
    let nodes = render(scene, cx);
    let gone: Vec<String> = OLD
        .iter()
        .filter(|row| row.scene == scene)
        .filter(|row| cfg!(target_os = "macos") || !names_mac_keys(&row.said))
        .filter(|row| {
            !nodes.iter().any(|node| {
                node.role == row.role
                    && row.said.matches(&node.label)
                    && (node.presses || !crate::primitives::a11y::pressable(row.role))
            })
        })
        .map(|row| format!("{} {} -> {:?} {:?}", row.file, row.expr, row.role, row.said))
        .chain(
            EXTRA
                .iter()
                .filter(|(at, _, _)| *at == scene)
                .filter(|(_, role, label)| {
                    !nodes
                        .iter()
                        .any(|node| node.role == *role && node.label == *label)
                })
                .map(|(_, role, label)| format!("{role:?} {label:?}")),
        )
        .collect();
    assert!(
        gone.is_empty(),
        "old labels missing from {scene:?}: {gone:#?}\nshown: {:#?}",
        nodes
            .iter()
            .filter(|node| !node.label.is_empty())
            .map(|node| format!("{:?} {:?}", node.role, node.label))
            .collect::<Vec<_>>()
    );
}

macro_rules! scene_tests {
    ($($name:ident => $scene:expr,)+) => {
        $(
            #[gpui::test]
            fn $name(cx: &mut TestAppContext) {
                check($scene, cx);
            }
        )+

        #[test]
        fn every_scene_has_a_test() {
            let tested = [$($scene),+];
            for row in OLD {
                assert!(tested.contains(&row.scene), "{:?} has no test", row.scene);
            }
        }
    };
}

scene_tests! {
    old_labels_in_the_sidebar => S::Sidebar,
    old_labels_away_from_a_pin => S::Away,
    old_labels_in_peek => S::Peek,
    old_labels_in_tile_letters => S::TileLetters,
    old_labels_in_the_tab_strip => S::Strip,
    old_labels_for_an_engine_mark => S::Engine,
    old_labels_on_the_new_tab_page => S::Ntp,
    old_labels_in_personalize => S::NtpPersonalize,
    old_labels_in_general_settings => S::General,
    old_labels_in_tabs_settings => S::Tabs,
    old_labels_in_appearance_settings => S::Appearance,
    old_labels_in_profiles_settings => S::Profiles,
    old_labels_in_shortcuts_settings => S::Shortcuts,
    old_labels_in_advanced_settings => S::Advanced,
    old_labels_in_site_settings => S::Sites,
    old_labels_in_the_webkit_limits_sheet => S::WebkitLimits,
    old_labels_in_the_recovery_kit => S::RecoveryKit,
    old_labels_in_live_folders => S::LiveFolders,
    old_labels_for_a_shared_folder => S::SharedFolder,
    old_labels_in_the_hover_card => S::HoverCard,
    old_labels_in_the_player => S::Player,
    old_labels_in_the_live_player => S::PlayerLive,
    old_labels_in_the_share_picker => S::SharePicker,
    old_labels_in_site_controls => S::SiteControls,
    old_labels_in_the_bookmarks_bar => S::Bookmarks,
    old_labels_in_a_bookmarks_folder => S::BookmarksFolder,
    old_labels_in_the_report_sheet => S::Report,
    old_labels_in_the_icon_picker => S::IconPicker,
    old_labels_in_new_tab_cards => S::NtpExtras,
    old_labels_in_the_control_pill => S::ControlPill,
    old_labels_in_the_new_tab_notice => S::NewTabNotice,
    old_labels_in_the_developer_bar => S::DeveloperBar,
    old_labels_in_the_onboarding_intro => S::OnboardingIntro,
    old_labels_in_the_setup_code_entry => S::OnboardingSetupCode,
    old_labels_in_onboarding_checkboxes => S::OnboardingChecks,
    old_labels_in_onboarding_choices => S::OnboardingChoices,
    old_labels_on_onboarding_buttons => S::OnboardingButtons,
    old_labels_for_screen_recording_permission => S::SharePermission,
    old_labels_in_release_notes => S::ReleaseNotes,
    old_labels_on_profile_dots => S::ProfileDots,
    old_labels_on_a_hovered_shortcut => S::ShortcutsHovered,
    old_labels_in_automations => S::AutomationsFull,
    old_labels_with_app_icons => S::AppearanceFull,
    old_labels_in_toolbar_settings => S::ToolbarSettings,
    old_labels_in_search_settings => S::SearchSettings,
    old_labels_with_updates_and_login => S::GeneralFull,
    old_labels_in_the_plugins_pane => S::PluginsFull,
    old_labels_on_a_plugin_page => S::PluginDetail,
    old_labels_with_two_synced_profiles => S::ProfilesFull,
    old_labels_on_the_selected_row_pill => S::SelectedPill,
    old_labels_on_a_frozen_page => S::Frozen,
    old_labels_on_the_loading_pill => S::LoadingPill,
    new_labels_on_the_telemetry_ask => S::TelemetryAsk,
}
