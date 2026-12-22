use cosmic_text::{
    FontSystem,
    fontdb::{Database, FaceInfo, ID, Language, Source, Stretch, Style, Weight},
};
use fontconfig_parser::FontConfig;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsString,
    fs::{self, DirBuilder, DirEntry, FileType, Metadata},
    hash::{DefaultHasher, Hasher},
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, FileExt, MetadataExt},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

const FORMAT: &str = "ardia-font-index 1 fontdb 0.23.0";
const AXIS_READERS: usize = 4;
const LARGEST_INDEX: u64 = 64 << 20;
const STRETCHES: [Stretch; 9] = [
    Stretch::UltraCondensed,
    Stretch::ExtraCondensed,
    Stretch::Condensed,
    Stretch::SemiCondensed,
    Stretch::Normal,
    Stretch::SemiExpanded,
    Stretch::Expanded,
    Stretch::ExtraExpanded,
    Stretch::UltraExpanded,
];

type Entries = HashMap<PathBuf, Entry>;

#[derive(Serialize, Deserialize)]
struct Entry {
    stamp: Stamp,
    faces: Vec<Face>,
    #[serde(skip)]
    used: bool,
}

#[derive(PartialEq, Serialize, Deserialize)]
struct Stamp {
    size: u64,
    inode: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

#[derive(Serialize, Deserialize)]
struct Face {
    index: u32,
    families: Vec<(String, bool)>,
    post_script_name: String,
    italic: bool,
    oblique: bool,
    weight: u16,
    stretch: u16,
    monospaced: bool,
}

#[derive(Default)]
struct Scan {
    database: Database,
    entries: Entries,
    seen: HashSet<PathBuf>,
    parsed: usize,
    changed: bool,
}

pub(crate) fn font_system() -> FontSystem {
    let shared = !cfg!(any(test, debug_assertions));
    let index = index_path(|name| env::var_os(name), shared);
    let mut scan = Scan::new(index.as_deref());
    for folder in configure(&mut scan.database) {
        scan.folder(&folder);
    }
    let reused = scan.parsed < scan.entries.len();
    let (database, entries) = scan.finish();
    let known = reused.then(|| font_files(&database));
    let work = move || {
        if let Some(files) = known {
            preload_axes(&files);
        }
        if let (Some(index), Some(entries)) = (index, entries)
            && let Err(error) = write(&index, &entries)
        {
            log::warn!("the font index wasn't saved: {}", error.kind());
        }
    };
    let _ = thread::Builder::new().name("font-index".into()).spawn(work);
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en-US".into());
    FontSystem::new_with_locale_and_db(locale, database)
}

fn font_files(database: &Database) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = database
        .faces()
        .filter_map(|face| match &face.source {
            Source::File(path) => Some(path.clone()),
            _ => None,
        })
        .collect();
    files.dedup();
    files
}

fn preload_axes(files: &[PathBuf]) {
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..AXIS_READERS {
            let read = || {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let _ = read_axes(file);
                }
            };
            let _ = thread::Builder::new().spawn_scoped(scope, read);
        }
    });
}

fn read_axes(path: &Path) -> io::Result<bool> {
    let file = fs::File::open(path)?;
    unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
    let mut page = [0; 4096];
    let length = file.read_at(&mut page, 0)?;
    let tables = page[..length].get(12..).unwrap_or_default();
    let axes = tables
        .chunks_exact(16)
        .find(|table| table.starts_with(b"fvar"));
    let Some(&[_, _, _, _, _, _, _, _, a, b, c, d, ..]) = axes else {
        return Ok(false);
    };
    let offset = u32::from_be_bytes([a, b, c, d]);
    Ok(file.read_at(&mut page, offset.into())? > 0)
}

