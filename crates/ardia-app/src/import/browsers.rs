use ardia_ui::host_data::ImportSidebar;

use super::{BrowserDefinition, Family};

const fn chromium(
    id: &'static str,
    name: &'static str,
    bundle_ids: &'static [&'static str],
    data_path: &'static str,
    keychain: (&'static str, &'static str),
) -> BrowserDefinition {
    BrowserDefinition {
        id,
        name,
        family: Family::Chromium,
        bundle_ids,
        data_path: Some(data_path),
        linux_path: None,
        keychain: Some(keychain),
        root_is_profile: false,
        sidebar: ImportSidebar::None,
    }
}

const fn linux(mut definition: BrowserDefinition, path: &'static str) -> BrowserDefinition {
    definition.linux_path = Some(path);
    definition
}

const fn root_profile(mut definition: BrowserDefinition) -> BrowserDefinition {
    definition.root_is_profile = true;
    definition
}

pub const BROWSERS: [BrowserDefinition; 28] = [
    linux(
        chromium(
            "chrome",
            "Google Chrome",
            &["com.google.Chrome"],
            "Google/Chrome",
            ("Chrome Safe Storage", "Chrome"),
        ),
        ".config/google-chrome",
    ),
    BrowserDefinition {
        id: "arc",
        name: "Arc",
        family: Family::Arc,
        bundle_ids: &["company.thebrowser.Browser"],
        data_path: Some("Arc/User Data"),
        linux_path: Some(".config/arc"),
        keychain: Some(("Arc Safe Storage", "Arc")),
        root_is_profile: false,
        sidebar: ImportSidebar::Arc,
    },
    linux(
        chromium(
            "dia",
            "Dia",
            &["company.thebrowser.dia"],
            "Dia/User Data",
            ("Dia Safe Storage", "Dia"),
        ),
        ".config/dia",
    ),
    BrowserDefinition {
        id: "safari",
        name: "Safari",
        family: Family::Safari,
        bundle_ids: &["com.apple.Safari"],
        data_path: None,
        linux_path: None,
        keychain: None,
        root_is_profile: false,
        sidebar: ImportSidebar::None,
    },
    BrowserDefinition {
        id: "firefox",
        name: "Firefox",
        family: Family::Firefox,
        bundle_ids: &["org.mozilla.firefox"],
        data_path: Some("Firefox"),
        linux_path: Some(".mozilla/firefox"),
        keychain: None,
        root_is_profile: false,
        sidebar: ImportSidebar::None,
    },
    BrowserDefinition {
        id: "zen",
        name: "Zen",
        family: Family::Firefox,
        bundle_ids: &["app.zen-browser.zen"],
        data_path: Some("zen"),
        linux_path: Some(".zen"),
        keychain: None,
        root_is_profile: false,
        sidebar: ImportSidebar::Zen,
    },
    linux(
        chromium(
            "edge",
            "Microsoft Edge",
            &["com.microsoft.edgemac"],
            "Microsoft Edge",
            ("Microsoft Edge Safe Storage", "Microsoft Edge"),
        ),
        ".config/microsoft-edge",
    ),
    linux(
        chromium(
            "edgeBeta",
            "Microsoft Edge Beta",
            &["com.microsoft.edgemac.Beta"],
            "Microsoft Edge Beta",
            ("Microsoft Edge Safe Storage", "Microsoft Edge"),
        ),
        ".config/microsoft-edge-beta",
    ),
    linux(
        chromium(
            "edgeDev",
            "Microsoft Edge Dev",
            &["com.microsoft.edgemac.Dev"],
            "Microsoft Edge Dev",
            ("Microsoft Edge Safe Storage", "Microsoft Edge"),
        ),
        ".config/microsoft-edge-dev",
    ),
    chromium(
        "edgeCanary",
        "Microsoft Edge Canary",
        &["com.microsoft.edgemac.Canary"],
        "Microsoft Edge Canary",
        ("Microsoft Edge Safe Storage", "Microsoft Edge"),
    ),
    linux(
        chromium(
            "brave",
            "Brave",
            &["com.brave.Browser"],
            "BraveSoftware/Brave-Browser",
            ("Brave Safe Storage", "Brave"),
        ),
        ".config/BraveSoftware/Brave-Browser",
    ),
    linux(
        chromium(
            "braveBeta",
            "Brave Beta",
            &["com.brave.Browser.beta"],
            "BraveSoftware/Brave-Browser-Beta",
            ("Brave Safe Storage", "Brave"),
        ),
        ".config/BraveSoftware/Brave-Browser-Beta",
    ),
    linux(
        chromium(
            "braveNightly",
            "Brave Nightly",
            &["com.brave.Browser.nightly"],
            "BraveSoftware/Brave-Browser-Nightly",
            ("Brave Safe Storage", "Brave"),
        ),
        ".config/BraveSoftware/Brave-Browser-Nightly",
    ),
    chromium(
        "braveDev",
        "Brave Dev",
        &["com.brave.Browser.dev"],
        "BraveSoftware/Brave-Browser-Dev",
        ("Brave Safe Storage", "Brave"),
    ),
    chromium(
        "braveOrigin",
        "Brave Origin",
        &["com.brave.Browser.origin"],
        "BraveSoftware/Brave-Origin",
        ("Brave Safe Storage", "Brave"),
    ),
    chromium(
        "braveOriginBeta",
        "Brave Origin Beta",
        &["com.brave.Browser.origin.beta"],
        "BraveSoftware/Brave-Origin-Beta",
        ("Brave Safe Storage", "Brave"),
    ),
    chromium(
        "braveOriginNightly",
        "Brave Origin Nightly",
        &["com.brave.Browser.origin.nightly"],
        "BraveSoftware/Brave-Origin-Nightly",
        ("Brave Safe Storage", "Brave"),
    ),
    linux(
        chromium(
            "helium",
            "Helium",
            &["net.imput.helium"],
            "net.imput.helium",
            ("Helium Storage Key", "Helium"),
        ),
        ".config/net.imput.helium",
    ),
    chromium(
        "aside",
        "Aside",
        &["at.studio.AsideBrowser"],
        "Aside",
        ("Aside Safe Storage", "Aside"),
    ),
    root_profile(chromium(
        "opera",
        "Opera",
        &["com.operasoftware.Opera"],
        "com.operasoftware.Opera",
        ("Opera Safe Storage", "Opera"),
    )),
    root_profile(chromium(
        "operaGX",
        "Opera GX",
        &["com.operasoftware.OperaGX"],
        "com.operasoftware.OperaGX",
        ("Opera Safe Storage", "Opera"),
    )),
    linux(
        chromium(
            "vivaldi",
            "Vivaldi",
            &["com.vivaldi.Vivaldi"],
            "Vivaldi",
            ("Vivaldi Safe Storage", "Vivaldi"),
        ),
        ".config/vivaldi",
    ),
    linux(
        chromium(
            "vivaldiSnapshot",
            "Vivaldi Snapshot",
            &["com.vivaldi.Vivaldi.snapshot"],
            "Vivaldi Snapshot",
            ("Vivaldi Safe Storage", "Vivaldi"),
        ),
        ".config/vivaldi-snapshot",
    ),
    chromium(
        "island",
        "Island",
        &["io.island.Island", "com.island.Island"],
        "Island",
        ("Island Safe Storage", "Island"),
    ),
    linux(
        chromium(
            "chromeBeta",
            "Google Chrome Beta",
            &["com.google.Chrome.beta"],
            "Google/Chrome Beta",
            ("Chrome Safe Storage", "Chrome"),
        ),
        ".config/google-chrome-beta",
    ),
    linux(
        chromium(
            "chromeDev",
            "Google Chrome Dev",
            &["com.google.Chrome.dev"],
            "Google/Chrome Dev",
            ("Chrome Safe Storage", "Chrome"),
        ),
        ".config/google-chrome-unstable",
    ),
    linux(
        chromium(
            "chromeCanary",
            "Google Chrome Canary",
            &["com.google.Chrome.canary"],
            "Google/Chrome Canary",
            ("Chrome Safe Storage", "Chrome"),
        ),
        ".config/google-chrome-canary",
    ),
    linux(
        chromium(
            "chromium",
            "Chromium",
            &["org.chromium.Chromium"],
            "Chromium",
            ("Chromium Safe Storage", "Chromium"),
        ),
        ".config/chromium",
    ),
];

pub fn windows_data_path(id: &str) -> Option<&'static str> {
    Some(match id {
        "chrome" => "Google/Chrome/User Data",
        "chromeBeta" => "Google/Chrome Beta/User Data",
        "chromeDev" => "Google/Chrome Dev/User Data",
        "chromeCanary" => "Google/Chrome SxS/User Data",
        "chromium" => "Chromium/User Data",
        "dia" => "Dia/User Data",
        "edge" => "Microsoft/Edge/User Data",
        "edgeBeta" => "Microsoft/Edge Beta/User Data",
        "edgeDev" => "Microsoft/Edge Dev/User Data",
        "edgeCanary" => "Microsoft/Edge SxS/User Data",
        "brave" => "BraveSoftware/Brave-Browser/User Data",
        "braveBeta" => "BraveSoftware/Brave-Browser-Beta/User Data",
        "braveNightly" => "BraveSoftware/Brave-Browser-Nightly/User Data",
        "vivaldi" => "Vivaldi/User Data",
        _ => return None,
    })
}

pub fn windows_roaming_path(id: &str) -> Option<&'static str> {
    Some(match id {
        "firefox" => "Mozilla/Firefox",
        "zen" => "zen",
        _ => return None,
    })
}
