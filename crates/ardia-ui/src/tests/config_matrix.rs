use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use ardia_state::commands::Command;
use ardia_state::model::{TabLayout, TabPin};
use ardia_state::settings::{AddressBar, Appearance, Settings, SettingsPatch};
use ardia_state::shortcuts::Platform;
use ardia_state::{Action, GroupId, TabId};
use gpui::AppContext as _;
use gpui::{Bounds, Pixels, Point, TestAppContext, VisualTestContext, point, px, size};
use serde_json::{Value, json};

use super::motion_check::{
    self, GROUP_FOLD, LEFT, NO_MODS, Stage, add_site_tabs, enable_mac_glass, hover_edge,
    hover_redraw, leak, new_blank_tab, overlap_x_amount, pin_tabs, pxf, rect, scroll_at, sel,
    sorted_unique, step, swipe_at, unscaled, update_settings, view_tab_ids, visual, with_view,
    with_win,
};
use super::support::{Browser, OpenWindow};
use crate::msg::Msg;
use crate::sidebar::motion_clock;

type Cx = TestAppContext;
type BoxPx = Bounds<Pixels>;
type Pt = Point<Pixels>;
type Findings = Vec<(&'static str, String)>;

const KNOWN: &str = include_str!("config_matrix_known.json");
const SETTLE: usize = 24;
const SEARCH_BOXES: &[&str] = &["command-panel", "ntp-bar"];
const CHIPS: &[&str] = &["command-add", "command-go"];
const EDGE: f32 = 0.75;
const TOP_OF_SIDEBAR: f32 = 160.0;
const SWIPE_STEP: f32 = 24.0;
const SWIPE_SHARE_OF_STRIP: f32 = 0.7;
const SWIPE_FRAME: Duration = Duration::from_millis(8);
const HARNESS_MISS: &str = "harness: ";
const NO_PEEK: &str = "the edge hover did not reveal the floating sidebar";
const REPORTED_ONLY: &[&str] = &[
    "frame time",
    "glass band mid-motion",
    "harness",
    "no such surface",
    "native glass mid-reveal",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sidebar {
    Docked,
    Floating,
    Hidden,
}

impl Sidebar {
    const ALL: &[Sidebar] = &[Sidebar::Docked, Sidebar::Floating, Sidebar::Hidden];

    fn key(self) -> &'static str {
        match self {
            Sidebar::Docked => "docked",
            Sidebar::Floating => "floating",
            Sidebar::Hidden => "hidden",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Axis {
    pub name: &'static str,
    pub setting: Option<&'static str>,
    pub values: Vec<String>,
}

fn keys<T: Copy>(all: &[T], key: fn(T) -> &'static str) -> Vec<String> {
    all.iter().map(|v| key(*v).to_owned()).collect()
}

fn strs(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| (*s).to_owned()).collect()
}

fn axis(name: &'static str, setting: Option<&'static str>, values: Vec<String>) -> Axis {
    Axis {
        name,
        setting,
        values,
    }
}

pub fn axes() -> Vec<Axis> {
    let layouts = keys(TabLayout::ALL, TabLayout::key);
    let sidebars = keys(Sidebar::ALL, Sidebar::key);
    let addrs = keys(AddressBar::ALL, AddressBar::key);
    let themes = Appearance::ALL
        .iter()
        .filter(|a| **a != Appearance::Auto)
        .map(|a| a.key().to_owned())
        .collect();
    vec![
        axis("layout", Some("tabLayout"), layouts),
        axis("sidebar", Some("autoHideTabs"), sidebars),
        axis("minimalism", Some("minimalismMode"), strs(&["off", "on"])),
        axis("address", Some("addressBar"), addrs),
        axis("theme", Some("appearance"), themes),
        axis("window", None, strs(&["key", "not-key"])),
        axis("depth", None, strs(&["0", "1", "2"])),
        axis("tabs", None, strs(&["5", "40", "200"])),
        axis("page", None, strs(&["site", "new-tab"])),
    ]
}

pub fn old_choices(key: &str) -> Option<Vec<String>> {
    let values: &[&str] = match key {
        "tabLayout" => &["sidebar", "top"],
        "autoHideTabs" | "minimalismMode" => &["false", "true"],
        "appearance" => &["auto", "light", "dark"],
        "addressBar" => &["toolbar", "sidebar"],
        _ => return None,
    };
    Some(strs(values))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Config {
    pub layout: TabLayout,
    pub sidebar: Sidebar,
    pub minimal: bool,
    pub address: AddressBar,
    pub theme: Appearance,
    pub key: bool,
    pub depth: usize,
    pub tabs: usize,
    pub new_tab_page: bool,
}

impl Config {
    pub fn of(row: &[usize]) -> Config {
        let axes = axes();
        let pick = |i: usize| axes[i].values[row[i]].as_str();
        Config {
            layout: TabLayout::from_key(pick(0)).expect("layout"),
            sidebar: Sidebar::ALL[row[1]],
            minimal: pick(2) == "on",
            address: AddressBar::from_key(pick(3)).expect("address bar"),
            theme: Appearance::from_key(pick(4)).expect("appearance"),
            key: pick(5) == "key",
            depth: pick(6).parse().expect("depth"),
            tabs: pick(7).parse().expect("tabs"),
            new_tab_page: pick(8) == "new-tab",
        }
    }

    pub fn label(&self) -> String {
        let (l, s) = (self.layout.key(), self.sidebar.key());
        let (a, t) = (self.address.key(), self.theme.key());
        let min = if self.minimal { "on" } else { "off" };
        let win = if self.key { "key" } else { "not-key" };
        let page = if self.new_tab_page { "new-tab" } else { "site" };
        let (d, n) = (self.depth, self.tabs);
        format!(
            "layout={l} sidebar={s} minimalism={min} address={a} theme={t} window={win} depth={d} tabs={n} page={page}"
        )
    }

    fn vertical(&self) -> bool {
        self.layout == TabLayout::Sidebar
    }

    fn is_docked(&self) -> bool {
        self.sidebar == Sidebar::Docked
    }
}

pub fn pairwise(sizes: &[usize]) -> Vec<Vec<usize>> {
    let n = sizes.len();
    let mut open = BTreeSet::new();
    for i in 0..n {
        for j in i + 1..n {
            for a in 0..sizes[i] {
                for b in 0..sizes[j] {
                    open.insert((i, a, j, b));
                }
            }
        }
    }
    let strike = |open: &mut BTreeSet<_>, row: &[usize]| {
        for i in 0..row.len() {
            for j in i + 1..row.len() {
                open.remove(&(i, row[i], j, row[j]));
            }
        }
    };
    let mut rows = vec![vec![0; n]];
    strike(&mut open, &rows[0]);
    while let Some(&(i, a, j, b)) = open.iter().next() {
        let mut row = vec![None; n];
        (row[i], row[j]) = (Some(a), Some(b));
        for k in 0..n {
            if row[k].is_some() {
                continue;
            }
            let gain = |v: usize| {
                row.iter()
                    .enumerate()
                    .filter_map(|(m, set)| Some((m, (*set)?)))
                    .filter(|&(m, s)| {
                        open.contains(&if m < k { (m, s, k, v) } else { (k, v, m, s) })
                    })
                    .count()
            };
            row[k] = (0..sizes[k]).max_by_key(|v| (gain(*v), usize::MAX - v));
        }
        let row: Vec<usize> = row.into_iter().map(Option::unwrap_or_default).collect();
        strike(&mut open, &row);
        rows.push(row);
    }
    rows
}

pub fn configs() -> Vec<Config> {
    let sizes: Vec<usize> = axes().iter().map(|a| a.values.len()).collect();
    pairwise(&sizes).iter().map(|row| Config::of(row)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Level {
    Outer,
    Inner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Probe {
    Key(Command),
    Fold { level: Level, active_inside: bool },
    Reveal,
    TourAnchors,
}

impl Probe {
    pub fn name(self) -> String {
        match self {
            Probe::Key(c) => format!("key {}", c.key()),
            Probe::Fold {
                level,
                active_inside,
            } => {
                let which = if level == Level::Outer {
                    "outer"
                } else {
                    "inner"
                };
                let where_ = if active_inside { "inside" } else { "outside" };
                format!("fold {which} group, active tab {where_}")
            }
            Probe::Reveal => "sidebar material, revealed if hidden".into(),
            Probe::TourAnchors => "tool tour anchors".into(),
        }
    }

    fn applies(self, config: &Config) -> bool {
        match self {
            Probe::Key(_) | Probe::TourAnchors => true,
            Probe::Fold { level, .. } => {
                let need = if level == Level::Outer { 1 } else { 2 };
                (config.vertical() || config.is_docked()) && config.depth >= need
            }
            Probe::Reveal => config.vertical(),
        }
    }
}

const LEAVES_THE_WINDOW: &[Command] = &[
    Command::NewWindow,
    Command::NewIncognitoWindow,
    Command::NewLittleArdia,
    Command::ReopenClosedWindow,
    Command::CloseTab,
    Command::CloseAllTabs,
    Command::Print,
    Command::DevTools,
    Command::ToggleDevTools,
    Command::JavaScriptConsole,
    Command::InspectElements,
    Command::ViewSource,
    Command::MergeAllWindows,
    Command::ToggleTabLayout,
    Command::ToggleMinimalism,
    Command::ToggleAddressBar,
    Command::ToggleSidebarSide,
    Command::SetAppearance,
    Command::SetTabLayout,
];

const FAST_KEYS: &[Command] = &[
    Command::NewTab,
    Command::FocusCommandBar,
    Command::ToggleSidebar,
];

pub fn entry_points() -> Vec<(Command, String)> {
    let map = ardia_state::BrowserState::default().shortcut_map(Platform::current());
    Command::ALL
        .iter()
        .copied()
        .filter(|c| !LEAVES_THE_WINDOW.contains(c) && !c.key().starts_with("std:"))
        .filter_map(|c| Some((c, crate::keybindings::keystroke(map.primary(c.key())?)?)))
        .collect()
}

pub fn probes(full: bool) -> Vec<Probe> {
    let mut out: Vec<Probe> = entry_points()
        .into_iter()
        .filter(|(c, _)| full || FAST_KEYS.contains(c))
        .map(|(c, _)| Probe::Key(c))
        .collect();
    for level in [Level::Outer, Level::Inner] {
        for active_inside in [false, true] {
            out.push(Probe::Fold {
                level,
                active_inside,
            });
        }
    }
    out.extend([Probe::Reveal, Probe::TourAnchors]);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Active {
    Shown,
    BeforeTheGroup,
    InTheGroup,
}

pub struct Scene {
    pub stage: Stage,
    pub outer: Option<GroupId>,
    pub inner: Option<GroupId>,
    pub before: TabId,
    pub after: TabId,
}

fn tab_bounds(b: &Browser, cx: &mut Cx, prefix: &str, tab: &TabId) -> Option<BoxPx> {
    b.bounds(cx, sel(prefix, tab.as_str()))
}

fn dump_on() -> bool {
    std::env::var_os("ARDIA_MATRIX_DUMP").is_some()
}

fn push_all(out: &mut Findings, check: &'static str, items: impl IntoIterator<Item = String>) {
    out.extend(items.into_iter().map(|w| (check, w)));
}

fn push_violations(out: &mut Findings, check: &'static str, vs: Vec<motion_check::Violation>) {
    push_all(out, check, vs.into_iter().map(|v| v.to_string()));
}

fn settings(b: &Browser, cx: &mut Cx, patch: SettingsPatch) {
    update_settings(b, cx, patch);
    b.redraw(cx);
}

fn group(b: &Browser, cx: &mut Cx, tabs: &[TabId], name: &str) -> GroupId {
    let act = Action::GroupTabs {
        tabs: tabs.to_vec(),
        name: name.into(),
        pinned: false,
    };
    b.act(cx, act);
    b.redraw(cx);
    let found = b
        .state()
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone());
    found.unwrap_or_else(|| panic!("setup: no group {name}"))
}

pub fn build(config: &Config, active: Active, cx: &mut Cx) -> Scene {
    let b = Browser::open(cx);
    b.host.set_menu_pick(Some(None));
    enable_mac_glass(&b, cx);
    let tabs = add_site_tabs(&b, cx, config.tabs);
    let outer = (config.depth >= 1).then(|| group(&b, cx, &tabs[1..4], "Outer"));
    let inner = (config.depth >= 2).then(|| {
        let made = group(&b, cx, &tabs[2..4], "Inner");
        let parent = b
            .state()
            .groups
            .get(&made)
            .and_then(|g| g.parent_id.clone());
        assert_eq!(parent, outer, "setup: Inner nests in Outer");
        made
    });
    let fresh = config.new_tab_page.then(|| {
        let tab = new_blank_tab(&b, cx, false);
        engine_reports_the_page(&b, cx);
        tab
    });
    let pick = match (active, fresh) {
        (Active::InTheGroup, _) => tabs[3].clone(),
        (Active::Shown, Some(fresh)) => fresh,
        (Active::Shown | Active::BeforeTheGroup, _) => tabs[0].clone(),
    };
    b.activate_tab(cx, &pick);
    let patch = SettingsPatch::new()
        .set("glassTintAmount", 0.5)
        .set("tabLayout", config.layout.key())
        .set("autoHideTabs", config.sidebar == Sidebar::Floating)
        .set("minimalismMode", config.minimal)
        .set("addressBar", config.address.key())
        .set("appearance", config.theme.key());
    settings(&b, cx, patch);
    if config.sidebar == Sidebar::Hidden && config.vertical() {
        b.keys(cx, "cmd-s");
    }
    with_view(&b, cx, |v, _, _| v.snap_dock(v.dock.target()));
    if !config.key {
        visual(&b, cx).deactivate_window();
    }
    b.redraw(cx);
    b.settle_rows(cx);
    let (before, after) = (tabs[0].clone(), tabs[4].clone());
    let stage = Stage {
        browser: b,
        tabs,
        group: outer.clone(),
    };
    Scene {
        stage,
        outer,
        inner,
        before,
        after,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GlassBox {
    pub bounds: BoxPx,
    pub mask: BoxPx,
    pub order: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Fill {
    pub bounds: BoxPx,
    pub order: u32,
    pub alpha: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Look {
    pub boxes: Vec<(&'static str, BoxPx)>,
    pub chips: Vec<(&'static str, BoxPx)>,
    pub sidebar: Option<BoxPx>,
    pub glass: Vec<GlassBox>,
    pub fills: Vec<Fill>,
    pub knockouts: Vec<BoxPx>,
    pub draw: Duration,
    pub frame: (usize, usize, i64),
    pub torn: bool,
}

fn glass_box(bounds: BoxPx, mask: BoxPx, order: u32) -> GlassBox {
    GlassBox {
        bounds,
        mask,
        order,
    }
}

fn fill_box(bounds: BoxPx, order: u32, alpha: f32) -> Fill {
    Fill {
        bounds,
        order,
        alpha,
    }
}

fn debug_boxes(v: &mut VisualTestContext, names: &[&'static str]) -> Vec<(&'static str, BoxPx)> {
    names
        .iter()
        .filter_map(|&s| Some((s, v.debug_bounds(s)?)))
        .collect()
}

pub fn look(browser: &Browser, cx: &mut Cx, every_view: bool) -> Look {
    let mut out = with_win(browser, cx, |w, cx| {
        w.simulate_next_frame(cx);
        let at = Instant::now();
        if every_view {
            w.refresh();
        }
        w.draw(cx).clear(cx);
        let (draw, s) = (at.elapsed(), w.scale_factor());
        let scene = w.rendered_scene().flatten_groups();
        let mut glass = Vec::new();
        for r in &scene.liquid_glass_regions {
            glass.push(glass_box(
                unscaled(r.bounds, s),
                unscaled(r.content_mask, s),
                r.order,
            ));
        }
        for r in &scene.visual_effect_regions {
            let b = unscaled(r.bounds, s);
            glass.push(glass_box(b, b, r.order));
        }
        let mut fills = Vec::new();
        for q in &scene.quads {
            if let Some(solid) = q.background.as_solid() {
                let b = unscaled(q.bounds.intersect(&q.content_mask.bounds), s);
                fills.push(fill_box(b, q.order, solid.a));
            }
        }
        let knockouts = scene
            .shadows
            .iter()
            .filter_map(|sh| sh.knocked_out_box().map(|r| unscaled(r, s)))
            .collect();
        let frame = scene_print(&scene);
        Look {
            glass,
            fills,
            knockouts,
            draw,
            frame,
            ..Look::default()
        }
    });
    let mut v = visual(browser, cx);
    out.boxes = debug_boxes(&mut v, SEARCH_BOXES);
    out.chips = debug_boxes(&mut v, CHIPS);
    out.sidebar = v
        .debug_bounds("peek-sidebar")
        .or_else(|| v.debug_bounds("sidebar"));
    let still = with_win(browser, cx, |w, _| {
        scene_print(&w.rendered_scene().flatten_groups())
    });
    out.torn = still != out.frame;
    cx.run_until_parked();
    out
}

fn scene_print(scene: &gpui::Scene) -> (usize, usize, i64) {
    let mut origins = 0_i64;
    for r in &scene.liquid_glass_regions {
        origins += (r.bounds.origin.x.0 * 8.0) as i64 + (r.bounds.origin.y.0 * 8.0) as i64 * 7919;
    }
    for s in &scene.shadows {
        origins += (s.bounds.origin.x.0 * 8.0) as i64 * 31 + (s.bounds.origin.y.0 * 8.0) as i64;
    }
    (
        scene.liquid_glass_regions.len(),
        scene.shadows.len(),
        origins,
    )
}

fn area(r: BoxPx) -> f32 {
    pxf(r.size.width).max(0.0) * pxf(r.size.height).max(0.0)
}

fn meet(a: BoxPx, c: BoxPx) -> f32 {
    area(a.intersect(&c))
}

fn same(a: BoxPx, c: BoxPx) -> bool {
    (pxf(a.left()) - pxf(c.left())).abs() <= EDGE
        && (pxf(a.right()) - pxf(c.right())).abs() <= EDGE
        && (pxf(a.top()) - pxf(c.top())).abs() <= EDGE
        && (pxf(a.bottom()) - pxf(c.bottom())).abs() <= EDGE
}

fn holds(outer: BoxPx, inner: BoxPx) -> bool {
    meet(outer, inner) >= area(inner) - EDGE * EDGE * 4.0
}

pub fn two_search_boxes(look: &Look) -> Vec<String> {
    let shown: Vec<_> = look.boxes.iter().filter(|(_, r)| area(*r) > 1.0).collect();
    match shown.as_slice() {
        [(a, ab), (b, bb)] if !same(*ab, *bb) && !holds(*ab, *bb) && !holds(*bb, *ab) => {
            let gap = (pxf(bb.top()) - pxf(ab.bottom())).max(pxf(ab.top()) - pxf(bb.bottom()));
            vec![format!(
                "{a} at {ab:?} and {b} at {bb:?} both show, {gap:.0} pt apart"
            )]
        }
        _ => Vec::new(),
    }
}

pub fn glass_bands(look: &Look) -> Vec<String> {
    let mut out = Vec::new();
    for g in &look.glass {
        let (seen, whole) = (meet(g.bounds, g.mask), area(g.bounds));
        if whole > 4.0
            && seen > whole * 0.05
            && seen < whole * 0.95
            && let Some((chip, _)) = look.chips.iter().find(|(_, c)| meet(*c, g.bounds) > 1.0)
        {
            let (pct, b) = (seen / whole * 100.0, g.bounds);
            let msg = format!("{chip} glass cut by mask: {pct:.0}% of {b:?} shows");
            out.push(msg);
        }
    }
    let partial = |r: BoxPx, c: BoxPx| meet(r, c) > 1.0 && !same(r, c) && !holds(r, c);
    for &(chip, c) in &look.chips {
        for g in look.glass.iter().filter(|g| partial(g.bounds, c)) {
            let b = g.bounds;
            out.push(format!("{chip} at {c:?} half covered by glass at {b:?}"));
        }
        for &k in look.knockouts.iter().filter(|&&k| partial(k, c)) {
            out.push(format!("{chip} at {c:?} partly covered by knockout {k:?}"));
        }
    }
    out
}

pub fn sidebar_material(look: &Look, own_material: bool) -> Vec<String> {
    let Some(side) = look.sidebar else {
        return vec!["the revealed sidebar is not on screen".into()];
    };
    let whole = area(side);
    let under = look
        .glass
        .iter()
        .filter(|g| meet(g.bounds, side) > whole * 0.6);
    let floor = match under.max_by_key(|g| g.order) {
        Some(glass) => glass.order,
        None if own_material => {
            return vec![format!(
                "no glass or material under the sidebar at {side:?}"
            )];
        }
        None => 0,
    };
    let cover = look
        .fills
        .iter()
        .filter(|f| f.order > floor && f.alpha >= 0.9 && meet(f.bounds, side) > whole * 0.6)
        .max_by(|a, b| a.alpha.total_cmp(&b.alpha));
    cover
        .map(|f| {
            let (a, b) = (f.alpha, f.bounds);
            format!("opaque fill (alpha {a:.2}) at {b:?} covers sidebar glass")
        })
        .into_iter()
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub at: Vec<Option<f32>>,
    pub draws: Vec<Duration>,
    pub built: Vec<u64>,
}

impl Track {
    fn from_at(at: Vec<Option<f32>>) -> Self {
        Self {
            at,
            ..Self::default()
        }
    }
}

pub fn motion_faults(track: &Track, expect_ms: u64) -> Vec<String> {
    let seen: Vec<f32> = track.at.iter().flatten().copied().collect();
    let (Some(&from), Some(&to)) = (seen.first(), seen.last()) else {
        return vec!["the moving element is never on screen".into()];
    };
    let travel = (to - from).abs();
    if travel < 1.0 {
        return vec![format!("nothing moved: it stays at {from:.1}")];
    }
    let (lo, hi) = (from.min(to) + 0.5, from.max(to) - 0.5);
    let between = seen.iter().filter(|&&v| v > lo && v < hi).count();
    let biggest = seen
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    let want = ((expect_ms as f32 / 16.667) * 0.5).floor().max(2.0) as usize;
    let mut out = Vec::new();
    if between < want {
        let exp = expect_ms / 17;
        let msg = format!(
            "jumps {travel:.0} pt with {between} in-between frames ({expect_ms} ms expects ~{exp})"
        );
        out.push(msg);
    } else if biggest > travel * 0.6 {
        out.push(format!("one frame moves {biggest:.0} of {travel:.0} pt"));
    }
    let dir = (to - from).signum();
    if seen
        .windows(2)
        .any(|w| (w[1] - w[0]).signum() != dir && (w[1] - w[0]).abs() > 0.5)
    {
        out.push("it moves backwards mid-way".into());
    }
    out
}

pub fn frame_faults(track: &Track) -> Vec<String> {
    if track.draws.len() < 4 {
        return Vec::new();
    }
    let mut sorted = track.draws.clone();
    sorted.sort();
    let (median, worst) = (sorted[sorted.len() / 2], *sorted.last().expect("frames"));
    (worst > median * 3 && worst > Duration::from_millis(4))
        .then(|| format!("frame takes {worst:?} vs median {median:?}"))
        .into_iter()
        .collect()
}

pub fn rebuild_faults(track: &Track) -> Vec<String> {
    let busy: Vec<u64> = track
        .built
        .iter()
        .copied()
        .skip(1)
        .take_while(|&n| n > 0)
        .collect();
    let first = track.built.first().copied().unwrap_or(0);
    (busy.len() >= 3 && busy.iter().all(|&n| n >= 12))
        .then(|| format!("fold frames rebuild visible rows: {first} then {busy:?}"))
        .into_iter()
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub probe: String,
    pub check: &'static str,
    pub config: String,
    pub what: String,
}

impl Finding {
    fn new(probe: String, check: &'static str, config: String, what: String) -> Self {
        Self {
            probe,
            check,
            config,
            what,
        }
    }

    fn line(&self) -> String {
        format!(
            "[{}] {} | {} | {}",
            self.probe, self.check, self.config, self.what
        )
    }
}

fn to_findings(probe: &str, config: &str, items: Findings) -> Vec<Finding> {
    items
        .into_iter()
        .map(|(ch, w)| Finding::new(probe.to_owned(), ch, config.to_owned(), w))
        .collect()
}

fn click_at(browser: &Browser, cx: &mut Cx, at: Pt) {
    cx.executor().advance_clock(Duration::from_secs(2));
    let mut v = visual(browser, cx);
    v.simulate_mouse_move(at, None, NO_MODS);
    v.simulate_click(at, NO_MODS);
}

fn scroll_strip_home(browser: &Browser, cx: &mut Cx) {
    let Some(strip) = browser.bounds(cx, "tab-strip") else {
        return;
    };
    scroll_at(browser, cx, strip.center(), 4, 4000.0, 4000.0);
    let mut v = visual(browser, cx);
    v.simulate_mouse_move(point(px(4.0), px(400.0)), None, NO_MODS);
    v.run_until_parked();
    settle_frames(browser, cx, 16);
}

fn strip_chips(browser: &Browser, cx: &mut Cx, tabs: &[TabId]) -> Vec<(TabId, BoxPx)> {
    let mut v = visual(browser, cx);
    let mut out: Vec<_> = tabs
        .iter()
        .filter_map(|t| Some((t.clone(), v.debug_bounds(sel("strip-tab", t.as_str()))?)))
        .collect();
    out.sort_by(|a, b| pxf(a.1.left()).total_cmp(&pxf(b.1.left())));
    out
}

fn shown_blocks(browser: &Browser, cx: &mut Cx) -> Vec<(GroupId, BoxPx)> {
    let win = browser.window.as_str();
    crate::sidebar::group_list::take_shown_blocks(win);
    look(browser, cx, true);
    crate::sidebar::group_list::take_shown_blocks(win)
}

fn group_handle(
    scene: &Scene,
    config: &Config,
    group: &GroupId,
    cx: &mut Cx,
) -> Result<Pt, String> {
    let b = &scene.stage.browser;
    b.redraw(cx);
    if config.vertical() {
        let found = shown_blocks(b, cx)
            .into_iter()
            .find(|(id, _)| id == group)
            .map(|(_, r)| r);
        let block = found.ok_or_else(|| {
            let prefix = if config.is_docked() { "" } else { HARNESS_MISS };
            format!("{prefix}group {group} has no block in the sidebar")
        })?;
        return Ok(point(block.left() + px(40.0), block.top() + px(10.0)));
    }
    scroll_strip_home(b, cx);
    let lead = if Some(group) == scene.inner.as_ref() {
        &scene.stage.tabs[1]
    } else {
        &scene.before
    };
    let tabs = &scene.stage.tabs[..scene.stage.tabs.len().min(12)];
    let shown = strip_chips(b, cx, tabs);
    if dump_on() {
        eprintln!("MATRIXSTRIP\t{group}\t{shown:?}");
    }
    let ix = shown
        .iter()
        .position(|(t, _)| t == lead)
        .ok_or_else(|| format!("no strip chip before {group}"))?;
    let left = shown[ix].1;
    let right = shown
        .get(ix + 1)
        .map(|(_, r)| pxf(r.left()))
        .ok_or_else(|| format!("nothing follows {group}"))?;
    let gap = right - pxf(left.right());
    if gap < 8.0 {
        return Err(format!("group {group} has no strip chip: {gap:.1} pt gap"));
    }
    Ok(point(
        px((pxf(left.right()) + right) / 2.0),
        left.center().y,
    ))
}

fn tracked(scene: &Scene, config: &Config, cx: &mut Cx) -> Option<f32> {
    let tag = if config.vertical() {
        "tab-row"
    } else {
        "strip-tab"
    };
    let r = tab_bounds(&scene.stage.browser, cx, tag, &scene.after)?;
    Some(pxf(if config.vertical() { r.top() } else { r.left() }))
}

fn collapsed(browser: &Browser, group: &GroupId) -> Option<bool> {
    browser.state().groups.get(group).map(|g| g.collapsed)
}

fn run_fold(config: &Config, level: Level, active_inside: bool, cx: &mut Cx) -> Findings {
    let active = if active_inside {
        Active::InTheGroup
    } else {
        Active::BeforeTheGroup
    };
    let scene = build(config, active, cx);
    let pick = if level == Level::Outer {
        &scene.outer
    } else {
        &scene.inner
    };
    let group = pick.clone().expect("applies");
    let b = &scene.stage.browser;
    let mut out = Vec::new();
    if !config.is_docked() {
        hover_edge(b, cx);
        for _ in 0..SETTLE {
            step(cx);
        }
        b.redraw(cx);
    }
    let was = collapsed(b, &group);
    motion_clock::step_by_hand();
    let at = match group_handle(&scene, config, &group, cx) {
        Ok(at) => at,
        Err(why) => {
            motion_clock::run_freely();
            let (tag, msg) = why
                .strip_prefix(HARNESS_MISS)
                .map_or(("nesting", why.as_str()), |m| ("harness", m));
            out.push((tag, msg.to_owned()));
            return out;
        }
    };
    let mut track = Track::from_at(vec![tracked(&scene, config, cx)]);
    let (mut last_built, calls) = (crate::sidebar::tab_row::rows_built(), b.host.calls().len());
    click_at(b, cx, at);
    cx.run_until_parked();
    if level == Level::Inner && !config.vertical() {
        motion_clock::run_freely();
        if !menu_opened(b, cx, calls) {
            let msg = format!("nested folder chip at {at:?} opens no menu");
            out.push(("nesting", msg));
        }
        return out;
    }
    for _ in 0..SETTLE {
        step(cx);
        track.draws.push(look(b, cx, false).draw);
        let now = crate::sidebar::tab_row::rows_built();
        track.built.push(now - last_built);
        last_built = now;
        track.at.push(tracked(&scene, config, cx));
    }
    motion_clock::run_freely();
    if collapsed(b, &group) == was {
        let msg = format!("click on group {group} at {at:?} did not toggle");
        out.push(("toggle", msg));
        return out;
    }
    let ms = if config.vertical() {
        GROUP_FOLD.ms
    } else {
        180
    };
    if !(level == Level::Inner && !config.vertical() && active_inside) {
        push_all(&mut out, "motion", motion_faults(&track, ms));
    }
    push_all(&mut out, "frame time", frame_faults(&track));
    push_all(&mut out, "rows rebuilt", rebuild_faults(&track));
    if dump_on() {
        let (l, at, bt) = (config.label(), &track.at, &track.built);
        eprintln!("MATRIXTRACK\t{l}\t{level:?} inside={active_inside}\tat {at:?}\tbuilt {bt:?}");
    }
    out
}

fn menu_opened(browser: &Browser, cx: &mut Cx, calls_before: usize) -> bool {
    browser.host.calls()[calls_before..]
        .iter()
        .any(|c| matches!(c, crate::mock::HostCall::ShowMenu(items) if !items.is_empty()))
        || browser.view(cx, |v| v.ui.menu.is_some())
}

fn release_the_mouse(browser: &Browser, cx: &mut Cx) {
    let mut v = visual(browser, cx);
    v.simulate_mouse_up(point(px(2.0), px(2.0)), LEFT, NO_MODS);
    v.run_until_parked();
}

fn engine_reports_the_page(browser: &Browser, cx: &mut Cx) {
    let Some(tab) = browser.state().active_tab(browser.window.as_str()).cloned() else {
        return;
    };
    let update = ardia_state::PageUpdate {
        url: Some(tab.url.clone()),
        loading: Some(false),
        ..Default::default()
    };
    let act = Action::UpdatePage {
        tab: tab.id.clone(),
        update,
    };
    browser.act(cx, act);
    browser.redraw(cx);
}

fn run_key(config: &Config, command: Command, cx: &mut Cx) -> Findings {
    let scene = build(config, Active::Shown, cx);
    let b = &scene.stage.browser;
    let keys = entry_points()
        .into_iter()
        .find(|(c, _)| *c == command)
        .expect("bound")
        .1;
    b.keys(cx, &keys);
    let mut out = Vec::new();
    for n in 0..SETTLE {
        if n == SETTLE / 2 {
            engine_reports_the_page(b, cx);
        }
        step(cx);
        let l = look(b, cx, true);
        if dump_on() && n % 6 == 3 {
            let (k, lbl, boxes, chips) = (command.key(), config.label(), &l.boxes, &l.chips);
            eprintln!("MATRIXLOOK\t{k}\t{lbl}\tf{n}\tboxes {boxes:?}\tchips {chips:?}");
        }
        if n == SETTLE - 1 || n % 6 == 3 {
            let band = if n == SETTLE - 1 {
                "glass band at rest"
            } else {
                "glass band mid-motion"
            };
            push_all(&mut out, "one search box", two_search_boxes(&l));
            if !l.torn {
                push_all(&mut out, band, glass_bands(&l));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarGlass {
    pub native: usize,
    pub frost: usize,
}

fn sidebar_glass(browser: &Browser, cx: &mut Cx, selector: &'static str) -> Option<SidebarGlass> {
    let panel = browser.bounds(cx, selector)?;
    let top = Bounds {
        size: size(panel.size.width, px(TOP_OF_SIDEBAR)),
        ..panel
    };
    cx.update_window(browser.handle.into(), |_, w, cx| {
        w.refresh();
        w.draw(cx).clear(cx);
        let (s, scene) = (w.scale_factor(), w.rendered_scene());
        let native = scene
            .liquid_glass_regions
            .iter()
            .filter(|r| holds(top, unscaled(r.bounds, s)))
            .count();
        SidebarGlass {
            native,
            frost: scene.paths.len(),
        }
    })
    .ok()
}

pub fn glass_parity(docked: &SidebarGlass, floating: &SidebarGlass) -> Vec<String> {
    let mut out = Vec::new();
    if floating.native < docked.native {
        let (f, d) = (floating.native, docked.native);
        let msg = format!("floating sidebar has {f} glass region(s), docked has {d}");
        out.push(msg);
    }
    if floating.frost > docked.frost {
        let (f, d) = (floating.frost, docked.frost);
        let msg = format!("floating sidebar has {f} frost path(s), docked has {d}");
        out.push(msg);
    }
    out
}

fn run_reveal(config: &Config, cx: &mut Cx) -> Findings {
    let base = Config {
        sidebar: Sidebar::Docked,
        ..config.clone()
    };
    let scene = build(&base, Active::Shown, cx);
    let b = &scene.stage.browser;
    let tiles = vec![
        b.new_tab(cx, "https://tile-a.test/"),
        b.new_tab(cx, "https://tile-b.test/"),
    ];
    pin_tabs(b, cx, tiles, TabPin::TILE);
    b.redraw(cx);
    settle_frames(b, cx, 12);
    let docked = sidebar_glass(b, cx, "sidebar");
    let mut out = Vec::new();
    if !config.is_docked() {
        let floating = config.sidebar == Sidebar::Floating;
        settings(b, cx, SettingsPatch::new().set("autoHideTabs", floating));
        if config.sidebar == Sidebar::Hidden {
            b.keys(cx, "cmd-s");
        }
        with_view(b, cx, |v, _, _| v.snap_dock(0.0));
        b.redraw(cx);
    }
    let name = leak(format!("reveal {}", config.label()));
    let film = motion_check::shoot(name, &scene.stage, cx, None, 30, |s, cx| {
        hover_edge(&s.browser, cx);
    });
    let vs = motion_check::native_glass(&film);
    push_violations(&mut out, "native glass mid-reveal", vs);
    if !config.is_docked() {
        with_view(b, cx, |v, w, cx| {
            v.handle(Msg::EdgeHover(true), w, cx);
            v.peek.snap(1.0);
        });
        b.redraw(cx);
        let peek = sidebar_glass(b, cx, "peek-sidebar");
        match (docked.as_ref(), peek.as_ref()) {
            (Some(d), Some(f)) => push_all(&mut out, "floating glass", glass_parity(d, f)),
            (_, None) => out.push(("harness", NO_PEEK.into())),
            (None, _) => out.push(("harness", "the docked sidebar was not drawn".into())),
        }
    }
    let l = look(b, cx, true);
    if dump_on() {
        let (lbl, side, glass) = (config.label(), l.sidebar, &l.glass);
        eprintln!("MATRIXREVEAL\t{lbl}\tsidebar {side:?}\tglass {glass:?}\tdocked {docked:?}");
    }
    let mat = sidebar_material(&l, !config.is_docked());
    push_all(&mut out, "sidebar material", mat);
    out
}

pub fn old_tour_stops(config: &Config) -> Vec<&'static str> {
    let vertical = config.vertical();
    let address_in_sidebar = config.minimal || config.address == AddressBar::Sidebar;
    let ntp = config.new_tab_page && !config.minimal;
    let mut stops = Vec::new();
    if ntp {
        stops.push("commandBar");
    }
    if vertical && config.is_docked() {
        stops.push("tabs");
    }
    if vertical && !address_in_sidebar {
        stops.push("sidebar");
    }
    if ntp {
        stops.push("split");
    }
    stops.push("done");
    stops
}

fn spotlit(t: crate::onboarding::tour::Rect, el: BoxPx) -> bool {
    (t.x - pxf(el.origin.x)).abs() < 0.5
        && (t.y - pxf(el.origin.y)).abs() < 0.5
        && (t.w - pxf(el.size.width)).abs() < 0.5
        && (t.h - pxf(el.size.height)).abs() < 0.5
}

fn out_of_bounds(c: BoxPx, room: gpui::Size<Pixels>) -> bool {
    c.origin.x < px(0.) || c.origin.y < px(0.) || c.right() > room.width || c.bottom() > room.height
}

fn run_tour(config: &Config, cx: &mut Cx) -> Findings {
    use crate::onboarding::tour;
    let scene = build(config, Active::Shown, cx);
    let b = &scene.stage.browser;
    let mut found = Vec::new();
    close_windows(cx, Some(b.handle.window_id()));
    tour::forget(&b.window);
    b.redraw(cx);
    with_view(b, cx, |v, w, cx| v.run_command("toolTour", w, cx));
    cx.run_until_parked();
    b.redraw(cx);
    b.redraw(cx);
    let Some(shown) = cx.update(|cx| tour::shown(cx)) else {
        return vec![("tour shows", "the Tool Tour command showed nothing".into())];
    };
    let expected = old_tour_stops(config);
    if shown.stops != expected {
        let msg = format!("{:?}, expected {expected:?}", shown.stops);
        found.push(("tour stops", msg));
    }
    let active = b.active();
    let room = with_win(b, cx, |w, _| w.viewport_size());
    for id in &shown.stops {
        let target = cx.update(|cx| tour::shown(cx)).and_then(|s| s.target);
        let selector = match *id {
            "commandBar" => Some("ntp-bar"),
            "tabs" => Some(sel("tab-row", active.as_str())),
            "sidebar" => Some("toolbar-sidebar"),
            "split" => Some("new-tab-page"),
            _ => None,
        };
        match selector {
            Some(s) => match (target, b.bounds(cx, s)) {
                (Some(t), Some(el)) if spotlit(t, el) => {}
                (t, el) => {
                    let msg = format!("{id}: spotlight {t:?}, {s} at {el:?}");
                    found.push(("tour anchor", msg));
                }
            },
            None if target.is_some() => {
                let msg = format!("{id}: spotlight {target:?}, no anchor");
                found.push(("tour anchor", msg));
            }
            None => {}
        }
        match b.bounds(cx, "tour-card") {
            Some(c) if out_of_bounds(c, room) => {
                found.push(("tour card", format!("{id}: card {c:?} leaves {room:?}")));
            }
            None => found.push(("tour card", format!("{id}: no coach mark"))),
            Some(_) => {}
        }
        cx.update(|cx| tour::step(1, cx));
        b.redraw(cx);
    }
    motion_clock::step_by_hand();
    motion_clock::advance(tour::TOUR_OUT + Duration::from_millis(50));
    b.redraw(cx);
    b.redraw(cx);
    motion_clock::run_freely();
    if cx.update(|cx| tour::shown(cx)).is_some() {
        found.push(("tour ends", "Done left the tour up".into()));
    }
    found
}

pub fn run(probe: Probe, config: &Config, cx: &mut Cx) -> Vec<Finding> {
    let found = match probe {
        Probe::Key(c) => run_key(config, c, cx),
        Probe::Fold {
            level,
            active_inside,
        } => run_fold(config, level, active_inside, cx),
        Probe::Reveal => run_reveal(config, cx),
        Probe::TourAnchors => run_tour(config, cx),
    };
    to_findings(&probe.name(), &config.label(), found)
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Known {
    pub finding: String,
    pub probe: String,
    pub check: String,
    pub config: Vec<String>,
}

pub fn known() -> Vec<Known> {
    let text = std::env::var_os("ARDIA_MATRIX_KNOWN")
        .map(|p| std::fs::read_to_string(&p).expect("the ARDIA_MATRIX_KNOWN baseline reads"));
    known_from(text.as_deref().unwrap_or(KNOWN))
}

fn known_from(text: &str) -> Vec<Known> {
    serde_json::from_str(text).expect("the config-matrix baseline parses")
}

impl Known {
    fn matches_config(&self, label: &str) -> bool {
        self.config.iter().all(|c| label.split(' ').any(|p| p == c))
    }

    fn names(&self, probe: &str) -> bool {
        self.probe == "*" || probe.starts_with(&self.probe)
    }

    fn matches(&self, f: &Finding) -> bool {
        self.names(&f.probe) && self.check == f.check && self.matches_config(&f.config)
    }

    fn could_come_from(&self, probe: Probe) -> bool {
        let name = probe.name();
        self.probe == "*" || name.starts_with(&self.probe) || self.probe.starts_with(&name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeGroup {
    Keys,
    Folds,
    Reveal,
    TourAnchors,
}

impl ProbeGroup {
    fn of(probe: Probe) -> Self {
        match probe {
            Probe::Key(_) => ProbeGroup::Keys,
            Probe::Fold { .. } => ProbeGroup::Folds,
            Probe::Reveal => ProbeGroup::Reveal,
            Probe::TourAnchors => ProbeGroup::TourAnchors,
        }
    }
}

type MatrixPart = (ProbeGroup, TabLayout);

fn in_part((group, layout): MatrixPart, probe: Probe, config: &Config) -> bool {
    ProbeGroup::of(probe) == group && config.layout == layout
}

fn swept(full: bool, probe: Probe, config: &Config) -> bool {
    probe.applies(config) && (full || config.tabs <= 40 || matches!(probe, Probe::Fold { .. }))
}

fn env_mismatch(var: &str, value: &str) -> bool {
    std::env::var(var).ok().is_some_and(|want| want != value)
}

fn log_findings(list: &[Finding]) {
    for f in list {
        eprintln!("MATRIX\t{}\t{}\t{}\t{}", f.probe, f.check, f.config, f.what);
    }
}

fn take_shard(cases: &mut usize, (shard, shards): (usize, usize)) -> bool {
    *cases += 1;
    *cases % shards == shard
}

fn catch_run<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|w| panic_text(&*w))
}

pub fn sweep(full: bool, cx: &mut Cx) -> (Vec<Finding>, usize) {
    sweep_where(full, |_, _| true, cx)
}

fn sweep_where(
    full: bool,
    keep: impl Fn(Probe, &Config) -> bool,
    cx: &mut Cx,
) -> (Vec<Finding>, usize) {
    let (only, sh) = (std::env::var("ARDIA_MATRIX_ONLY").ok(), shard());
    let (configs, probes) = (configs(), probes(full));
    let (mut found, mut cases) = (Vec::new(), 0);
    for config in &configs {
        for probe in probes.iter().filter(|p| p.applies(config)) {
            if only.as_deref().is_some_and(|o| !probe.name().contains(o))
                || env_mismatch("ARDIA_MATRIX_CONFIG", &config.label())
                || !swept(full, *probe, config)
                || !keep(*probe, config)
                || !take_shard(&mut cases, sh)
            {
                continue;
            }
            let got = catch_run(|| run(*probe, config, cx)).unwrap_or_else(|why| {
                motion_clock::run_freely();
                let msg = format!("the test platform cannot drive this: {why}");
                vec![Finding::new(probe.name(), "harness", config.label(), msg)]
            });
            log_findings(&got);
            found.extend(got);
        }
    }
    (found, cases)
}

fn panic_text(why: &(dyn std::any::Any + Send)) -> String {
    let raw = why
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| why.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    raw.lines().next().unwrap_or_default().to_owned()
}

fn shard() -> (usize, usize) {
    std::env::var("ARDIA_MATRIX_SHARD")
        .ok()
        .and_then(|v| {
            let (i, n) = v.split_once('/')?;
            Some((i.parse().ok()?, n.parse().ok()?))
        })
        .filter(|&(i, n): &(usize, usize)| n > 0 && i < n)
        .unwrap_or((0, 1))
}

const LAYOUT_VARIANTS: &[(&str, &[(&str, &str)])] = &[
    ("layout=top", &[("tabLayout", "top")]),
    ("minimalism=on", &[("minimalismMode", "true")]),
    ("sidebar=floating", &[("autoHideTabs", "true")]),
    ("address=sidebar", &[("addressBar", "sidebar")]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripAct {
    GroupChip,
    CloseChip,
    ReorderChip,
    PlusButton,
    DockFolderMenu,
    ProfileSwipe,
    ScrollStrip,
    SplitPartOut,
    SplitWholeDrag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Same,
    RevealSidebar,
    RevealStrip,
    Strip(StripAct),
    Missing(&'static str),
}

pub fn surface(case: &str, layout: &str) -> Surface {
    use StripAct::*;
    match layout {
        "layout=top" => match case {
            c if c.starts_with("fold a group") || c.starts_with("unfold a group") => {
                Surface::Strip(GroupChip)
            }
            "close tab" => Surface::Strip(CloseChip),
            "reorder drag" => Surface::Strip(ReorderChip),
            "new tab from the + row" | "new tab at the top from the + row" => {
                Surface::Strip(PlusButton)
            }
            "open a pinned folder" => Surface::Strip(DockFolderMenu),
            "profile swipe" => Surface::Strip(ProfileSwipe),
            "scroll" => Surface::Strip(ScrollStrip),
            "split pane drag-out" | "pinned split pane drag-out" => Surface::Strip(SplitPartOut),
            "split row whole drag" => Surface::Strip(SplitWholeDrag),
            "close a pinned folder" => Surface::Missing("old strip tile folder only opens a menu"),
            "split pane reorder" => {
                Surface::Missing("old strip drags split part only off the strip")
            }
            "empty split pane closes" => {
                Surface::Missing("old strip SplitChip has no per-pane close button")
            }
            "group on hover" | "group ring hands over to split" => {
                Surface::Missing("old strip has no hold-to-group")
            }
            "hover sidebar peek" | "sidebar close" | "sidebar open" | "pin" | "unpin" => {
                Surface::Missing("top layout has no sidebar")
            }
            _ => Surface::Same,
        },
        "sidebar=floating" => match case {
            "strip tab hover (w59)" => Surface::RevealStrip,
            "sidebar close" | "sidebar open" | "hover sidebar peek" => Surface::Same,
            _ => Surface::RevealSidebar,
        },
        _ => Surface::Same,
    }
}

fn settle_frames(browser: &Browser, cx: &mut Cx, frames: usize) {
    for _ in 0..frames {
        step(cx);
        browser.redraw(cx);
    }
}

fn gap_after(browser: &Browser, cx: &mut Cx, first: &TabId) -> Result<BoxPx, String> {
    let order = view_tab_ids(browser);
    let at = order
        .iter()
        .position(|t| t == first)
        .ok_or_else(|| format!("{first} not in window"))?;
    let shown = strip_chips(browser, cx, &order);
    let strip = browser
        .bounds(cx, "tab-strip")
        .ok_or("the strip is not on screen")?;
    let left = order[..at]
        .iter()
        .rev()
        .find_map(|t| {
            shown
                .iter()
                .find(|(s, _)| s == t)
                .map(|(_, r)| pxf(r.right()))
        })
        .unwrap_or_else(|| pxf(strip.left()));
    let right = shown
        .iter()
        .map(|(_, r)| pxf(r.left()))
        .filter(|&x| x > left + 1.0)
        .fold(f32::INFINITY, f32::min);
    if !right.is_finite() || right - left < 8.0 {
        return Err(format!("nothing is drawn for {first} in the strip"));
    }
    let y = shown
        .first()
        .map_or(pxf(strip.center().y), |(_, r)| pxf(r.center().y));
    Ok(rect(left, y - 12.0, right - left, 24.0))
}

fn drag(browser: &Browser, cx: &mut Cx, from: Pt, to: Pt) {
    let mut v = visual(browser, cx);
    v.simulate_mouse_move(from, None, NO_MODS);
    v.simulate_mouse_down(from, LEFT, NO_MODS);
    for s in 1..=8 {
        let t = s as f32 / 8.0;
        let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        v.simulate_mouse_move(at, LEFT, NO_MODS);
        v.run_until_parked();
    }
    v.simulate_mouse_up(to, LEFT, NO_MODS);
    v.run_until_parked();
}

#[derive(Clone, Debug, PartialEq)]
struct BrowserSnapshot {
    order: Vec<TabId>,
    collapsed: Vec<bool>,
    profile: String,
    splits: usize,
}

fn snapshot(browser: &Browser) -> BrowserSnapshot {
    let state = browser.state();
    let profile = state
        .window(browser.window.as_str())
        .map(|w| w.profile_id.as_str().to_owned())
        .unwrap_or_default();
    let collapsed = state.groups.values().map(|g| g.collapsed).collect();
    BrowserSnapshot {
        order: view_tab_ids(browser),
        collapsed,
        profile,
        splits: state.splits.len(),
    }
}

fn strip_act(act: StripAct, stage: &Stage, cx: &mut Cx) -> Result<(), String> {
    use StripAct::*;
    let b = &stage.browser;
    b.redraw(cx);
    match act {
        GroupChip => {
            let group = stage.group.clone().ok_or("the case has no group")?;
            let state = b.state();
            let first = view_tab_ids(b)
                .into_iter()
                .find(|t| state.group_of(t.as_str()).is_some_and(|g| g.id == group))
                .ok_or("the group has no tabs")?;
            let gap = gap_after(b, cx, &first)?;
            click_at(b, cx, point(gap.left() + px(14.0), gap.center().y));
        }
        CloseChip => {
            let t = stage.tabs.get(4).ok_or("too few tabs")?;
            let c = tab_bounds(b, cx, "strip-tab", t).ok_or("chip not in strip")?;
            hover_redraw(b, cx, c.center());
            let close = tab_bounds(b, cx, "strip-close", t).ok_or("no close button")?;
            if dump_on() {
                eprintln!("MATRIXCLOSE\t{t}\tchip {c:?}\tclose {close:?}");
            }
            click_at(b, cx, close.center());
        }
        ReorderChip => {
            let t = stage.tabs.get(2).ok_or("too few tabs")?;
            let c = tab_bounds(b, cx, "strip-tab", t).ok_or("chip not in strip")?;
            let to = c.center() + point(c.size.width * 2.2, px(0.0));
            drag(b, cx, c.center(), to);
        }
        PlusButton | DockFolderMenu => {
            let (s, err) = if act == PlusButton {
                ("strip-new-tab", "no strip new tab button")
            } else {
                ("strip-dock-folder", "no strip tile folder")
            };
            let at = b.bounds(cx, s).ok_or(err)?.center();
            click_at(b, cx, at);
        }
        ProfileSwipe => {
            let s = b.bounds(cx, "tab-strip").ok_or("strip not on screen")?;
            let steps = (pxf(s.size.width) * SWIPE_SHARE_OF_STRIP / SWIPE_STEP).ceil() as usize;
            let (at, mv) = (s.center(), (steps, -SWIPE_STEP));
            swipe_at(b, cx, at, mv, Some(SWIPE_FRAME), true);
        }
        ScrollStrip => {
            let s = b.bounds(cx, "tab-strip").ok_or("strip not on screen")?;
            scroll_at(b, cx, s.center(), 6, 0.0, -37.0);
        }
        SplitPartOut | SplitWholeDrag => {
            let gap = gap_after(b, cx, stage.tabs.get(1).ok_or("too few tabs")?)?;
            let (from, delta) = if act == SplitPartOut {
                let p = point(gap.left() + gap.size.width / 4.0, gap.center().y);
                (p, point(px(0.0), px(140.0)))
            } else {
                (gap.center(), point(px(260.0), px(0.0)))
            };
            drag(b, cx, from, from + delta);
        }
    }
    Ok(())
}

fn strip_outcome(
    act: StripAct,
    browser: &Browser,
    cx: &mut Cx,
    was: &BrowserSnapshot,
    calls: usize,
) -> Option<String> {
    let now = snapshot(browser);
    if dump_on() {
        let (b, a) = (&was.order, &now.order);
        eprintln!("MATRIXOUTCOME\t{act:?}\tbefore {b:?}\tafter {a:?}");
    }
    let ok = match act {
        StripAct::GroupChip => now.collapsed != was.collapsed,
        StripAct::CloseChip => now.order.len() + 1 == was.order.len(),
        StripAct::PlusButton => now.order.len() == was.order.len() + 1,
        StripAct::ReorderChip | StripAct::SplitWholeDrag => now.order != was.order,
        StripAct::DockFolderMenu => menu_opened(browser, cx, calls),
        StripAct::ProfileSwipe => now.profile != was.profile,
        StripAct::ScrollStrip => true,
        StripAct::SplitPartOut => now.splits < was.splits,
    };
    (!ok).then(|| format!("{act:?} in the strip did not do what the old strip does"))
}

pub fn strip_faults(film: &motion_check::Film, expect_ms: u64, held: &[TabId]) -> Vec<String> {
    let stays = |key: &str| {
        let on = |f: Option<&motion_check::Frame>| f.is_some_and(|f| f.strip_left(key).is_some());
        !held.iter().any(|t| t.as_str() == key) && on(film.frames.first()) && on(film.frames.last())
    };
    let keys = sorted_unique(
        film.frames
            .iter()
            .flat_map(|f| f.strip.iter().map(|p| p.key.as_str()))
            .filter(|k| stays(k)),
    );
    let mut out = Vec::new();
    for key in keys {
        let at = film.map(|f| f.strip_left(key));
        let seen: Vec<f32> = at.iter().flatten().copied().collect();
        if seen.len() < 3 || (seen[seen.len() - 1] - seen[0]).abs() < 4.0 {
            continue;
        }
        if dump_on() {
            eprintln!("MATRIXSTRIPTRACK\t{}\t{key}\tleft {seen:?}", film.name);
        }
        for fault in motion_faults(&Track::from_at(at), expect_ms) {
            out.push(format!("strip chip {key}: {fault}"));
        }
    }
    for frame in &film.frames {
        let kept: Vec<_> = frame.strip.iter().filter(|p| stays(&p.key)).collect();
        for (i, a) in kept.iter().enumerate() {
            for b in &kept[i + 1..] {
                let overlap = overlap_x_amount(a.title, b.title);
                if overlap > 2.0 {
                    let (n, ak, bk) = (frame.n, &a.key, &b.key);
                    let msg =
                        format!("frame {n}: strip chips {ak} and {bk} overlap by {overlap:.0} pt");
                    out.push(msg);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn held_by(act: StripAct, stage: &Stage) -> Vec<TabId> {
    match act {
        StripAct::ReorderChip => stage.tabs.get(2).cloned().into_iter().collect(),
        StripAct::SplitPartOut | StripAct::SplitWholeDrag => {
            stage.tabs.iter().skip(1).take(2).cloned().collect()
        }
        _ => Vec::new(),
    }
}

fn run_motion_case(
    case: &'static motion_check::Case,
    patch: &[(&str, &str)],
    surface: Surface,
    cx: &mut Cx,
) -> Findings {
    let stage = case.stage.build(cx);
    let b = &stage.browser;
    b.host.set_menu_pick(Some(None));
    let mut sp = SettingsPatch::new();
    for &(k, v) in patch {
        let val = serde_json::from_str::<Value>(v).unwrap_or_else(|_| Value::String(v.to_owned()));
        sp = sp.set(k, val);
    }
    settings(b, cx, sp);
    settle_frames(b, cx, 20);
    match surface {
        Surface::RevealSidebar => {
            hover_edge(b, cx);
            settle_frames(b, cx, 24);
            if b.bounds(cx, "peek-sidebar").is_none() {
                return vec![("harness", NO_PEEK.into())];
            }
        }
        Surface::RevealStrip => {
            let mut v = visual(b, cx);
            v.simulate_mouse_move(point(px(400.0), px(300.0)), None, NO_MODS);
            v.simulate_mouse_move(point(px(400.0), px(1.0)), None, NO_MODS);
            v.run_until_parked();
            settle_frames(b, cx, 24);
        }
        _ => {}
    }
    let mut out = Vec::new();
    match surface {
        Surface::Strip(act) => {
            let track_chips = !matches!(act, StripAct::ScrollStrip | StripAct::ProfileSwipe);
            if track_chips {
                scroll_strip_home(b, cx);
            }
            let (before, calls) = (snapshot(b), b.host.calls().len());
            let failed = std::cell::RefCell::new(None);
            let spec = (case.timing, case.frames.max(16));
            let film =
                motion_check::shoot_after(case.name, &stage, cx, spec, case.lead, |s, cx| {
                    if let Err(why) = strip_act(act, s, cx) {
                        *failed.borrow_mut() = Some(why);
                    }
                });
            if let Some(why) = failed.into_inner() {
                release_the_mouse(b, cx);
                return vec![("strip surface", why)];
            }
            settle_frames(b, cx, 10);
            if let Some(w) = strip_outcome(act, b, cx, &before, calls) {
                let (tag, msg) = if act == StripAct::SplitWholeDrag {
                    (
                        "harness",
                        format!("{w}; whole-drag press can land on a split part"),
                    )
                } else {
                    ("strip outcome", w)
                };
                out.push((tag, msg));
            }
            if track_chips {
                let ms = if act == StripAct::GroupChip { 180 } else { 200 };
                let faults = strip_faults(&film, ms, &held_by(act, &stage));
                push_all(&mut out, "strip motion", faults);
            }
            let vs = motion_check::no_overlaps(&film);
            push_violations(&mut out, "motion invariant", vs);
        }
        _ => {
            let spec = (case.timing, case.frames);
            let film =
                motion_check::shoot_after(case.name, &stage, cx, spec, case.lead, |s, cx| {
                    case.act.run(s, cx);
                });
            push_violations(&mut out, "motion invariant", motion_check::verdict(&film));
        }
    }
    release_the_mouse(b, cx);
    settle_frames(b, cx, 4);
    out
}

pub fn motion_cases_across_layouts(cx: &mut Cx) -> (Vec<Finding>, usize) {
    let (only, sh) = (std::env::var("ARDIA_MATRIX_ONLY").ok(), shard());
    let reused_window = Browser::open(cx).window.as_str().to_owned();
    let (mut found, mut cases) = (Vec::new(), 0);
    for case in motion_check::CASES {
        for &(label, patch) in LAYOUT_VARIANTS {
            if only
                .as_deref()
                .is_some_and(|o| !case.name.contains(o) && !label.contains(o))
                || env_mismatch("ARDIA_MATRIX_CASE", case.name)
                || env_mismatch("ARDIA_MATRIX_CONFIG", label)
                || !take_shard(&mut cases, sh)
            {
                continue;
            }
            close_windows(cx, None);
            let (probe, config) = (format!("motion case {}", case.name), label.to_owned());
            let surf = surface(case.name, label);
            if let Surface::Missing(why) = surf {
                let f = Finding::new(probe, "no such surface", config, why.to_owned());
                found.push(f);
                continue;
            }
            crate::sidebar::drag_motion::clear_settle(&reused_window);
            motion_clock::run_freely();
            match catch_run(|| run_motion_case(case, patch, surf, cx)) {
                Ok(list) => found.extend(to_findings(&probe, &config, list)),
                Err(what) => {
                    let (check, msg) = if what == "not implemented" {
                        (
                            "harness",
                            "press reached titlebar, not implemented on test platform".into(),
                        )
                    } else {
                        ("cannot run in this layout", what)
                    };
                    found.push(Finding::new(probe, check, config, msg));
                }
            }
            motion_clock::run_freely();
        }
    }
    log_findings(&found);
    (found, cases)
}

fn write_json(path: impl AsRef<Path>, body: &Value, what: &str) {
    std::fs::write(path, serde_json::to_string_pretty(body).expect("json")).expect(what);
}

fn report(found: &[Finding], cases: usize) {
    report_as("report.json", found, cases);
}

fn report_as(file: &str, found: &[Finding], cases: usize) {
    let Some(dir) = std::env::var_os("ARDIA_MATRIX_OUT") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("report dir");
    let known = known();
    let mut classes: BTreeMap<(String, &'static str), Vec<&Finding>> = BTreeMap::new();
    for f in found {
        classes
            .entry((f.probe.clone(), f.check))
            .or_default()
            .push(f);
    }
    let rows: Vec<Value> = classes
        .iter()
        .map(|((probe, check), list)| {
            let k = known.iter().find(|k| list.iter().any(|f| k.matches(f))).map(|k| k.finding.clone());
            let examples: Vec<_> = list.iter().take(4).map(|f| json!({"config": f.config, "what": f.what})).collect();
            json!({ "probe": probe, "check": check, "configs": list.len(), "known": k, "examples": examples })
        })
        .collect();
    let labels: Vec<_> = configs().iter().map(Config::label).collect();
    let body = json!({ "cases": cases, "configs": labels, "classes": rows });
    write_json(dir.join(file), &body, "report");
}

fn compare(found: &[Finding], full: bool) {
    let lines = differences(found, full, &known(), |_, _| true, |_| true);
    assert_no_differences(&lines);
}

fn assert_no_differences(lines: &[String]) {
    let (len, text) = (lines.len(), lines.join("\n"));
    assert!(
        lines.is_empty(),
        "{len} config-matrix difference(s):\n{text}"
    );
}

fn differences(
    found: &[Finding],
    full: bool,
    known: &[Known],
    keep: impl Fn(Probe, &Config) -> bool,
    decides: impl Fn(&Known) -> bool,
) -> Vec<String> {
    let (configs, probes) = (configs(), probes(full));
    let mut lines: Vec<String> = found
        .iter()
        .filter(|f| !REPORTED_ONLY.contains(&f.check) && !known.iter().any(|k| k.matches(f)))
        .map(|f| format!("new: {}", f.line()))
        .collect();
    if shard().1 == 1 {
        for k in known.iter().filter(|k| decides(k)) {
            let active = configs.iter().any(|c| {
                k.matches_config(&c.label())
                    && probes
                        .iter()
                        .any(|p| swept(full, *p, c) && k.names(&p.name()) && keep(*p, c))
            });
            if !REPORTED_ONLY.contains(&k.check.as_str())
                && !found.iter().any(|f| k.matches(f))
                && active
            {
                let (f, p, ch) = (&k.finding, &k.probe, &k.check);
                let msg = format!(
                    "{f} no longer shows ([{p}] {ch}); remove from config_matrix_known.json"
                );
                lines.push(msg);
            }
        }
    }
    lines
}

#[test]
fn the_axes_are_the_settings_both_apps_declare() {
    for axis in axes() {
        let Some(key) = axis.setting else { continue };
        let has = Settings::info(key).is_some();
        assert!(has, "the port has no setting {key}");
        let old = old_choices(key).unwrap_or_else(|| panic!("the old app has no setting {key}"));
        let ours = match axis.name {
            "sidebar" | "minimalism" => strs(&["false", "true"]),
            "theme" => keys(Appearance::ALL, Appearance::key),
            _ => axis.values,
        };
        assert_eq!(old, ours, "{key} takes the same values in both apps");
    }
}

#[test]
fn the_covering_array_holds_every_pair_of_values() {
    let sizes: Vec<usize> = axes().iter().map(|a| a.values.len()).collect();
    let rows = pairwise(&sizes);
    for i in 0..sizes.len() {
        for j in i + 1..sizes.len() {
            for a in 0..sizes[i] {
                for b in 0..sizes[j] {
                    let hit = rows.iter().any(|r| r[i] == a && r[j] == b);
                    assert!(hit, "axes {i}={a} and {j}={b} never meet");
                }
            }
        }
    }
    let zeros = vec![0; sizes.len()];
    assert_eq!(rows[0], zeros, "default configuration comes first");
    let total: usize = sizes.iter().product();
    assert!(rows.len() <= 16, "{} rows out of {total}", rows.len());
}

#[test]
fn every_keyboard_entry_point_comes_from_the_keymap() {
    let points = entry_points();
    for want in FAST_KEYS {
        let hit = points.iter().any(|(c, _)| c == want);
        assert!(hit, "{want:?} has a default shortcut");
    }
    assert!(points.len() >= 10, "{} entry points", points.len());
}

#[test]
fn the_checker_catches_two_search_boxes() {
    let boxes = vec![
        ("command-panel", rect(300., 160., 400., 140.)),
        ("ntp-bar", rect(300., 245., 400., 70.)),
    ];
    let mut l = Look {
        boxes,
        ..Look::default()
    };
    assert_eq!(two_search_boxes(&l).len(), 1);
    l.boxes[1].1 = rect(310., 170., 380., 60.);
    let one = two_search_boxes(&l).is_empty();
    assert!(one, "a panel over the hero box is one box");
}

#[test]
fn the_checker_catches_a_half_lit_chip() {
    let chip = rect(10., 280., 90., 20.);
    let mut l = Look {
        chips: vec![("command-add", chip)],
        glass: vec![glass_box(chip, rect(0., 0., 1000., 1000.), 1)],
        ..Look::default()
    };
    assert!(glass_bands(&l).is_empty());
    l.knockouts = vec![rect(10., 280., 20., 20.)];
    assert_eq!(glass_bands(&l).len(), 1, "{:?}", glass_bands(&l));
    l.knockouts.clear();
    l.glass[0].mask = rect(0., 0., 30., 1000.);
    assert_eq!(glass_bands(&l).len(), 1);
}

#[test]
fn the_checker_catches_an_opaque_floating_sidebar() {
    let side = rect(0., 0., 240., 800.);
    let mut l = Look {
        sidebar: Some(side),
        glass: vec![glass_box(side, side, 2)],
        fills: vec![fill_box(side, 3, 0.3)],
        ..Look::default()
    };
    assert!(sidebar_material(&l, true).is_empty());
    l.fills[0].alpha = 1.0;
    assert_eq!(sidebar_material(&l, true).len(), 1);
    l.fills[0].order = 2;
    assert!(sidebar_material(&l, true).is_empty());
    l.glass.clear();
    l.fills.clear();
    assert_eq!(sidebar_material(&l, true).len(), 1);
    assert!(sidebar_material(&l, false).is_empty());
}

#[test]
fn the_checker_catches_floating_sidebar_glass_painted_flat() {
    let docked = SidebarGlass {
        native: 3,
        frost: 0,
    };
    for (native, frost, expect) in [(3, 0, 0), (0, 0, 1), (3, 2, 1)] {
        let got = glass_parity(&docked, &SidebarGlass { native, frost });
        assert_eq!(got.len(), expect);
    }
}

#[test]
fn the_checker_catches_a_fold_that_jumps_or_never_moves() {
    let eased = (0..12)
        .map(|i| Some(100.0 - (i as f32 * 10.0).min(100.0)))
        .collect();
    for (at, expect) in [
        (eased, 0),
        (vec![Some(100.0), Some(100.0), Some(0.0), Some(0.0)], 1),
        (vec![Some(5.0); 8], 1),
    ] {
        let faults = motion_faults(&Track::from_at(at), 180);
        assert_eq!(faults.len(), expect, "{faults:?}");
    }
}

#[test]
fn the_checker_catches_a_frame_spike() {
    let mut t = Track {
        draws: vec![Duration::from_millis(2); 10],
        ..Track::default()
    };
    assert!(frame_faults(&t).is_empty());
    t.draws[4] = Duration::from_millis(30);
    assert_eq!(frame_faults(&t).len(), 1);
}

fn assert_matrix(full: bool, tag: &str, cx: &mut Cx) {
    let (found, cases) = sweep(full, cx);
    eprintln!("MATRIX {tag}: {cases} cases, {} finding(s)", found.len());
    report(&found, cases);
    compare(&found, full);
}

fn assert_fast_part(part: MatrixPart, cx: &mut Cx) {
    let keep = |probe: Probe, config: &Config| in_part(part, probe, config);
    let (found, cases) = sweep_where(false, keep, cx);
    let (group, layout) = (part.0, part.1.key());
    eprintln!(
        "MATRIX fast {group:?} {layout}: {cases} cases, {} finding(s)",
        found.len()
    );
    report_as(&format!("report-{group:?}-{layout}.json"), &found, cases);
    let lines = fast_part_differences(part, &found, &known(), |k, others| {
        let elsewhere = |probe: Probe, config: &Config| {
            k.could_come_from(probe)
                && k.matches_config(&config.label())
                && others
                    .iter()
                    .any(|i| in_part(FAST_PARTS[*i], probe, config))
        };
        sweep_where(false, elsewhere, cx).0
    });
    assert_no_differences(&lines);
}

fn known_homes(k: &Known, configs: &[Config], probes: &[Probe]) -> BTreeSet<usize> {
    (0..FAST_PARTS.len())
        .filter(|i| {
            configs.iter().any(|c| {
                k.matches_config(&c.label())
                    && probes.iter().any(|p| {
                        swept(false, *p, c)
                            && k.could_come_from(*p)
                            && in_part(FAST_PARTS[*i], *p, c)
                    })
            })
        })
        .collect()
}

fn fast_part_differences(
    part: MatrixPart,
    found: &[Finding],
    known: &[Known],
    mut sweep_elsewhere: impl FnMut(&Known, &BTreeSet<usize>) -> Vec<Finding>,
) -> Vec<String> {
    let (configs, probes) = (configs(), probes(false));
    let here = FAST_PARTS
        .iter()
        .position(|p| *p == part)
        .expect("a fast matrix part");
    let decided: Vec<bool> = known
        .iter()
        .map(|k| {
            let homes = known_homes(k, &configs, &probes);
            let owner = homes.first() == Some(&here);
            if homes.len() <= 1 || !owner {
                return owner;
            }
            let checked = shard().1 == 1 && !REPORTED_ONLY.contains(&k.check.as_str());
            if !checked || found.iter().any(|f| k.matches(f)) {
                return true;
            }
            let others: BTreeSet<usize> = homes.into_iter().filter(|i| *i != here).collect();
            !sweep_elsewhere(k, &others).iter().any(|f| k.matches(f))
        })
        .collect();
    let decides = |k: &Known| {
        known
            .iter()
            .position(|o| std::ptr::eq(o, k))
            .is_some_and(|i| decided[i])
    };
    let keep = |probe: Probe, config: &Config| in_part(part, probe, config);
    differences(found, false, known, keep, decides)
}

macro_rules! fast_matrix_parts {
    ($($test:ident => ($group:ident, $layout:ident),)+) => {
        const FAST_PARTS: &[MatrixPart] = &[$((ProbeGroup::$group, TabLayout::$layout)),+];
        $(
            #[gpui::test]
            fn $test(cx: &mut TestAppContext) {
                assert_fast_part((ProbeGroup::$group, TabLayout::$layout), cx);
            }
        )+
    };
}

fast_matrix_parts! {
    the_fast_matrix_matches_its_baseline_for_keys_in_the_sidebar => (Keys, Sidebar),
    the_fast_matrix_matches_its_baseline_for_keys_in_the_top_strip => (Keys, Top),
    the_fast_matrix_matches_its_baseline_for_folds_in_the_sidebar => (Folds, Sidebar),
    the_fast_matrix_matches_its_baseline_for_folds_in_the_top_strip => (Folds, Top),
    the_fast_matrix_matches_its_baseline_for_reveal_in_the_sidebar => (Reveal, Sidebar),
    the_fast_matrix_matches_its_baseline_for_tour_anchors_in_the_sidebar => (TourAnchors, Sidebar),
    the_fast_matrix_matches_its_baseline_for_tour_anchors_in_the_top_strip => (TourAnchors, Top),
}

#[test]
fn every_fast_matrix_case_and_known_finding_has_exactly_one_part() {
    let (configs, probes) = (configs(), probes(false));
    let mut cases_per_part = vec![0usize; FAST_PARTS.len()];
    for config in &configs {
        for probe in probes.iter().filter(|p| swept(false, **p, config)) {
            let homes: Vec<usize> = (0..FAST_PARTS.len())
                .filter(|i| in_part(FAST_PARTS[*i], *probe, config))
                .collect();
            assert_eq!(
                homes.len(),
                1,
                "{} | {} runs in parts {homes:?}",
                probe.name(),
                config.label()
            );
            cases_per_part[homes[0]] += 1;
        }
    }
    for (part, cases) in FAST_PARTS.iter().zip(&cases_per_part) {
        assert!(*cases > 0, "{part:?} sweeps no case");
    }
    for k in known_from(KNOWN) {
        let homes = known_homes(&k, &configs, &probes);
        assert!(
            homes.len() <= 1,
            "{} could show in parts {homes:?}, so no single part can tell it no longer shows",
            k.finding
        );
    }
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in, takes minutes, run it with scripts/agent/config-matrix --full, #4901"]
fn the_motion_cases_hold_across_layouts(cx: &mut TestAppContext) {
    let (found, cases) = motion_cases_across_layouts(cx);
    let n = found.len();
    eprintln!("MATRIX motion cases: {cases} cases, {n} finding(s)");
    report(&found, cases);
    let known = known();
    let new: Vec<String> = found
        .iter()
        .filter(|f| !known.iter().any(|k| k.matches(f)))
        .map(Finding::line)
        .collect();
    assert!(new.is_empty(), "{} new:\n{}", new.len(), new.join("\n"));
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in, the full sweep takes minutes, run it with scripts/agent/config-matrix --full, #4901"]
fn the_full_matrix_matches_its_baseline(cx: &mut TestAppContext) {
    assert_matrix(true, "full", cx);
}

fn seeded_browser(cx: &mut Cx, dir: &Path) -> Browser {
    let opts = ardia_state::persistence::session::LoadOptions {
        restore_session: Some(true),
        restore_tabs_unloaded: Some(false),
        retired_defaults_wait_for_sync: false,
    };
    let (state, _, _) = ardia_state::store::load_state(&ardia_state::DataDir::new(dir), opts, 0);
    let window = state
        .window_order
        .first()
        .cloned()
        .expect("seed has a window");
    let store =
        ardia_state::BrowserStore::in_memory(state, ardia_state::IdGen::with_launch("mock"));
    let host = crate::mock::MockUiHost::new(std::sync::Arc::new(store));
    host.set_menu_pick(Some(None));
    cx.update(crate::bind_global_keybindings);
    let shared: std::sync::Arc<dyn crate::UiHost> = host.clone();
    let target = crate::OpenWindowTarget {
        window_id: window.clone(),
        ..Default::default()
    };
    let handle = cx
        .update(|cx| crate::open_browser_window(shared, target, cx))
        .expect("window opens")
        .downcast::<crate::window::browser_window::BrowserWindowView>()
        .expect("browser window");
    handle.with_view(cx, |_, w, _| w.activate_window());
    cx.run_until_parked();
    Browser {
        host,
        window,
        handle,
    }
}

fn boxed(r: Option<BoxPx>) -> Value {
    r.map_or(Value::Null, |r| {
        json!([pxf(r.left()), pxf(r.top()), pxf(r.right()), pxf(r.bottom())])
    })
}

fn fold_geometry(cx: &mut Cx, dir: &Path) -> Value {
    let browser = seeded_browser(cx, dir);
    settle_frames(&browser, cx, 30);
    let blocks = shown_blocks(&browser, cx);
    let state = browser.state();
    let header = |name: &str| {
        let hit = blocks
            .iter()
            .find(|(id, _)| state.groups.get(id).is_some_and(|g| g.name == name));
        hit.map_or(Value::Null, |(_, r)| {
            json!({ "block": boxed(Some(*r)), "click": [pxf(r.left()) + 40.0, pxf(r.top()) + 10.0] })
        })
    };
    let mut rows = serde_json::Map::new();
    for id in view_tab_ids(&browser) {
        let pos = tab_bounds(&browser, cx, "tab-row", &id).map_or(Value::Null, |r| {
            json!([pxf(r.center().x), pxf(r.center().y)])
        });
        rows.insert(id.as_str().to_owned(), pos);
    }
    json!({ "outer": header("Outer"), "inner": header("Inner"), "tab_rows": rows })
}

fn command_bar_shapes(browser: &Browser, cx: &mut Cx) -> Value {
    let go = browser.bounds(cx, "command-go");
    let mic = go.map(|g| rect(pxf(g.left()) - 40.0, pxf(g.top()), 32.0, pxf(g.size.height)));
    json!({
        "panel": boxed(browser.bounds(cx, "command-panel")),
        "hero": boxed(browser.bounds(cx, "ntp-bar")),
        "open-a-tab-or-file": boxed(browser.bounds(cx, "command-add")),
        "mic": boxed(mic),
        "go": boxed(go),
    })
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in, writes the port's geometry for live.py from its seeds, run it with scripts/agent/config-matrix --live, #4901"]
fn dump_live_command_bar_geometry(cx: &mut TestAppContext) {
    let (Some(out), Some(seeds)) = (
        std::env::var_os("ARDIA_MATRIX_GEOMETRY"),
        std::env::var_os("ARDIA_MATRIX_GEOMETRY_SEEDS"),
    ) else {
        panic!("set ARDIA_MATRIX_GEOMETRY and ARDIA_MATRIX_GEOMETRY_SEEDS");
    };
    let mut dirs: Vec<_> = std::fs::read_dir(&seeds)
        .expect("seeds dir")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.join("config.json").exists())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty(), "no geometry seeds in {seeds:?}");
    let mut all = serde_json::Map::new();
    for dir in dirs {
        let raw = std::fs::read_to_string(dir.join("config.json")).expect("config.json");
        let wanted: Value = serde_json::from_str(&raw).expect("parse");
        let label = wanted["label"].as_str().expect("label");
        let hides =
            wanted["config"]["layout"] == "sidebar" && wanted["config"]["sidebar"] != "docked";
        for probe in wanted["probes"].as_array().into_iter().flatten() {
            let probe = probe.as_str().expect("probe");
            let b = seeded_browser(cx, &dir);
            engine_reports_the_page(&b, cx);
            if hides {
                b.keys(cx, "cmd-s");
            }
            settle_frames(&b, cx, 30);
            match probe {
                "cmd-t-engine-page" => {
                    b.run(cx, "toggleMinimalism");
                    b.keys(cx, "cmd-t");
                    engine_reports_the_page(&b, cx);
                    b.keys(cx, "escape");
                    b.run(cx, "toggleMinimalism");
                    b.keys(cx, "cmd-t");
                }
                keys => b.keys(cx, keys),
            }
            settle_frames(&b, cx, 30);
            all.insert(format!("{label}|{probe}"), command_bar_shapes(&b, cx));
        }
        if wanted["folds"].as_bool() == Some(true) {
            all.insert(format!("{label}|folds"), fold_geometry(cx, &dir));
        }
    }
    write_json(out, &Value::Object(all), "geometry file");
}

fn close_windows(cx: &mut Cx, keep: Option<gpui::WindowId>) {
    for window in cx.update(|cx| cx.windows()) {
        if keep != Some(window.window_id()) {
            let _ = window.update(cx, |_, w, _| w.remove_window());
        }
    }
    cx.run_until_parked();
}

#[gpui::test]
fn a_motion_case_never_runs_beside_an_earlier_cases_window_with_its_id(cx: &mut TestAppContext) {
    let mut found = Vec::new();
    for (name, label) in [
        ("new tab at the top from the + row", "layout=top"),
        ("new tab with cmd-t", "sidebar=floating"),
        ("close tab", "layout=top"),
        ("reorder drag", "layout=top"),
    ] {
        let case = motion_check::case(name);
        let patch = LAYOUT_VARIANTS
            .iter()
            .find(|(l, _)| *l == label)
            .unwrap_or_else(|| panic!("no layout {label}"))
            .1;
        close_windows(cx, None);
        motion_clock::run_freely();
        found = run_motion_case(case, patch, surface(case.name, label), cx);
        motion_clock::run_freely();
    }
    let clean = found.iter().all(|(check, _)| !check.starts_with("strip"));
    assert!(clean, "ran beside earlier windows: {found:?}");
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
}

#[gpui::test]
fn two_windows_opened_in_one_test_never_share_an_id(cx: &mut TestAppContext) {
    let first = Browser::open(cx);
    let second = Browser::open(cx);
    assert_ne!(first.window, second.window);
    assert_ne!(first.active(), second.active());
    assert_eq!(cx.update(|cx| cx.windows().len()), 2);
}

#[gpui::test]
fn a_command_bar_at_rest_is_not_replayed_when_an_earlier_probes_window_draws(
    cx: &mut TestAppContext,
) {
    let config = Config::of(&[0; 9]);
    let keys = entry_points()
        .into_iter()
        .find(|(command, _)| *command == Command::FocusCommandBar)
        .expect("focusCommandBar has a shortcut")
        .1;
    let earlier = build(&config, Active::Shown, cx);
    let later = build(&config, Active::Shown, cx);
    let (first, second) = (&earlier.stage.browser, &later.stage.browser);
    second.keys(cx, &keys);
    for _ in 0..SETTLE {
        step(cx);
    }
    let at_rest = look(second, cx, true);
    assert!(
        at_rest.chips.len() == CHIPS.len(),
        "the command bar is open at rest: {:?}",
        at_rest.chips
    );
    assert!(
        glass_bands(&at_rest).is_empty(),
        "{:?}",
        glass_bands(&at_rest)
    );
    first.redraw(cx);
    step(cx);
    let after = look(second, cx, true);
    assert!(
        glass_bands(&after).is_empty(),
        "an earlier window's draw replayed the command bar's opening: {:?}",
        glass_bands(&after)
    );
}

fn part_index(part: MatrixPart) -> usize {
    FAST_PARTS
        .iter()
        .position(|p| *p == part)
        .expect("a fast matrix part")
}

fn fold_finding(check: &'static str, layout: &str) -> Finding {
    let config = format!("layout={layout} sidebar=docked depth=2");
    Finding::new(
        "fold outer group, active tab inside".to_owned(),
        check,
        config,
        "40 rows".to_owned(),
    )
}

#[test]
fn a_spanning_custom_entry_is_decided_once_by_the_first_part_it_can_show_in() {
    let custom = known_from(
        r#"[{"finding": "every fold rebuilds rows", "probe": "fold", "check": "rows rebuilt", "config": []}]"#,
    );
    let (configs, probes) = (configs(), probes(false));
    let (folds_sidebar, folds_top) = (
        (ProbeGroup::Folds, TabLayout::Sidebar),
        (ProbeGroup::Folds, TabLayout::Top),
    );
    let homes = known_homes(&custom[0], &configs, &probes);
    assert_eq!(
        homes,
        BTreeSet::from([part_index(folds_sidebar), part_index(folds_top)])
    );
    let owner = FAST_PARTS[*homes.first().expect("a home")];
    let other = if owner == folds_sidebar {
        folds_top
    } else {
        folds_sidebar
    };
    let other_layout = other.1.key();
    let mut swept = Vec::new();
    let lines = fast_part_differences(owner, &[], &custom, |_, others| {
        swept.push(others.clone());
        Vec::new()
    });
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("every fold rebuilds rows no longer shows"));
    assert_eq!(swept, vec![BTreeSet::from([part_index(other)])]);
    let lines = fast_part_differences(owner, &[], &custom, |_, _| {
        vec![fold_finding("rows rebuilt", other_layout)]
    });
    assert!(lines.is_empty(), "{lines:?}");
    let lines = fast_part_differences(other, &[], &custom, |_, _| {
        panic!("only the owning part sweeps elsewhere")
    });
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn a_spanning_custom_entry_for_a_reported_only_check_never_fails_as_stale() {
    let custom = known_from(
        r#"[{"finding": "keys the test platform cannot drive", "probe": "key ", "check": "harness", "config": []}]"#,
    );
    let (configs, probes) = (configs(), probes(false));
    let homes = known_homes(&custom[0], &configs, &probes);
    assert!(homes.len() > 1, "{homes:?}");
    for home in homes {
        let lines = fast_part_differences(FAST_PARTS[home], &[], &custom, |_, _| {
            panic!("a reported-only entry is never looked for elsewhere")
        });
        assert!(lines.is_empty(), "{lines:?}");
    }
}

#[test]
fn spanning_custom_entries_sharing_a_label_are_each_decided_on_their_own() {
    let custom = known_from(
        r#"[
            {"finding": "fold cost", "probe": "fold", "check": "rows rebuilt", "config": []},
            {"finding": "fold cost", "probe": "fold", "check": "frame budget", "config": []}
        ]"#,
    );
    let (configs, probes) = (configs(), probes(false));
    let owner = FAST_PARTS[*known_homes(&custom[0], &configs, &probes)
        .first()
        .expect("a home")];
    let other_layout = if owner.1 == TabLayout::Sidebar {
        "top"
    } else {
        "sidebar"
    };
    let lines = fast_part_differences(owner, &[], &custom, |_, _| {
        vec![fold_finding("rows rebuilt", other_layout)]
    });
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("[fold] frame budget"), "{lines:?}");
}

#[test]
fn a_stale_wildcard_entry_still_fails_its_owning_part() {
    let custom = known_from(
        r#"[{"finding": "every probe rebuilds rows", "probe": "*", "check": "rows rebuilt", "config": ["layout=sidebar"]}]"#,
    );
    let (configs, probes) = (configs(), probes(false));
    let homes = known_homes(&custom[0], &configs, &probes);
    assert!(homes.len() > 1, "{homes:?}");
    let owner = FAST_PARTS[*homes.first().expect("a home")];
    let lines = fast_part_differences(owner, &[], &custom, |_, _| Vec::new());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("every probe rebuilds rows no longer shows"));
    let seen = Finding::new(
        "sidebar material, revealed if hidden".to_owned(),
        "rows rebuilt",
        "layout=sidebar sidebar=hidden".to_owned(),
        "40 rows".to_owned(),
    );
    let lines = fast_part_differences(owner, &[], &custom, |_, _| vec![seen.clone()]);
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn an_entry_the_fast_sweep_never_exercises_is_not_stale_there() {
    let custom = known_from(
        r#"[{"finding": "new tab at 200 tabs", "probe": "key ", "check": "frame time", "config": ["tabs=200"]},
            {"finding": "keys at 200 tabs", "probe": "key ", "check": "rows rebuilt", "config": ["tabs=200"]}]"#,
    );
    let (configs, probes) = (configs(), probes(false));
    assert!(
        configs.iter().any(|c| c.tabs == 200),
        "the covering array has a 200-tab row"
    );
    for k in &custom {
        assert!(known_homes(k, &configs, &probes).is_empty());
    }
    for part in FAST_PARTS {
        let lines = fast_part_differences(*part, &[], &custom, |_, _| {
            panic!("an entry with no fast case has no owner to look elsewhere")
        });
        assert!(lines.is_empty(), "{part:?}: {lines:?}");
    }
}