fn index_path(env: impl Fn(&str) -> Option<OsString>, shared: bool) -> Option<PathBuf> {
    let folder = |name| {
        env(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if env("ARDIA_DATA_DIR").is_some_and(|value| !value.is_empty()) {
        let data = folder("ARDIA_DATA_DIR").filter(|data| data.is_dir())?;
        return Some(data.join("Cache/font-index"));
    }
    if !shared || env("ARDIA_BACKGROUND").is_some_and(|value| !value.is_empty() && value != "0") {
        return None;
    }
    let cache = folder("XDG_CACHE_HOME").or_else(|| Some(folder("HOME")?.join(".cache")))?;
    Some(cache.join("ardia-gpui/font-index"))
}

fn configure(database: &mut Database) -> Vec<PathBuf> {
    let home = env::var("HOME").ok().map(PathBuf::from);
    let mut config = FontConfig::default();
    if let Ok(file) = env::var("FONTCONFIG_FILE") {
        let _ = config.merge_config(&file);
    } else {
        let user = env::var("XDG_CONFIG_HOME").ok().map(PathBuf::from);
        let user = user.or_else(|| Some(home.as_ref()?.join(".config")));
        if !user.is_some_and(|user| {
            let file = user.join("fontconfig/fonts.conf");
            config.merge_config(&file).is_ok()
        }) {
            let _ = config.merge_config("/etc/fonts/local.conf");
        }
        let _ = config.merge_config("/etc/fonts/fonts.conf");
    }
    for alias in &config.aliases {
        let mut names = [&alias.prefer, &alias.accept, &alias.default]
            .into_iter()
            .flatten();
        let Some(name) = names.next() else {
            continue;
        };
        match alias.alias.to_lowercase().as_str() {
            "cursive" => database.set_cursive_family(name),
            "fantasy" => database.set_fantasy_family(name),
            _ => {}
        }
    }
    database.set_monospace_family("Noto Sans Mono");
    database.set_sans_serif_family("Open Sans");
    database.set_serif_family("DejaVu Serif");
    let mut folders: Vec<PathBuf> = config.dirs.into_iter().map(|dir| dir.path).collect();
    if folders.is_empty() {
        let usual = [
            "/usr/share/fonts",
            "/usr/local/share/fonts",
            "~/.fonts",
            "~/.local/share/fonts",
        ];
        folders.extend(usual.map(PathBuf::from));
    }
    let resolve = |folder: PathBuf| match folder.strip_prefix("~") {
        Ok(rest) => Some(home.as_ref()?.join(rest)),
        Err(_) => Some(folder),
    };
    folders.into_iter().filter_map(resolve).collect()
}

impl Scan {
    fn new(index: Option<&Path>) -> Self {
        Self {
            entries: index.and_then(read).unwrap_or_default(),
            ..Self::default()
        }
    }

    fn folder(&mut self, folder: &Path) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let Some((path, kind)) = self.unseen(&entry) else {
                continue;
            };
            if kind.is_dir() {
                self.folder(&path);
            } else if kind.is_file()
                && let Some("ttf" | "ttc" | "TTF" | "TTC" | "otf" | "otc" | "OTF" | "OTC") =
                    path.extension().and_then(|extension| extension.to_str())
                && let Err(error) = self.file(&path)
            {
                log::warn!("a font file can't be read: {}", error.kind());
            }
        }
    }

    fn unseen(&mut self, entry: &DirEntry) -> Option<(PathBuf, FileType)> {
        let path = entry.path();
        let kind = entry.file_type().ok()?;
        if !kind.is_symlink() {
            let fresh = self.seen.is_empty() || self.seen.insert(path.clone());
            return fresh.then_some((path, kind));
        }
        let kind = fs::metadata(&path).ok()?.file_type();
        let path = fs::canonicalize(path).ok()?;
        self.seen.insert(path.clone()).then_some((path, kind))
    }

    fn file(&mut self, path: &Path) -> io::Result<()> {
        let stamp = Stamp::from(fs::metadata(path)?);
        if self
            .entries
            .get(path)
            .is_none_or(|entry| entry.stamp != stamp)
        {
            self.parsed += 1;
            let mut parsed = Database::new();
            parsed.load_font_file(path)?;
            let entry = Entry {
                stamp,
                faces: parsed.faces().map(Face::from).collect(),
                used: false,
            };
            self.entries.insert(path.to_owned(), entry);
            self.changed |= path.to_str().is_some();
        }
        if let Some(entry) = self.entries.get_mut(path) {
            entry.used = true;
            for face in &entry.faces {
                self.database.push_face_info(face.info(path));
            }
        }
        Ok(())
    }

    fn finish(mut self) -> (Database, Option<Entries>) {
        let known = self.entries.len();
        self.entries.retain(|_, entry| entry.used);
        let changed = self.changed || self.entries.len() != known;
        (self.database, changed.then_some(self.entries))
    }
}

impl From<Metadata> for Stamp {
    fn from(file: Metadata) -> Self {
        Self {
            size: file.size(),
            inode: file.ino(),
            modified: (file.mtime(), file.mtime_nsec()),
            changed: (file.ctime(), file.ctime_nsec()),
        }
    }
}

