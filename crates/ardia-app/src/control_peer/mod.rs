use crate::control_approvals::StoredApproval;

use crate::platform::control_peer as backend;

pub use backend::*;

pub const TEST_ENV: &str = "ARDIA_TEST";
pub const DOORBELL_TEST_KEY: &str = "controlDoorbell";
pub const DOORBELL_SHOWN_IN_BACKGROUND: &str = "shown";
pub const HANDOFF_TEST_KEY: &str = "controlHandoff";
pub const HALF_HOUR_SECONDS: f64 = 30.0 * 60.0;
const NAME_LIMIT: usize = 64;
const DEVELOPER_LIMIT: usize = 80;
pub const PATH_LIMIT: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signer {
    Team(String),
    Apple,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlPeer {
    pub pid: i32,
    pub path: Option<String>,
    pub identifier: Option<String>,
    pub signer: Signer,
    pub developer: Option<String>,
    pub cdhash: Option<String>,
    pub hardened: bool,
    pub bundle_name: Option<String>,
}

impl ControlPeer {
    pub fn unknown(pid: i32) -> Self {
        Self {
            pid,
            path: None,
            identifier: None,
            signer: Signer::Other,
            developer: None,
            cdhash: None,
            hardened: false,
            bundle_name: None,
        }
    }

    pub fn acts_for_others(&self) -> bool {
        self.path.as_deref().is_some_and(acts_for_others)
            || self
                .identifier
                .as_deref()
                .and_then(|identifier| identifier.rsplit('.').next())
                .is_some_and(acts_for_others)
    }

    pub fn approval_key(&self) -> Option<String> {
        if self.acts_for_others() {
            return None;
        }
        let identifier = self.identifier.as_deref().filter(|id| !id.is_empty());
        match &self.signer {
            Signer::Team(team) => identifier.map(|id| format!("team:{team}:{id}")),
            Signer::Apple => identifier.map(|id| format!("apple:{id}")),
            Signer::Other => match (&self.path, &self.cdhash) {
                (Some(path), Some(cdhash)) => Some(format!("code:{cdhash}:{path}")),
                _ => None,
            },
        }
    }

    pub fn name(&self) -> String {
        if let Some(bundle) = self.bundle_name.as_deref().filter(|b| !b.is_empty()) {
            return plain(bundle, NAME_LIMIT);
        }
        if let Some(path) = &self.path {
            let last = path
                .rsplit('/')
                .find(|part| !part.is_empty())
                .unwrap_or(path);
            return plain(last, NAME_LIMIT);
        }
        if let Some(identifier) = &self.identifier {
            return plain(identifier, NAME_LIMIT);
        }
        "An unknown program".to_owned()
    }

    pub fn signed_by(&self) -> String {
        match &self.signer {
            Signer::Team(team) => match self.developer.as_deref().filter(|d| !d.is_empty()) {
                Some(developer) => {
                    format!("Signed by {} ({team})", plain(developer, DEVELOPER_LIMIT))
                }
                None => format!("Signed by developer team {team}"),
            },
            Signer::Apple => "Part of macOS, signed by Apple".to_owned(),
            Signer::Other => "Not signed by an identified developer".to_owned(),
        }
    }

    pub fn same_code_as(&self, other: &ControlPeer) -> bool {
        self.cdhash.is_some() && self.cdhash == other.cdhash && self.path == other.path
    }

    pub fn approval(&self, key: &str, added: f64, until: Option<f64>) -> StoredApproval {
        StoredApproval {
            key: key.to_owned(),
            name: self.name(),
            signed_by: self.signed_by(),
            path: self.path.as_deref().map(|path| plain(path, PATH_LIMIT)),
            added,
            until,
        }
    }
}

fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061C}'
            | '\u{06DD}'
            | '\u{070F}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

fn is_noncharacter(c: char) -> bool {
    let code = u32::from(c);
    (0xFDD0..=0xFDEF).contains(&code) || code & 0xFFFE == 0xFFFE
}

