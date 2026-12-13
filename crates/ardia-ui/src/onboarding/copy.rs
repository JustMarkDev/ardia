pub struct Choice {
    pub value: &'static str,
    pub title: &'static str,
}

const fn choice(value: &'static str, title: &'static str) -> Choice {
    Choice { value, title }
}

pub const TAB_CHOICES: [Choice; 2] = [
    choice("sidebar", "In the sidebar"),
    choice("top", "Along the top"),
];

pub const ADDRESS_CHOICES: [Choice; 2] = [
    choice("toolbar", "In the toolbar"),
    choice("sidebar", "In the sidebar"),
];

pub const CMDL_CHOICES: [Choice; 2] = [
    choice("field", "Below the address bar"),
    choice("centred", "Centered on the page"),
];

pub const NEW_TAB_CHOICES: [Choice; 2] = [
    choice("page", "The New Tab page"),
    choice("commandBar", "The command bar"),
];

pub const TIDY_CHOICES: [Choice; 2] = [
    choice("keep", "Keep tabs until I close them"),
    choice("tidy", "Close inactive tabs automatically"),
];

pub const QUIT_CHOICES: [Choice; 2] = [
    choice("true", "Restore my tabs"),
    choice("false", "Start fresh"),
];

pub const WINDOW_CHOICES: [Choice; 2] = [
    choice("false", "Keep tabs separate in each window"),
    choice("true", "Share tabs across windows"),
];

pub const CTRL_TAB_CHOICES: [Choice; 2] = [
    choice("step", "Switch tabs in order"),
    choice("switcher", "Show recent tabs"),
];

pub const APPEARANCE_CHOICES: [Choice; 3] = [
    choice("auto", "Match the system"),
    choice("light", "Light"),
    choice("dark", "Dark"),
];

pub const SITE_COLOR_CHOICES: [Choice; 2] = [
    choice("true", "Take on the site's color"),
    choice("false", "Keep my theme color"),
];

pub const STYLE_CHOICES: [Choice; 2] = [
    choice("glass", "Liquid Glass"),
    choice("classic", "Classic"),
];

pub const LINK_CHOICES: [Choice; 2] = [
    choice("true", "In a small Little Ardia window"),
    choice("false", "In a new tab"),
];

pub const FRAME_DEFAULT: f64 = 9.0;
pub const FRAME_MAX: f64 = 12.0;

pub const FRAME_CHOICES: [(f64, &str); 3] = [
    (FRAME_DEFAULT, "Framed"),
    (4.0, "Thin"),
    (0.0, "Edge to edge"),
];

pub const TIDY_AFTER: [(f64, &str); 3] = [(720.0, "12 h"), (1440.0, "1 day"), (10080.0, "1 week")];

pub const PEEK_WITH: [(&str, &str); 3] = [("shift", "⇧-click"), ("alt", "⌥-click"), ("off", "Off")];

pub const BOOKMARKS_BAR: [(&str, &str); 3] = [
    ("always", "Always"),
    ("newTab", "New Tab"),
    ("never", "Never"),
];

pub const ENGINES: [&str; 7] = [
    "google",
    "duckduckgo",
    "bing",
    "kagi",
    "ecosia",
    "brave",
    "startpage",
];

pub const SWITCH_TABS_KEY: &str = "⌃Tab";

pub struct PinnableSite {
    pub id: &'static str,
    pub title: &'static str,
    pub url: &'static str,
}

const fn site(id: &'static str, title: &'static str, url: &'static str) -> PinnableSite {
    PinnableSite { id, title, url }
}

pub const PINNABLE_SITES: [PinnableSite; 12] = [
    site("gmail", "Gmail", "https://mail.google.com/"),
    site("calendar", "Calendar", "https://calendar.google.com/"),
    site("slack", "Slack", "https://app.slack.com/"),
    site("notion", "Notion", "https://www.notion.so/"),
    site("figma", "Figma", "https://www.figma.com/"),
    site("github", "GitHub", "https://github.com/"),
    site("linear", "Linear", "https://linear.app/"),
    site("docs", "Docs", "https://docs.google.com/"),
    site("drive", "Drive", "https://drive.google.com/"),
    site("outlook", "Outlook", "https://outlook.office.com/mail/"),
    site("youtube", "YouTube", "https://www.youtube.com/"),
    site("spotify", "Spotify", "https://open.spotify.com/"),
];

pub const OUTRO_COMMANDS: [(&str, &str); 3] = [
    ("newTab", "Open a new tab"),
    ("focusCommandBar", "Go anywhere from the command bar"),
    ("toggleSidebar", "Hide the sidebar for more room"),
];

pub fn duration_title(minutes: f64) -> String {
    if let Some((_, title)) = TIDY_AFTER
        .iter()
        .skip(1)
        .find(|(value, _)| *value == minutes)
    {
        return (*title).to_owned();
    }
    let minutes = minutes.max(0.0).round() as u64;
    if minutes >= 1440 && minutes.is_multiple_of(1440) {
        let days = minutes / 1440;
        return if days == 1 {
            "1 day".to_owned()
        } else {
            format!("{days} days")
        };
    }
    if minutes >= 60 && minutes.is_multiple_of(60) {
        let hours = minutes / 60;
        return if hours == 1 {
            "1 hour".to_owned()
        } else {
            format!("{hours} hours")
        };
    }
    if minutes == 1 {
        "1 minute".to_owned()
    } else {
        format!("{minutes} minutes")
    }
}

pub fn frame_picked(frame: f64) -> Vec<String> {
    if frame == FRAME_DEFAULT {
        Vec::new()
    } else if frame == 0.0 {
        vec!["Edge-to-edge page".to_owned()]
    } else {
        vec![format!("Page frame {frame} pt")]
    }
}