impl From<&FaceInfo> for Face {
    fn from(face: &FaceInfo) -> Self {
        let english = |language: &Language| *language == Language::English_UnitedStates;
        let families = face.families.iter();
        Self {
            index: face.index,
            families: families
                .map(|(name, language)| (name.clone(), english(language)))
                .collect(),
            post_script_name: face.post_script_name.clone(),
            italic: face.style == Style::Italic,
            oblique: face.style == Style::Oblique,
            weight: face.weight.0,
            stretch: face.stretch.to_number(),
            monospaced: face.monospaced,
        }
    }
}

impl Face {
    fn info(&self, path: &Path) -> FaceInfo {
        let language = |english| match english {
            true => Language::English_UnitedStates,
            false => Language::Unknown,
        };
        let families = self.families.iter();
        FaceInfo {
            id: ID::dummy(),
            source: Source::File(path.to_owned()),
            index: self.index,
            families: families
                .map(|(name, english)| (name.clone(), language(*english)))
                .collect(),
            post_script_name: self.post_script_name.clone(),
            style: match (self.italic, self.oblique) {
                (true, _) => Style::Italic,
                (_, true) => Style::Oblique,
                _ => Style::Normal,
            },
            weight: Weight(self.weight),
            stretch: STRETCHES[usize::from(self.stretch.clamp(1, 9)) - 1],
            monospaced: self.monospaced,
        }
    }
}

fn header(body: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    hasher.write(body);
    format!("{FORMAT} {:016x}\n", hasher.finish())
}

fn read(index: &Path) -> Option<Entries> {
    let file = fs::symlink_metadata(index).ok()?;
    if !file.is_file() || file.len() > LARGEST_INDEX {
        return None;
    }
    let bytes = fs::read(index).ok()?;
    let start = bytes.iter().position(|byte| *byte == b'\n')? + 1;
    let (found, body) = bytes.split_at(start);
    if found != header(body).as_bytes() {
        return None;
    }
    let entries: Vec<(PathBuf, Entry)> = serde_json::from_slice(body).ok()?;
    Some(entries.into_iter().collect())
}