pub fn plain(text: &str, limit: usize) -> String {
    let kept: Vec<char> = text
        .chars()
        .filter(|c| !c.is_control() && !is_format(*c) && !is_noncharacter(*c))
        .collect();
    if kept.len() > limit {
        let mut cut: String = kept[..limit.saturating_sub(1)].iter().collect();
        cut.push('…');
        cut
    } else {
        kept.into_iter().collect()
    }
}

pub fn developer_name(summary: &str) -> String {
    let mut name = summary;
    if let Some((_, after)) = name.split_once(": ") {
        name = after;
    }
    if name.ends_with(')')
        && let Some(open) = name.rfind(" (")
    {
        name = &name[..open];
    }
    name.to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ardia,
    SameUser,
    Approved(String),
    Ask(Option<String>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub own_team: Option<String>,
    pub own_code: Option<ControlPeer>,
    pub own_executable: Option<String>,
    pub same_user_is_enough: bool,
    pub shown_in_background: bool,
    pub handoff_in_background: bool,
}

impl Policy {
    pub fn for_launch(scratch: bool, test: Option<&str>) -> Self {
        let me = resolve_self();
        let test_instance = scratch && !signed_for_distribution();
        let doorbell_test = test
            .filter(|_| test_instance)
            .and_then(|text| test_value(text, DOORBELL_TEST_KEY));
        Self {
            own_team: match &me.signer {
                Signer::Team(team) => Some(team.clone()),
                _ => None,
            },
            own_code: Some(me),
            own_executable: own_executable(),
            same_user_is_enough: test_instance && !doorbell_test.as_deref().is_some_and(truthy),
            shown_in_background: doorbell_test.as_deref() == Some(DOORBELL_SHOWN_IN_BACKGROUND),
            handoff_in_background: test
                .filter(|_| test_instance)
                .and_then(|text| test_value(text, HANDOFF_TEST_KEY))
                .as_deref()
                == Some(DOORBELL_SHOWN_IN_BACKGROUND),
        }
    }

    pub fn verdict(
        &self,
        peer: &ControlPeer,
        approvals: &[StoredApproval],
        now_seconds: f64,
    ) -> Verdict {
        self.verdict_reading(peer, approvals, now_seconds, &installed_version)
    }

    pub fn verdict_reading(
        &self,
        peer: &ControlPeer,
        approvals: &[StoredApproval],
        now_seconds: f64,
        installed: &InstalledVersion,
    ) -> Verdict {
        if self.same_user_is_enough {
            return Verdict::SameUser;
        }
        if let (Some(own), Signer::Team(team)) = (&self.own_team, &peer.signer)
            && team == own
            && peer.hardened
        {
            return Verdict::Ardia;
        }
        if self
            .own_code
            .as_ref()
            .is_some_and(|me| me.same_code_as(peer))
        {
            return Verdict::Ardia;
        }
        let key = peer.approval_key();
        if let Some(key) = &key
            && approvals
                .iter()
                .any(|a| &a.key == key && a.live(now_seconds))
        {
            return Verdict::Approved(key.clone());
        }
        if let Some(key) = &key
            && let Some(kept) = approvals
                .iter()
                .find(|a| a.live(now_seconds) && carries_over(&a.key, key, installed))
        {
            return Verdict::Approved(kept.key.clone());
        }
        Verdict::Ask(key)
    }
}

pub const APPROVALS_CARRIED_OVER: &str = "cli_socket_approvals_carried_over";

pub type InstalledVersion = dyn Fn(&std::path::Path) -> Option<String>;

pub fn installed_version(plugin_store: &std::path::Path) -> Option<String> {
    crate::plugins::programs::link_target(&plugin_store.join(crate::plugins::programs::CURRENT))
}

#[derive(Debug, PartialEq, Eq)]
pub struct InstalledProgram<'a> {
    pub plugin_store: &'a str,
    pub version: &'a str,
    pub inside: &'a str,
}

fn plain_segment(segment: &str) -> bool {
    !segment.is_empty() && !segment.starts_with('.')
}

pub fn installed_program(path: &str) -> Option<InstalledProgram<'_>> {
    let marker = format!("/{}/", crate::plugins::v3::programs::STORE);
    let start = path.rfind(&marker)? + marker.len();
    let (plugin, rest) = path[start..].split_once('/')?;
    let (version, inside) = rest.split_once('/')?;
    let walks_out = inside
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..");
    (plain_segment(plugin) && plain_segment(version) && !walks_out).then(|| InstalledProgram {
        plugin_store: &path[..start + plugin.len()],
        version,
        inside,
    })
}

fn code_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix("code:")?
        .split_once(':')
        .filter(|(hash, path)| !hash.is_empty() && path.starts_with('/'))
}

pub fn carries_over(stored: &str, peer: &str, installed: &InstalledVersion) -> bool {
    let (Some((kept_hash, kept_path)), Some((hash, path))) = (code_key(stored), code_key(peer))
    else {
        return false;
    };
    let (Some(kept), Some(now)) = (installed_program(kept_path), installed_program(path)) else {
        return false;
    };
    kept_hash == hash
        && kept.plugin_store == now.plugin_store
        && kept.inside == now.inside
        && kept.version != now.version
        && installed(std::path::Path::new(now.plugin_store)).as_deref() == Some(now.version)
}

pub fn truthy(value: &str) -> bool {
    !matches!(value, "0" | "off" | "false")
}

pub fn test_value(text: &str, wanted: &str) -> Option<String> {
    text.split(',').find_map(|piece| {
        let (key, value) = match piece.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),
            None => (piece.trim(), "1"),
        };
        (key == wanted).then(|| value.to_owned())
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PeerToken(pub [u32; 8]);

impl PeerToken {
    pub fn pid(&self) -> i32 {
        self.0[5] as i32
    }

    pub fn process(&self) -> String {
        format!("{}:{}", self.0[5], self.0[7])
    }
}

pub const BROWSER_EXECUTABLES: &[&str] = &["ardia", "chrome"];

pub fn start_time_in_stat(stat: &str) -> Option<u64> {
    let after_name = &stat[stat.rfind(')')? + 1..];
    after_name.split_whitespace().nth(19)?.parse().ok()
}

pub fn token_for(uid: u32, gid: u32, pid: i32, started: u64) -> Option<PeerToken> {
    (pid > 0).then_some(PeerToken([
        0,
        uid,
        gid,
        0,
        0,
        pid as u32,
        (started >> 32) as u32,
        started as u32,
    ]))
}

pub fn started_of(token: &PeerToken) -> u64 {
    (u64::from(token.0[6]) << 32) | u64::from(token.0[7])
}

const SHELLS: &[&str] = &[
    "sh", "ash", "bash", "dash", "zsh", "ksh", "mksh", "fish", "tcsh", "csh", "busybox", "toybox",
    "env",
];

const INTERPRETERS: &[&str] = &[
    "python",
    "pypy",
    "node",
    "nodejs",
    "bun",
    "deno",
    "perl",
    "ruby",
    "jruby",
    "php",
    "php-cgi",
    "php-fpm",
    "lua",
    "luajit",
    "tclsh",
    "wish",
    "expect",
    "java",
    "mono",
    "dotnet",
    "pwsh",
    "rscript",
    "julia",
    "qjs",
    "gjs",
    "guile",
    "racket",
    "escript",
    "erl",
    "elixir",
    "osascript",
    "swift",
    "swift-frontend",
];

const CODE_HOSTS: &[&str] = &[
    "valgrind",
    "gdb",
    "gdb-multiarch",
    "lldb",
    "electron",
    "box64",
    "box86",
    "fex",
    "fexinterpreter",
    "fexloader",
    "fexbash",
    "rosetta",
    "wine",
    "wine-preloader",
    "wine64-preloader",
];

const RELAYS: &[&str] = &[
    "socat",
    "nc",
    "ncat",
    "netcat",
    "websocat",
    "curl",
    "ssh",
    "sshd",
    "sshd-session",
    "sshd-auth",
    "dropbear",
    "dbclient",
    "systemd-socket-proxyd",
];

const LOADER_AND_EMULATOR_PREFIXES: &[&str] = &["ld-", "ld.so", "qemu-"];

const ABI_LETTERS: &[char] = &['t', 'd', 'm', 'u'];

fn is_version_suffix(rest: &str) -> bool {
    let rest = rest.strip_suffix("-dbg").unwrap_or(rest);
    if rest.is_empty() {
        return true;
    }
    let numbered = rest.strip_prefix(['-', '_']).unwrap_or(rest);
    let unsuffixed = numbered.trim_end_matches(ABI_LETTERS);
    numbered.len() - unsuffixed.len() <= 2
        && unsuffixed.starts_with(|c: char| c.is_ascii_digit())
        && unsuffixed.ends_with(|c: char| c.is_ascii_digit())
        && unsuffixed
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | '_'))
}