fn write(index: &Path, entries: &Entries) -> io::Result<()> {
    let named = entries.iter().filter(|(path, _)| path.to_str().is_some());
    let body = serde_json::to_vec(&named.collect::<Vec<_>>())?;
    let folder = index.parent().ok_or(io::ErrorKind::InvalidInput)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(header(&body).as_bytes())?;
    file.write_all(&body)?;
    file.persist(index)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic_text::fontdb::Family;
    use std::os::unix::fs::symlink;

    const FONTS: [(&str, &[u8]); 7] = [
        ("Arabic", include_bytes!("../../tests/fonts/Arabic.ttf")),
        ("Han", include_bytes!("../../tests/fonts/Han.ttf")),
        ("Kana", include_bytes!("../../tests/fonts/Kana.ttf")),
        ("Mono", include_bytes!("../../tests/fonts/Mono.ttf")),
        ("Primary", include_bytes!("../../tests/fonts/Primary.ttf")),
        ("Static", include_bytes!("../../tests/fonts/Static.ttf")),
        ("Thai", include_bytes!("../../tests/fonts/Thai.ttf")),
    ];

    fn font(name: &str) -> &'static [u8] {
        FONTS.iter().find(|(known, _)| *known == name).unwrap().1
    }

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for folder in ["fonts/nested", "elsewhere"] {
            fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        for (name, path) in [
            ("Primary", "fonts/Primary.ttf"),
            ("Static", "fonts/nested/Static.ttf"),
            ("Mono", "fonts/nested/Mono.TTF"),
            ("Han", "elsewhere/Han.ttf"),
            ("Thai", "elsewhere/Thai.ttf"),
            ("Kana", "fonts/ignored.woff"),
        ] {
            fs::write(root.path().join(path), font(name)).unwrap();
        }
        fs::write(root.path().join("fonts/broken.ttf"), "not a font").unwrap();
        for (target, link) in [
            ("elsewhere", "fonts/linked"),
            ("elsewhere/Thai.ttf", "fonts/Thai.ttf"),
            ("fonts", "elsewhere/loop"),
        ] {
            symlink(root.path().join(target), root.path().join(link)).unwrap();
        }
        root
    }

    const FIXTURE_FILES: usize = 6;

    fn describe(database: &Database) -> Vec<String> {
        let faces = database.faces().map(|face| {
            let mut face = face.clone();
            for (_, language) in &mut face.families {
                if *language != Language::English_UnitedStates {
                    *language = Language::Unknown;
                }
            }
            format!("{face:?}")
        });
        faces.collect()
    }

    fn load(root: &Path) -> (Database, usize) {
        let index = root.join("cache/index");
        let mut scan = Scan::new(Some(&index));
        scan.folder(&root.join("fonts"));
        let parsed = scan.parsed;
        let (database, entries) = scan.finish();
        if let Some(entries) = entries {
            let _ = write(&index, &entries);
        }
        (database, parsed)
    }

    #[track_caller]
    fn check(root: &Path, expected_parses: usize) {
        let mut full = Database::new();
        full.load_fonts_dir(root.join("fonts"));
        let (database, parsed) = load(root);
        assert_eq!(describe(&database), describe(&full));
        assert_eq!(parsed, expected_parses);
    }

    #[test]
    fn unchanged_fonts_are_never_parsed_again() {
        let root = fixture();
        check(root.path(), FIXTURE_FILES);
        check(root.path(), 0);
    }

    #[test]
    fn added_replaced_and_removed_fonts_are_noticed() {
        let root = fixture();
        let primary = root.path().join("fonts/Primary.ttf");
        check(root.path(), FIXTURE_FILES);
        fs::write(root.path().join("fonts/Arabic.ttf"), font("Arabic")).unwrap();
        check(root.path(), 1);
        let old = fs::metadata(&primary).unwrap();
        let mut other = font("Static").to_vec();
        other.resize(old.len() as usize, 0);
        let replacement = root.path().join("replacement");
        fs::write(&replacement, other).unwrap();
        let file = fs::File::options().write(true).open(&replacement).unwrap();
        file.set_modified(old.modified().unwrap()).unwrap();
        fs::rename(&replacement, &primary).unwrap();
        check(root.path(), 1);
        fs::remove_file(&primary).unwrap();
        check(root.path(), 0);
        assert!(
            !read(&root.path().join("cache/index"))
                .unwrap()
                .contains_key(&primary)
        );
    }

    #[test]
    fn an_unusable_index_falls_back_to_a_full_scan() {
        let root = fixture();
        let index = root.path().join("cache/index");
        check(root.path(), FIXTURE_FILES);
        let good = fs::read(&index).unwrap();
        let mut damaged = good.clone();
        let last = damaged.len() - 9;
        damaged[last] ^= 1;
        let older = String::from_utf8(good.clone())
            .unwrap()
            .replacen("index 1", "index 0", 1);
        for bad in [
            &good[..good.len() / 2],
            &damaged,
            older.as_bytes(),
            b"",
            b"\n",
            b"\xff",
        ] {
            fs::write(&index, bad).unwrap();
            check(root.path(), FIXTURE_FILES);
            check(root.path(), 0);
        }
        fs::remove_file(&index).unwrap();
        check(root.path(), FIXTURE_FILES);
    }

    #[test]
    fn a_cache_that_cannot_be_written_loses_no_font() {
        let root = fixture();
        fs::write(root.path().join("cache"), "a file, not a folder").unwrap();
        check(root.path(), FIXTURE_FILES);
        check(root.path(), FIXTURE_FILES);
    }

    #[test]
    fn saves_replace_a_link_and_never_show_a_partial_index() {
        let root = fixture();
        let index = root.path().join("cache/index");
        let target = root.path().join("precious");
        check(root.path(), FIXTURE_FILES);
        fs::rename(&index, &target).unwrap();
        let before = fs::read(&target).unwrap();
        symlink(&target, &index).unwrap();
        check(root.path(), FIXTURE_FILES);
        assert_eq!(fs::read(&target).unwrap(), before);
        assert!(fs::symlink_metadata(&index).unwrap().is_file());
        let entries = read(&index).unwrap();
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| (0..25).for_each(|_| write(&index, &entries).unwrap()));
            }
            for _ in 0..100 {
                assert_eq!(read(&index).unwrap().len(), FIXTURE_FILES);
            }
        });
        assert_eq!(fs::read_dir(root.path().join("cache")).unwrap().count(), 1);
    }

    #[test]
    fn the_font_system_matches_cosmic_text() {
        if env::var_os("FONT_INDEX_TEST").is_none() {
            let root = fixture();
            let config = root.path().join("fonts.conf");
            let text = "<fontconfig><dir>~/fonts</dir><dir>~/elsewhere</dir>\
                <alias><family>cursive</family><prefer><family>Hand</family></prefer></alias>\
                <alias><family>Fantasy</family><default><family>Dragon</family></default></alias>\
                <alias><family>monospace</family><accept><family>Mono</family></accept></alias>\
                </fontconfig>";
            fs::write(&config, text).unwrap();
            let output = std::process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "linux::font_index::tests::the_font_system_matches_cosmic_text",
                ])
                .env("FONT_INDEX_TEST", "1")
                .env("FONTCONFIG_FILE", config)
                .env("HOME", root.path())
                .env("ARDIA_DATA_DIR", root.path())
                .env("LANG", "de_DE.UTF-8")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && text.contains("1 passed"),
                "{text}"
            );
            return;
        }
        let expected = FontSystem::new();
        for _ in 0..2 {
            let actual = font_system();
            assert_eq!(actual.locale(), expected.locale());
            assert_eq!(describe(actual.db()), describe(expected.db()));
            for family in [
                Family::Serif,
                Family::SansSerif,
                Family::Cursive,
                Family::Fantasy,
                Family::Monospace,
            ] {
                assert_eq!(
                    actual.db().family_name(&family),
                    expected.db().family_name(&family)
                );
            }
        }
        assert_eq!(expected.db().family_name(&Family::Fantasy), "Dragon");
    }

    #[test]
    fn only_an_installed_app_uses_the_shared_cache() {
        let data = tempfile::tempdir().unwrap();
        let data = data.path().to_str().unwrap();
        let path = |shared, values: &[(&str, &str)]| {
            let value = |name: &str| values.iter().find(|(key, _)| *key == name);
            index_path(|name| value(name).map(|(_, value)| value.into()), shared)
        };
        let home = ("HOME", "/home/a");
        let shared = Some(PathBuf::from("/home/a/.cache/ardia-gpui/font-index"));
        assert_eq!(path(true, &[home]), shared);
        assert_eq!(path(true, &[home, ("XDG_CACHE_HOME", "relative")]), shared);
        assert_eq!(
            path(true, &[home, ("XDG_CACHE_HOME", "/cache")]),
            Some("/cache/ardia-gpui/font-index".into())
        );
        assert_eq!(path(false, &[home]), None);
        assert_eq!(path(true, &[home, ("ARDIA_BACKGROUND", "1")]), None);
        assert_eq!(
            path(true, &[home, ("ARDIA_DATA_DIR", "/missing/folder")]),
            None
        );
        for shared in [true, false] {
            assert_eq!(
                path(
                    shared,
                    &[home, ("ARDIA_BACKGROUND", "1"), ("ARDIA_DATA_DIR", data)]
                ),
                Some(Path::new(data).join("Cache/font-index"))
            );
        }
    }

    #[test]
    fn axes_are_found_in_variable_fonts_only() {
        for (name, variable) in [("Primary", true), ("Mono", true), ("Static", false)] {
            let file = tempfile::NamedTempFile::new().unwrap();
            fs::write(file.path(), font(name)).unwrap();
            assert_eq!(read_axes(file.path()).unwrap(), variable, "{name}");
        }
        let short = tempfile::NamedTempFile::new().unwrap();
        assert!(!read_axes(short.path()).unwrap());
    }

    #[test]
    fn launch_never_builds_the_full_scan() {
        let launch = include_str!("platform.rs");
        assert!(launch.contains("font_index::font_system()"));
        for scan in ["CosmicTextSystem::new(", "FontSystem::new("] {
            assert!(!launch.contains(scan), "{scan} parses every installed font");
        }
    }

    #[test]
    fn the_format_names_the_fontdb_that_parsed_the_faces() {
        let lock = include_str!("../../../../../Cargo.lock");
        let cosmic = lock
            .split("[[package]]")
            .find(|entry| entry.contains("name = \"cosmic-text\""));
        let version = FORMAT.split_once("fontdb").unwrap().1;
        assert!(
            cosmic.unwrap().contains(&format!("\"fontdb{version}\"")),
            "fontdb changed: compare Scan and configure with its load_system_fonts, then update FORMAT"
        );
    }
}