pub fn acts_for_others(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if LOADER_AND_EMULATOR_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        return true;
    }
    let stem = name.split('.').next().unwrap_or(&name);
    [SHELLS, INTERPRETERS, CODE_HOSTS, RELAYS]
        .iter()
        .flat_map(|names| names.iter())
        .any(|root| stem.strip_prefix(root).is_some_and(is_version_suffix))
}

#[cfg(test)]
#[path = "tests/carry_over.rs"]
mod carry_over_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_linux_peer_token_carries_its_start_time_so_a_reused_pid_isnt_the_same_peer() {
        let stat =
            "1234 (odd ) name (x)) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654321 99";
        assert_eq!(start_time_in_stat(stat), Some(987_654_321));
        assert_eq!(start_time_in_stat("1234 no parens"), None);
        assert_eq!(start_time_in_stat("1 (a) S 1"), None);
        let token = token_for(1000, 1000, 1234, 0x1_0000_0002).unwrap();
        assert_eq!(token.pid(), 1234);
        assert_eq!(started_of(&token), 0x1_0000_0002);
        assert_ne!(token, token_for(1000, 1000, 1234, 3).unwrap());
        assert_eq!(token_for(1000, 1000, 0, 1), None);
        assert_eq!(token_for(1000, 1000, -1, 1), None);
    }

    #[test]
    fn a_program_that_acts_for_others_is_named_whatever_its_version_suffix_or_case() {
        for path in [
            "/usr/bin/python3.12",
            "/usr/bin/python3",
            "/usr/bin/node",
            "/usr/bin/bun",
            "/usr/bin/perl5.38.2",
            "/usr/bin/bash",
            "/usr/bin/java",
            "/lib64/ld-linux-x86-64.so.2",
            "/lib/ld-musl-x86_64.so.1",
            "/usr/bin/qemu-aarch64",
            "/usr/bin/python3.13t",
            "/usr/bin/python3t",
            "/usr/bin/python3.13td",
            "/usr/bin/python3.12m",
            "/usr/bin/python3.12-dbg",
            "/usr/bin/pypy3.10",
            "/bin/ash",
            "/usr/bin/ruby3.3",
            "/usr/bin/php-cgi8.3",
            "/usr/bin/zsh-5.9",
            "/usr/bin/lua5.4",
            "/usr/bin/node20",
            "/usr/bin/gdb",
            "/usr/bin/gdb-multiarch",
            "/usr/bin/lldb",
            "/usr/bin/lldb-18",
            "/usr/lib/llvm-18/bin/lldb",
            "/usr/bin/socat",
            "/usr/bin/socat1",
            "/bin/nc",
            "/bin/nc.openbsd",
            "/bin/nc.traditional",
            "/usr/bin/nc6",
            "/usr/bin/ncat",
            "/usr/bin/netcat",
            "/usr/local/bin/websocat",
            "/usr/bin/curl",
            "/usr/bin/ssh",
            "/usr/sbin/sshd",
            "/usr/lib/openssh/sshd-session",
            "/usr/libexec/sshd-session",
            "/usr/lib/openssh/sshd-auth",
            "/usr/sbin/dropbear",
            "/usr/bin/dbclient",
            "/usr/lib/systemd/systemd-socket-proxyd",
            "/opt/app/electron",
            "/Applications/Electron.app/Contents/MacOS/Electron",
            "/usr/bin/toybox",
            "/bin/busybox",
            "/usr/local/bin/box64",
            "/usr/local/bin/box86",
            "/usr/bin/FEXInterpreter",
            "/usr/bin/FEXLoader",
            "/usr/bin/FEX",
            "/usr/bin/FEXBash",
            "/mnt/rosetta/rosetta",
            "/usr/bin/wine",
            "/usr/bin/wine64",
            "/usr/lib/wine/wine64-preloader",
            "/usr/lib/wine/wine-preloader",
            "/usr/bin/mono",
            "/usr/bin/dotnet",
            "/usr/bin/expect",
            "/usr/bin/osascript",
            "/usr/bin/swift-frontend",
            "/usr/bin/BASH",
            "/usr/bin/SoCat",
            "/Library/Frameworks/Python.framework/Versions/3.12/Resources/Python.app/Contents/MacOS/Python",
            "/usr/local/bin/box64-dbg",
            "/usr/local/bin/box64-1.0",
            "/usr/local/bin/box64_2",
            "/usr/local/bin/box86-dbg",
            "/usr/local/bin/box86-0.3.8",
            "/usr/lib/wine/wine64-1.0",
            "/usr/lib/wine/wine64-preloader-dbg",
            "/usr/bin/FEXInterpreter-2503",
            "/usr/bin/socat-dbg",
            "/usr/bin/python3-dbg",
            "/usr/bin/python3_12",
        ] {
            assert!(acts_for_others(path), "{path}");
        }
        for path in [
            "/home/a/.local/share/ardia/cli/bin/ardia-core",
            "/usr/bin/sleep",
            "/usr/local/bin/agent",
            "/usr/bin/ldconfig",
            "/usr/bin/shellcheck",
            "/opt/nodetool",
            "/usr/bin/mutt",
            "/usr/bin/umount",
            "/usr/bin/x264",
            "/usr/bin/bashd",
            "/usr/bin/ssh-agent",
            "/usr/bin/ssh-keygen",
            "/usr/bin/ncdu",
            "/usr/bin/curl-config",
            "/usr/bin/box",
            "/usr/bin/boxes",
            "/usr/bin/fexpr",
            "/usr/bin/wineserver",
            "/usr/bin/electron-builder",
            "/usr/bin/swiftlint",
            "/usr/local/bin/socatx",
            "/Applications/Claude.app/Contents/MacOS/Claude",
            "/usr/bin/box-dbg",
            "/usr/bin/box-1.0",
            "/usr/bin/box2",
            "/usr/bin/box64x",
            "/usr/bin/nc-",
            "/usr/bin/python3x",
            "/usr/bin/python3tdm",
            "/usr/bin/wine64-preloaderx",
        ] {
            assert!(!acts_for_others(path), "{path}");
        }
    }

    fn signed(signer: Signer, path: &str, identifier: &str) -> ControlPeer {
        ControlPeer {
            path: Some(path.into()),
            identifier: Some(identifier.into()),
            cdhash: Some("c0ffee".into()),
            ..peer(signer)
        }
    }

    #[test]
    fn a_macos_relay_or_code_host_is_never_remembered_by_identifier_team_or_cdhash() {
        let refused = [
            signed(Signer::Apple, "/usr/bin/ssh", "com.apple.ssh"),
            signed(Signer::Apple, "/usr/sbin/sshd", "com.apple.sshd"),
            signed(
                Signer::Apple,
                "/usr/libexec/sshd-session",
                "com.apple.sshd-session",
            ),
            signed(Signer::Apple, "/usr/bin/nc", "com.apple.nc"),
            signed(Signer::Apple, "/usr/bin/curl", "com.apple.curl"),
            signed(Signer::Apple, "/bin/zsh", "com.apple.zsh"),
            signed(Signer::Apple, "/usr/bin/perl5.34", "com.apple.perl5"),
            signed(Signer::Apple, "/usr/bin/osascript", "com.apple.osascript"),
            signed(Signer::Apple, "/Users/a/bin/agent", "com.apple.ssh"),
            signed(Signer::Apple, "/Users/a/bin/agent", "com.apple.bash"),
            signed(
                Signer::Team("59GAB85EFG".into()),
                "/Library/Developer/CommandLineTools/Library/Frameworks/Python3.framework/Versions/3.9/Resources/Python.app/Contents/MacOS/Python",
                "com.apple.python3",
            ),
            signed(Signer::Team("TEAM2".into()), "/usr/local/bin/node", "node"),
            signed(
                Signer::Team("TEAM1".into()),
                "/Applications/Electron.app/Contents/MacOS/Electron",
                "com.github.Electron",
            ),
            signed(
                Signer::Team("TEAM3".into()),
                "/Applications/Visual Studio Code.app/Contents/MacOS/Electron",
                "com.microsoft.VSCode",
            ),
            signed(
                Signer::Other,
                "/opt/homebrew/Cellar/socat/1.8.0.3/bin/socat",
                "socat",
            ),
            signed(
                Signer::Other,
                "/opt/homebrew/Cellar/websocat/1.14.0/bin/websocat",
                "websocat-55554944",
            ),
            signed(
                Signer::Other,
                "/opt/homebrew/Cellar/node/25.2.1/bin/node",
                "node-555549441a98308d58cf3829b0d78c7dfa24a12d",
            ),
        ];
        let policy = Policy::default();
        for program in refused {
            assert!(program.acts_for_others(), "{program:?}");
            assert_eq!(program.approval_key(), None, "{program:?}");
            let old_key = match &program.signer {
                Signer::Team(team) => format!(
                    "team:{team}:{}",
                    program.identifier.as_deref().unwrap_or("")
                ),
                Signer::Apple => format!("apple:{}", program.identifier.as_deref().unwrap_or("")),
                Signer::Other => format!("code:c0ffee:{}", program.path.as_deref().unwrap_or("")),
            };
            assert_eq!(
                policy.verdict(&program, &[stored(&old_key, None)], 0.0),
                Verdict::Ask(None),
                "an Always Allow saved before still asks {program:?}"
            );
        }
        let remembered = [
            signed(Signer::Apple, "/usr/bin/sqlite3", "com.apple.sqlite3"),
            signed(
                Signer::Team("TEAM1".into()),
                "/Applications/Claude.app/Contents/MacOS/Claude",
                "com.anthropic.claudefordesktop",
            ),
            signed(Signer::Other, "/usr/local/bin/agent", "agent-1f2e"),
        ];
        for program in remembered {
            let key = program.approval_key();
            assert!(key.is_some(), "{program:?}");
            assert_eq!(policy.verdict(&program, &[], 0.0), Verdict::Ask(key));
        }
    }

    fn peer(signer: Signer) -> ControlPeer {
        ControlPeer {
            pid: 42,
            path: Some("/usr/local/bin/agent".into()),
            identifier: Some("com.example.agent".into()),
            signer,
            developer: Some("Example Corp".into()),
            cdhash: Some("abc123".into()),
            hardened: true,
            bundle_name: None,
        }
    }

    pub(crate) fn stored(key: &str, until: Option<f64>) -> StoredApproval {
        StoredApproval {
            key: key.into(),
            name: "agent".into(),
            signed_by: "x".into(),
            path: None,
            added: 0.0,
            until,
        }
    }

    #[test]
    fn keys_names_and_signers_match_the_old_peer() {
        let team = peer(Signer::Team("TEAM1".into()));
        assert_eq!(
            team.approval_key().as_deref(),
            Some("team:TEAM1:com.example.agent")
        );
        assert_eq!(team.signed_by(), "Signed by Example Corp (TEAM1)");
        assert_eq!(team.name(), "agent");
        let apple = peer(Signer::Apple);
        assert_eq!(
            apple.approval_key().as_deref(),
            Some("apple:com.example.agent")
        );
        assert_eq!(apple.signed_by(), "Part of macOS, signed by Apple");
        let other = peer(Signer::Other);
        assert_eq!(
            other.approval_key().as_deref(),
            Some("code:abc123:/usr/local/bin/agent")
        );
        assert_eq!(other.signed_by(), "Not signed by an identified developer");
        let unhashed = ControlPeer {
            cdhash: None,
            ..other
        };
        assert_eq!(unhashed.approval_key(), None);
        let nameless = ControlPeer {
            developer: None,
            ..peer(Signer::Team("T".into()))
        };
        assert_eq!(nameless.signed_by(), "Signed by developer team T");
        let bundled = ControlPeer {
            bundle_name: Some("Claude".into()),
            ..peer(Signer::Other)
        };
        assert_eq!(bundled.name(), "Claude");
        assert_eq!(ControlPeer::unknown(1).name(), "An unknown program");
    }

    #[test]
    fn plain_text_drops_controls_and_cuts_with_an_ellipsis() {
        assert_eq!(plain("a\u{0007}b\u{200B}c\u{202E}d", 10), "abcd");
        assert_eq!(plain("abcdef", 4), "abc…");
        assert_eq!(plain("abcd", 4), "abcd");
        assert_eq!(
            developer_name("Developer ID Application: Example Corp (TEAM1)"),
            "Example Corp"
        );
        assert_eq!(developer_name("Plain"), "Plain");
    }

    #[test]
    fn verdicts_follow_the_old_policy() {
        let now = 1_000.0;
        let other = peer(Signer::Other);
        let key = other.approval_key().expect("key");
        let policy = Policy::default();
        assert_eq!(
            policy.verdict(&other, &[], now),
            Verdict::Ask(Some(key.clone()))
        );
        assert_eq!(
            policy.verdict(&other, &[stored(&key, None)], now),
            Verdict::Approved(key.clone())
        );
        assert_eq!(
            policy.verdict(&other, &[stored(&key, Some(now + 1.0))], now),
            Verdict::Approved(key.clone())
        );
        assert_eq!(
            policy.verdict(&other, &[stored(&key, Some(now))], now),
            Verdict::Ask(Some(key.clone()))
        );
        assert_eq!(
            policy.verdict(&other, &[stored("code:other:/x", None)], now),
            Verdict::Ask(Some(key))
        );
        let bypass = Policy {
            same_user_is_enough: true,
            ..Policy::default()
        };
        assert_eq!(bypass.verdict(&other, &[], now), Verdict::SameUser);
        let ours = Policy {
            own_team: Some("TEAM1".into()),
            ..Policy::default()
        };
        let sibling = peer(Signer::Team("TEAM1".into()));
        assert_eq!(ours.verdict(&sibling, &[], now), Verdict::Ardia);
        let soft = ControlPeer {
            hardened: false,
            ..sibling
        };
        assert!(matches!(
            ours.verdict(&soft, &[], now),
            Verdict::Ask(Some(_))
        ));
        let same_binary = Policy {
            own_code: Some(other.clone()),
            ..Policy::default()
        };
        assert_eq!(same_binary.verdict(&other, &[], now), Verdict::Ardia);
        let unkeyed = ControlPeer::unknown(9);
        assert_eq!(policy.verdict(&unkeyed, &[], now), Verdict::Ask(None));
    }

    #[test]
    fn the_test_variable_reads_like_launch_config() {
        assert_eq!(
            test_value("onboarding,controlDoorbell", DOORBELL_TEST_KEY).as_deref(),
            Some("1")
        );
        assert_eq!(
            test_value("controlDoorbell = shown", DOORBELL_TEST_KEY).as_deref(),
            Some("shown")
        );
        assert_eq!(test_value("onboarding=1", DOORBELL_TEST_KEY), None);
        assert!(truthy("1") && truthy("shown"));
        assert!(!truthy("0") && !truthy("off") && !truthy("false"));
        let token = PeerToken([0, 0, 0, 0, 0, 77, 0, 3]);
        assert_eq!(token.pid(), 77);
        assert_eq!(token.process(), "77:3");
    }

    #[test]
    fn half_hour_approvals_carry_the_old_expiry() {
        let approval = peer(Signer::Other).approval("k", 100.0, Some(100.0 + HALF_HOUR_SECONDS));
        assert_eq!(approval.until, Some(1_900.0));
        assert_eq!(approval.name, "agent");
        assert_eq!(approval.path.as_deref(), Some("/usr/local/bin/agent"));
    }
}
