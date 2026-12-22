import assert from "node:assert/strict";
import land from "../.github/land/gate.cjs";
import design from "../tools/lint-rules/design-system.cjs";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, posix } from "node:path";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import { fileURLToPath } from "node:url";
import baseline from "./gpui-invariants-baseline.json" with { type: "json" };
import windowReaders from "./gpui-window-readers.json" with { type: "json" };

const root = fileURLToPath(new URL("../", import.meta.url));
const readCache = new Map();
const read = (path) => {
  let text = readCache.get(path);
  if (text === undefined) {
    text = readFileSync(join(root, path), "utf8");
    readCache.set(path, text);
  }
  return text;
};
const matches = (text, pattern) => [...text.matchAll(pattern)].map((match) => match[1]);
const quoted = (text) => matches(text, /"([^"\n]+)"/g);
const withoutCommentsCache = new Map();
const withoutComments = (text) => {
  let clean = withoutCommentsCache.get(text);
  if (clean === undefined) {
    clean = text.replace(/\bb?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.|[^'\\\n])*'|`(?:\\[\s\S]|[^`\\])*`|\/\/[^\n]*|\/\*[\s\S]*?\*\//g,
      (token) => token.startsWith("/") ? token.replace(/[^\n]/g, " ") : token);
    withoutCommentsCache.set(text, clean);
  }
  return clean;
};

function files(dir, filter) {
  return readdirSync(join(root, dir), { withFileTypes: true }).flatMap((entry) => {
    const path = `${dir}/${entry.name}`;
    if (entry.isDirectory() && !["node_modules", "tests", "race_lab", "fixtures"].includes(entry.name)) return files(path, filter);
    return entry.isFile() && filter(path) ? [path] : [];
  }).sort();
}

function block(text, pattern, name) {
  const match = pattern.exec(text);
  assert.ok(match?.[1]?.trim(), `cannot read ${name}`);
  return match[1];
}

function requireParity(wanted, actual, exceptions = {}) {
  assert.ok(wanted.length, "the source declares at least one item");
  const missing = new Set(wanted.filter((key) => !actual.has(key)));
  assert.deepEqual([...missing].filter((key) => !exceptions[key]).sort(), [], "missing GPUI equivalents");
  assert.deepEqual(Object.keys(exceptions).filter((key) => !missing.has(key)), [], "remove unused parity exemptions");
}

const rustCache = new Map();
const rust = (dir) => {
  let list = rustCache.get(dir);
  if (list === undefined) {
    list = files(dir, (path) => /\.rs$/.test(path) && !/(?:^|\/)[^/]*tests?\.rs$/.test(path));
    rustCache.set(dir, list);
  }
  return list;
};
const sync = "crates/ardia-sync/src";
const app = "crates/ardia-app/src";
const webkit = "crates/ardia-webkit/src";
const counted = "crates/ardia-telemetry/src/counted.rs";
const ui = "crates/ardia-ui/src";
const state = "crates/ardia-state/src";
const testModule = /^[ \t]*#\[cfg\((?:test|all\([^)]*\btest\b[^)]*\))\)\]\s*\n[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod \w+\s*\{/gm;
const productionCache = new Map();
const production = (text) => {
  const cached = productionCache.get(text);
  if (cached !== undefined) return cached;
  const code = withoutComments(text);
  const literal = /\bb?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.|[^'\\\n])'/g;
  const blank = code.replace(literal, (token) => token.replace(/[^\n]/g, " "));
  let kept = "";
  let from = 0;
  for (const match of blank.matchAll(testModule)) {
    if (match.index < from) continue;
    let at = match.index + match[0].length - 1;
    for (let depth = 0; at < blank.length; at++) {
      if (blank[at] === "{") depth++;
      else if (blank[at] === "}" && --depth === 0) break;
    }
    kept += code.slice(from, match.index) + code.slice(match.index, at + 1).replace(/[^\n]/g, "");
    from = at + 1;
  }
  const result = kept + code.slice(from);
  productionCache.set(text, result);
  return result;
};

const generatedPathsWatched = (source) => {
  const generated = new Set();
  for (const [, name, value] of source.matchAll(/\blet (?:mut )?(\w+)[^=;]*=([^;]*);/g))
    if (/"OUT_DIR"/.test(value) || [...generated].some((from) => new RegExp(`\\b${from}\\b`).test(value))) generated.add(name);
  return [...source.matchAll(/cargo:{1,2}rerun-if-changed=([^"\n]*)"([^\n]*)/g)]
    .filter(([, path, rest]) => [...path.matchAll(/\{(\w+)/g)].some(([, name]) => generated.has(name)) || [...rest.matchAll(/\w+/g)].some(([name]) => generated.has(name)))
    .map(([line]) => line);
};

test("no build script asks to rerun when a file it writes itself changes, which would rebuild the crate every time", () => {
  const watched = (line) => generatedPathsWatched(`let out = env::var("OUT_DIR").unwrap();\nlet shader = Path::new(&out).join("a.hlsl");\nlet input = Path::new("src/a.hlsl");\n${line}`).length;
  assert.equal(watched('println!("cargo:rerun-if-changed={}", shader.display());'), 1);
  assert.equal(watched('println!("cargo:rerun-if-changed={shader}");'), 1);
  assert.equal(watched('println!("cargo:rerun-if-changed={}", input.display());'), 0);
  assert.equal(watched('println!("cargo:rerun-if-changed=src/shader.rs");'), 0);
  const scripts = [...files("crates", (path) => path.endsWith("/build.rs")), ...files("third_party/gpui", (path) => path.endsWith("/build.rs"))];
  assert.ok(scripts.length > 5);
  assert.deepEqual(scripts.flatMap((path) => generatedPathsWatched(read(path)).map((line) => `${path}: ${line}`)), []);
});

const testsThatLeaveFrames = (source) =>
  [...source.matchAll(/#\[test\]\n(?:[ \t]*#\[[^\n]*\]\n)*([ \t]*)fn (\w+)\([\s\S]*?\n\1\}/g)]
    .filter(([body]) => /\brenderer\s*\.draw\(/.test(body) && !/\b(?:finished|wait_until_rendered|waitUntilCompleted)\(/.test(body))
    .map(([, , name]) => name);

test("a Mac launch notes its run before Chromium loads, since a crash no run claims is never sent", () => {
  const boot = read("crates/ardia-app/src/boot/macos.rs");
  const launch = boot.slice(boot.indexOf("pub(crate) fn launch("));
  const noted = launch.indexOf("note_this_run(&config.data_dir)");
  assert.ok(noted > 0 && noted < launch.indexOf("load()"));
});

test("both ways a session ends mark the run as still alive, since a helper started after the last mark is never claimed", () => {
  const body = (path, name) => {
    const text = read(path);
    const start = text.indexOf(`pub fn ${name}() {`);
    assert.ok(start >= 0, name);
    return text.slice(start, text.indexOf("\n}", start));
  };
  assert.match(body("crates/ardia-app/src/telemetry_events.rs", "session_ending"), /^pub fn session_ending\(\) \{\s*note_still_running\(\);/);
  for (const name of ["session_ending_captures", "quit"]) assert.match(body("crates/ardia-app/src/telemetry/mod.rs", name), /telemetry_events::session_ending\(\);/);
});

test("every Metal test that draws waits for its frames, since one left on a CI Mac's shared GPU fails another test", () => {
  const body = (line) => `    #[test]\n    fn draws() -> Result<()> {\n        ${line}\n        Ok(())\n    }`;
  assert.deepEqual(testsThatLeaveFrames(body("let _ = renderer.draw(&scene);")), ["draws"]);
  assert.deepEqual(testsThatLeaveFrames(body("assert!(finished(renderer.draw(&scene))?);")), []);
  assert.deepEqual(testsThatLeaveFrames(body("wait_until_rendered(&renderer.draw(&scene).unwrap())?;")), []);
  const renderers = ["gpui_apple", "gpui_macos"].flatMap((crate) => files(`third_party/gpui/${crate}/src`, (path) => path.endsWith(".rs")));
  assert.ok(renderers.some((path) => /\brenderer\s*\.draw\(/.test(read(path))));
  assert.deepEqual(renderers.flatMap((path) => testsThatLeaveFrames(read(path)).map((name) => `${path}: ${name}`)), []);
});

test("app tests never sync to an invented absolute folder, since the Linux watcher then walks the disk from the nearest real one", () => {
  const invented = /"enabled":\s*true,\s*"folder":\s*"\//;
  assert.match('json!({"v": 1, "enabled": true, "folder": "/definitely/not/here"})', invented);
  assert.doesNotMatch('json!({"v": 1, "enabled": true, "folder": data.path().join("missing")})', invented);
  const tests = ["src", "tests/integration", "tests/common"].flatMap((folder) => files(`crates/ardia-app/${folder}`, (path) => path.endsWith(".rs")));
  assert.deepEqual(tests.filter((path) => invented.test(read(path))), []);
});

test("every way input reaches a GPUI window runs the frame-stall recovery once it has been dispatched", () => {
  const gpui = "third_party/gpui/gpui/src";
  const callers = new Set();
  for (const path of rust(gpui)) {
    for (const { name, body } of rustFns(production(read(path)))) {
      if (/\.dispatch_scoped_event\s*\(/.test(body)) callers.add(name);
    }
  }
  assert.deepEqual(
    [...callers].sort(),
    ["dispatch_event", "dispatch_with_control_clicks"],
    "input dispatched any other way skips recover_stalled_frames; route it through Window::dispatch_event or dispatch_platform_event",
  );
  const body = (path, name) => rustFns(production(read(path))).find((fn) => fn.name === name)?.body ?? "";
  for (const [path, name] of [[`${gpui}/window.rs`, "dispatch_event"], [`${gpui}/window/control_click.rs`, "dispatch_platform_event"]]) {
    assert.match(body(path, name), /\.dispatch_(?:scoped_event|with_control_clicks)\s*\([\s\S]*\brecover_stalled_frames\s*\(/, `${path}::${name}`);
  }
  for (const path of [`${gpui}/fast/misc/reentrant_window.rs`]) {
    const code = production(read(path));
    assert.doesNotMatch(code, /\.dispatch_scoped_event\s*\(/, path);
    assert.match(code, /\.dispatch_platform_event\s*\(/, `${path}: platform input reaches the window through dispatch_platform_event`);
  }
  const platform = production(read(`${gpui}/platform.rs`));
  const handler = platform.slice(platform.indexOf("impl PlatformInputHandler {"));
  const methods = rustFns(handler.slice(0, handler.indexOf("\n}\n")));
  for (const name of ["replace_text_in_range", "replace_and_mark_text_in_range", "unmark_text", "paste"]) {
    const method = methods.find((fn) => fn.name === name);
    assert.ok(method, `PlatformInputHandler::${name}`);
    assert.match(method.body, /\brecover_stalled_frames\s*\(/, `input method text through PlatformInputHandler::${name} must reach the frame-stall recovery`);
  }
});

test("a release build never reads ARDIA_GPUI_DEBUG_STALL, so an inherited variable can't freeze a shipped window", () => {
  const stall = "third_party/gpui/gpui_macos/src/window/debug_stall.rs";
  const text = withoutComments(read(stall));
  assert.match(text, /#\[cfg\(debug_assertions\)\]\s*const DEBUG_STALL_ENV\b/, `${stall}: the variable name exists only in debug builds`);
  assert.match(
    text,
    /#\[cfg\(debug_assertions\)\]\s*pub\(super\) fn from_env\(\) -> Self \{[^}]*std::env::var\(DEBUG_STALL_ENV\)/,
    `${stall}: only the debug-build from_env reads the environment`,
  );
  assert.match(
    text,
    /#\[cfg\(not\(debug_assertions\)\)\]\s*pub\(super\) fn from_env\(\) -> Self \{\s*Self::default\(\)\s*\}/,
    `${stall}: a release build starts with the stall off`,
  );
  assert.equal((text.match(/std::env::var/g) ?? []).length, 1, `${stall}: one environment read, under cfg(debug_assertions)`);
  for (const path of rust("third_party/gpui").filter((path) => path !== stall)) {
    assert.doesNotMatch(read(path), /ARDIA_GPUI_DEBUG_STALL/, `${path}: read the debug stall only through debug_stall.rs`);
  }
  for (const [profile, body] of read("Cargo.toml").split(/^\[profile\./m).slice(1).map((part) => [part.split("]")[0], part])) {
    if (profile === "release" || profile === "ci-package") {
      assert.doesNotMatch(body, /debug-assertions\s*=\s*true/, `Cargo.toml [profile.${profile}] keeps debug assertions off`);
    }
  }
});

test("a macOS frame-source restart counts only when a frame source is running, not when a display link failed to subscribe", () => {
  const window = "third_party/gpui/gpui_macos/src/window.rs";
  const text = withoutComments(read(window));
  const recover = text.match(/fn recover_frame_source\(&self\) -> bool \{[\s\S]*?\n    \}\n/)?.[0] ?? "";
  assert.match(recover, /let armed = lock\.frame_source_running\(\) \|\| lock\.commit_request\.is_pending\(\);/, `${window}: recover_frame_source arms on a running source`);
  assert.doesNotMatch(recover, /frame_source_attached/, `${window}: an attached CVDisplayLink whose subscribe failed isn't a restart`);
  const running = text.match(/fn frame_source_running\(&self\) -> bool \{[\s\S]*?\n    \}\n/)?.[0] ?? "";
  assert.match(running, /WindowFrameSource::is_running/, `${window}: a CVDisplayLink runs only once it holds a registration`);
});

test("a Windows draw that renders or presents no frame never reports it as shown, so the window keeps owing that present", () => {
  const window = "third_party/gpui/gpui_windows/src/window.rs";
  const draw = withoutComments(read(window)).match(/fn draw\(&self, scene: &Scene\) -> bool \{[\s\S]*?\n    \}\n/)?.[0] ?? "";
  assert.match(draw, /Some\(None\) => false,/, `${window}: a skipped frame isn't presented`);
  assert.doesNotMatch(draw, /=> true,/, `${window}: no arm of draw reports a present it didn't make`);
  const renderer = "third_party/gpui/gpui_windows/src/directx_renderer.rs";
  assert.match(
    withoutComments(read(renderer)),
    /pub\(crate\) fn draw\([^)]*\) -> Result<bool> \{[^}]*return Ok\(false\);\s*\};\s*Ok\(self\.present_frame\(frame\)\?\.presented\)/,
    `${renderer}: draw reports a skipped or refused frame as not shown`,
  );
  const composition = "third_party/gpui/gpui_windows/src/fast/composition.rs";
  assert.doesNotMatch(withoutComments(read(composition)), /\.map\(\|\(\)\| true\)/, `${composition}: a composed draw passes the base draw's result through`);
});

test("a Wayland frame sent to a lost device isn't shown, and a recovered device waits for no callback of the lost one (#13871)", () => {
  const window = "third_party/gpui/gpui_linux/src/linux/wayland/window.rs";
  const draw = withoutComments(read(window)).match(/fn draw\(&self, scene: &Scene\) -> bool \{[\s\S]*?\n    \}\n/)?.[0] ?? "";
  assert.match(draw, /renderer\.recover\(&raw_window\) \{\s*Ok\(\(\)\) => \{\s*self\.0\.frame_callbacks\.borrow_mut\(\)\.forget\(\);/, `${window}: recovering the device forgets the callbacks its lost frames requested`);
  assert.match(draw, /let drew = present_frame\([\s\S]*?\n        \);\s*if renderer\.device_lost\(\) \{\s*state\.redraw_requested = true;\s*self\.0\.frame_loop\.set\(FrameLoop::RescheduleRequested\);\s*return false;\s*\}/, `${window}: a frame the device lost isn't presented, and its retry doesn't wait for the compositor`);
});

test("macOS attached tests wait for a drawable before asserting a draw, and wait for events instead of a short budget", () => {
  const attached = "third_party/gpui/gpui_platform/tests/attached_macos.rs";
  const files = [attached, ...rust("third_party/gpui/gpui_platform/tests/macos")];
  const poolCheck = "own_window_fades_a_material_and_its_content_as_one_layer";
  for (const path of files) {
    const fns = rustFns(withoutComments(read(path))).filter((fn) => fn.name !== poolCheck);
    assert.doesNotMatch(
      fns.map((fn) => fn.body).join("\n"),
      /assert!\(\s*[a-z_]+\.draw\(/,
      `${path}: assert a draw through drawn(), which waits for its drawable first; a draw that finds the fetch still out is skipped`,
    );
  }
  const text = withoutComments(read(attached));
  const until = text.match(/fn run_main_queue_until\([^)]*\)[^{]*\{[\s\S]*?\n    \}\n/)?.[0] ?? "";
  assert.match(until, /HANG_GUARD/, `${attached}: run_main_queue_until waits for its event behind a hang guard`);
  assert.doesNotMatch(until, /for _ in 0\.\./, `${attached}: run_main_queue_until has no fixed number of turns`);
  const drawn = text.match(/fn drawn\([^)]*\)[^{]*\{[\s\S]*?\n    \}\n/)?.[0] ?? "";
  assert.match(drawn, /wait_for_drawable\(window\)[\s\S]*window\.draw\(scene\)/, `${attached}: drawn() waits for the drawable, then draws`);
});

test("sliding snapshots key PiP badges by tab instead of disabling reuse globally", () => {
  for (const path of rust("crates")) {
    const text = read(path);
    if (!/media_pip|pip_tabs/.test(text)) continue;
    const code = maskLiterals(production(text));
    assert.doesNotMatch(code, /\bany_media_pip_open\s*\(/, path);
    for (const { name, body } of rustFns(code)) {
      if (!/\bmedia_pip_tabs\s*\(/.test(body) || !/\bsnapshot\w*\b/.test(body)) continue;
      assert.doesNotMatch(body, /\b(?:media_pip_tabs\s*\(\s*\)|pip_tabs)\s*\.\s*(?:is_empty|len)\s*\(/, path);
      assert.match(body, /\bSnapshotKey\s*\{[^}]*\bpip_tabs\b/, path + "::" + name);
    }
  }
});

test("a page swipe still waiting on the page's answer survives the fingers lifting", () => {
  const tracker = withoutComments(read("crates/ardia-ui/src/window/swipe_tracker.rs")).split("#[cfg(test)]")[0];
  const release = tracker.slice(tracker.indexOf("if self.state != State::Tracking {"));
  const untracked = release.slice(0, release.indexOf("return Handled::pass();"));
  assert.match(untracked, /State::Releasing/, "an untracked release must keep a page gesture that only waits on the renderer");
  assert.match(untracked, /tracks_once_the_page_answers\(/);
  const feed = withoutComments(read("crates/ardia-app/src/page_swipe/mod.rs"));
  const fed = feed.slice(feed.indexOf("fn feed_swipe("), feed.indexOf("fn page_scroll_from_gpui("));
  assert.match(fed, /tracker\.scroll\([\s\S]*tracker\.settle\(/, "a scroll event must settle a flick whose page already answered");
  const production = files("crates", (path) => path.endsWith(".rs"))
    .map((path) => [path, withoutComments(read(path)).split("#[cfg(test)]")[0]])
    .filter(([, text]) => /\.renderer_(acked|overscrolled)\(/.test(text));
  assert.ok(production.length > 0, "the page renderer's scroll answers must reach the swipe tracker");
  for (const [path, text] of production) {
    for (const call of text.matchAll(/\.renderer_(acked|overscrolled)\(/g)) {
      const start = text.lastIndexOf(" fn ", call.index);
      const end = text.indexOf("\n    }\n", call.index);
      assert.match(text.slice(start, end), /\.settle\(/, `${path}: a renderer answer must settle a released swipe in the same call`);
    }
  }
});

test("Stateright models keep their hot paths optimized under the GPUI test profile", () => {
  const profiles = read("Cargo.toml").split(/^\[/m);
  for (const name of ["ardia-state", "ardia-sync", "ardia-sync-merge"]) {
    const profile = profiles.find((section) => section.startsWith(`profile.test.package.${name}]`));
    assert.match(profile ?? "", /^opt-level\s*=\s*[23]\s*$/m, `${name} would run unoptimized on GPUI shards`);
  }
});

test("Linux and Windows tab PiP can reach a player without a media session", () => {
  for (const host of ["engine/ardiacore-linux/src/ardia/linux/ac_linux_app_host.cc", "scripts/windows/engine/src/ardia/win/tab_calls.cc"]) {
    assert.match(withoutComments(read(host)), /ardia::desktop::DispatchDesktopTabOp\(/, host);
  }
  const desktop = withoutComments(read("engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_calls.cc"));
  const enter = block(desktop, /if \(op == "enterPip"\) \{([\s\S]*?)\n  \}/, "desktop enterPip");
  assert.match(enter, /ArdiaMainFrameHandlesEnterPictureInPicture\(contents\)[\s\S]*?session->EnterPictureInPicture\(\);/);
  assert.match(enter, /else if \(RequestPlayerPictureInPicture\(contents\)\)/);
  const player = block(desktop, /bool RequestPlayerPictureInPicture\([^{]+\{([\s\S]*?)\n\}/, "player PiP");
  assert.doesNotMatch(player, /MediaSession|SessionIsActive|SessionHasVideo/);
  assert.match(player, /ArdiaLinuxPictureInPictureCandidates\(contents\)[\s\S]*?ArdiaLinuxRequestPictureInPicture\(contents,/);
});

test("every engine mute names Ardia as its reason, so Chromium keeps it across reloads and wakes", () => {
  const roots = ["engine/ardiacore/src", "engine/ardiacore-desktop/src", "engine/ardiacore-linux/src", "engine/chromium/src/chrome/browser/ardia", "scripts/windows/engine/src"];
  const sources = roots.flatMap((dir) => files(dir, (path) => /\.(?:cc|mm|h)$/.test(path)));
  assert.ok(sources.length > 100, "cannot read the engine sources");
  const muting = [];
  for (const path of sources) {
    const code = withoutComments(read(path));
    assert.doesNotMatch(code, /(?:->|\.)SetAudioMuted\(/, `${path}: an untagged mute is undone by the next reload; call SetTabAudioMuted with TabMutedReason::kAudioIndicator`);
    for (const call of code.matchAll(/\bSetTabAudioMuted\(([^;]*)\);/g)) {
      assert.match(call[1], /TabMutedReason::kAudioIndicator/, path);
      muting.push(path);
    }
  }
  assert.deepEqual([...new Set(muting)].sort(), [
    "engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_calls.cc",
    "engine/ardiacore-linux/src/ardia/linux/ac_linux_host.cc",
    "engine/ardiacore/src/ardia/core/ardiacore_tab.mm",
    "scripts/windows/engine/src/ardia/win/webui/webui_host_tabs.cc",
  ]);
});

test("every engine mute report reaches the tab's mute mirror, asleep or not, and an explicit mute is always resent", () => {
  const pump = production(read(`${app}/events_pump.rs`));
  const onAudio = block(pump, /fn on_audio\([^{]+\{([\s\S]*?)\n    \}/, "on_audio");
  const noted = onAudio.indexOf("self.note_engine_mute(tab, muted);");
  assert.ok(noted >= 0 && noted < onAudio.indexOf("engine_media_tab("), "a media gate must not drop the engine's mute report");
  const resync = block(pump, /pub\(crate\) fn resync\(&self\) \{([\s\S]*?)\n    \}/, "resync");
  assert.match(resync, /let Ok\(info\) = engine\.tab_info\(engine_tab\)[\s\S]*?self\.note_engine_mute\(engine_tab, \*muted\);/);
  assert.match(production(read(`${app}/coordinator/dispatch.rs`)), /Action::SetMuted \{ tab, \.\. \} => self\.send_mute_again\(tab\),/);
  const mute = block(production(read(`${app}/control_apply.rs`)), /fn mute\(&self, op: &Op, muted: bool\)[^{]+\{([\s\S]*?)\n    \}/, "tab.mute");
  assert.doesNotMatch(mute, /t\.muted != muted\)\s*\{\s*self\.act\(Action::SetMuted/, "repeating a mute must reach the engine");
});

test("copied links are cleaned and written as Markdown in one place (#13285)", () => {
  const byHand = crateRustPaths.filter((path) => /"[^"\n]*\]\(\{/.test(production(read(path))));
  assert.deepEqual(byHand, ["crates/ardia-omnibox/src/copied_link.rs"],
    "build a Markdown link with copied_link::markdown_link or copied_links, which strip trackers and escape the title and the address");
});

test("Copy Link shows its toast before asking the page anything and never waits on the engine (#12225)", () => {
  const quote = production(read(`${app}/quote_link.rs`));
  const toasting = block(quote, /pub\(crate\) fn toast_copied_url_of\([^{]+\{([\s\S]*?)\n    \}/, "toast_copied_url_of");
  const pushed = toasting.indexOf("Action::PushToast");
  assert.ok(pushed >= 0, "the copy toast is pushed by toast_copied_url_of itself");
  assert.ok(pushed < toasting.indexOf("evaluate_page("), "push the Copied toast before asking the page for its selection");
  assert.ok(pushed < toasting.indexOf("self.spawn("), "push the Copied toast before any async work");
  const answered = toasting.slice(toasting.indexOf("self.spawn("));
  assert.doesNotMatch(answered, /copied_url_toast\(/, "a late page answer may only upgrade the shown toast in place");
  assert.match(answered, /offered_in_place\(/, "a late page answer checks the toast, tab and URL are still the copied ones");
  const host = production(read(`${app}/coordinator/ui_host.rs`));
  const pending = block(host, /fn awaits_first_page\(&self, tab: &TabId\) -> bool \{([\s\S]*?)\n    \}/, "awaits_first_page");
  assert.doesNotMatch(pending, /tab_info\(|\.engine\(\)/, "Copy Link must not make a synchronous engine call on the main thread");
  const commands = production(read(`${ui}/window/commands.rs`));
  const copy = block(commands, /fn copy_url\([^{]+\{([\s\S]*?)\n    \}/, "copy_url");
  assert.doesNotMatch(copy, /tab_info\(|evaluate_page\(/, "Copy Link must not wait on the engine or the page before its toast");
});

test("search suggestions are asked for only where typing is waited out and the search engine's rest is kept (#13284)", () => {
  const callers = (call) => crateRustPaths
    .filter((path) => !/(?:^|[/_])tests?(?:\.rs|\/)/.test(path) && call.test(production(read(path))));
  assert.deepEqual(callers(/\.search_suggestions\(/), [`${ui}/omnibox/provider_queries.rs`],
    "ask through query_engine or query_providers, which wait for a pause and drop the request when the text changes");
  assert.deepEqual(callers(/call_service\(\s*"ac_search_suggest"|\bsearch\(\)\s*\.suggest\(/), [`${app}/ntp_extras.rs`],
    "send suggestion requests through fetch_search_suggestions, which spaces them out and backs off after a 429");
  assert.equal(production(read(`${ui}/omnibox/provider_queries.rs`)).match(/from_millis\(REMOTE_DEBOUNCE_MS\)/g)?.length, 2,
    "both senders wait for a pause in typing");
});

test("every close Ardia dispatches says who picked the tab, and an automatic one asks the shared answer first (#13211)", () => {
  const picked = {
    "app_link_tabs.rs": 1,
    "ardia-sync/src/adapters/pinned/open_tabs.rs": 1,
    "auto_clean_up.rs": 1,
    "control_apply.rs": 4,
    "control_decide/new_tab.rs": 1,
    "control_decide/pending_opening.rs": 1,
    "control_ops/offscreen.rs": 1,
    "control_ops/tab_fork.rs": 2,
    "control_ops/windows/private.rs": 1,
    "coordinator/closing.rs": 3,
    "events_pump.rs": 2,
    "extension_window_requests.rs": 1,
    "import_run/session_tabs.rs": 1,
    "ipc.rs": 1,
    "little_downloads.rs": 1,
    "live/mod.rs": 1,
    "live/oauth.rs": 1,
    "menu_bridge/commands.rs": 4,
    "plugins/v3/host/browser.rs": 1,
    "scripting.rs": 1,
    "shared_folders/bindings/rounds.rs": 1,
    "undo_reopen/mod.rs": 2,
    "webkit/tabs.rs": 1,
  };
  const close = /\bAction::(?:CloseTabs|CloseGroup|CloseSyncedTabs|CloseTabsClosedElsewhere|ForgetTabs|CleanUpTabs)\s*\{(?!\s*\.\.)/g;
  const arm = /\{[^{}]*\}\s*(?:=>|\||if\b|=[^=])/y;
  const found = {};
  for (const path of [...rust(app), ...rust(sync)]) {
    if (/(?:^|[/_])(?:tests?|cases|regressions)(?:\.rs|\/)/.test(path)) continue;
    const code = production(read(path));
    for (const match of code.matchAll(close)) {
      arm.lastIndex = match.index + match[0].length - 1;
      if (arm.test(code)) continue;
      const key = path.replace(/^crates\/(?:ardia-app\/src\/)?/, "");
      found[key] = (found[key] ?? 0) + 1;
    }
  }
  assert.deepEqual(found, picked,
    "a close nobody picked goes through BrowserStore::close_unless_in_use or close_group_unless_in_use; add a site here only when a person, page, extension or other device asked for that tab to close");
});

test("every sidebar and bookmarks bar overlay that takes the keyboard gives it back when it closes (#12607)", () => {
  const view = production(read(`${ui}/window/browser_window.rs`));
  const restore = block(
    view,
    /(let sidebar_editor_open =[\s\S]*?self\.overlay_state\.keyboard_overlay_open = keyboard_overlay_open;)/,
    "the keyboard overlay restore in BrowserWindowView::render",
  );
  assert.match(restore, /if self\.overlay_state\.keyboard_overlay_open && !keyboard_overlay_open \{[\s\S]*?refocus_page\(/);
  const takers = ["sidebar", "bookmarks_bar"].flatMap((dir) =>
    files(`${ui}/${dir}`, (path) => path.endsWith(".rs")).filter((path) => /\bfocus_input\(/.test(production(read(path)))),
  );
  assert.ok(takers.some((path) => path.includes("/bookmarks_bar/")), "the bookmarks bar dialog still focuses its name field");
  for (const path of takers) {
    const module = path.slice(ui.length + 1).replace(/(?:\/mod)?\.rs$/, "").split("/");
    const named = module[0] === "bookmarks_bar" ? "crate::bookmarks_bar::holds_keyboard(" : `crate::${module.join("::")}::`;
    assert.ok(
      restore.includes(named),
      `${path} focuses a text field, so name it in keyboard_overlay_open in BrowserWindowView::render, or its close leaves the keyboard on a removed field and every window shortcut stops working`,
    );
  }
  const bar = production(read(`${ui}/bookmarks_bar/mod.rs`));
  const holds = block(bar, /pub fn holds_keyboard\(&self\) -> bool \{([\s\S]*?)\n    \}/, "BarUi::holds_keyboard");
  for (const field of ["dialog", "prompt"]) {
    assert.match(holds, new RegExp(`self\\.${field}\\.is_some\\(\\)`), `BarUi::holds_keyboard covers ${field}`);
  }
});

test("every extension view the browser window hosts takes the keyboard when it opens (#9778, #12474, #9826)", () => {
  const slots = new Set();
  for (const path of files(ui, (path) => path.endsWith(".rs"))) {
    const text = production(read(path));
    for (const slot of matches(text, /const \w*SLOT: &str = "(extension-[a-z-]+)"/g)) slots.add(slot);
    for (const slot of matches(text, /TabId::new\("(extension-[a-z-]+)"\)/g)) slots.add(slot);
  }
  const handoffs = { "extension-popup": "hand_keys_to_extension_popup", "extension-side-panel": "hand_keys_to_side_panel" };
  assert.deepEqual(
    [...slots].sort(),
    Object.keys(handoffs).sort(),
    "a new extension native slot must hand it the keyboard when it opens, or its autofocus field never gets keys on any OS",
  );
  const view = production(read(`${ui}/window/browser_window.rs`));
  const modules = files(`${ui}/window/browser_window`, (path) => path.endsWith(".rs")).map((path) => production(read(path))).join("\n");
  for (const [slot, handoff] of Object.entries(handoffs)) {
    assert.match(view, new RegExp(`self\\.${handoff}\\(`), `BrowserWindowView::render runs ${handoff} for ${slot}`);
    const body = block(modules, new RegExp(`(fn ${handoff}\\([\\s\\S]*?)\\n    \\}\\n\\n    (?:pub|fn)`), handoff);
    assert.match(body, /popup_natives\.focus_handle\(/, `${handoff} focuses the ${slot} native view, so each OS moves native focus into it`);
    assert.match(body, /window\.focus\(&keys, cx\)/, `${handoff} gives the ${slot} view GPUI focus`);
    assert.match(body, /focus_engine_extension_view\(/, `${handoff} asks the engine to focus the ${slot} WebContents`);
    assert.match(body, /refocus_page\(/, `${handoff} hands the keyboard back to the page when a focused ${slot} closes`);
  }
  const focusEngine = block(modules, /(fn focus_engine_extension_view[\s\S]*?\n    \})/, "focus_engine_extension_view");
  assert.match(focusEngine, /ExtensionCommand::FocusExtensionView\(/, "an extension view's WebContents is asked to focus once its native view holds the keyboard");
  const app = production(read("crates/ardia-app/src/extensions/popup_focus.rs"));
  assert.match(app, /TabCommand::Focus\b/, "FocusExtensionView reaches the engine as a tab focus on the extension view's WebContents");
  for (const entries of ["popups", "side_panels"]) {
    assert.match(app, new RegExp(`\\.${entries}\\b`), `FocusExtensionView can focus the WebContents behind ${entries}`);
  }
});

test("the collapsed toolbar rides the hidden strip's peek like the card it replaces (#12742)", () => {
  const view = production(read(`${ui}/window/browser_window.rs`));
  const card = block(view, /(self\.card_pane\.place_card\([\s\S]*?card: [^\n]*)/, "the card pane's CardSpec");
  assert.match(card, /card: tab_strip::peeked_card\(card, strip_cover\),$/);
  const bars = [...view.matchAll(/crate::content::toolbar::toolbar,\s*&chrome,\s*([\s\S]*?),\s*Some\(/g)].map((match) => match[1].trim());
  assert.ok(bars.length > 0, "BrowserWindowView::render draws the collapsed toolbar");
  for (const placed of bars) {
    assert.equal(placed, "tab_strip::peeked_card(card, strip_cover)", "a toolbar drawn over the page at the unpeeked card covers the peeked strip under the traffic lights");
  }
});

test("Linux hands a window move to the window manager only after a held drag past the slop (#12709)", () => {
  const linux = "third_party/gpui/gpui_linux/src";
  const x11 = production(read(`${linux}/linux/x11/window.rs`));
  const wayland = production(read(`${linux}/linux/wayland/window.rs`));
  const x11Start = block(x11, /fn start_window_move\(&self\) \{([\s\S]*?)\n    \}/, "X11Window::start_window_move");
  assert.match(x11Start, /^\s*if crate::fast::x11_window_move::deferred\(&self\.0\) \{\s*return;\s*\}\s*self\.0\.begin_window_move\(\);\s*$/);
  const waylandStart = block(wayland, /fn start_window_move\(&self\) \{([\s\S]*?)\n    \}/, "WaylandWindow::start_window_move");
  assert.match(waylandStart, /if let WindowMoveStart::Now\(press\) = client\.window_move_start\(\) \{\s*self\.0\.begin_window_move\(press\);\s*\}\s*$/);
  assert.equal((x11.match(/MOVERESIZE_MOVE/g) ?? []).length, 2, "only begin_window_move sends _NET_WM_MOVERESIZE_MOVE");
  assert.equal((wayland.match(/\._move\(/g) ?? []).length, 1, "only begin_window_move asks the compositor for a move");
  const x11Client = production(read(`${linux}/linux/x11/client.rs`));
  assert.match(x11Client, /crate::fast::x11_window_move::pressed\(&window, &event\);/);
  assert.match(x11Client, /if crate::fast::x11_window_move::dragged_past_slop\(&window, &event\) \{\s*window\.begin_window_move\(\);\s*\}/);
  const waylandClient = production(read(`${linux}/linux/wayland/client.rs`));
  assert.match(waylandClient, /state\.fast_move_gate\.pressed\(/);
  assert.match(waylandClient, /if button == MouseButton::Left && button_state == wl_pointer::ButtonState::Released\s*\{\s*state\.fast_move_gate\.released\(\);\s*state\.fast_move_press = None;\s*\}\s*if state\.mouse_focused_window\.is_none\(\)/, "a left release disarms the gate even over a native view");
  assert.match(waylandClient, /wl_pointer::Event::Leave \{ \.\. \} => \{\s*drop\(state\);\s*this\.pointer_left\(\);\s*\}/);
  const pointerLeft = block(waylandClient, /fn pointer_left\(&self\) \{([\s\S]*?)\n    \}/, "WaylandClientStatePtr::pointer_left");
  assert.match(pointerLeft, /state\.fast_move_gate\.released\(\);\s*state\.fast_move_press = None;/, "leaving the surface, or losing the seat's pointer, drops a pending move");
  assert.match(read("crates/ardia-ui/src/sidebar/header/press_to_drag.rs"), /super::move_window_after_drag\(window\);/, "PressToDrag starts its move only after its own drag, so it must not be gated a second time in another coordinate space");
  assert.doesNotMatch(read("crates/ardia-ui/src/sidebar/header/press_to_drag.rs"), /move_window_natively/);
  const x11Held = block(x11, /fn start_held_window_move\(&self\) \{([\s\S]*?)\n    \}/, "X11Window::start_held_window_move");
  assert.match(x11Held, /x11_window_move::disarm\(&self\.0\);\s*self\.0\.begin_window_move\(\);/);
  const waylandHeld = block(wayland, /fn start_held_window_move\(&self\) \{([\s\S]*?)\n    \}/, "WaylandWindow::start_held_window_move");
  assert.match(waylandHeld, /self\.0\.begin_window_move\(client\.held_window_move_press\(\)\);/);
  assert.match(waylandClient, /state\.fast_move_press = Some\(serial\);/);
  assert.match(waylandClient, /if let Some\(press\) = start_move \{\s*window\.begin_window_move\(Some\(press\)\);\s*\}/);
  assert.doesNotMatch(waylandClient, /\} else \{\s*state\.fast_move_gate\.released\(\);/, "another button's press must not drop a held left drag's pending move");
});

test("keys a focused page hands to Ardia never wait on or give up for the bridge lock (#12753)", () => {
  const policy = production(read("crates/ardia-app/src/policy.rs"));
  for (const name of ["take_mac_page_key", "take_mac_safe_mode_key", "take_linux_page_shortcut", "run_page_key", "step_linux_page_hold", "linux_page_keys_held"]) {
    const body = block(policy, new RegExp(`(fn ${name}\\([\\s\\S]*?\\n    \\}\\n)`), name);
    assert.doesNotMatch(body, /\bbridge\b/, `${name} reads the bridge, so a reconcile holding it drops the key: use engine_windows and linux_page_holds`);
  }
  const bridge = production(read("crates/ardia-app/src/coordinator/bridge.rs"));
  assert.match(bridge, /pub windows: crate::maps::MirroredBiMap<WindowId, EngineWindowId>,/);
  assert.doesNotMatch(bridge, /linux_page_holds/);
});

const bridgeTryLock = /\bbridge\s*\.\s*try_lock\s*\(/g;
const escapeFactMutation = /(?:\b(\w+)|\))\s*\.\s*(?:popups\s*\.\s*(?:insert|remove|retain|clear|entry)|gpui\s*\.\s*(?:insert|remove|retain|clear|entry)|chrome_recoverable\s*\.\s*(?:insert|remove|retain|clear)|overlay_holds\s*\.\s*(?:hold|windows\s*\.\s*(?:insert|remove|retain|clear)))\s*\(/g;
const enclosingFunction = (code, offset) => {
  const lines = code.split("\n");
  const at = code.slice(0, offset).split("\n").length - 1;
  let start = at;
  while (start > 0 && !/^\s*(?:pub(?:\([^)]*\))?\s+)?fn\s/.test(lines[start])) start -= 1;
  const indent = lines[start].match(/^\s*/)[0];
  let end = at;
  while (end < lines.length - 1 && lines[end] !== `${indent}}`) end += 1;
  return { line: at + 1, name: lines[start].match(/fn\s+(\w+)/)?.[1] ?? "", body: lines.slice(start, end + 1).join("\n") };
};
const bridgeTryLocks = (code) => [...code.matchAll(bridgeTryLock)].map((match) => enclosingFunction(code, match.index + match[0].length - 1));
const unmirroredEscapeFacts = (code) => [...code.matchAll(escapeFactMutation)]
  .filter((match) => !["share", "self", "page"].includes(match[1]))
  .map((match) => enclosingFunction(code, match.index + match[0].length - 1))
  .filter(({ body }) => !body.includes("mirror_escape_facts("))
  .map(({ line }) => line);

test("the busy-bridge scanners see chains split across lines", () => {
  const split = "impl A {\n    fn close(&self) {\n        let entry = self\n            .bridge\n            .lock()\n            .popups\n            .remove(window);\n    }\n\n    fn ask(&self) -> bool {\n        app.bridge\n            .try_lock()\n            .is_some()\n    }\n}\n";
  assert.deepEqual(unmirroredEscapeFacts(split), [7]);
  assert.deepEqual(unmirroredEscapeFacts(split.replace(".remove(window);", ".remove(window);\n        bridge.mirror_escape_facts(window);")), []);
  assert.deepEqual(unmirroredEscapeFacts("fn share(&self) {\n    self.share\n        .popups\n        .remove(&popup);\n}\n"), []);
  assert.deepEqual(bridgeTryLocks(split).map(({ name, line }) => [name, line]), [["ask", 12]]);
});

test("engine callbacks never give up on a busy bridge: no try_lock, and the read indexes stay mirrored (#12773)", () => {
  const app = "crates/ardia-app/src";
  const sources = rust(app).map((path) => [path, production(read(path))]);
  const allowed = new Map([
    [`${app}/policy.rs:escape_closes_little_ardia`, "defers the ask check and the close to the pump while the bridge is busy"],
  ]);
  const policy = production(read(`${app}/policy.rs`));
  const tryLocks = sources.flatMap(([path, code]) => bridgeTryLocks(code).map((found) => ({ ...found, key: `${path}:${found.name}` })));
  assert.deepEqual(tryLocks.filter(({ key }) => !allowed.has(key)).map(({ key, line }) => `${key}:${line}`), [], "bridge.try_lock() drops the person's action whenever a reconcile or another thread holds the bridge: read engine_windows, engine_tabs, engine_profiles or escape_facts instead");
  for (const [key] of allowed) assert.equal(tryLocks.filter((found) => found.key === key).length, 1, `${key} should hold exactly one tracked bridge.try_lock(): drop or update its allowance`);
  const deferring = tryLocks.find(({ key }) => key === `${app}/policy.rs:escape_closes_little_ardia`).body;
  assert.match(deferring, /let Some\(bridge\) = self\.bridge\.try_lock\(\) else \{\s*self\.post\(/, "a busy bridge must defer Little Ardia's Escape to the pump, never drop or block on it");
  assert.match(deferring, /little_ardia_ask_waits\(&bridge, /, "Little Ardia's Escape reads the ask from the guard its probe holds, so nothing between the probe and the read can block it");
  const askWaits = block(policy, /(fn little_ardia_ask_waits\([\s\S]*?\n\}\n)/, "little_ardia_ask_waits");
  for (const body of [deferring.replace(/self\.post\(move \|coordinator\| \{[\s\S]*?\n            \}\);/, ""), askWaits]) {
    assert.doesNotMatch(body, /\.lock\(\)|prompt_waits_on_screen|site_page\(/, "the Escape callback takes no blocking bridge read; only the job it posts to the pump may");
  }
  const callbacks = [
    [policy, "handle_unclaimed_escape"], [policy, "handle_unclaimed_escape_in_window"], [policy, "window_for_new_tabs"], [policy, "windows_for_new_tabs"], [policy, "engine_window_closing"],
    [production(read(`${app}/policy/new_browser.rs`)), "window_hosts_engine_profile"],
  ];
  for (const [code, name] of callbacks) {
    const body = block(code, new RegExp(`(fn ${name}\\([\\s\\S]*?\\n    \\}\\n)`), name);
    assert.doesNotMatch(body, /\bbridge\b/, `${name} reads the bridge, so a busy bridge drops the Escape or misplaces the tab`);
  }
  const pageCommand = block(production(read(`${app}/mac_switcher_keys.rs`)), /(pub\(crate\) fn mac_page_command\([\s\S]*?\n\}\n)/, "mac_page_command");
  assert.doesNotMatch(pageCommand, /\bbridge\b/, "mac_page_command reads the bridge, so a busy bridge drops returnToPinnedUrl from a focused page: read focused_link_frames");
  assert.match(pageCommand, /app\.focused_link_frames\.contains_key\(/);
  const editingText = block(production(read(`${app}/coordinator/ui_host.rs`)), /(fn page_editing_text\([\s\S]*?\n    \}\n)/, "page_editing_text");
  assert.doesNotMatch(editingText, /\bbridge\b|\bengine_tab\(/, "page_editing_text answers a focused page's key, so it must read engine_tabs, never the bridge");
  assert.doesNotMatch(production(read(`${app}/coordinator/bridge.rs`)), /\bfocused_link_frame\b/, "a focused link frame kept in the tab runtime needs the bridge to read: keep it in focused_link_frames");
  const unmirrored = sources.flatMap(([path, code]) => unmirroredEscapeFacts(code).map((line) => `${path}:${line}`));
  assert.deepEqual(unmirrored, [], "a popup, GPUI window, recoverable chrome or overlay hold changed without bridge.mirror_escape_facts, so Escape reads a stale fact");
  const reassigned = sources.filter(([, code]) => /\bbridge\s*\.\s*(?:windows|tabs|profiles|closing_windows|escape_facts|focused_link_frames)\s*=[^=]/.test(code)).map(([path]) => path);
  assert.deepEqual(reassigned, [], "replacing a mirrored bridge map detaches the coordinator's read index from it");
  const bridge = production(read(`${app}/coordinator/bridge.rs`));
  assert.match(bridge, /pub tabs: crate::maps::MirroredBiMap<TabId, EngineTabId>,/);
  assert.match(bridge, /pub closing_windows: crate::maps::SharedMap<EngineWindowId, crate::counted::Token>,/);
});

test("the overflow resync names every TabInfo field and re-reads each engine value Ardia mirrors", () => {
  const types = read("crates/ardia-engine/src/types.rs");
  const struct = block(types, /pub struct TabInfo \{([\s\S]*?)\n\}/, "TabInfo");
  const fields = [...struct.matchAll(/^\s*pub (\w+):/gm)].map((m) => m[1]);
  assert.ok(fields.length > 20, "cannot read the TabInfo fields");
  const pump = production(read(`${app}/events_pump.rs`));
  const resync = block(pump, /pub\(crate\) fn resync\(&self\) \{([\s\S]*?)\n    \}/, "resync");
  const pattern = block(resync, /let TabInfo \{([\s\S]*?)\} = &info;/, "the resync's TabInfo pattern");
  assert.doesNotMatch(pattern, /\.\./, "a rest pattern would let a new engine field skip the resync");
  const named = [...pattern.matchAll(/(\w+)(?::\s*_)?,/g)].map((m) => m[1]);
  assert.deepEqual([...named].sort(), [...fields].sort());
  assert.match(resync, /self\.note_engine_zoom\(\s*engine_tab,\s*\*zoom_factor,\s*crate::engine_zoom::ZoomReport::Resync,?\s*\)/);
  assert.match(resync, /theme_color: engine_tints\s*\.then\(/);
  assert.match(resync, /self\.resync_page_chrome\(&tab, engine_tab, \*has_dev_tools, \*fullscreen\);/);
  assert.match(resync, /self\.resync_icon\(&tab, &info\);/);
  assert.match(production(read(`${app}/events_pump/resync_page.rs`)), /info\.favicon_url\.as_deref\(\)/);
  const desktop = production(read("crates/ardia-engine/src/desktop.rs"));
  assert.match(desktop, /"favicon" => events\.push\(entry\.favicon_changed\(tab, text\("url"\)\)\)/);
  assert.match(desktop, /DevToolsChanged \{ tab, open, \.\. \} => state\.note_dev_tools\(\*tab, \*open\)/);
  const chrome = production(read("crates/ardia-engine/src/desktop/page_chrome.rs"));
  assert.match(chrome, /self\.info\.favicon_url = url\.clone\(\);/);
  assert.match(desktop, /entry\.info\.fullscreen = Some\(fullscreen\);/);
  assert.match(chrome, /entry\.info\.has_dev_tools = open;/);
  assert.match(pump, /EngineEvent::ZoomChanged \{ tab, zoom \} => \{\s*self\.note_engine_zoom\(tab, zoom, crate::engine_zoom::ZoomReport::Event\);/);
  const reconcile = production(read(`${app}/reconcile.rs`));
  assert.match(reconcile, /ardia_state::zoom::to_send\(listed\.zoom, applied\.zoom\)/);
  assert.doesNotMatch(reconcile, /\.zoom\)\.abs\(\) > 1e-6/, "a NaN record must not stop Ardia resending its zoom");
});

test("the pinned tab PiP badge raises its own window without activating the tab", () => {
  const grid = production(read(`${ui}/sidebar/pinned_grid.rs`));
  const badge = block(grid, /"tile-pip"([\s\S]*?)Icon::PictureInPicture/, "pinned PiP action");
  assert.match(badge, /on_mouse_down\(MouseButton::Left,[^;]*?stop_propagation\(\)/);
  assert.match(badge, /on_click\([\s\S]*?stop_propagation\(\);[\s\S]*?HostCommand::EnterPip\(/);
  assert.match(production(read(`${app}/coordinator/host_commands.rs`)), /HostCommand::EnterPip\(tab\) => self\.enter_pip\(tab\)[\s\S]*?engine\.enter_pip\(engine_tab,/);
  assert.match(withoutComments(read("crates/ardia-engine/src/macos/bridge.mm")), /@"enterPip"\]\) \{\s*if \(\[\[ACPiPSource existingForTab:tab\] raisePictureInPicture\]\)/);
  const desktop = withoutComments(read("engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_calls.cc"));
  assert.match(desktop, /if \(already_open\) \{\s*RaisePictureInPicture\(contents, manager\);/);
  assert.match(block(desktop, /void RaisePictureInPicture\([^{]+\{([\s\S]*?)\n\}/, "raise PiP"), /manager->GetWebContents\(\) != contents[\s\S]*?window->Activate\(\);/);
});

test("macOS frames leave the display cycle to AppKit and use guarded subtree layout", () => {
  const dir = "third_party/gpui/gpui_macos/src";
  for (const path of rust(dir)) {
    const code = maskLiterals(production(read(path)));
    assert.doesNotMatch(code, /\bCATransaction\s*(?:::\s*|\)\s*,\s*)flush\b/, path);
    if (path.startsWith(`${dir}/window`)) {
      assert.doesNotMatch(code, /\bCATransaction\s*(?:::\s*|\)\s*,\s*)commit\b/, path);
    }
    if (path !== `${dir}/window/layout_writes.rs`) {
      assert.doesNotMatch(code, /\blayoutSubtreeIfNeeded\b/, path);
    }
  }
});

test("every macOS glass view is built with adaptive appearance off", () => {
  const glass = production(read("third_party/gpui/gpui_macos/src/window/liquid_glass.rs"));
  const constructor = rustFns(glass).find((fn) => fn.name === "new_glass_view");
  assert.ok(constructor, "liquid_glass::new_glass_view builds every NSGlassEffectView");
  assert.match(constructor.body, /\bdisable_adaptive_appearance\s*\(\s*&view\s*\)/);
  assert.match(read("scripts/lint-patterns.sh"), /^gpui_rules='[^'\n]*\bglass-view-outside-constructor\b/m);
});

function rawEngineGlass(code) {
  let rest = code;
  for (const helper of code.matchAll(/\bNewGlassView\s*\([^)]*\)\s*\{/g)) {
    const open = helper.index + helper[0].length - 1;
    const close = closingBrace(code, open);
    rest = rest.slice(0, open) + rest.slice(open, close + 1).replace(/[^\n]/g, " ") + rest.slice(close + 1);
  }
  const checks = /NSClassFromString\(\s*@"NSGlassEffectView"\s*\)\s*[!=]=\s*nil|isKindOfClass:\s*NSClassFromString\(\s*@"NSGlassEffectView"\s*\)/g;
  return rest.replace(checks, "").split("\n").map((line) => line.trim()).filter((line) => /\bNSGlassEffectView\b/.test(line));
}

test("every engine NSGlassEffectView is built by NewGlassView with adaptive appearance off (#12023)", () => {
  const sources = files("engine", (path) => /\.(?:mm|m|h|cc|swift|patch)$/.test(path));
  assert.ok(sources.length > 500, "cannot read the engine sources");
  const offenders = sources.flatMap((path) => rawEngineGlass(withoutComments(read(path))).map((line) => `${path}: ${line}`));
  assert.deepEqual(offenders, [], "build engine glass with NewGlassView in ac_pip_glass_controls_mac.mm so adaptive appearance is off; a re-pinned PiP overlay re-dirties layout 475 times in-pass across 8 switches with it on, 5 with it off");
  const controls = withoutComments(read("engine/chromium/src/chrome/browser/ardia/pip/ac_pip_glass_controls_mac.mm"));
  assert.match(controls, /\bconstexpr NSInteger kAdaptiveAppearanceOff = 1;/);
  assert.match(controls, /\bvoid DisableAdaptiveAppearance\(NSView\* view\) \{\s*SEL setter = NSSelectorFromString\(@"set_adaptiveAppearance:"\);\s*if \(\[view respondsToSelector:setter\]\) \{[^}]*objc_msgSend\)\(\s*view, setter, kAdaptiveAppearanceOff\);/);
  assert.match(controls, /\bNSView\* NewGlassView\(NSRect frame\) \{[^}]*\bDisableAdaptiveAppearance\(view\);\s*return view;\s*\}/);
  assert.deepEqual(rawEngineGlass('NSView* MakeMaterial() {\n  NSView* glass = [[NSClassFromString(@"NSGlassEffectView") alloc]\n      initWithFrame:NSZeroRect];\n}'), ['NSView* glass = [[NSClassFromString(@"NSGlassEffectView") alloc]']);
  assert.deepEqual(rawEngineGlass('Class glass = NSClassFromString(@"NSGlassEffectView");\nid view = [NSGlassEffectView new];'), ['Class glass = NSClassFromString(@"NSGlassEffectView");', "id view = [NSGlassEffectView new];"]);
  assert.deepEqual(rawEngineGlass('NSView* NewGlassView(NSRect frame) {\n  NSView* view = [[NSClassFromString(@"NSGlassEffectView") alloc] initWithFrame:frame];\n  if (frame.size.width) { DisableAdaptiveAppearance(view); }\n  return view;\n}\nBOOL GlassAvailable() { return NSClassFromString(@"NSGlassEffectView") != nil; }\nBOOL IsGlass(NSView* v) { return [v isKindOfClass:NSClassFromString(@"NSGlassEffectView")]; }'), []);
});

test("macOS glass appearance pins wait until AppKit's layout and display passes end", () => {
  const dir = "third_party/gpui/gpui_macos/src";
  const natives = production(read(`${dir}/window/native_views.rs`));
  const apply = rustFns(natives).find((fn) => fn.name === "apply_frame_layout");
  assert.ok(apply, "native_views::apply_frame_layout places glass");
  const deferred = apply.body.search(/if\s+layout_writes::in_layout_or_display_callback\(\)\s*\{\s*super::after_window_callbacks\(/);
  const synced = apply.body.search(/\bglass\.sync\s*\(/);
  assert.ok(deferred >= 0 && synced > deferred, "glass.sync re-pins appearance; it must run after the callback deferral");
  const syncers = rust(dir).filter((path) => /\bglass\.sync\s*\(\s*&layout\.glass\b/.test(maskLiterals(production(read(path)))));
  assert.deepEqual(syncers, [`${dir}/window/native_views.rs`]);
});

test("every crash-note dirty-view category reaches the telemetry allowlist", () => {
  const writes = production(read("third_party/gpui/gpui_macos/src/window/layout_writes.rs"));
  const classify = rustFns(writes).find((fn) => fn.name === "classify_view_class");
  assert.ok(classify, "layout_writes::classify_view_class names dirty views");
  const categories = new Set([
    ...matches(classify.body, /=>\s*"([a-z_]+)"/g),
    ...matches(classify.body, /\{\s*"([a-z_]+)"\s*\}/g),
    ...matches(block(writes, /const PASSIVE_DIRTY_VIEWS: \[&str; \d+\] = \[([^\]]*)\]/, "passive dirty views"), /"([a-z_]+)"/g),
    "none",
  ]);
  assert.ok(categories.has("compositor_superview") && categories.has("swiftui_hosting"), [...categories].join(", "));
  const layout = production(read("crates/ardia-telemetry/src/native_crash/layout.rs"));
  const allowed = new Set(matches(block(layout, /const LAYOUT_DIRTY_VIEWS: \[&str; \d+\] = \[([^\]]*)\]/, "telemetry dirty views"), /"([a-z_]+)"/g));
  const dropped = [...categories].filter((category) => !allowed.has(category));
  assert.deepEqual(dropped, [], "a category GPUI writes but telemetry drops reads as an empty crash_layout_dirty_view");
});

test("desktop frame readers never clone the entire held prompt ledger", () => {
  for (const path of rust(app)) {
    const code = maskLiterals(production(read(path)));
    assert.doesNotMatch(code, /\.\s*held_prompts\s*\(/, path);
    if (!code.includes("prompts")) continue;
    for (const { name, body } of rustFns(code)) {
      if (name === "held_prompts") continue;
      assert.doesNotMatch(body, /\.prompts\s*\.held\(\)\s*\.cloned\(\)\s*\.collect\b/, path);
    }
  }
  const prompts = production(read(app + "/prompts.rs"));
  assert.match(prompts, /fn held\(&self\) -> impl DoubleEndedIterator<Item = &EngineEvent>/);
});

test("macOS key activation queues drawing outside the native callback", () => {
  const window = maskLiterals(production(read("third_party/gpui/gpui_macos/src/window.rs")));
  const key = rustFns(window).find((fn) => fn.name === "window_did_change_key_status").body;
  assert.doesNotMatch(key, /\bpresent_commit_frame\s*\(/);
  assert.match(key, /\bqueue_display_frame\s*\(/);
});

test("macOS display notifications cannot interrupt a pending Metal frame", () => {
  const window = maskLiterals(production(read("third_party/gpui/gpui_macos/src/window.rs")));
  const before = rustFns(window).find((fn) => fn.name === "commit_display_before_waiting").body;
  assert.match(before, /frames\.is_attached\(\)\s*&& frames\.has_follow_up\(\)\s*&& !lock\.native_window\(\)\.inLiveResize\(\)[\s\S]*?yield_to_link\(now, interval\)[\s\S]*?before_waiting\(closed, now\)/);
  const commit = rustFns(window).find((fn) => fn.name === "present_commit_frame").body;
  assert.doesNotMatch(commit, /has_follow_up/, "a missed link deadline must reach the direct presenter");
});

test("drag pointer input and drag cancels wake a frame the platform still owes", () => {
  const dispatch = rustFns(production(read("third_party/gpui/gpui/src/window.rs"))).find((fn) => fn.name === "dispatch_mouse_event").body;
  assert.match(dispatch, /let drag_frame_owed = cx\.active_drag\.is_some\(\)\s*&& \(event\.is::<MouseMoveEvent>\(\) \|\| event\.is::<MouseUpEvent>\(\)\)\s*&& self\.invalidator\.is_dirty\(\);/);
  assert.match(dispatch, /if drag_frame_owed \{\s*self\.invalidator\.wake_platform\(\);\s*\}/);
  const stop = rustFns(production(read("third_party/gpui/gpui/src/app.rs"))).find((fn) => fn.name === "stop_active_drag").body;
  assert.match(stop, /let frame_owed = window\.invalidator\.is_dirty\(\);\s*window\.request_redraw\(\);\s*if frame_owed \{\s*window\.invalidator\.wake_platform\(\);\s*\}/);
});

test("macOS link frames already bound to chrome surfaces keep their display driver", () => {
  const window = maskLiterals(production(read("third_party/gpui/gpui_macos/src/window.rs")));
  const draw = rustFns(window).find((fn) => fn.name === "draw_scene").body;
  assert.match(draw, /set_chrome_transaction\(chrome_transaction\)[\s\S]*?let presents_material_changes = [^;]*&& !\(link_callback && this\.renderer\.uses_chrome_surfaces\(\)\);/);
});

test("a tab switch wakes its page while earlier chrome frames wait for the GPU", () => {
  const views = rustFns(maskLiterals(production(read("third_party/gpui/gpui_macos/src/window/native_views.rs"))));
  const wake = views.find((fn) => fn.name === "wake_behind")?.body;
  assert.ok(wake, "wake_behind");
  assert.doesNotMatch(wake, /deferred_presents\s*\.\s*(?:is_empty|len|holds_layouts?)\s*\(/, "standard-refresh chrome frames are nearly always pending, so gating the wake on them refuses most tab switch wakes");
  assert.match(wake, /target\.warming = true;[\s\S]*?deferred_presents\s*\.revise_layouts\(\|layout\| layout\.forget_placement\(id\)\)/, "layouts planned before the wake must not hide, show or move the woken page when they present");
  const forget = views.find((fn) => fn.name === "forget_placement")?.body;
  assert.match(forget ?? "", /placements\.retain\(\|\(placed, _, _\)\| \*placed != id\)/, "every queued placement of the woken page goes, so the wake's alpha 0 and warming state stand");
});

test("visible IOSurface frames keep their cadence budget without a drawable ID", () => {
  const profile = maskLiterals(production(read("crates/ardia-ui/src/profiled.rs")));
  const watch = rustFns(profile).find((fn) => fn.name === "watch_window_with").body;
  assert.match(watch, /let refresh = if window\.is_visible\(\) \{\s*frame_budget\(window\.refresh_interval\(cx\), event\.minimum_interval\)/);
  assert.doesNotMatch(watch, /drawable\.is_(?:some|none)\(\)/);
});

test("macOS chrome moves only with its rendered scene and ready drawable", () => {
  const body = (path, name) => {
    const fn = rustFns(maskLiterals(production(read(path)))).find((item) => item.name === name);
    assert.ok(fn, name);
    return fn.body;
  };
  const mac = "third_party/gpui/gpui_macos/src/window";
  for (const path of rust(ui)) {
    assert.doesNotMatch(maskLiterals(production(read(path))), /\.reveal_native_view_immediately\s*\(/, path + " must reveal pages with their scene");
  }
  const sync = body(`${ui}/window/browser_window.rs`, "sync_platform");
  assert.doesNotMatch(sync, /\b(?:set_traffic_light_\w+|place_lights)\s*\(/, "render cannot move AppKit buttons ahead of the scene");
  assert.match(sync, /place_frame_lights\(origin, alpha, window\)/);
  const draw = body(`${mac}.rs`, "draw_scene");
  assert.match(draw, /set_traffic_light\([\s\S]*?scene\.traffic_lights[\s\S]*?let material_changes/);
  assert.match(body(`${ui}/window/motion.rs`, "begin_chrome_motion"), /window\.begin_material_motion\(\);\s*window\.hold_interactive_motion\(\)/);
  for (const path of ["window/sidebar_peek", "window/browser_window", "sidebar/tab_strip/peek"]) {
    assert.match(maskLiterals(production(read(`${ui}/${path}.rs`))), /\bbegin_chrome_motion\(/, path);
  }
  assert.match(body(`${mac}/native_views.rs`, "changes_composited_groups"), /!self\.reuse_surfaces && \(!state\.composited_groups\.is_idle\(\) \|\| self\.has_groups\)/);
  assert.match(body(`${mac}/native_views.rs`, "changes_shown_materials"), /self\.changes_composited_groups\(state\)/);
  assert.match(draw, /let link_callback = this\.in_frame_callback\s*&& metal_frames\s*\.as_ref\(\)\s*\.is_some_and\(\|frames\| frames\.is_attached\(\)\)/);
  assert.match(draw, /let chrome_transaction = material_changes\s*&& presentation == first_frame::Presentation::Normal\s*&& \(!link_callback \|\| this\.deferred_present_delivery\.is_some\(\)\)\s*&& \(scene\.traffic_lights\.is_some\(\)\s*\|\| native_view_layout\.changes_composited_groups\(&this\)\s*\|\| \(link_callback && !supports_gesture_present\)\);\s*this\.renderer\.set_chrome_transaction\(chrome_transaction\)[\s\S]*?frame_drawable::next_drawable/, "group placement and withdrawal must bind fresh pixels even without traffic lights");
  assert.match(draw, /if onset && !chrome_transaction \{\s*composited_groups::Prepared::none\(\)\s*\} else \{\s*self\.prepare_composited/);
  assert.match(draw, /if draws_into_link_drawable\s*&& !this\.renderer\.uses_chrome_surfaces\(\)\s*&& composited_groups::moves_groups/);
  assert.match(draw, /let present = \|\| self\.present_and_place\([\s\S]*?if uses_chrome_surfaces \{\s*liquid_glass::with_disabled_actions\(present\)/);
  assert.doesNotMatch(draw, /native_views::apply_layout/, "a parked or skipped drawable cannot advance the native panel");
  assert.match(draw, /if this\.keeps_drawables_parked\(\) \{\s*this\.unpresented_frames = 0;\s*self\.place_native_views_unseen\(this, scene\);\s*return false;\s*\}/, "an unseen parked window (ARDIA_BACKGROUND=1, occluded) still sizes its pages: they otherwise stay 0x0 forever (#12123)");
  const unseen = body(`${mac}.rs`, "place_native_views_unseen");
  assert.match(unseen, /let places_every_view = this\.deferred_presents\.holds_layouts\(\);\s*let native_view_layout = native_views::plan_layout\(&this, scene, places_every_view, &\[\]\);\s*let native_view_layout = this\.deferred_presents\.supersede_all\(native_view_layout\);[\s\S]*?native_views::scene_drawn\(&mut this, scene\);\s*drop\(this\);\s*native_views::apply_layout\(&self\.0, native_view_layout\);/, "a parked window places every page with the layouts its frames left behind");
  assert.doesNotMatch(unseen, /traffic_light/, "window buttons still move only with a presented frame");
  const present = body(`${mac}.rs`, "present_and_place");
  assert.match(present, /if this\.renderer\.presents_with_transaction\(\) \|\| this\.renderer\.uses_chrome_surfaces\(\) \{\s*let interval = this\.cached_refresh_interval\(\);\s*this\.renderer\.set_display_refresh_interval\(interval\)/, "bound chrome must follow the display even after an explicit transaction ends");
  assert.match(present, /if drew \{[\s\S]*?take_deferred_present\(\)[\s\S]*?push\(present, native_view_layout\)[\s\S]*?return true;[\s\S]*?native_views::apply_layout/);
  assert.match(present, /FrameDrawable::Unavailable => \{[^}]*drawable_acquisition\.is_pending\(\)[^}]*retry_after_acquisition\(pending, failures\)/);
  assert.match(body(`${mac}/commit_request.rs`, "retry_after_acquisition"), /if pending && failures < super::PRESENT_RETRIES \{\s*self\.require_next_frame\(\)/);
  const delivery = (name) => body(`${mac}/deferred_presents.rs`, name);
  assert.match(delivery("present_ready_frame"), /schedule_ready\(&window_state\)/);
  assert.doesNotMatch(delivery("present_ready_frame"), /\bpresent_ready\(/, "GPU notifications cannot present midway through a run-loop turn");
  assert.match(delivery("schedule_ready"), /if delivery\.observing_commit[\s\S]*?schedule_before_ca_commit\(window_state, present_before_waiting\)/);
  assert.match(body(`${mac}.rs`, "schedule_before_ca_commit"), /kCFRunLoopBeforeWaiting,\s*0,\s*BEFORE_CA_COMMIT_ORDER/);
  assert.match(delivery("present_ready"), /needs_replacement\(\)\s*&& !lock\.closed\.load\(std::sync::atomic::Ordering::Acquire\)\s*&& lock\.commit_request\.request\(\)\s*\{\s*drop\(lock\);\s*super::schedule_commit_display\(window_state\)/, "a layout a frame left behind asks for its replacement draw even while parked, which places it unseen (#12123)");
  const nothingReady = delivery("present_ready").match(/take_ready\(\) else \{([\s\S]*?)return;\s*\};/);
  assert.ok(nothingReady, "present_ready handles a run-loop turn with no ready frame");
  assert.doesNotMatch(nothingReady[1], /keeps_drawables_parked/, "parking must not strand a layout waiting for its replacement draw");
  assert.match(delivery("present_ready"), /take_ready\(\)[\s\S]*?set_presents_with_transaction\(true\)[\s\S]*?with_disabled_actions\(\|\| \{\s*present\.present\(\);\s*native_views::apply_layout\(window_state, layout\)/);
  const metal = "third_party/gpui/gpui_apple/src/metal_renderer.rs";
  assert.match(body(metal, "transaction_enabled"), /self\.presents_with_transaction \|\| self\.chrome_transaction/);
  assert.match(body(metal, "sync_transaction_mode"), /self\.transaction_enabled\(\)[\s\S]*?setPresentsWithTransaction\(transaction\)/);
  assert.match(body(metal, "draw"), /let transactional = self\.transaction_enabled\(\)[\s\S]*?if transactional \{\s*let frame = if chrome \{\s*TransactionFrame::Chrome\(images\)[\s\S]*?self\.present_in_transaction\(&command_buffer, frame,/);
  const submit = body(metal, "present_in_transaction");
  assert.match(submit, /buffer\.as_ref\(\) \}\.status\(\);[\s\S]*?handoff\.mark_ready\(status\)/);
  assert.match(body(metal, "mark_ready"), /MTLCommandBufferStatus::Error[\s\S]*?HandoffState::Failed/);
  assert.match(body(metal, "is_stale"), /self\.handoff\.failed\(\)/, "failed GPU writes must discard the image and carry its layout");
  assert.doesNotMatch(submit, /\b(?:waitUntilCompleted|waitUntilScheduled|presentDrawable)\b/, "never block the main thread on a stalled GPU");
  assert.match(body(metal, "transaction_enabled"), /\|\| self\.chrome_surfaces\.is_bound\(\)/);
  assert.match(body(metal, "uses_chrome_surfaces"), /\(self\.chrome_transaction \|\| self\.chrome_surfaces\.is_bound\(\)\)\s*&& self\.deferred_present_ready\.is_some\(\)/);
  assert.match(submit, /let chrome = matches!\(frame, TransactionFrame::Chrome\(_\)\);[\s\S]*?if chrome \{\s*command_buffer\.addCompletedHandler\([\s\S]*?else \{\s*command_buffer\.addScheduledHandler\([\s\S]*?command_buffer\.commit\(\);[\s\S]*?if !defer_chrome && handoff\.wait_for_ready\(wait\) \{\s*set_layer_opacity\([^;]*;\s*self\.chrome_surfaces\.present_frame\(frame\);/);
  assert.match(submit, /transaction_schedule_wait\(\s*self\.deferred_present_ready\.is_some\(\),\s*chrome,\s*self\.display_refresh_interval,?\s*\);\s*let defer_chrome = chrome && wait\.is_zero\(\);\s*let handoff = Arc::new\(TransactionHandoff::new\(defer_chrome\)\)/, "use the same frame kind for readiness and the main-thread wait budget");
  assert.match(body(metal, "wait_for_ready"), /while !timeout\.is_zero\(\) && \*state == HandoffState::Waiting/, "a zero budget must hand off without entering a condition wait");
  assert.match(body(metal, "transaction_schedule_wait"), /transaction_wait::budget\(deferred, chrome, refresh_interval, wait_override\)/);
  assert.match(body("third_party/gpui/gpui_apple/src/metal_renderer/transaction_wait.rs", "budget"), /else if chrome \{\s*Duration::ZERO\s*\} else if !is_standard_refresh_interval/, "all deferred chrome must defer GPU completion without the queue scheduling wait");
  assert.match(submit, /DeferredPresent \{\s*chrome_surfaces: self\.chrome_surfaces\.clone\(\),\s*frame,/);
  assert.match(body(metal, "present"), /self\.chrome_surfaces\.present_frame\(self\.frame\)/);
  assert.match(body(metal, "allocate"), /IOSurfaceRef::new\([\s\S]*?newTextureWithDescriptor_iosurface_plane\(/);
  assert.match(body(metal, "target"), /frame\.spares[\s\S]*?!surface\.is_in_use\(\)[\s\S]*?swap_remove/);
  assert.match(body(metal, "draw"), /if chrome \{\s*texture = self\s*\.chrome_surfaces\s*\.target\([\s\S]*?target\.texture = self\.chrome_surfaces\.target\([\s\S]*?render_frame_inner\(/, "base and overlay must render directly into independent textures");
  const frame = body(metal, "present_frame");
  assert.doesNotMatch(frame, /restore_queues/, "steady frames must not re-expose a pre-motion drawable");
  const surfaces = frame.split("TransactionFrame::Chrome(images) => images,")[1];
  assert.match(surfaces, /image\.texture\.iosurface\(\)[\s\S]*?layer\.setContents\(Some\([\s\S]*?current\.push\(frame\)/);
  assert.doesNotMatch(surfaces, /\.(?:present|presentDrawable)\(/, "chrome must bypass the image queue during native motion");
  for (const name of ["ChromeImage", "ChromeSurface"]) {
    const fields = block(production(read(metal)), new RegExp("\\bstruct " + name + " \\{([^}]+)\\}"), name);
    assert.doesNotMatch(fields, /Drawable/, "the displayed surface must not pin a pooled drawable");
  }
  assert.doesNotMatch(body(metal, "draw"), /restore_queues|setContents/, "direct submits must never expose the previous queue");
  assert.doesNotMatch(body(metal, "set_purgeable_volatile"), /restore_queues/, "idle parking must retain the visible IOSurface");
  assert.match(body(metal, "set_drawable_size"), /if clear_layers \{\s*self\.chrome_surfaces\.restore_queues\(\);\s*\}\s*self\.set_purgeable_volatile\(\)/);
  assert.match(body(metal, "observable_drawable"), /TransactionFrame::Chrome\(_\) => None/);
  assert.match(production(read(metal)), /\(!self\.uses_chrome_surfaces\(\)\)\.then_some\(drawable\)/);
  assert.match(body(metal, "draw"), /self\.observe_display_time\(&drawable\)/);
  assert.match(body(metal, "observe_display_time"), /self\.observable_drawable\(drawable\)[\s\S]*?submitted\.set\(observed\.map\([\s\S]*?if let Some\(drawable\) = observed \{\s*unsafe \{ drawable\.addPresentedHandler/);
  assert.match(present, /this\.renderer\.observable_drawable\(drawable\)[\s\S]*?frames\.watch_gesture_display\(drawable\)[\s\S]*?log\.watch\(drawable,/);
  assert.match(delivery("present_ready"), /let Some\(drawable\) = present\.observable_drawable\(\)\s*\{\s*log\.watch_input\(drawable,/);
  const link = production(read("third_party/gpui/gpui_macos/src/display_link.rs"));
  assert.match(link, /fn begin_gesture_frame\(&self\)/);
  assert.deepEqual(rustFns(link).filter((fn) => /\.watch_display\(/.test(fn.body)).map((fn) => fn.name), ["watch_gesture_display"]);
  assert.match(rustFns(link).find((fn) => fn.name === "record_deferred_gesture_present").body, /\.presented_after_handoff\(frame\.started, committed\)/, "a frame handed off to the GPU keeps the refresh slot it started in (#12548)");
  assert.match(rustFns(link).find((fn) => fn.name === "end_gesture_frame").body, /\} else if deferred \{\s*gesture\s*\.presenter\s*\.borrow_mut\(\)\s*\.claimed\(gesture\.frame_started\.get\(\)\);/, "a frame still with the GPU holds its refresh slot, so no second frame draws in the same refresh");
  const presenterFns = rustFns(production(read("third_party/gpui/gpui_macos/src/display_link/gesture_mode.rs")));
  assert.match(presenterFns.find((fn) => fn.name === "claimed").body, /self\.last_present\.map_or\(started, \|last\| last\.max\(started\)\)/, "a late handoff never rewinds a newer frame's slot");
  assert.match(presenterFns.find((fn) => fn.name === "presented_after_handoff").body, /self\.claimed\(started\.min\(delivered\)\);/);
  for (const path of [metal, ...rust("third_party/gpui/gpui_macos/src")]) {
    assert.doesNotMatch(maskLiterals(production(read(path))), /\bsetDisplaySyncEnabled\b/, path);
  }
});

test("consecutive macOS chrome frames leave the drawable pool available", () => {
  const source = read("third_party/gpui/gpui_platform/tests/attached_macos.rs");
  const fade = rustFns(source).find((fn) => fn.name === "own_window_fades_a_material_and_its_content_as_one_layer").body;
  const timed = fade.slice(fade.indexOf("let fade_frames"));
  assert.equal(matches(timed, /(window\.draw)\(/g).length, 1);
  assert.doesNotMatch(timed, /wait_for_last_frame|CATransaction|run_main_queue_until/);
  assert.match(timed, /fade_frames\(false\)[\s\S]*?fade_frames\(true\)[\s\S]*?composited\("frames"\) - before, 18[\s\S]*?"unavailable_drawables"\], 0/);
  const pressure = rustFns(read("third_party/gpui/gpui_apple/src/metal_renderer.rs")).find((fn) => fn.name === "consecutive_chrome_frames_share_the_last_available_drawable").body;
  assert.match(pressure, /1\.\.layer\.maximumDrawableCount\(\)[\s\S]*?layer\.nextDrawable\(\)[\s\S]*?for _ in 0\.\.6[\s\S]*?renderer\.draw\(/);
});

test("dialogs, empty states and page rows draw through their shared primitives", () => {
  const source = (path) => maskLiterals(production(read(`${ui}/${path}.rs`)));
  const requireCalls = (path, name, ...calls) => {
    const fn = rustFns(source(path)).find((item) => item.name === name);
    assert.ok(fn, `${path} ${name}`);
    for (const call of calls) assert.ok(fn.body.includes(call), `${path} ${name} must use ${call}`);
  };
  requireCalls("pages/history", "clear_dialog", "Dialog::sheet(", "PushButton::new");
  requireCalls("profiles/layer", "sheet_frame", "Dialog::sheet(");
  requireCalls("bookmarks_bar/dialog", "render_prompt", "Dialog::sheet(", "PushButton::new");
  requireCalls("bookmarks_bar/dialog", "render", "Dialog::sheet(", "dialog_actions(");
  for (const path of ["report/sheet", "shell_widgets"]) {
    assert.match(source(path), /Dialog::sheet\(/, `${path} draws its modal with Dialog::sheet`);
  }
  for (const path of ["pages/history", "report/sheet", "profiles/layer", "bookmarks_bar/dialog", "shell_widgets"]) {
    assert.doesNotMatch(source(path), /Dialog::layer\(/, `${path} builds its own scrim instead of using Dialog`);
  }
  requireCalls("pages/downloads", "download_card", "ListRow::new", "group_frame(");
  requireCalls("settings/mod", "results", "list::empty_state(");
  requireCalls("settings/panes", "shortcut_list", "list::empty_state(");
  requireCalls("settings/subpages", "passwords_page", "list::empty_state(");
  requireCalls("settings/automations/calendar", "blocks", "list::empty_state_with(");
  for (const path of [...rust(`${ui}/pages`), ...rust(`${ui}/report`)]) {
    assert.doesNotMatch(maskLiterals(production(read(path))), /\bp\.group_(?:box|stroke)\b/, `${path} paints a page card with the sidebar tab-group colors; use group_fill and group_border`);
  }
});

test("Settings uses shared Design System controls and themed values", () => {
  const source = (path) => maskLiterals(production(read(`${ui}/${path}.rs`)));
  const requireCalls = (path, name, ...calls) => {
    const fn = rustFns(source(path)).find((item) => item.name === name);
    assert.ok(fn, name);
    for (const call of calls) assert.ok(fn.body.includes(call), `${path} ${name} must use ${call}`);
  };
  requireCalls("settings/mod", "pane_list", "ListRow::new");
  requireCalls("primitives/controls/forms/fields", "search_field_box", "search_box(");
  requireCalls("settings/search_field", "search_field", "search_field_box(", "KeyCap::hint(");
  requireCalls("settings/panes", "row_shell", "FormRow::new", "row_description(");
  requireCalls("settings/panes/shortcut_fields", "shortcut_row", "FormRow::new");
  requireCalls("settings/panes", "section_header", "list::group_header(");
  for (const file of ["subpages", "sync_sheets"]) requireCalls(`settings/${file}`, "header", "list::group_header(");
  requireCalls("settings/memo", "group_piece", "list::group_frame(");
  requireCalls("settings/panes", "inline_row", "PushButton::new");
  requireCalls("settings/panes", "checklist", "Select::new", ".multiple(");
  requireCalls("settings/automations/parts", "render", "Row::new");
  requireCalls("pages/components/surfaces", "settings", "list::group_header(", "Row::new", "PushButton::new", "KeyCap::new");
  for (const path of rust(`${ui}/settings`)) {
    const code = maskLiterals(production(read(path)));
    assert.doesNotMatch(code, /\b0x[\da-f_]{6,8}\b|\b(?:rgb|rgba|hsla)\(\s*[\d.]/i, path);
    assert.doesNotMatch(code, /\.(?:rounded(?:_\w+)?|text_size|line_height)\(\s*px\(\s*\d|\.square\([^,()]+,\s*\d/, path);
  }
});

function rawSettingsMenu(path, text) {
  let code = maskLiterals(production(text));
  if (path === `${ui}/settings/fitted_menu.rs`) {
    const show = rustFns(code).find((fn) => fn.name === "show")?.body ?? "";
    const guarded = /host\.native_menus\(\)\s*&&\s*let Some\(reply\) = host\.show_menu\(/;
    if (show.includes("popup.update(")) code = code.replace(show, show.replace(guarded, ""));
  }
  if (path === `${ui}/settings/sync_sheets.rs`) {
    const sync = rustFns(code).find((fn) => fn.name === "show_menu")?.body ?? "";
    code = code.replace(sync, sync.replace(/view\.host\.show_menu\(items\)/, ""));
  }
  return /\.\s*show_menu\s*\(/.test(code);
}

test("Settings and theme editors route native menus through the fitted fallback", () => {
  const editors = ["theme_editor", "ntp/personalize", "onboarding/mod"].map((name) => `${ui}/${name}.rs`);
  const paths = [...rust(`${ui}/settings`), ...rust(`${ui}/theme_editor`), ...editors];
  const raw = "fn open() { view.host\n    .show_menu(items); }";
  assert.ok(rawSettingsMenu(`${ui}/settings/fitted_menu.rs`, raw));
  assert.ok(rawSettingsMenu(`${ui}/settings/sync_sheets.rs`, raw));
  assert.deepEqual(paths.filter((path) => rawSettingsMenu(path, read(path))), [],
    "Use Popup::show so hosts without native menus still get a choice");
});

const settingsTargets = () => {
  const rows = read(`${ui}/settings/rows.rs`);
  const navigation = read(`${ui}/settings/navigation.rs`);
  const detail = read(`${ui}/settings/destination.rs`);
  return new Set([
    ...matches(block(rows, /(?:const fn meta|pub const fn title)[\s\S]*?match self \{([\s\S]*?)\n        \}/, "GPUI pane titles"), /=>\s*\(?\s*"([^"]+)"/g),
    ...matches(block(rows, /const SECTION_ALIASES[^=]+=[^\[]*\[([\s\S]*?)\];/, "GPUI pane aliases"), /\("([^"]+)", Pane::/g),
    ...matches(block(navigation, /pub fn key\(self\)[^{]+\{\s*match self \{([\s\S]*?)\n        \}/, "Settings subpages"), /=> "([a-zA-Z]+)"/g),
    ...matches(block(detail, /pub fn from_section[\s\S]*?match lower\.as_str\(\) \{([\s\S]*?)\n            _ =>/, "GPUI Settings destinations"), /"([a-z]+)"(?=[ |])/g),
  ].map((name) => name.toLowerCase()));
};

const explicitRoutes = (source) => matches(source, /(?:["'`])ardia:\/\/([a-z][a-z\d-]*(?:\/[a-z][a-z\d-]*)?)(?=[/?#"'\x60\\])/gi);
const isDestination = (route, native, sections) => {
  const [host, section] = route.toLowerCase().split("/");
  return native.has(host) && (host !== "settings" || !section || sections.has(section));
};

test("Design System lint blocks new violations even when an old one disappears", (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "ardia-design-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_")));
  const git = (...args) => execFileSync("git", args, { cwd, env, encoding: "utf8" }).trim();
  git("init", "--quiet");
  mkdirSync(join(cwd, ui), { recursive: true });
  const file = ui + "/panel.rs";
  writeFileSync(join(cwd, file), "old\nstable\nother\nremoved\n");
  git("add", "--", file);
  const base = git("write-tree");
  writeFileSync(join(cwd, file), "old\nstable\nother\nnew\n");
  writeFileSync(join(cwd, ui, "new.rs"), "new\n");
  const changes = design.changedLines(cwd, base, env);
  const match = (line, ruleId, path = file) => design.regression({
    ruleId, file: path, range: { start: { line }, end: { line } },
  }, changes);
  for (const rule of ["no-raw-color-literal", "no-raw-rounded-literal", "no-raw-typography", "no-raw-text-size", "no-restyle-primitive", "no-local-control", "no-restyle-shell", "restyled-primitive", "hand-text-style", "hand-text-pair", "hand-built-card-or-pill"]) {
    assert.equal(match(0, rule), false, rule);
    assert.equal(match(3, rule), true, rule);
    assert.equal(match(0, rule, ui + "/new.rs"), true, rule);
  }
  assert.equal(match(3, "unrelated-warning"), false);
});

test("all production desktop surfaces require before and after proof at the Land gate", () => {
  for (const file of [...rust(ui), ...rust("crates/ardia-theme/src")]) {
    const facts = land.visualFacts({ bodyHTML: "<p>Verified manually</p>", files: { nodes: [{ path: file }], totalCount: 1 } });
    assert.equal(facts.state, "none", file);
  }
});

const controlFunctions = (source) => matches(maskLiterals(production(source)),
  /^pub(?:\(crate\))?\s+fn\s+(\w+)\b[^{}]*?\)\s*->\s*(?:impl\s+)?(?:\w+::)*(?:Div|AnyElement|IntoElement|PagePanel|Stateful<[^>]*Div>|ProgressTrack|Badge)(?=\s*[{+])/gm);

test("shared control functions require a rendered gallery example", () => {
  const code = (dir) => rust(ui + "/" + dir).map((path) => read(path)).join("\n");
  const gallery = maskLiterals(production(code("pages/components")));
  const names = new Set(controlFunctions(code("primitives/controls")));
  assert.ok(names.has("primary_button") && names.has("progress_bar") && names.has("radio"));
  const via = new Map([
    ["circle_button", "back_button("], ["secondary_button_face", "secondary_button("],
    ["color_swatch", "profile_swatch("], ["mark", "Checkbox::new("],
    ["search_box", "search_field_box("],
    ["pill_surface", "pill_face("],
    ["multiline_field_box", "multiline_text_field("], ["keyboard_only", "Segmented::new("],
    ["keycap", "KeyCap::new("], ["badge", "Badge::new("],
    ["surface", "popover_panel("],
    ["popover", "pointed_popover("],
  ]);
  for (const [name, parent] of via) {
    assert.ok(names.has(name), "remove stale gallery mapping for " + name);
    assert.ok(gallery.includes(parent), "missing " + name + " example via " + parent);
  }
  for (const name of names) {
    if (!via.has(name)) assert.match(gallery, new RegExp("\\b" + name + "\\s*\\("), "missing Design System example for " + name);
  }
  assert.equal(matches(gallery, /\b(progress_bar)\s*\(/g).length, 1, "show one horizontal progress example");
});

test("the Dev gallery references each shared control variant and color role", () => {
  const gallery = rust(`${ui}/pages/components`).map((path) => maskLiterals(production(read(path)))).join("\n");
  const primitives = rust(`${ui}/primitives`).map((path) => maskLiterals(production(read(path)))).join("\n");
  const exported = new Set(matches(primitives, /pub(?:\(crate\))? struct (\w+)/g));
  const renderers = matches(primitives, /impl(?:<[^{}]*?>)?\s+(?:gpui::)?RenderOnce\s+for\s+(\w+)/g).filter((name) => exported.has(name));
  assert.ok(renderers.includes("PushButton") && renderers.includes("Segmented"));
  const examples = new Map([
    ["Dialog", ["panel_surface", "dialog_title", "dialog_actions"]],
    ["ProgressTrack", ["progress_bar"]],
    ["SectionLabel", ["section_label"]],
  ]);
  for (const name of renderers) {
    if (name === "SheetFocus") continue;
    if (examples.has(name)) {
      for (const part of examples.get(name)) assert.ok(gallery.includes(`${part}(`), `missing ${name} example using ${part}`);
    } else {
      assert.match(gallery, new RegExp(`\\b${name}(?:::|\\s*\\{)`), `missing ${name} example`);
    }
  }
  for (const part of [
    "selected_pill::pill_face", "hover_card::action_face", "controls::site_controls_panel",
    "flow_buttons::back_button", "flow_buttons::primary_button", "flow_buttons::secondary_button",
    "parts::option_radio", "parts::option_check", "parts::check_tile", "parts::select_tile", "parts::option_row",
    "Divider::horizontal", "Divider::vertical", "progress_ring", "progress_bar", "text_field_box",
    "multiline_text_field", "radio", "tooltip_above_plate_raw", "toast_card", "toast_capsule",
  ]) {
    assert.ok(gallery.includes(`${part}(`), `missing ${part} example`);
  }
  const variants = [
    ["controls/buttons", ["ButtonKind", "BadgeTone", "BadgeSize"]],
    ["controls/forms", ["ToggleLook", "RadioLook"]],
    ["shapes", ["IconTileSize"]],
    ["tokens", ["SheetSize"]],
  ];
  const missing = [];
  for (const [file, names] of variants) {
    const source = read(`${ui}/primitives/${file}.rs`);
    for (const name of names) {
      const body = block(source, new RegExp(`pub enum ${name} [{]([\\s\\S]+?)^}`, "m"), name);
      const cases = matches(body, /^    ([A-Z]\w*)\b/gm);
      assert.ok(cases.length, `no variants parsed for ${name}`);
      for (const variant of cases) {
        if (!new RegExp(`\\b${name}::${variant}\\b`).test(gallery)) missing.push(`${name}::${variant}`);
      }
    }
  }
  const tokens = read("crates/ardia-theme/src/tokens.rs");
  const colors = block(tokens, /pub struct ColorRoles \{([^}]+)\}/, "ColorRoles");
  const roles = matches(colors, /pub (\w+): (?:\[)?RgbaColor/g);
  assert.ok(roles.length, "no named color roles parsed");
  for (const role of roles) {
    if (!new RegExp(`\\.${role}\\b`).test(gallery)) missing.push(`ColorRoles.${role}`);
  }
  assert.deepEqual(missing, [], "add examples to the native component gallery");
});

test("shared core crates deny production panics and unchecked indexing", () => {
  for (const path of [
    "crates/ardia-omnibox",
    "crates/ardia-browsing-core",
    "packages/core-rs/crates/ardia-crypto",
    "packages/core-rs/crates/ardia-import-core",
  ]) {
    const source = maskLiterals(read(path + "/src/lib.rs")).replace(/\s/g, "");
    const guard = block(source, /#!\[cfg_attr\(not\(test\),deny\(([^)]+)\),?\)\]/, path);
    for (const lint of ["unwrap_used", "expect_used", "panic", "indexing_slicing"]) {
      assert.ok(guard.split(",").includes("clippy::" + lint), path + " must deny " + lint);
    }
  }
});

test("omnibox selection streams into bounded heaps and reuses the tab index", () => {
  const core = "crates/ardia-omnibox/src";
  const desktop = `${ui}/omnibox`;
  const ranked = [`${core}/suggest.rs`, `${core}/suggest/actions.rs`, `${core}/suggest/groups.rs`,
    `${core}/suggest/session.rs`, `${desktop}/mod.rs`, `${desktop}/index.rs`, `${app}/control_ops/bookmarks.rs`];
  const fullSort = /\.\s*sort(?:_unstable)?(?:_by(?:_key)?|_by_cached_key)?\s*\(/;
  for (const path of ranked) {
    const code = maskLiterals(production(read(path)));
    assert.doesNotMatch(code, fullSort, `${path} must select only the requested rows`);
  }
  const providers = maskLiterals(production(read(`${core}/providers.rs`)));
  assert.doesNotMatch(block(providers, /fn match_provider_rows\([\s\S]*?\{([\s\S]*?)\n\}/, "provider ranking"), fullSort);
  const history = maskLiterals(production(read(`${app}/control_ops/history.rs`)));
  assert.doesNotMatch(block(history, /fn handle\([\s\S]*?\{([\s\S]*?)\n\}/, "history handle allocation"), /\.\s*min_by_key\s*\(/);
  const panel = maskLiterals(production(read(`${desktop}/mod.rs`)));
  const suggest = block(panel, /fn suggest\([\s\S]*?\{([\s\S]*?)\n    \}/, "desktop omnibox query");
  assert.match(suggest, /self\s*\.session\s*\.suggest\s*\(/);
  assert.doesNotMatch(suggest, /\.collect\b|\.to_lowercase\b|\.values\s*\(/);
  for (const path of [...rust(core), ...rust(desktop), `${app}/bookmark_engine.rs`, `${app}/control_ops/bookmarks.rs`, `${app}/control_ops/history.rs`]) {
    assert.doesNotMatch(maskLiterals(read(path)), /\.\s*(?:insert\s*\(\s*0\s*,|remove\s*\(\s*0\s*\))/, `${path} shifts a whole vector from the front`);
  }
});

test("omnibox matchers cannot truncate ranked hits directly by query length", () => {
  const suggest = "crates/ardia-omnibox/src/suggest";
  for (const path of [`${suggest}.rs`, ...rust(suggest)]) {
    const source = maskLiterals(production(read(path)));
    assert.doesNotMatch(source, /\.\s*(?:take|truncate)\s*\(\s*(?:if|match)\b/, `${path} must budget exact ties before capping partial matches`);
  }
});

test("desktop internal URLs are routed and native routes render through the GPUI page dispatcher", () => {
  const core = read("packages/core/src/appUrls.ts");
  const appPages = quoted(block(core, /APP_PAGE_HOSTS\s*=\s*\[([^\]]+)\]/, "desktop app URL hosts"));
  const router = read("crates/ardia-omnibox/src/url/app_route.rs");
  const appHosts = quoted(block(router, /const APP_PAGES[^=]+=[^\[]*\[([\s\S]+?)\];/, "GPUI app URL hosts"));
  const renderHosts = matches(block(read(`${ui}/pages/mod.rs`), /pub fn of\([\s\S]*?match [^\n]+\.as_str\(\) \{([\s\S]*?)\n        \}\)?/, "GPUI page dispatcher"), /"([a-z-]+)"\s*=>/g);
  const destinations = settingsTargets();
  const native = new Set([...appHosts.filter((host) => renderHosts.includes(host)), ...renderHosts.filter((host) => host === "newtab"), "settings"]);
  const desktopRouter = block(core, /export function appUrlRoute[\s\S]*?\{\n([\s\S]*?)^\}/m, "desktop app URL router");
  const gpuiRouter = block(router, /pub fn app_url_route[\s\S]*?\{\n([\s\S]*?)^\}/m, "GPUI app URL router");
  const builtin = matches(desktopRouter, /parts\.host === "([^"]+)"/g);
  for (const host of builtin) assert.match(gpuiRouter, new RegExp(`"${host}"\\s*=>`));
  requireParity([...appPages, ...builtin], native);
  const exceptions = {
    "crates/ardia-ui/src/pages/history_model.rs#flags": "Chromium diagnostic WebUI",
    "crates/ardia-sync/src/adapters/mod.rs#game": "Legacy game URL retained for data migration",
  };
  const unrouted = [];
  for (const path of [...rust(ui), ...rust(app), ...rust(webkit), ...rust(sync)]) {
    for (const url of explicitRoutes(production(read(path)))) {
      if (exceptions[`${path}#${url}`] || isDestination(url, native, destinations)) continue;
      unrouted.push(`${path} → ardia://${url}`);
    }
  }
  assert.deepEqual([...new Set(unrouted)], []);
});

test("desktop settings panes, sections and deep-link targets have a native counterpart", () => {
  const rows = read(`${ui}/settings/rows.rs`);
  const sections = new Set(matches(rows, /\brow\(\s*"([a-z]+)\.[^"]+"\s*,\s*\w+\s*,\s*"[^"]+"/g));
  requireParity(baseline.settingsPanes, sections);
  const nativeSections = new Set([...rows.matchAll(/\brow\(\s*"([a-z]+)\.[^"]+"\s*,\s*\w+\s*,\s*"([^"]+)"/g)].map(([, pane, title]) => `${pane}/${title}`));
  const movedSections = new Map([
    ["appearance/Switching tabs", "tabs/Switching tabs"],
    ["profiles/Search", "general/Search"],
    ["general/Crash reports", "general/Privacy"],
    ["plugins/Plugins", "plugins/Your plugins"],
  ]);
  requireParity(baseline.settingsSections.map(section => movedSections.get(section) ?? section), nativeSections, {
    "profiles/For all profiles": "GPUI places the shared profile controls in their feature sections",
  });
  for (const section of baseline.settingsLinks) assert.ok(settingsTargets().has(section.toLowerCase()), `Settings destination ${section}`);
});

test("Copy URL is reserved before a page can cancel keydown on both Mac dispatch paths", () => {
  const bindings = production(read(`${ui}/keybindings.rs`));
  for (const list of ["RESERVED", "MENU_RESERVED"]) {
    const body = block(bindings, new RegExp(`const ${list}: [^=]+ = &\\[([^\\]]+)`), list);
    assert.match(body, /\bCOPY_URL_COMMAND\b/, `${list} must include Copy URL`);
  }
  const preflight = production(read(`${app}/mac_switcher_keys.rs`));
  assert.match(preflight, /map\.command_for\(&pressed\)[\s\S]*COPY_URL_COMMAND => Some\(COPY_URL_COMMAND\)/);
});

test("Mac preflight yields only the default Copy URL binding to focused docked DevTools", () => {
  const bindings = production(read(`${ui}/keybindings.rs`));
  assert.match(bindings, /fn is_devtools_picker[^{]+\{\s*map\.defaults\(COPY_URL_COMMAND\)\.contains\(shortcut\)/);
  assert.match(bindings, /is_devtools_picker\(map, shortcut\)[^}]+\{name\} && !\{DEVTOOLS_CONTEXT\}/);
  const preflight = production(read(`${app}/mac_switcher_keys.rs`));
  assert.match(preflight, /COPY_URL_COMMAND if is_devtools_picker\(&map, &pressed\) && devtools_focused\(\) => None,\s*COPY_URL_COMMAND => Some\(COPY_URL_COMMAND\)/);
  assert.match(production(read(`${app}/policy.rs`)), /mac_page_command\([\s\S]*?self\.docked_devtools_focused\(engine_window\)/);
  const mac = production(read(`${app}/coordinator/platform/macos.rs`));
  assert.match(mac, /fn docked_devtools_focused[\s\S]*?hosted\.get\(&window\)[\s\S]*?firstResponder\(\)[\s\S]*?devtools\.values\(\)[\s\S]*?isDescendantOf/);
});

test("Windows hosted pages resolve Copy URL with Chromium's docked DevTools focus", () => {
  const hook = production(read(`${app}/page_keys.rs`));
  const host = read("scripts/windows/engine/src/ardia/win/host.cc");
  const message = block(hook, /RegisterWindowMessageW\(windows_sys::w!\("([^"]+)"\)/, "Windows focus query");
  assert.ok(host.includes(`RegisterWindowMessageW(L"${message}")`));
  assert.match(host, /message == devtools_focus\) \{\s*return Host::Get\(\)->DockedDevToolsFocused\(window\)/);
  assert.match(host, /DevToolsWindow::GetInTabWebContents[\s\S]*?Contains\(focused\)/);
  assert.match(hook, /SendMessageW\(root, \*DEVTOOLS_FOCUS,/);
  assert.match(hook, /COPY_URL_COMMAND && docked_devtools_focused\(target\)[\s\S]*?DEVTOOLS_CONTEXT[\s\S]*?reserved_command_for\(&keystroke, &contexts, cx\)/);
});

test("every docked DevTools view keeps the element picker ahead of Copy URL", () => {
  const mounts = new Set();
  for (const path of rust(ui)) {
    const code = production(read(path));
    if (!code.includes("devtools") && !code.includes("docked.view")) continue;
    for (const { at, calls } of divChains(blankLiterals(code))) {
      if (!calls.some(({ name, args }) => name === "child" && /^(?:devtools|docked\.view)(?:\.clone\(\))?$/.test(args.trim()))) continue;
      mounts.add(path);
      assert.ok(calls.some(({ name, args }) => name === "key_context" && /\bDEVTOOLS_CONTEXT\b/.test(args)),
        `${path}:${code.slice(0, at).split("\n").length} needs DEVTOOLS_CONTEXT on the DevTools view`);
    }
  }
  for (const path of ["content/web_slot.rs", "window/viewport_devtools.rs"]) assert.ok(mounts.has(`${ui}/${path}`), path);
});

test("desktop default shortcuts and native menu actions are registered in GPUI", () => {
  const rustCatalog = read(`${state}/commands.rs`);
  const ids = new Map([...rustCatalog.matchAll(/^    (\w+) = "([^"]+)",/gm)].map(([, variant, id]) => [variant, id]));
  const rustSpecs = [...rustCatalog.matchAll(/\bspec\(\s*Command::(\w+),([\s\S]*?)(?=\bspec\(\s*Command::|^\];)/gm)];
  const nativeKeys = new Set(rustSpecs.flatMap(([, id, spec]) => matches(spec, /\.keys\(\s*&\[([\s\S]*?)\]\)/g).flatMap(quoted).map((key) => `${ids.get(id)} ${key}`)));
  const nativeMenus = production(read("crates/ardia-engine/src/macos/menu.rs"));
  const actions = new Set(matches(nativeMenus, /\bcommand\(\s*(?:&?format!\([^\n]+?\)|&entry\.title|"[^"]+")\s*,\s*"([^"]+)"/g));
  for (const id of matches(nativeMenus, /\bentries\(\s*&context\.\w+\s*,\s*"([^"]+)"/g)) actions.add(id);
  const menuBridge = production(read(`${app}/menu_bridge.rs`));
  const appMenuActions = matches(menuBridge, /^\s*"([^"]+)"(?:\s*\|\s*"[^"]+")*\s*=>/gm);
  requireParity([...actions], new Set([...ids.values(), ...appMenuActions]));
  const macSwitcher = block(rustCatalog, /const SWITCHER: [^=]+=[^\[]*\[([\s\S]*?)\];/, "GPUI tab switcher variants");
  for (const [, variant, keys] of macSwitcher.matchAll(/variant\("([^"]+)", [^\n]+?\.keys\(&\[([^\]]+)\]/g)) {
    for (const key of quoted(keys)) nativeKeys.add(`tabSwitcher:${variant} ${key}`);
  }
  assert.ok(baseline.defaultShortcuts.some((key) => key.startsWith("tabSwitcher:")), "the baseline declares tab switcher keys");
  requireParity(baseline.defaultShortcuts, nativeKeys);
});

function expressionAt(source, start) {
  let depth = 0;
  for (let at = start; at < source.length; at++) {
    const c = source[at];
    if (c === "(") depth++;
    if (c === ")" && --depth === 0) return source.slice(start, at + 1);
  }
  return "";
}

function splitUseBranches(text) {
  const out = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "{") depth++;
    else if (text[i] === "}") depth--;
    else if (text[i] === "," && depth === 0) {
      const part = text.slice(start, i).trim();
      if (part) out.push(part);
      start = i + 1;
    }
  }
  const tail = text.slice(start).trim();
  if (tail) out.push(tail);
  return out;
}

function walkUseTree(tree, prefix, out) {
  const trimmed = tree.trim();
  if (!trimmed) return;
  const open = trimmed.indexOf("{");
  const close = trimmed.lastIndexOf("}");
  if (open !== -1 && close > open) {
    const head = trimmed.slice(0, open).trim().replace(/::\s*$/, "");
    const nextPrefix = [...prefix, ...head.split("::").map((s) => s.trim()).filter(Boolean)];
    for (const branch of splitUseBranches(trimmed.slice(open + 1, close))) {
      walkUseTree(branch, nextPrefix, out);
    }
    return;
  }
  const asMatch = trimmed.match(/^([\s\S]+?)\s+as\s+([A-Za-z_]\w*)$/);
  const pathPart = (asMatch ? asMatch[1] : trimmed).trim();
  const alias = asMatch ? asMatch[2] : null;
  if (alias === "_") return;
  const full = [...prefix];
  for (const rawSeg of pathPart.split("::")) {
    const seg = rawSeg.trim();
    if (!seg) continue;
    if (seg === "self" && full.length > 0) continue;
    full.push(seg);
  }
  if (full.length === 2 && full[0] === "std" && full[1] === "thread" && alias) {
    out.threadModules.add(alias);
  } else if (full.length === 3 && full[0] === "std" && full[1] === "thread") {
    if (full[2] === "spawn") out.spawnNames.add(alias ?? "spawn");
    else if (full[2] === "Builder") out.builderNames.add(alias ?? "Builder");
    else if (full[2] === "sleep") out.sleepNames.add(alias ?? "sleep");
    else if (full[2] === "*") {
      out.spawnNames.add("spawn");
      out.builderNames.add("Builder");
      out.sleepNames.add("sleep");
    }
  }
}

function threadImports(code) {
  const out = {
    threadModules: new Set(["thread"]),
    spawnNames: new Set(),
    builderNames: new Set(),
    sleepNames: new Set(),
  };
  for (const [, stmt] of code.matchAll(/\buse\b([\s\S]*?);/g)) {
    walkUseTree(stmt, [], out);
  }
  return {
    threadModules: [...out.threadModules],
    spawnNames: [...out.spawnNames],
    builderNames: [...out.builderNames],
    sleepNames: [...out.sleepNames],
  };
}

function threadTimers(source) {
  const code = production(source).replace(/"(?:\\[\s\S]|[^"\\])*"/g, '""');
  const { threadModules, spawnNames, builderNames, sleepNames } = threadImports(code);
  const mods = threadModules.join("|");
  const builders = ["Builder", ...builderNames].join("|");
  const spawnAlts = [
    String.raw`(?:${mods})\s*::\s*spawn`,
    String.raw`(?:(?:${builders})::new\(\)[^;]*?|\bthread_builder)\s*\.\s*spawn`,
    ...spawnNames.map((name) => String.raw`(?<![.:])\b${name}`),
  ];
  const spawnRe = new RegExp(String.raw`\b(?:${spawnAlts.join("|")})\s*\(`, "g");
  const sleepAlts = ["sleep", "park_timeout", "recv_timeout", ...sleepNames];
  const bodyRe = new RegExp(String.raw`\b(?:${sleepAlts.join("|")})\s*\(|\b(?:loop\s*\{|while\b)`);
  return [...code.matchAll(spawnRe)].flatMap((m) => {
    const body = expressionAt(code, m.index + m[0].length - 1);
    if (!bodyRe.test(body)) return [];
    const before = code.slice(0, m.index);
    const owner = matches(before, /\bfn\s+(\w+)\s*(?=[(<])/g).at(-1) ?? "<module>";
    return [{ owner, line: before.split("\n").length }];
  });
}

test("app and UI timers and loops never add a dedicated worker thread", () => {
  const approved = {
    "calendar.rs#start": 1,
    "context_menu_share.rs#sweep_when_due": 1,
    "control_events.rs#note_url_change": 1,
    "control_events.rs#queue_for": 1,
    "control_events.rs#start_idle_thread": 1,
    "control_holds.rs#keep_refreshing_cli_holds": 1,
    "control_signals.rs#watch_user_idle": 1,
    "crates/ardia-telemetry/src/counted.rs#start": 1,
    "intro_music/macos.rs#play": 1,
    "native_messaging/macos.rs#resync_after_activation": 1,
    "plugins/official/fetch.rs#download": 1,
    "report.rs#save_draft": 1,
    "report.rs#send": 1,
    "scripting.rs#ticks": 1,
    "shutdown_watchdog.rs#arm": 1,
    "symbols/mod.rs#warm_from_last_launch": 1,
    "tab_lifecycle.rs#start_tab_lifecycle": 1,
    "webkit/notifications.rs#show_web_notification": 1,
  };
  const found = new Map();
  for (const path of [...rust(app), ...rust(ui), ...rust(webkit), ...rust(sync), counted]) {
    for (const { owner, line } of threadTimers(read(path))) {
      const key = `${path.replace(/^crates\/ardia-app\/src\//, "")}#${owner}`;
      found.set(key, [...(found.get(key) ?? []), line]);
    }
  }
  const extra = [...found].filter(([key, lines]) => (approved[key] ?? 0) !== lines.length);
  assert.deepEqual(extra.flatMap(([key, lines]) => [`${key} at line(s) ${lines.join(", ")}`]), [],
    "use TimerWheel, the runtime or an approved worker pool");
  assert.deepEqual(Object.keys(approved).filter((key) => !found.has(key)), [], "remove unused worker exemptions");
});

function threadSleeps(source) {
  const code = production(source).replace(/"(?:\\[\s\S]|[^"\\])*"/g, '""');
  const { threadModules, spawnNames, builderNames, sleepNames } = threadImports(code);
  const mods = threadModules.join("|");
  const bare = (names) => names.map((name) => String.raw`(?<![.:])\b${name}\s*\(`);
  const spawns = [
    String.raw`\b(?:${mods})\s*::\s*(?:spawn\s*\(|Builder\b)`,
    ...builderNames.map((name) => String.raw`\b${name}::new\b`),
    ...bare(spawnNames),
  ];
  if (!new RegExp(spawns.join("|")).test(code)) return 0;
  const sleeps = [String.raw`\b(?:${mods})\s*::\s*sleep\s*\(`, ...bare(sleepNames)];
  return code.match(new RegExp(sleeps.join("|"), "g"))?.length ?? 0;
}

test("production code drops test modules at any indent", () => {
  const source = "fn live() {}\nmod inner {\n    #[cfg(test)]\n    mod tests {\n        fn t() { sleep(); }\n    }\n}\n";
  assert.ok(!production(source).includes("sleep"));
  assert.ok(production(source).includes("fn live"));
  const continued = 'fn live() {}\n#[cfg(test)]\nmod tests {\n    const SQL: &str = "a \\\n        }} // b";\n    fn t() { sleep(); }\n}\nfn after() {}\n';
  assert.ok(!production(continued).includes("sleep"), "a string continued on the next line doesn't end the test module early");
  assert.ok(production(continued).includes("fn after"));
});

test("app and UI files that spawn threads keep their thread::sleep budget", () => {
  const found = Object.fromEntries([...rust(app), ...rust(ui), ...rust(webkit), ...rust(sync), counted]
    .map((path) => [path.replace(/^crates\/ardia-app\/src\//, ""), threadSleeps(read(path))])
    .filter(([, count]) => count > 0));
  assert.deepEqual(found, {
    "context_menu_share.rs": 1,
    "control_events.rs": 2,
    "control_holds.rs": 1,
    "import_readers/dia_tabs/macos.rs": 1,
    "intro_music/macos.rs": 2,
    "ipc/unix/mod.rs": 1,
    "native_messaging/macos.rs": 1,
    "plugins/official/fetch.rs": 1,
    "program_control_recovery.rs": 1,
    "report.rs": 1,
    "scripting.rs": 1,
    "shutdown_watchdog.rs": 1,
    "symbols/mod.rs": 1,
    "crates/ardia-sync/src/lib.rs": 2,
    "crates/ardia-webkit/src/page_safety.rs": 1,
  }, "use counted::schedule_under or counted::sleep_under instead of a sleeping thread");
});

const wallClock = /\bInstant\s*::\s*now\b|\.elapsed\s*\(\s*\)|\bSystemTime\s*::\s*now\b|\bthread\s*::\s*sleep\s*\(/;

test("the wall-clock pattern catches sleeps, elapsed reads and Instant::now", () => {
  for (const line of ["std::thread::sleep(t);", "let a = Instant::now();", "x.elapsed()", "SystemTime::now()", "s.get_or_insert_with(Instant::now)"]) {
    assert.match(line, wallClock, line);
  }
  assert.doesNotMatch("let a = motion_clock::now(); motion_clock::since(a);", wallClock);
});

test("hosted input waits for events without fixed sleeps", () => {
  const source = maskLiterals(withoutComments(read("crates/ardia-app/tests/macos_harnesses/hosted_input.rs")));
  const route = functionBody(source, "gpui_routes_input_through_a_plain_host_window");
  const fixedWait = /\b(?:run_main_queue|sleep|pump)\s*\([^;]*?\)|\brunUntilDate\s*:/;
  const fixed = route?.match(fixedWait) ?? source.match(fixedWait);
  assert.ok(!fixed, `use pump_until to wait for the event, found ${fixed?.[0]}`);
  assert.match(route, /set_focused_native_view\(None\);[^}]*\bpump_until\([^;]*control_states\(\)/,
    "wait for the modifier callback after GPUI takes focus");
});

test("macOS harness pages never pace the steps a test waits on with a repeating page timer", () => {
  const harnesses = readdirSync(join(root, "crates/ardia-app/tests/macos_harnesses"))
    .filter((name) => name.endsWith(".rs"))
    .map((name) => `crates/ardia-app/tests/macos_harnesses/${name}`);
  assert.ok(harnesses.length > 0, "no macOS harnesses found");
  const paced = harnesses.flatMap((path) => {
    const source = withoutComments(read(path));
    return [...source.matchAll(/\bsetInterval\s*\(/g)].map((match) => `${path}:${source.slice(0, match.index).split("\n").length}`);
  });
  assert.deepEqual(paced, [],
    "a harness page is windowless, so WebKit throttles its timers; drive each step from the test with page::evaluate instead of setInterval");
});

test("a pending WebKit navigation waits for the request before sampling the document", () => {
  const source = maskLiterals(withoutComments(read("crates/ardia-app/tests/macos_harnesses/webkit_native.rs")));
  const upload = functionBody(source, "uploads_reach_the_page");
  assert.match(upload, /\bwait\([^;]*\bserver\s*\.\s*pending\b[^;]*;[^]*?\bpage::committed_document\(tab\)[^]*?\bpage::stop\(tab\)/,
    "wait for the held request because isLoading can be true before it reaches the server");
});

test("a new WebKit page sends its first request, restored or not, only through the content-rules gate", () => {
  const source = maskLiterals(withoutComments(read("crates/ardia-webkit/src/page/macos/lifecycle.rs")));
  const open = functionBody(source, "open");
  assert.ok(open, "page open is missing");
  assert.match(open, /\bbegin_first_load\s*\([^;]*\bcontent_rules::when_ready\s*\(/,
    "queue the first load behind content_rules::when_ready");
  const direct = open.match(/\b(?:start_loading|apply_history|restore_history)\s*\(|setInteractionState|loadRequest|loadFileURL/);
  assert.ok(!direct, `open loads before the content rules attach: ${direct?.[0]}`);
});

test("a typed WebKit URL waits for the content-rules gate and the newest navigation wins", () => {
  const commands = maskLiterals(withoutComments(read("crates/ardia-webkit/src/page/macos/commands.rs")));
  const load = functionBody(commands, "load");
  assert.ok(load, "page load is missing");
  assert.match(load, /\bfirst_load\s*\.\s*arm\s*\(\)[^]*\bqueue_navigation\s*\(/,
    "arm a fresh ticket and queue the load with queue_navigation");
  const direct = load.match(/\b(?:start_loading|apply_history)\s*\(|loadRequest|loadFileURL/);
  assert.ok(!direct, `page load sends its request before the content rules attach: ${direct?.[0]}`);
  for (const name of ["go_back", "go_forward"]) {
    assert.match(functionBody(commands, name), /\bqueue_page_step\s*\(/,
      `${name} must replace a typed URL still waiting for the content rules with its own ticket`);
  }
  const lifecycle = maskLiterals(withoutComments(read("crates/ardia-webkit/src/page/macos/lifecycle.rs")));
  const queue = functionBody(lifecycle, "queue_navigation");
  assert.ok(queue, "queue_navigation is missing");
  assert.match(queue, /\bbegin_navigation\s*\([^;]*\bcontent_rules::when_ready\s*\(\s*1\.0\b/,
    "queue typed URLs behind content_rules::when_ready with the first load's 1 s cap");
});

function braceSpans(code, opener) {
  const spans = [];
  for (const match of code.matchAll(opener)) {
    const open = code.indexOf("{", match.index + match[0].length - 1);
    const stop = code.indexOf(";", match.index);
    if (open < 0 || (stop >= 0 && stop < open)) continue;
    for (let at = open, depth = 0; at < code.length; at++) {
      if (code[at] === "{") depth++;
      else if (code[at] === "}" && --depth === 0) {
        spans.push({ name: match[1], header: code.slice(match.index, open), start: open, end: at });
        break;
      }
    }
  }
  return spans;
}

function innermost(spans, index) {
  return spans.filter((span) => span.start < index && index < span.end).sort((a, b) => b.start - a.start)[0];
}

const webkitRequestCall = /(?<!\bfn\s+)\bstart_loading\s*\(|\.\s*(?:loadRequest|loadFileURL_allowingReadAccessToURL|goBack|goForward|reload|reloadFromOrigin|goToBackForwardListItem)\s*\(|msg_send!\s*\[[^\]]*?[\s,](?:(?:goBack|goForward|reload|reloadFromOrigin)\s*\]|(?:goToBackForwardListItem|loadRequest|loadFileURL)\s*:)|\bsel!\(\s*(?:goBack|goForward|reload|reloadFromOrigin|goToBackForwardListItem:|loadRequest:|loadFileURL:allowingReadAccessToURL:)\s*\)/g;

test("every WebKit request, even one inside define_class!, is sent only from the content-rules gate's load or step", () => {
  const offenders = [];
  for (const path of rust(webkit)) {
    const code = maskLiterals(production(read(path)));
    const fns = braceSpans(code, /\bfn\s+(\w+)\b/g);
    const impls = braceSpans(code, /\bimpl\b(?:<[^>{]*>)?\s+([\w:]+)[^{;]*/g);
    for (const call of code.matchAll(webkitRequestCall)) {
      const fn = innermost(fns, call.index);
      const impl = innermost(impls, call.index);
      const trait = impl?.header.match(/\bimpl\b(?:<[^>{]*>)?\s+([\w:]+)\s+for\b/)?.[1] ?? "";
      const raw = /^start_loading$/.test(fn?.name ?? "") && /loadRequest|loadFileURL/.test(call[0]);
      const gatedLoad = fn?.name === "load" && /FirstLoadTarget$/.test(trait) && /start_loading/.test(call[0]);
      const gatedStep = fn?.name === "step" && /StepTarget$/.test(trait);
      if (!raw && !gatedLoad && !gatedStep) {
        const line = code.slice(0, call.index).split("\n").length;
        offenders.push(`${path}:${line} ${call[0].replace(/\s+/g, " ")} in fn ${fn?.name ?? "?"}`);
      }
    }
  }
  assert.deepEqual(offenders, [], "send WebKit requests only from FirstLoadTarget::load or StepTarget::step behind content_rules::when_ready");
  const delegate = maskLiterals(production(read("crates/ardia-webkit/src/page/macos/delegate.rs")));
  const loadUrl = delegate.match(/#\[unsafe\(method\(ardiaLoadUrl:\)\)\]\s*fn\s+(\w+)/);
  assert.ok(loadUrl, "the strict-blocker proceed selector ardiaLoadUrl: is missing");
  assert.match(functionBody(delegate, loadUrl[1]), /\bqueue_delegate_load\s*\(/,
    "ardiaLoadUrl: must queue its URL behind the content rules with queue_delegate_load");
  const gate = maskLiterals(production(read("crates/ardia-webkit/src/page/macos/gate.rs")));
  assert.match(functionBody(gate, "queue_step"), /\bbegin_step\s*\([^;]*\bcontent_rules::when_ready\s*\(\s*1\.0\b/,
    "queue reloads and history moves behind content_rules::when_ready with the first load's 1 s cap");
  assert.match(functionBody(gate, "delegate_ticket"), /\bfirst_load\s*\.\s*arm\s*\(\)/,
    "a request from the page delegate must arm a fresh ticket so the newest navigation wins");
  const commands = maskLiterals(production(read("crates/ardia-webkit/src/page/macos/commands.rs")));
  for (const name of ["go_back", "go_forward", "reload"]) {
    assert.match(functionBody(commands, name), /\bqueue_page_step\s*\(/, `${name} must queue its step behind the content rules`);
  }
  assert.match(functionBody(commands, "queue_page_step"), /\bfirst_load\s*\.\s*arm\s*\(\)[^]*\bqueue_step\s*\(/,
    "arm a fresh ticket and queue the step with queue_step");
  const safety = maskLiterals(production(read("crates/ardia-webkit/src/page_safety.rs")));
  const action = functionBody(safety, "page_action");
  assert.ok(action, "page_action is missing");
  assert.equal((action.match(/\bqueue_delegate_step\s*\(/g) ?? []).length, 3,
    "error-page reload, back and proceed must each queue a step behind the content rules");
  for (const sample of [
    "fn go_back(tab: &TabId) { with_page(tab, |page| unsafe { page.web.goBack(); }); }",
    "define_class!( impl D { #[unsafe(method(ardiaLoadUrl:))] fn load_url_later(&self, url: &NSString) { start_loading(&web, &url.to_string()); } } );",
    "fn again(web: &WKWebView) { let _: () = unsafe { msg_send![web, reload] }; }",
    "fn request(web: &WKWebView) { let _: Option<Retained<WKNavigation>> = unsafe { msg_send![web, loadRequest: &request] }; }",
    "fn item(web: &WKWebView) { let _: Option<Retained<WKNavigation>> = unsafe { msg_send![web, goToBackForwardListItem: &item] }; }",
    "fn file(web: &WKWebView) { let _: Option<Retained<WKNavigation>> = unsafe { msg_send![web, loadFileURL: &target, allowingReadAccessToURL: &folder] }; }",
    "fn later(page: &PageDelegate) { unsafe { msg_send![page, performSelector: sel!(goBack), withObject: None::<&AnyObject>, afterDelay: 0.0f64] } }",
  ]) {
    assert.ok([...sample.matchAll(webkitRequestCall)].length > 0, `the request scan must see ${sample}`);
  }
});

const pageDecisionBypass = /\bsite_settings::apply\s*\(|\bsite_gate::hold\s*\(|\.\s*give\s*\(\s*WKNavigationActionPolicy::Allow\b|\bhandler\s*\.\s*call\s*\(\s*\(\s*WKNavigationActionPolicy::Allow\b/;

test("a page-started or adopted-popup WebKit navigation waits for the content-rules gate and answers WebKit once", () => {
  const navigation = maskLiterals(production(read("crates/ardia-webkit/src/page/macos/navigation.rs")));
  const decide = functionBody(navigation, "decide_navigation");
  assert.ok(decide, "decide_navigation is missing");
  const bypass = decide.match(pageDecisionBypass);
  assert.ok(!bypass, `decide_navigation allows a main-frame navigation before the content rules attach: ${bypass?.[0]}`);
  assert.match(decide, /\bparks_until_adopted\s*\(\s*&url\s*,\s*bound\s*\)[^]*?\bheld_decisions\b/,
    "park an unadopted popup's web navigation with parks_until_adopted until adoption binds it");
  assert.match(decide, /\blet\s+allow_now\s*=\s*!\s*waits_for_rules\s*\(\s*&url\s*\)\s*\|\|\s*sent_by_browser\s*\(\s*delegate\s*,\s*&url\s*\)\s*;/,
    "only about: URLs and requests the browser sent itself may skip the content-rules gate");
  assert.match(decide, /\bif\s+allow_now\s*\{\s*settle\s*\(\s*FirstLoadOutcome::Loaded\s*\)\s*;?\s*\}\s*else\s*\{\s*queue_page_decision\s*\(\s*delegate\s*,\s*settle\s*\)/,
    "hold every other main-frame decision with queue_page_decision");
  const aboutCheck = decide.match(/\bstarts_with\s*\(|to_ascii_lowercase/);
  assert.ok(!aboutCheck, `decide_navigation must route about: URLs only through waits_for_rules: ${aboutCheck?.[0]}`);
  const settle = functionBody(navigation, "settle_page_decision");
  assert.ok(settle, "settle_page_decision is missing");
  assert.match(settle, /\(\s*FirstLoadOutcome::Loaded\s*,\s*Some\s*\(\s*web\s*\)\s*\)\s*=[^;]*else\s*\{\s*return\s+answer\s*\.\s*give\s*\(\s*WKNavigationActionPolicy::Cancel\s*\)/,
    "a closed, freed or superseded page decision must answer Cancel");
  const gate = maskLiterals(production(read("crates/ardia-webkit/src/page/macos/gate.rs")));
  assert.match(functionBody(gate, "queue_page_decision"), /\bfirst_load\s*\.\s*hold_page\s*\([^]*\bbegin_page_navigation\s*\([^;]*\bcontent_rules::when_ready\s*\(\s*1\.0\b/,
    "hold the page decision and release it behind content_rules::when_ready with the first load's 1 s cap");
  const lifecycle = maskLiterals(production(read("crates/ardia-webkit/src/page/macos/lifecycle.rs")));
  const adopt = functionBody(lifecycle, "adopt_held");
  assert.ok(adopt, "adopt_held is missing");
  assert.match(adopt, /\bheld_decisions\s*\.\s*take\s*\(\)[^]*\bdecide_navigation\s*\(/,
    "an adopted popup must replay its held decisions through decide_navigation");
  const answered = adopt.match(/\.\s*call\s*\(\s*\(|\.\s*cancel\s*\(\s*\)/) ?? adopt.match(pageDecisionBypass);
  assert.ok(!answered, `adopt_held answers a held decision without the content-rules gate: ${answered?.[0]}`);
  assert.match(functionBody(lifecycle, "retire"), /\bfirst_load\s*\.\s*close_page\s*\(\)/,
    "closing a page must answer its held page decision with Cancel at once");
  const holders = [];
  for (const path of rust(webkit)) {
    const code = maskLiterals(production(read(path)));
    for (const call of code.matchAll(/\.\s*(hold_page|take_page)\s*\(/g)) {
      holders.push(`${path.replace(/^.*ardia-webkit\/src\//, "")}:${call[1]}`);
    }
  }
  assert.deepEqual(holders.sort(), ["page/macos/gate.rs:hold_page", "page/macos/gate.rs:take_page"],
    "only queue_page_decision may hold a page decision and only the gate may release it");
  for (const sample of [
    "crate::site_settings::apply(web, preferences, &profile, &url, decided);",
    "answer.give(WKNavigationActionPolicy::Allow);",
    "handler.call((WKNavigationActionPolicy::Allow, NonNull::from(preferences)));",
  ]) {
    assert.match(sample, pageDecisionBypass, `the page decision scan must see ${sample}`);
  }
});

test("sidebar_part never wraps a folding group container", () => {
  const offenders = [];
  for (const path of rust(ui)) {
    const code = maskLiterals(production(read(path)));
    for (const call of code.matchAll(/\bsidebar_part\s*\(/g)) {
      const args = expressionAt(code, call.index + call[0].length - 1);
      if (/\b(?:GroupBlock|group_block|live_folder_block|stack_block|CompletedFold|CompletingRow)\b/.test(args)) {
        const line = code.slice(0, call.index).split("\n").length;
        offenders.push(`${path}:${line}`);
      }
    }
  }
  assert.deepEqual(offenders, [], "sidebar_part caches fixed row bounds and isolates request_animation_frame from the sidebar pane");
});

test("a WebKit notification worker page loads only behind the content-rules gate and answers WebKit once", () => {
  const worker = maskLiterals(withoutComments(read("crates/ardia-webkit/src/page/macos/worker.rs")));
  const hold = functionBody(worker, "hold_worker_window");
  assert.ok(hold, "hold_worker_window is missing");
  const direct = hold.match(/\b(?:start_loading|apply_history)\s*\(|loadRequest|loadFileURL/);
  assert.ok(!direct, `hold_worker_window loads before the content rules attach: ${direct?.[0]}`);
  const load = functionBody(worker, "load_worker_window");
  assert.ok(load, "load_worker_window is missing");
  assert.match(load, /\bfirst_load\s*\.\s*arm\s*\(\)[^]*\bbegin_worker_load\s*\([^;]*\bcontent_rules::when_ready\s*\(\s*1\.0\b/,
    "arm a ticket and queue the worker load behind content_rules::when_ready with the first load's 1 s cap");
  const workers = maskLiterals(withoutComments(read("crates/ardia-webkit/src/notification_workers/macos.rs")));
  const open = functionBody(workers, "open_worker_window");
  assert.ok(open, "open_worker_window is missing");
  assert.match(open, /\bopen_worker_window\s*\([^]*\bdrop_held\s*\([^]*\bload_worker_window\s*\(/,
    "load the held worker page only after the host takes it");
});

const engine = "crates/ardia-engine/src";
const telemetry = "crates/ardia-telemetry/src";
const SUBSECOND_POLL_MS = 1000;
const timerDuration = String.raw`(?:std::time::)?Duration::from_(millis|secs|micros)\(\s*([\d_]+)\s*\)`;
const durationConst = new RegExp(String.raw`\bconst\s+(\w+)\s*:\s*(?:std::time::)?Duration\s*=\s*${timerDuration}`, "g");
const executorTimer = new RegExp(String.raw`(?:\.timer|\bTimer::after|\btokio::time::(?:sleep|interval))\(\s*(?:${timerDuration}|(?:\w+::)*([A-Z][A-Z0-9_]+))\s*\)`, "g");
const durationMs = (unit, count) => ({ micros: 0.001, millis: 1, secs: 1000 })[unit] * Number(count.replace(/_/g, ""));

function durationConsts(code) {
  return new Map([...code.matchAll(durationConst)].map((m) => [m[1], durationMs(m[2], m[3])]));
}

function sharedDurationConsts(codes) {
  const shared = new Map();
  for (const code of codes) {
    for (const [name, ms] of durationConsts(code)) shared.set(name, shared.has(name) && shared.get(name) !== ms ? null : ms);
  }
  return shared;
}

function braceBlockEnd(code, open) {
  for (let at = open, depth = 0; at < code.length; at++) {
    if (code[at] === "{") depth++;
    else if (code[at] === "}" && --depth === 0) return at;
  }
  return code.length;
}

function subsecondPollingLoops(code, shared = new Map()) {
  const local = durationConsts(code);
  const seen = new Set();
  const found = [];
  for (const loop of code.matchAll(/\b(?:loop\s*\{|while\b[^{;]*\{)/g)) {
    const open = loop.index + loop[0].length - 1;
    const body = code.slice(open, braceBlockEnd(code, open));
    for (const timer of body.matchAll(executorTimer)) {
      const at = open + timer.index;
      if (seen.has(at)) continue;
      seen.add(at);
      const ms = timer[3] ? (local.get(timer[3]) ?? shared.get(timer[3])) : durationMs(timer[1], timer[2]);
      if (ms == null || ms >= SUBSECOND_POLL_MS) continue;
      const before = code.slice(0, at);
      const owner = matches(before, /\bfn\s+(\w+)\s*(?=[(<])/g).at(-1) ?? "<module>";
      found.push({ owner, line: before.split("\n").length });
    }
  }
  return found;
}

test("idle app, UI, engine and sync code never polls an executor timer faster than once a second", () => {
  const approved = {
    "crates/ardia-app/src/shell/pump.rs#keep_pumping": 1,
    "crates/ardia-ui/src/plugins/inspector/view.rs#new": 1,
    "crates/ardia-ui/src/primitives/text_input.rs#drag_select_to": 1,
    "crates/ardia-ui/src/sidebar/drag.rs#auto_scroll": 1,
    "crates/ardia-ui/src/sidebar/drag.rs#retarget_after_relift": 1,
    "crates/ardia-ui/src/window/browser_window.rs#cover_then_toggle": 1,
    "crates/ardia-ui/src/window/browser_window.rs#wait_for_page_focus": 1,
  };
  const paths = [app, ui, engine, sync, webkit, telemetry].flatMap(rust);
  const codes = new Map(paths.map((path) => [path, production(read(path))]));
  const shared = sharedDurationConsts(codes.values());
  const found = new Map();
  for (const [path, code] of codes) {
    for (const { owner, line } of subsecondPollingLoops(code, shared)) {
      const key = `${path}#${owner}`;
      found.set(key, [...(found.get(key) ?? []), line]);
    }
  }
  const extra = [...found].filter(([key, lines]) => (approved[key] ?? 0) !== lines.length);
  assert.deepEqual(extra.map(([key, lines]) => `${key} at line(s) ${lines.join(", ")}`), [],
    "wake on the event itself (a channel, a notify, a platform callback), or poll no faster than once a second with the slowest pace the feature allows");
  assert.deepEqual(Object.keys(approved).filter((key) => !found.has(key)), [], "remove unused polling exemptions");
});

test("the polling rule rejects short executor timers in loops and allows slow or one-shot ones", () => {
  const polling = "const POLL: Duration = Duration::from_millis(250);\nfn watch(cx: &mut App) {\n    loop {\n        cx.background_executor().timer(POLL).await;\n    }\n}\n";
  assert.deepEqual(subsecondPollingLoops(polling), [{ owner: "watch", line: 4 }]);
  const literal = "fn watch() {\n    while alive() {\n        executor.timer(Duration::from_millis(16)).await;\n    }\n}\n";
  assert.deepEqual(subsecondPollingLoops(literal), [{ owner: "watch", line: 3 }]);
  const shared = "fn watch() {\n    loop {\n        smol::Timer::after(super::TICK).await;\n    }\n}\n";
  assert.deepEqual(subsecondPollingLoops(shared, new Map([["TICK", 100]])), [{ owner: "watch", line: 3 }]);
  assert.deepEqual(subsecondPollingLoops(polling.replace("from_millis(250)", "from_secs(5)")), []);
  assert.deepEqual(subsecondPollingLoops("fn once() {\n    executor.timer(Duration::from_millis(16)).await;\n}\n"), []);
});

test("the tour, onboarding, toolbar and tab motion tests step the motion clock instead of the wall clock", () => {
  const paths = [
    "onboarding/tour.rs",
    "tests/tool_tour.rs",
    "tests/onboarding_swipe.rs",
    "tests/pinned_folder_minus.rs",
    "tests/split_pane_replace.rs",
    "tests/strip_modes.rs",
    "tests/toolbar_motion.rs",
    "tests/toolbar_peek.rs",
    "tests/sidebar_scroll_clip.rs",
    "tests/stationary_dock.rs",
    "tests/stationary_strip.rs",
  ].map((path) => `${ui}/${path}`);
  const offenders = paths.filter((path) => wallClock.test(withoutComments(read(path))));
  assert.deepEqual(offenders, [], "use motion_clock::step_by_hand and motion_clock::advance so a loaded machine cannot move the card between a click's aim and its press");
});

test("GPUI rounds accessibility edges from logical bounds on draw and replay", () => {
  for (const path of ["element.rs", "elements/div.rs", "fast/a11y.rs"]) {
    const source = production(read(`third_party/gpui/gpui/src/${path}`));
    assert.match(source, /node\.set_bounds\((?:crate::element::)?a11y_device_rect\(/, path);
    assert.doesNotMatch(source, /node\.set_bounds\(accesskit::Rect\s*\{/, path);
  }
});

test("GPUI WGPU frame completion is independent of the queue submission index", () => {
  const frame = production(read("third_party/gpui/gpui_wgpu/src/fast/frame.rs"));
  const renderer = production(read("third_party/gpui/gpui_wgpu/src/wgpu_renderer.rs"));
  const record = rustFns(frame).find((fn) => fn.name === "record_frame").body;
  assert.match(record, /record_into\([^;]+\)\?;\s*Ok\(true\)/);
  assert.match(renderer, /if crate::fast::frame::record_frame\([^;]+\)\?\s*\{\s*return Ok\(\(\)\);/);
});

test("GPUI text caches bound raster keys, idle wrappers and character widths", () => {
  const text = production(read("third_party/gpui/gpui/src/text_system.rs"));
  const wrapper = production(read("third_party/gpui/gpui/src/text_system/line_wrapper.rs"));
  const wgpu = production(read("third_party/gpui/gpui_wgpu/src/cosmic_text_system.rs"));
  assert.match(wgpu, /pending_glyph_image:\s*Option<\(RenderGlyphParams,/);
  assert.match(text, /raster_bounds:\s*RwLock<TextCache<RenderGlyphParams,\s*Bounds<DevicePixels>,\s*MAX_RASTER_BOUNDS>>/);
  assert.match(text, /wrapper_pool:\s*Mutex<TextCache<FontIdWithSize,\s*Option<CharWidthCache>,\s*MAX_WRAPPER_SIZES>>/);
  assert.match(wrapper, /other:\s*TextCache<char,\s*Pixels,\s*\w+>/);
  assert.doesNotMatch(text, /self\.order\.remove\(0\)/);
});

test("Apple text keeps every UI font style in a sixteen-slot move-to-front thread cache", () => {
  const tables = production(read("third_party/gpui/gpui_apple/src/fast/ascii_tables.rs"));
  const slots = Number(/const TLS_ASCII_TABLE_SLOTS:\s*usize\s*=\s*(\d+)\s*;/.exec(tables)?.[1]);
  assert.ok(slots >= 16, `TLS_ASCII_TABLE_SLOTS is ${slots}; Ardia draws at least eight font styles at once, and fewer than sixteen slots sends text runs back to the shared table lock`);
  const hit = rustFns(tables).find((fn) => fn.name === "hit")?.body ?? "";
  assert.match(hit, /self\.promote\(at\)/, "a cache hit must move its table to the most recent slot");
  const text = production(read("third_party/gpui/gpui_apple/src/text_system.rs"));
  assert.match(text, /static TLS_ASCII_TABLES:\s*RefCell<\s*MruSlots<[^;]*?,\s*TLS_ASCII_TABLE_SLOTS\s*>,?\s*>/);
  assert.doesNotMatch(text, /entries\.remove\(0\)|entries\.push\(/, "evicting the oldest insert ignores hits; go through MruSlots");
});

test("Apple glyph rasterization releases the text system lock before CoreGraphics draws", () => {
  const text = production(read("third_party/gpui/gpui_apple/src/text_system.rs"));
  const entry = rustFns(text).find((fn) => fn.name === "rasterize_glyph" && /&self/.test(fn.body.split("{")[0]))?.body ?? "";
  assert.match(entry, /let font = self\.0\.read\(\)\.raster_font\([^;]*\);\s*AppleTextSystemState::rasterize_glyph\(&font,/, "take the kept CTFont under the read guard and drop the guard before drawing");
  assert.doesNotMatch(text, /\.read\(\)\s*\.rasterize_glyph\(/, "a read guard held across CGContext drawing stalls every font load behind glyph rasterization");
  const raster = rustFns(text).find((fn) => fn.name === "rasterize_glyph" && /font: &CTFont/.test(fn.body))?.body ?? "";
  assert.match(raster, /\bfont\.draw_glyphs\(/);
  assert.doesNotMatch(raster, /\bself\b|synthetic_italic::sized\(/, "the rasterizer must draw with the kept font and never reach back into the locked state");
});

test("the software window backdrop rasterizes a small fixed grid and batches few swipe rasters", () => {
  const fallback = production(read("crates/ardia-ui/src/window/backdrop_fallback.rs"));
  const backdrop = production(read("crates/ardia-ui/src/window/backdrop.rs"));
  const longSide = Number(/const RASTER_LONG_SIDE:\s*f32\s*=\s*([\d.]+)\s*;/.exec(fallback)?.[1]);
  const retired = Number(/const SWIPE_RASTER_LIMIT:\s*usize\s*=\s*(\d+)\s*;/.exec(backdrop)?.[1]);
  assert.ok(longSide > 0 && longSide <= 128, `RASTER_LONG_SIDE is ${longSide}; the GPU stretches the backdrop, so the CPU raster must stay a small grid, never the window's size`);
  assert.ok(retired > 0 && retired <= 32, `SWIPE_RASTER_LIMIT is ${retired}; retired swipe rasters must drain in small batches`);
  const raster = rustFns(fallback).find((fn) => fn.name === "raster")?.body ?? "";
  assert.match(raster, /Self::raster_size\(size\)/, "size the backdrop raster from raster_size, not from the viewport");
});

const clockFreeGestures = ["third_party/gpui/gpui/src/gestures.rs"];

test("GPUI gesture recognizers and the scroll axis lock read time only from their caller", () => {
  const offenders = clockFreeGestures.filter((path) => wallClock.test(production(read(path))));
  assert.deepEqual(offenders, [], "take `now` from the caller (cx.background_executor().now()) so a test's clock, not a loaded machine, decides when a scroll gesture ends");
});

test("the gesture clock rule rejects the wall-clock wrappers it targets", () => {
  const wrapper = "pub fn filter(&mut self, delta: &mut Point<Pixels>) {\n    self.filter_at(delta, Instant::now())\n}\n#[cfg(test)]\nmod tests {\n    fn t() { let now = Instant::now(); }\n}\n";
  assert.match(production(wrapper), wallClock);
  assert.doesNotMatch(production(wrapper.replace("Instant::now()", "now")), wallClock);
});

const wallInstant = String.raw`(?:std\s*::\s*time\s*::\s*)?Instant\s*::\s*now\s*\(\s*\)`;

function wallClockFutures(text) {
  const code = withoutComments(text);
  const offenders = [];
  for (const sum of code.matchAll(new RegExp(String.raw`${wallInstant}\s*\+`, "g"))) {
    const line = code.slice(0, sum.index).split("\n").length;
    const bound = /\blet\s+(\w+)\s*=\s*$/.exec(code.slice(code.lastIndexOf("\n", sum.index) + 1, sum.index));
    if (!bound) {
      offenders.push(line);
      continue;
    }
    const name = bound[1];
    const rest = code.slice(code.indexOf(";", sum.index) + 1).split(/\bfn\s/)[0];
    const uses = [...rest.matchAll(new RegExp(String.raw`\b${name}\b`, "g"))].length;
    const waits = [...rest.matchAll(new RegExp(String.raw`${wallInstant}\s*[<>]=?\s*${name}\b|\b${name}\s*[<>]=?\s*${wallInstant}`, "g"))].length;
    if (uses !== waits) offenders.push(line);
  }
  return offenders;
}

test("race lab tests read the wall clock only as a wait deadline, never as a time handed to the app", () => {
  const lab = `${app}/race_lab`;
  const offenders = readdirSync(join(root, lab)).filter((name) => name.endsWith(".rs"))
    .flatMap((name) => wallClockFutures(read(`${lab}/${name}`)).map((line) => `${lab}/${name}:${line}`));
  assert.deepEqual(offenders, [], "move the app's injected clock with lab.hold_time() and HeldTime::advance instead of handing it Instant::now() + a delay, so a loaded runner cannot land work after the made-up time was taken");
});

test("the race lab wall-clock rule rejects made-up future times and allows wait deadlines", () => {
  const faked = "fn t(lab: &Lab) {\n    let later = Instant::now() + FILE_ICON_RETRY;\n    lab.app.file_icon_drawn_by(path, 16.0, draw, later);\n}\n";
  assert.deepEqual(wallClockFutures(faked), [2]);
  assert.deepEqual(wallClockFutures("fn t(lab: &Lab) {\n    lab.app.ask(std::time::Instant::now() + RETRY);\n}\n"), [2]);
  const deadline = "fn t() {\n    let deadline = std::time::Instant::now() + Duration::from_secs(5);\n    while !done() && Instant::now() < deadline {}\n    assert!(deadline > Instant::now());\n}\nfn u(later: Instant) { use_it(later); }\n";
  assert.deepEqual(wallClockFutures(deadline), []);
});

test("the file icon cache reads time only from the app's injected clock", () => {
  assert.doesNotMatch(production(read(`${app}/library_actions/file_icons.rs`)), wallClock,
    "take `now` from self.clock_now() so a race lab's held clock, not when the drawing thread's post lands, decides when a failed icon is retried");
});

const ownedElementState = /(?:\.|\bWindow::)with_(?:optional_)?element_state\s*(?:::<[\s\S]*?>)?\s*\(/;
const rustLiteral = /\bb?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.|[^'\\\n])'/g;
const ownedElementStateCalls = (text) => ownedElementState.test(production(text).replace(rustLiteral, (token) => token.replace(/[^\n]/g, " ")));

test("GPUI draws borrow element state in place instead of moving it out and back", () => {
  const offenders = rust("third_party/gpui/gpui/src").filter((path) => ownedElementStateCalls(read(path)));
  assert.deepEqual(offenders, [], "use Window::with_element_state_mut or with_optional_state_mut so drawing keeps the state in its box");
});

test("the element state rule rejects owned calls and allows borrowed ones", () => {
  const owned = "fn a(w: &mut Window) {\n    w.with_element_state::<Entity<Cache>, _>(id, |s, _| ((), s.unwrap()));\n    w.with_optional_element_state(id, |s, _| ((), s));\n}\n";
  assert.ok(ownedElementStateCalls(owned));
  assert.ok(ownedElementStateCalls(owned.replace("with_element_state::<Entity<Cache>, _>", "with_element_state_mut")));
  for (const qualified of [
    "fn a(w: &mut Window) { Window::with_element_state(w, id, |s: Option<u8>, _| ((), s.unwrap())); }\n",
    "fn a(w: &mut Window) { crate::Window::with_optional_element_state::<u8, _>(w, None, |s, _| ((), None)); }\n",
    "fn a(w: &mut Window) { Window::with_element_state::<Entity<Cache>, _>(w, id, |s, _| ((), s.unwrap())); }\n",
  ]) {
    assert.ok(ownedElementStateCalls(qualified), qualified);
  }
  const borrowed = "fn a(w: &mut Window) {\n    w.with_element_state_mut::<Entity<Cache>, _>(id, |s, _| ());\n    Window::with_element_state_mut(w, id, |s: &mut Option<u8>, _| ());\n    w.with_optional_state_mut(id, |s, _| ());\n}\n#[cfg(test)]\nmod tests {\n    fn t(w: &mut Window) { w.with_element_state(id, |s, _| ((), s.unwrap())); }\n}\n";
  assert.ok(!ownedElementStateCalls(borrowed));
  for (const literal of [
    'fn a() { let hint = "call window.with_element_state(id, f) instead"; }\n',
    'fn a() { let hint = r#"Window::with_optional_element_state(w, None, f)"#; }\n',
    'fn a() { panic!("reentrant call to .with_element_state::<S, _>(id)"); }\n',
  ]) {
    assert.ok(!ownedElementStateCalls(literal), literal);
  }
});

const toastTimersHome = `${ui}/popovers/toast.rs`;
const holdsToastStack = /\btoast_stack\s*:\s*(?:crate::popovers::toast::)?ToastStack\b/;
const usesToastTimers = /\btoast_timers\s*:\s*(?:crate::popovers::toast::)?ToastTimers\b/;
const armedDeadline = /\bdeadline\s*<=\s*\*?armed\b/;

function strayToastTimers(path, code) {
  if (path === toastTimersHome) return armedDeadline.test(code);
  return armedDeadline.test(code) || (holdsToastStack.test(code) && !usesToastTimers.test(code));
}

test("every toast stack expires and leaves through ToastTimers on the motion clock", () => {
  const offenders = rust(ui).filter((path) => strayToastTimers(path, production(read(path))));
  assert.deepEqual(offenders, [], "hold a crate::popovers::toast::ToastTimers beside each ToastStack so expiry and the leave wait for motion_clock::now_ms(), never an executor timer's armed deadline");
});

test("the toast timer rule rejects a window's own timers and the armed-deadline fallback", () => {
  const own = "struct V {\n    toast_timers: HashMap<u64, Task<()>>,\n    toast_stack: crate::popovers::toast::ToastStack,\n}\n";
  assert.ok(strayToastTimers(`${ui}/window/v.rs`, own));
  assert.ok(!strayToastTimers(`${ui}/window/v.rs`, own.replace("HashMap<u64, Task<()>>", "crate::popovers::toast::ToastTimers")));
  const fallback = "Some(deadline) if deadline <= now || armed.is_some_and(|armed| deadline <= armed) => deadline,";
  assert.ok(strayToastTimers(toastTimersHome, fallback));
  assert.ok(!strayToastTimers(toastTimersHome, fallback.replace(/ \|\| armed.*\) =>/, " =>")));
});

const stripClick = /\.click(?:_with)?\(\s*cx\s*,[^;]*?"strip-[^"]*"/g;

function unsettledStripClicks(code) {
  const settles = /\bsettle_strip\(\s*cx\s*\)\s*;\s*$/;
  return [...code.matchAll(stripClick)]
    .filter((click) => !settles.test(code.slice(0, click.index).replace(/[\w.]*$/, "")))
    .map((click) => click[0]);
}

function attributesBefore(text) {
  const attributes = [];
  let rest = text.trimEnd();
  while (rest.endsWith("]")) {
    let depth = 0;
    let at = rest.length - 1;
    for (; at >= 0; at -= 1) {
      if (rest[at] === "]") depth += 1;
      if (rest[at] === "[" && (depth -= 1) === 0) break;
    }
    if (at < 1 || rest[at - 1] !== "#") break;
    attributes.push(rest.slice(at - 1).replace(/\s+/g, " "));
    rest = rest.slice(0, at - 1).trimEnd();
  }
  return attributes;
}

const rustFnQualifiers = String.raw`(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+(?:"[^"]*"\s+)?)?`;
const rustFnDeclaration = new RegExp(String.raw`^\s*${rustFnQualifiers}fn\s+(\w+)`);

function rustFns(code) {
  const lines = code.split("\n");
  const starts = lines.flatMap((line, at) => {
    const named = rustFnDeclaration.exec(line);
    return named ? [{ name: named[1], at }] : [];
  });
  return starts.map(({ name, at }, index) => {
    const attributes = attributesBefore(lines.slice(index ? starts[index - 1].at + 1 : 0, at).join("\n"));
    const body = lines.slice(at, index + 1 < starts.length ? starts[index + 1].at : lines.length).join("\n");
    return { name, body, test: attributes.some((attribute) => /^#\[(?:gpui::)?test\b/.test(attribute)) };
  });
}

test("site permission writes invalidate cached frame autoplay decisions", () => {
  const mutator = /\.\s*(?:set_setting|sites\s*\(\s*\)\s*\.\s*reset)\s*\(/;
  for (const path of rust(app)) {
    const source = production(read(path));
    assert.doesNotMatch(source, /"ac_site_settings_(?:set|reset)"/, path);
    const code = maskLiterals(source);
    if (!mutator.test(code) && !/(?:\.\s*sites|\bset_private_choice)\s*\(/.test(code)) continue;
    for (const { name, body } of rustFns(code)) {
      if (/\bset_private_choice\s*\(/.test(body)) assert.match(body, /\.invalidate_autoplay\(\)/, path);
      const sites = matches(body, /\blet\s+(?:mut\s+)?(\w+)\s*=\s*[^;]+\.\s*sites\s*\(\s*\)\s*;/g);
      if (!mutator.test(body) && !sites.some((name) => new RegExp(String.raw`\b${name}\s*\.\s*reset\s*\(`).test(body))) continue;
      assert.equal(`${path}::${name}`, `${app}/site/changes.rs::write_site_setting`, "route site permission writes through write_site_setting");
      assert.match(body, /\.begin_site_change\(\)/);
    }
  }
  const site = maskLiterals(production(read(`${app}/site/changes.rs`)));
  assert.match(site, /fn begin_site_change\b[^{]*\{\s*self\.invalidate_autoplay\(\)/);
});

test("state_download forwards Chromium's last interrupt reason to the failure allowlist", () => {
  const functions = rustFns(maskLiterals(production(read(`${app}/events_pump.rs`))));
  const convert = functions.find(({ name }) => name === "state_download");
  assert.ok(convert);
  assert.match(convert.body, /\bfailure_reason:\s*download_failure_reason\(\s*state,\s*item\.error\.as_deref\(\)\s*,?\s*\)/);
});

const engineServiceArguments = () => {
  const sources = files("engine/chromium/src/chrome/browser/ardia", (path) => /\.(?:cc|h)$/.test(path)).map((path) => withoutComments(read(path)));
  const bodyAt = (code, start) => code.slice(start, code.indexOf("\n}", start));
  const helpers = new Map();
  for (const code of sources) {
    for (const { 1: name, index } of code.matchAll(/\b(\w+)\((?:const )?(?:ardia::)?(?:Args)?Call& call\b[^;{]*\{/g)) {
      helpers.set(name, `${helpers.get(name) ?? ""}${bodyAt(code, index)}`);
    }
  }
  const namesIn = (body, seen = new Set()) => {
    const names = Array.from(body.matchAll(/(?:\bcall\.\w+|\bFind\w*)\(\s*"(\w+)"/g), (found) => found[1]);
    for (const [helper, code] of helpers) {
      if (seen.has(helper) || !new RegExp(`\\b${helper}\\(\\*?call\\b`).test(body)) continue;
      seen.add(helper);
      names.push(...namesIn(code, seen));
    }
    return names;
  };
  const everyCall = Array.from(read("engine/chromium/src/chrome/browser/ardia/ac_engine.cc").matchAll(/\bargs_\.Find\w+\("(\w+)"\)/g), (found) => found[1]);
  const services = new Map();
  for (const code of sources) {
    for (const { 1: name, index } of code.matchAll(/^AC_(?:PROFILE|ARGS)_CALL\((\w+)/gm)) {
      services.set(name, new Set([...everyCall, ...namesIn(bodyAt(code, index))]));
    }
  }
  return services;
};

const objectNames = (code, from) => {
  const names = [];
  let depth = 0;
  for (let at = code.indexOf("{", from); at < code.length; at++) {
    if (code[at] === '"') {
      const text = /^"((?:\\[\s\S]|[^"\\])*)"(\s*:(?!:))?/.exec(code.slice(at));
      if (depth === 1 && text[2]) names.push(text[1]);
      at += text[1].length + 1;
    } else if ("{[(".includes(code[at])) depth++;
    else if ("}])".includes(code[at]) && --depth === 0) return names;
  }
  return names;
};

const sentServiceArguments = (code) => Array.from(code.matchAll(/"(ac_\w+)",\s*(?:&\w+,\s*)?(&?json!\(\{|args\b)/g), (found) => {
  if (found[2] !== "args") return { service: found[1], names: objectNames(code, found.index + found[0].length - 1) };
  const start = code.lastIndexOf("fn ", found.index);
  const before = code.slice(start, found.index);
  const setting = Array.from(before.matchAll(/\blet (?:mut )?args\b[^;]*;/g)).at(-1);
  if (!setting?.[0].includes("json!({")) return null;
  const names = Array.from(setting[0].matchAll(/json!\(\{/g), (object) => objectNames(setting[0], object.index));
  const later = Array.from(before.matchAll(/\bargs\["(\w+)"\]\s*=/g), (set) => set[1]);
  return { service: found[1], names: [...new Set([...names.flat(), ...later])] };
}).filter(Boolean);

test("every argument written at an engine service call is one the engine reads", () => {
  const services = engineServiceArguments();
  let compared = 0;
  const unread = files("crates", (path) => path.endsWith(".rs") && !/(?:^|\/)(?:mock|proofs|benches)(?:\/|\.rs$)|_?tests\.rs$/.test(path)).flatMap((path) =>
    sentServiceArguments(production(read(path))).flatMap(({ service, names }) => {
      if (!services.has(service)) return [`${path}: ${service} isn't in the engine sources`];
      compared++;
      return names.filter((name) => !services.get(service).has(name)).map((name) => `${path}: ${service} never reads ${name}`);
    }));
  assert.ok(compared > 60, `only ${compared} calls were compared`);
  assert.deepEqual(unread, []);
});

test("the app and the engine use the same names for every address and card field", () => {
  const engine = "engine/chromium/src/chrome/browser/ardia";
  const names = (code, pattern) => new Set(Array.from(code.matchAll(pattern), (found) => found[1]));
  const body = (path, start) => {
    const code = withoutComments(read(path));
    const at = code.indexOf(start);
    assert.ok(at >= 0, `${path} has no ${start}`);
    return code.slice(at, code.indexOf("\n}", at));
  };
  const reads = /\b(?:Find\w+|IntArg)\((?:\*dict, )?"(\w+)"\)/g;
  const fields = names(body(`${engine}/ac_autofill_internal.h`, "kAddressFields[]"), /\{"(\w+)",/g);
  const sent = (path, start) => {
    const code = body(path, start);
    return new Set([...objectNames(code, code.indexOf("json!({")), ...names(code, /\b(?:input|entry)\["(\w+)"\]\s*=/g)]);
  };
  const address = sent("crates/ardia-ui/src/settings/data.rs", "pub fn address_input(");
  const readsOfAddress = names(body(`${engine}/ac_autofill_edit.cc`, "AC_PROFILE_CALL(ac_autofill_save_address)"), reads);
  readsOfAddress.delete("address");
  assert.ok(fields.size > 5 && address.size > 5);
  assert.deepEqual([...address].sort(), [...new Set([...fields, ...readsOfAddress])].sort(), "an address field without its twin would be erased or ignored");
  const card = sent("crates/ardia-ui/src/settings/data.rs", "pub fn card_input(");
  const readsOfCard = names(body(`${engine}/ac_autofill_edit.cc`, "AC_PROFILE_CALL(ac_autofill_save_card"), reads);
  readsOfCard.delete("card");
  assert.ok(card.size > 3);
  assert.deepEqual([...card].sort(), [...readsOfCard].sort());
  const webkitCard = objectNames(withoutComments(read("crates/ardia-app/src/webkit/autofill/save.rs")).match(/let fields = json!\([\s\S]*?\);/)[0], 0);
  assert.deepEqual(webkitCard.filter((name) => !readsOfCard.has(name)), []);
  const importer = "crates/ardia-import-readers/src/lib.rs";
  const importedAddress = names(body(importer, "impl ImportedAddress {"), /\("(\w+)", &self\.\w+\)/g);
  assert.deepEqual([...importedAddress].sort(), [...fields].sort());
  const importedCard = sent(importer, "pub fn autofill_wire(");
  const readsOfImportedCard = names(body(`${engine}/ac_autofill_import.cc`, "std::optional<autofill::CreditCard> ToCard("), /\b(?:dict->FindString|IntArg)\((?:\*dict, )?"(\w+)"\)/g);
  assert.ok(importedCard.size > 3);
  const wire = body(importer, "pub fn autofill_wire(");
  assert.deepEqual(objectNames(wire, wire.lastIndexOf("json!({")).filter((name) => !engineServiceArguments().get("ac_autofill_import").has(name)), []);
  assert.deepEqual([...importedCard].filter((name) => !readsOfImportedCard.has(name)), []);
});

test("the argument check sees names in objects, later assignments and engine helpers", () => {
  assert.deepEqual(sentServiceArguments('fn a() { let mut args = json!({ "origin": x, "deep": { "inner": 1 } }); args["extra"] = y; call("ac_a", args); }'),
    [{ service: "ac_a", names: ["origin", "deep", "extra"] }]);
  assert.deepEqual(sentServiceArguments('fn b() { call("ac_b", json!({ "say": "a: \\"b\\"", "list": [1] })) }'), [{ service: "ac_b", names: ["say", "list"] }]);
  assert.deepEqual(sentServiceArguments('fn c() { let args = match tab { Some(tab) => json!({ "path": p, "tabId": tab }), None => json!({ "path": p }) }; call("ac_c", args); }'),
    [{ service: "ac_c", names: ["path", "tabId"] }]);
  const services = engineServiceArguments();
  assert.ok(services.get("ac_passwords_update").has("newPassword"));
  assert.ok(!services.get("ac_passwords_update").has("password"));
  assert.ok(services.get("ac_passwords_add").has("password"));
});

const faviconLinks = "engine/ardiacore-desktop/src/ardia/desktop/renderer/favicon_links.js";
const webkitPage = "crates/ardia-webkit/src/page/mod.rs";

function webkitFallbackPage(href) {
  const reports = [];
  const listeners = {};
  let changed;
  const window = {
    addEventListener(name, listener) { listeners[name] = listener; },
    setTimeout(fn) { fn(); },
    MutationObserver: class {
      constructor(callback) { changed = callback; }
      observe() {}
    },
  };
  window.top = window;
  const touch = href && {
    nodeName: "LINK", rel: "apple-touch-icon", href,
    getAttribute(name) { return this[name]; },
  };
  const links = touch ? [touch] : [];
  const head = { querySelectorAll: () => links, querySelector: () => links.find((link) => link.rel === "apple-touch-icon") };
  const location = { protocol: "https:", origin: "https://chat.example" };
  const watch = runInNewContext(read(faviconLinks), { window, document: { head, readyState: "complete" }, location });
  watch((url) => reports.push(url), true);
  const mutate = (target, attributeName, value) => {
    const oldValue = target[attributeName];
    target[attributeName] = value;
    changed([{ type: "attributes", target, attributeName, oldValue }]);
  };
  const replace = (...addedNodes) => {
    const removedNodes = links.splice(0, links.length, ...addedNodes);
    changed([{ type: "childList", removedNodes, addedNodes }]);
  };
  return { reports, listeners, touch, mutate, replace };
}

for (const touch of [null, "https://chat.example/touch.png"]) {
  test(`WebKit restores the ${touch ? "apple-touch-icon" : "/favicon.ico"} fallback on persisted pageshow`, () => {
    const { reports, listeners } = webkitFallbackPage(touch);
    const expected = touch ?? "https://chat.example/favicon.ico";
    listeners.pageshow({ persisted: false });
    assert.deepEqual(reports, [expected]);
    listeners.pageshow({ persisted: true });
    assert.deepEqual(reports, [expected, expected]);
  });
}

test("WebKit follows touch icon changes only while the page uses a fallback", () => {
  const { reports, touch, mutate, replace } = webkitFallbackPage("https://chat.example/touch.png");
  const fallback = "https://chat.example/favicon.ico";
  const badge = "https://chat.example/unread.png";
  assert.deepEqual(reports.splice(0), [touch.href]);
  mutate(touch, "href", badge);
  replace();
  replace(touch);
  mutate(touch, "rel", "stylesheet");
  mutate(touch, "rel", "APPLE-TOUCH-ICON");
  assert.deepEqual(reports.splice(0), [badge, fallback, badge, fallback, badge]);
  const icon = { ...touch, rel: "icon", href: "https://chat.example/ordinary.png" };
  replace(icon, touch);
  mutate(touch, "href", "https://chat.example/other.png");
  replace(touch);
  mutate(touch, "href", badge);
  assert.deepEqual(reports, [icon.href, ""]);
});

test("a loaded document reports icon removal, blank href and repeated links without a driver update", () => {
  const normal = "https://chat.example/favicon.ico";
  const badge = "data:image/png;base64,AAAA";
  const link = (rel, raw) => ({
    nodeName: "LINK", rel, raw,
    getAttribute(name) { return name === "rel" ? this.rel : this.raw; },
    get href() { return this.raw || "https://chat.example/"; },
  });
  for (const platform of ["mac", "linux", "windows", "webkit"]) {
    const icon = link("shortcut ICON", normal);
    const touch = link("apple-touch-icon", "https://chat.example/touch.png");
    const links = [touch, icon];
    const reports = [];
    let changed;
    let pending;
    const window = {
      addEventListener() {},
      webkit: { messageHandlers: { ardia: { postMessage: (json) => reports.push(JSON.parse(json).data.icons[0] ?? "") } } },
      setTimeout(fn) { assert.equal(pending, undefined); pending = fn; },
      MutationObserver: class {
        constructor(callback) { changed = callback; }
        observe(head, options) { assert.ok(options.childList && options.attributes && options.attributeFilter.includes("href")); }
      },
    };
    window.top = window;
    const head = { querySelectorAll: () => links, querySelector: () => touch };
    const post = (kind, json) => {
      assert.equal(kind, "faviconLinks");
      reports.push(JSON.parse(json).url);
    };
    const context = {
      window, post, document: { head, readyState: "complete" }, location: { protocol: "https:" },
      ardiaPeekSend(json) { const { kind, data } = JSON.parse(json); post(kind, JSON.stringify(data)); },
    };
    const adapter = {
      mac: ["crates/ardia-engine/src/page_script.rs", /r#"(\(url => post[\s\S]*?;) return "#/],
      linux: ["engine/ardiacore-linux/src/ardia/linux/renderer/ac_linux_page_agent.cc", /R"\((\(url => post[\s\S]*?;) return \)"/],
      windows: ["scripts/windows/engine/src/ardia/win/renderer/win_page_agent.cc", /R"\((\(url => globalThis\.ardiaPeekSend[\s\S]*?;)\)"/],
      webkit: [webkitPage, /r#"(\(url => window\.webkit[\s\S]*?;)"#/],
    }[platform];
    runInNewContext(read(faviconLinks) + block(read(adapter[0]), adapter[1], platform), context);
    const flush = () => { pending(); pending = undefined; };
    const set = (href) => {
      icon.raw = href;
      changed([{ type: "attributes", attributeName: "href", target: icon }]);
      flush();
    };
    changed([{ type: "attributes", attributeName: "href", target: touch }]);
    assert.equal(pending, undefined);
    set(badge);
    set(normal);
    assert.deepEqual(reports.splice(0), platform === "webkit" ? [normal, badge, normal] : [badge, normal]);
    set(normal);
    set("");
    set(badge);
    links.pop();
    changed([{ type: "childList", removedNodes: [icon], addedNodes: [] }]);
    flush();
    assert.deepEqual(reports.splice(0), [normal, "", badge, ""]);
    links.push(icon);
    changed([{ type: "childList", removedNodes: [], addedNodes: [icon] }]);
    flush();
    const other = link("icon", normal);
    links.unshift(other);
    links.pop();
    changed([{ type: "childList", removedNodes: [icon], addedNodes: [other] }]);
    flush();
    assert.deepEqual(reports, [badge, normal]);
  }
});

test("all desktop page channels forward missing driver updates and revalidate icon bytes", () => {
  const linux = "engine/ardiacore-linux/src/ardia/linux";
  const win = "scripts/windows/engine/src/ardia/win";
  for (const file of ["crates/ardia-engine/src/page_script.rs", webkitPage]) {
    const include = block(read(file), /include_str!\(\s*"([^"]+favicon_links\.js)"\s*\)/, file);
    assert.equal(posix.join(posix.dirname(file), include), faviconLinks);
  }
  for (const file of [linux + "/renderer/ac_linux_page_agent.cc", win + "/renderer/win_page_agent.cc"]) {
    assert.match(read(file), /kFaviconLinks,[\s\S]*?"faviconLinks"/);
  }
  assert.match(read(linux + "/ac_linux_page_channel.cc"), /case LinuxPageMessageKind::kFaviconLinks:[\s\S]*?tab->Send\("favicon",/);
  assert.match(read(win + "/page_links.cc"), /"faviconLinks" && frame->IsInPrimaryMainFrame\(\)[\s\S]*?tab->Send\("favicon",/);
  assert.match(read("crates/ardia-engine/src/bridge_event.rs"), /"pageMessage" if event\["kind"\] == "faviconLinks"[\s\S]*?EngineEvent::FaviconChanged/);
  for (const file of ["engine/ardiacore/src/ardia/core/ac_icon_fetch.mm", "engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_profile_ops.cc"]) {
    assert.match(read(file), /request->load_flags = net::LOAD_VALIDATE_CACHE;/);
  }
});

test("WebKit and Chromium validate inline favicon prefixes without changing the payload", () => {
  const bridge = production(read("crates/ardia-engine/src/bridge_event.rs"));
  const webkit = production(read(webkitPage));
  for (const receiver of [bridge, webkit]) {
    assert.doesNotMatch(receiver, /\.(?:starts_with|strip_prefix)\("data:image\/"\)/);
  }
  assert.match(bridge, /!is_favicon_link\(url\)/);
  assert.match(webkit, /ardia_engine::bridge_event::is_favicon_link\(icon\)/);
  const check = rustFns(bridge).find(({ name }) => name === "is_favicon_link");
  assert.match(check.body, /\.eq_ignore_ascii_case\(/);
  assert.doesNotMatch(check.body, /url\.to_(?:ascii_)?lowercase\(/);
});

test("a live favicon report can replace cached pixels even at the same URL", () => {
  const body = (path, name) => {
    const fn = rustFns(maskLiterals(production(read(path)))).find((item) => item.name === name);
    assert.ok(fn, name);
    return fn.body;
  };
  const report = body(`${app}/events_pump.rs`, "favicon_for_tab");
  assert.doesNotMatch(report, /if\s+already\s*\{\s*return|if\s+\w+\.url\.as_deref\(\)\s*==[^{}]*\{\s*return/, "URL equality does not imply equal pixels");
  const pending = report.indexOf("self.cached_icon_theme(");
  const apply = report.indexOf("self.set_icon_theme(", pending);
  assert.ok(pending >= 0 && apply > pending, "apply the cached or pending theme");
  for (const request of ["self.refresh_icon(", "self.request_icon("]) {
    const start = report.indexOf(request);
    assert.ok(start > apply, `set the pending theme before ${request} can complete inline`);
    assert.doesNotMatch(report.slice(pending, start), /\breturn\b/, "a cached theme cannot suppress a live refresh");
    assert.doesNotMatch(report.slice(start), /self\.set_icon_theme\(/, "preserve the result of an inline completion");
  }
  const settled = body(`${app}/icon_loader.rs`, "icon_settled");
  const settle = body(`${app}/favicons.rs`, "settle");
  assert.match(settled, /let refresh = bridge\.icons\.settle\(/);
  assert.match(settle, /None if refresh\.is_some\(\) => \{\}[\s\S]*self\.failed\.insert\(/, "a queued refresh must survive a failed fetch before backoff applies");
  assert.match(settled, /apply_settled_icon_theme\([\s\S]*self\.refresh_icon\(/, "finish applying the older result before starting a queued refresh");
  const refresh = body(`${app}/icon_loader.rs`, "refresh_icon");
  assert.match(refresh, /\.fetch_remote_icon\(/, "a changed icon must bypass the disk cache");
  assert.doesNotMatch(refresh, /\.load_stored_icon\(/);
});

test("an explicit favicon clear cannot restore the last badge from pin or page history", () => {
  const observer = read("engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_tab_observer.cc");
  const update = block(observer, /void DesktopTabObserver::OnFaviconUpdated\(([\s\S]*?)\n}/, "desktop favicon observer");
  assert.doesNotMatch(update, /if\s*\(!icon_url\.is_valid\(\)\)\s*\{?\s*return/);
  const pinned = production(read(`${ui}/primitives/favicon/pinned_site_icons.rs`));
  const tile = rustFns(pinned).find(({ name }) => name === "pinned_tile_face");
  assert.doesNotMatch(tile.body, /\.remove\(&tab\.id\)|known\.icon\.map\(face\)/);
  assert.match(tile.body, /return Some\(face\(known\.icon(?:\.clone\(\))?\)\)/, "a cleared pin still represents its home site on redirects");
  const remember = rustFns(production(read(`${state}/tabs/pins.rs`))).find(({ name }) => name === "remember_pinned_favicon");
  assert.match(remember.body, /if icon\.is_none\(\) && !self\.favicon_cleared\(\)/, "an explicit clear records a cleared home icon");
  const chrome = production(read(`${ui}/window/chrome.rs`));
  assert.match(chrome, /if face\.icon\.is_none\(\)\s*\{\s*return face\.favicon;/, "a cleared home mark bypasses history");
  const icons = production(read(`${ui}/primitives/favicon/page_icon.rs`));
  assert.match(icons, /if tab\.favicon_cleared\(\)\s*\{\s*return favicon;/);
});

test("page scroll bars are set before the first window or page opens", () => {
  const fn = rustFns(maskLiterals(production(read(`${app}/reconcile.rs`)))).find(({ name }) => name === "reconcile_in");
  assert.ok(fn, "reconcile_in");
  const applied = fn.body.indexOf("self.apply_page_scroll_bars(");
  const opens = fn.body.indexOf("self.open_new_windows(");
  assert.ok(applied >= 0 && opens >= 0, "reconcile_in sets the scroll bars and opens windows");
  assert.ok(applied < opens, "a page drawn before the setting applies flashes the classic scroll bar at launch");
});

test("tab switch echoes and side effects cannot force a second reconcile", () => {
  const body = (path, name) => {
    const fn = rustFns(maskLiterals(production(read(`${app}/${path}.rs`)))).find((item) => item.name === name);
    assert.ok(fn, name);
    return fn.body;
  };
  const pump = body("coordinator/pump", "pump");
  assert.match(pump, /if\s+self\.take_dirty\(\)\s*&&\s*self\.is_started\(\)\s*\{\s*self\.reconcile_showing_windows_first\(\)/);
  assert.match(body("coordinator/pump", "event_needs_reconcile"), /EngineEvent::TabActivated\s*\{[^}]*\}\s*=>\s*false/);
  const beforeWaiting = body("reconcile", "show_window_tabs").split("WindowTabs::Waiting")[0];
  assert.match(beforeWaiting, /\.drop_stale_switch\(&window\.id,\s*window\.active_tab\(\)\)/, "retire stale tickets even when the next page is not live");
  assert.match(body("reconcile", "drop_stale_switch"), /spend_tab_switch\(&mut bridge,\s*window_id,\s*None,\s*active\)/, "keep the current visit's ticket");
  const activation = body("reconcile", "activate_engine_tab");
  assert.match(activation, /Err\([^)]+\)\s*=>\s*\{[\s\S]*?\.mark_dirty\(\)/, "retry a refused activation on both switch paths");
  for (const [path, name] of [
    ["app_icon_theme", "sync_app_icon_on_update"],
    ["app_icon_theme", "sync_app_icon_on_stale"],
    ["cli_active_tab", "report_cli_active_tab"],
    ["reconcile", "schedule_deferred_activate"],
    ["coordinator/pump", "post_deferred_activate"],
  ]) {
    assert.doesNotMatch(body(path, name), /\.(?:post|post_under|later_under|reconcile)\s*\(/, name);
  }
});

function clocklessStripTests(code) {
  const fns = rustFns(code);
  const byName = new Map(fns.map((fn) => [fn.name, fn]));
  const calls = (fn) => [...fn.body.slice(fn.body.indexOf("(")).matchAll(/\b(\w+)\s*\(/g)]
    .map((call) => byName.get(call[1]))
    .filter((callee) => callee && callee !== fn);
  const reaches = (fn, found, seen = new Set()) => {
    if (seen.has(fn)) return false;
    seen.add(fn);
    return found(fn.body) || calls(fn).some((callee) => reaches(callee, found, seen));
  };
  const presses = (body) => new RegExp(stripClick.source).test(body);
  const forwardsAStripSelector = (fn) => /"strip-/.test(fn.body) && reaches(fn, (body) => /\.click(?:_with)?\(\s*cx\s*,\s*[a-z_]\w*\s*[,)]/.test(body));
  const steps = (body) => /\bSteppedClock::start\(\)/.test(body);
  return fns
    .filter((fn) => fn.test && (reaches(fn, presses) || forwardsAStripSelector(fn)) && !reaches(fn, steps))
    .map((fn) => `${fn.name}: no SteppedClock`);
}

const stripClickProblems = (code) => [...unsettledStripClicks(code), ...clocklessStripTests(code)];

test("the unsettled strip click check wants a settled strip right before the press", () => {
  assert.deepEqual(unsettledStripClicks("browser.settle_strip(cx);\n    browser.click(cx, \"strip-tab-count\");"), []);
  assert.deepEqual(unsettledStripClicks("f.browser.click(cx, \"strip-group-close\");"), [".click(cx, \"strip-group-close\""]);
  assert.deepEqual(unsettledStripClicks("browser.click(cx, selector(\"strip-close\", &playing));"), [".click(cx, selector(\"strip-close\""]);
  assert.deepEqual(unsettledStripClicks("b.click(cx, &format!(\"strip-tab:{tab}\"));"), [".click(cx, &format!(\"strip-tab:{tab}\""]);
  assert.deepEqual(unsettledStripClicks("browser.settle_strip(cx);\nbrowser.click(cx, key(\"strip-tab\", &t));"), []);
  assert.deepEqual(unsettledStripClicks("browser.settle_strip(cx);\nbrowser.click_with(cx, \"strip-tab\", m);"), []);
  assert.deepEqual(unsettledStripClicks("browser.click(cx, name);\nlet s = \"strip-tab\";"), []);
  assert.deepEqual(unsettledStripClicks("browser.click(cx, \"group-close\");"), []);
});

test("the strip clock check wants each pressing test to start its own SteppedClock", () => {
  const press = "    browser.settle_strip(cx);\n    browser.click(cx, \"strip-tab-count\");\n";
  const borrowed = `#[gpui::test]\nfn steps_but_never_presses(cx: &mut TestAppContext) {\n    let _clock = SteppedClock::start();\n}\n\n#[gpui::test]\nfn presses_without_a_clock(cx: &mut TestAppContext) {\n${press}}\n`;
  assert.deepEqual(clocklessStripTests(borrowed), ["presses_without_a_clock: no SteppedClock"]);
  const own = `#[gpui::test]\nfn presses_on_its_clock(cx: &mut TestAppContext) {\n    let _clock = SteppedClock::start();\n${press}}\n`;
  assert.deepEqual(clocklessStripTests(own), []);
  const helpers = `fn open(cx: &mut TestAppContext) -> World {\n    let clock = SteppedClock::start();\n    World { clock }\n}\n\nimpl World {\n    fn press_count(&self, cx: &mut TestAppContext) {\n    ${press.trim()}\n    }\n}\n\n#[gpui::test]\nfn presses_through_helpers(cx: &mut TestAppContext) {\n    let w = open(cx);\n    w.press_count(cx);\n}\n\n#[gpui::test]\nfn presses_through_a_helper_without_open(cx: &mut TestAppContext) {\n    let w = World::default();\n    w.press_count(cx);\n}\n`;
  assert.deepEqual(clocklessStripTests(helpers), ["presses_through_a_helper_without_open: no SteppedClock"]);
  const spaced = `#[gpui::test]\n\nfn presses_after_a_blank_line(cx: &mut TestAppContext) {\n${press}}\n`;
  assert.deepEqual(clocklessStripTests(spaced), ["presses_after_a_blank_line: no SteppedClock"]);
  assert.deepEqual(clocklessStripTests(`#[gpui::test]\n\n#[cfg(target_os = "macos")]\n\nfn steps_after_blank_lines(cx: &mut TestAppContext) {\n    let _clock = SteppedClock::start();\n${press}}\n`), []);
  const multiline = `#[gpui::test]\n#[cfg(any(\n    target_os = "macos",\n    target_os = "linux"\n))]\nfn presses_under_a_multiline_cfg(cx: &mut TestAppContext) {\n${press}}\n`;
  assert.deepEqual(clocklessStripTests(multiline), ["presses_under_a_multiline_cfg: no SteppedClock"]);
  const forwarded = `fn mute_through(browser: &Browser, cx: &mut TestAppContext, name: &'static str) {\n    browser.click(cx, name);\n}\n\n#[gpui::test]\nfn forwards_a_strip_selector(cx: &mut TestAppContext) {\n    mute_through(&browser, cx, selector("strip-pin-mute", &tab));\n}\n\n#[gpui::test]\nfn forwards_a_tile_selector(cx: &mut TestAppContext) {\n    mute_through(&browser, cx, selector("tile-mute", &tab));\n}\n`;
  assert.deepEqual(clocklessStripTests(forwarded), ["forwards_a_strip_selector: no SteppedClock"]);
  assert.deepEqual(clocklessStripTests(`#[test]\nfn presses_nothing() {\n    browser.click(cx, \"group-close\");\n}\n`), []);
});

test("UI tests press top-strip controls only once the strip rests on a stepped clock", () => {
  const offenders = files(`${ui}/tests`, (path) => path.endsWith(".rs"))
    .flatMap((path) => stripClickProblems(withoutComments(read(path))).map((problem) => `${path}: ${problem}`));
  assert.deepEqual(offenders, [], "start a SteppedClock in each test that presses a strip-* control (directly or through a helper it calls) and call browser.settle_strip(cx) right before the click, so a loaded machine cannot glide the strip between the click's aim and its press");
});

test("helpers that advance sidebar motion measure deadlines on the same clock", () => {
  const helpers = rustFns(maskLiterals(withoutComments(read(`${ui}/tests/support.rs`))));
  for (const { name, body } of helpers) {
    if (/\bmotion_clock::advance\b/.test(body)) assert.doesNotMatch(body, /\bInstant\s*::\s*now\b|\.elapsed\s*\(/, name);
  }
});

test("UI tests sample sidebar pager animations on a stepped clock", () => {
  const samples = /\bpager::(?:paging|settling|pager_position)\s*\(|\bwith_pager\s*\([^;]*?\.animating\s*\(/;
  const steps = /\b(?:SteppedClock::start|motion_clock::step_by_hand)\s*\(/;
  const offenders = files(`${ui}/tests`, (path) => path.endsWith(".rs")).flatMap((path) => {
    const code = maskLiterals(withoutComments(read(path)));
    if (!samples.test(code)) return [];
    return rustFns(code).flatMap(({ test, name, body }) => {
      const first = body.search(samples);
      return test && first >= 0 && !steps.test(body.slice(0, first)) ? [`${path}::${name}`] : [];
    });
  });
  assert.deepEqual(offenders, [], "start a SteppedClock before testing whether a sidebar page is still moving");
});

test("UI window-rect hit tests never pick from an unordered HashMap", () => {
  const offenders = rust(ui).filter((path) => {
    const code = production(read(path)).replace(/\s+/g, "");
    return /HashMap<(?:WindowId,(?:ScreenRect,?>|Bounds<)|String,ScreenRect,?>)/.test(code) &&
      /\.(?:iter|values)\(\)\.find(?:_map)?\(/.test(code);
  });
  assert.deepEqual(offenders, []);
});

const forwardedClickCount = /\bclick_count:\s*[\w.]+\.click_count\s*,/g;
const readsClickCount = (code) => /\.click_count\b/.test(code.replace(forwardedClickCount, ""));
const ownClickChains = new Set([`${ui}/click_chain.rs`, `${ui}/sidebar/header.rs`, `${ui}/primitives/text_input.rs`]);

test("UI double-click handlers count clicks per target through click_chain", () => {
  const offenders = rust(ui).filter((path) => !ownClickChains.has(path) && readsClickCount(production(read(path))));
  assert.deepEqual(offenders, [], "use click_chain::down or click_chain::click so a press on another row or button never completes a double click (#8581)");
});

test("the click chain rule rejects the raw double-click reads it targets", () => {
  for (const code of ["if event.click_count == 2 {", "if event.click_count() >= 2 {", "2 == event.click_count", "match event.click_count {", "let clicks = click.down.click_count;"]) {
    assert.ok(readsClickCount(code), code);
  }
  for (const code of ["click_count: event.click_count,", "click_count: 2,", "if crate::click_chain::down(&target, event, window) == 2 {"]) {
    assert.ok(!readsClickCount(code), code);
  }
});

test("native traffic lights scale both center coordinates before subtracting the fixed radius", () => {
  const source = maskLiterals(production(read(`${ui}/primitives/theme_bridge.rs`)));
  const body = functionBody(source, "traffic_light_origin")?.replace(/\s+/g, "");
  assert.ok(body, "traffic_light_origin exists");
  for (const axis of [0, 1]) {
    assert.ok(body.includes(`crate::scale::px(center[${axis}])-`), "scale each axis before subtracting the AppKit radius");
  }
  assert.doesNotMatch(body, /(?<!scale::)px\(center\[/);
});

test("sidebar headers and tab strips take full screen from the live window frame", () => {
  const files = ["header.rs", "tab_strip.rs"].map((name) => `${ui}/sidebar/${name}`);
  const stale = files.filter((path) => /\.\s*is_full_screen\s*\(/.test(maskLiterals(production(read(path)))));
  assert.deepEqual(stale, [], "use c.layout.window_frame instead of persisted full screen state");
});

const drawsCaptionButtons = /caption_buttons::(?:caption_buttons|window_controls|window_controls_at|strip_peek_window_controls|corner_captions)\(/;

test("a server decoration alone never decides who supplies Linux window buttons", () => {
  const source = maskLiterals(production(read(`${ui}/window/caption_buttons.rs`)));
  const title = functionBody(source, "titled_by_desktop");
  assert.ok(title);
  assert.doesNotMatch(title, /^\{\s*window\.window_decorations\(\)\s*==\s*Decorations::Server\s*\}$/, "Wayland can negotiate Server without drawing a title bar");
  for (const name of ["sides", "placement", "metrics_of"]) {
    const body = functionBody(source, name);
    assert.ok(body, name);
    assert.doesNotMatch(body, /\bDecorations::Server\b|\.window_decorations\s*\(/, `${name} must follow the shared WindowFrame policy`);
  }
});

test("every UI window that draws caption buttons redraws when the desktop's button layout changes", () => {
  const drawing = rust(ui).filter((path) => !path.endsWith("/window/caption_buttons.rs") && drawsCaptionButtons.test(production(read(path))));
  assert.ok(drawing.length >= 3, `expected the browser, Settings and Little Ardia windows to draw caption buttons, found ${drawing}`);
  const deaf = drawing.filter((path) => !/\.observe_button_layout_changed\(/.test(production(read(path))));
  assert.deepEqual(deaf, []);
  const scale = production(read(`${ui}/scale.rs`));
  assert.match(scale, /caption_buttons::set_desktop_layout\(\s*cx\.button_layout\(\)\s*\)/, "scale::sync reads the desktop's button layout");
});

const tabPromptWiring = [
  ["draws the tab's page prompts", /\bsite::render::page_layer\(/],
  ["answers prompt presses", /\bMsg::Site\(/],
  ["redraws when a prompt arrives", /\bHostTopics::SITE\b/],
];
const missingTabPrompts = (source) => {
  const code = production(source);
  if (!/\bweb_slot\(/.test(code)) return [];
  return tabPromptWiring.filter(([, pattern]) => !pattern.test(code)).map(([need]) => need);
};

test("every UI window that shows a tab's page also shows and answers that tab's prompts", () => {
  const pages = rust(ui).filter((path) => !path.endsWith("/content/web_slot.rs") && /\bweb_slot\(/.test(production(read(path))));
  assert.ok(pages.length >= 2, `expected the browser and Little Ardia windows to show pages, found ${pages}`);
  const dropping = pages.flatMap((path) => missingTabPrompts(read(path)).map((need) => `${path} never ${need}`));
  assert.deepEqual(dropping, [], "route the window through site::render::page_layer, Msg::Site and HostTopics::SITE so prompts never wait for a hand-off");
});

test("the tab prompt rule rejects a page window that drops prompts", () => {
  assert.deepEqual(missingTabPrompts("fn render() { web_slot(&chrome, tab, page); }"), [
    "draws the tab's page prompts",
    "answers prompt presses",
    "redraws when a prompt arrives",
  ]);
  assert.deepEqual(missingTabPrompts("fn render() { web_slot(c); crate::site::render::page_layer(c); }\nfn handle() { Msg::Site(m) => {} }\nconst T: u8 = HostTopics::SITE;"), []);
  assert.deepEqual(missingTabPrompts("fn render() { crate::content::web_slot::page_hole(0.0); }"), []);
  assert.deepEqual(missingTabPrompts("#[cfg(test)]\nmod tests {\n    fn probe() { web_slot(c); }\n}\n"), []);
});

const rawPageTintReads = (source) => {
  const code = maskLiterals(production(source));
  return fnBodies(code)
    .filter(({ body }) => /\.theme_color\b/.test(body))
    .map(({ name }) => name)
    .filter((name, at, all) => all.indexOf(name) === at);
};
const hueOnlyPageTints = { [`${ui}/popovers/menu_items.rs`]: ["group_site_color"] };

test("chrome tints a page's colour through Adaptive Dark Mode, never the raw theme_color", () => {
  const offenders = rust(ui).flatMap((path) =>
    rawPageTintReads(read(path))
      .filter((name) => !(hueOnlyPageTints[path] ?? []).includes(name))
      .map((name) => `${path}::${name}`));
  assert.deepEqual(offenders, [], "read a tab's tint with ardia_state::adaptive_dark::page_tint so a darkened page never leaves a light toolbar (#8761)");
});

test("the page tint rule rejects the raw reads it targets", () => {
  assert.deepEqual(rawPageTintReads("fn ink(tab: &Tab) -> Option<RgbaColor> {\n    tab.live.theme_color\n}"), ["ink"]);
  assert.deepEqual(rawPageTintReads("fn backdrop(tab: &Tab) {\n    let theme = tab\n        .live\n        .theme_color\n        .filter(|_| true);\n}"), ["backdrop"]);
  assert.deepEqual(rawPageTintReads("fn ink(c: &Chrome, tab: &Tab) {\n    ardia_state::adaptive_dark::page_tint(c.state, tab, dark);\n}"), []);
  assert.deepEqual(rawPageTintReads("fn f() {\n    let note = \"tab.live.theme_color\";\n}\n#[cfg(test)]\nmod tests {\n    fn t() { tab.live.theme_color; }\n}"), []);
});

const siteLetterCallers = (source) => {
  const code = maskLiterals(production(source));
  const fns = fnBodies(code);
  return [...code.matchAll(/(?<!\bfn\s+)\btile_letter_of\s*\(/g)]
    .map((match) => enclosingFn(fns, match.index))
    .filter((name, at, all) => all.indexOf(name) === at);
};
const siteLetterOwners = {
  [`${ui}/sidebar/tile_letters.rs`]: ["pinned_site_letter"],
};

test("a Top App's letter names its pinned site through pinned_site_letter, never the tab's current address", () => {
  const offenders = rust(ui).flatMap((path) =>
    siteLetterCallers(read(path))
      .filter((name) => !(siteLetterOwners[path] ?? []).includes(name))
      .map((name) => `${path}::${name}`));
  assert.deepEqual(offenders, [], "draw a tab's tile letter with tile_letters::tile_letters_of or pinned_site_letter so a tile sent to a sign-in site keeps its pinned site's letter (#8648)");
  assert.deepEqual(Object.entries(siteLetterOwners).flatMap(([path, names]) =>
    names.filter((name) => !siteLetterCallers(read(path)).includes(name)).map((name) => `${path}::${name}`)), [], "remove unused site letter owners");
});

test("the site letter rule rejects the raw address reads it targets", () => {
  assert.deepEqual(siteLetterCallers("fn dock(tab: &Tab) -> String {\n    tile_letters::tile_letter_of(&tab.url, &tab.title)\n}"), ["dock"]);
  assert.deepEqual(siteLetterCallers("pub fn tile_letter_of(url: &str, title: &str) -> String {\n    String::new()\n}"), []);
  assert.deepEqual(siteLetterCallers("fn dock(tab: &Tab) -> String {\n    tile_letters_of(tab)\n}"), []);
  assert.deepEqual(siteLetterCallers("fn f() {\n    let note = \"tile_letter_of(&tab.url)\";\n}\n#[cfg(test)]\nmod tests {\n    fn t() { tile_letter_of(\"\", \"\"); }\n}"), []);
});

const rawPageTop = /\b(?:page|pane|viewport)\.y\s*\+\s*(?:(?:\w+::)*[A-Z][A-Z\d_]*\b|\d)/g;
const rawPageTopLines = (source) => {
  const code = production(source);
  return [...code.matchAll(rawPageTop)].map((match) => code.slice(0, match.index).split("\n").length);
};

test("page overlays measure their top from below the window buttons' corner plate", () => {
  const violations = rust(ui).flatMap((path) => rawPageTopLines(read(path)).map((line) => `${path}:${line}`));
  assert.deepEqual(violations, [], "anchor page-top overlays with caption_buttons::page_top_clear_of_corner or top_below_corner_plate");
});

test("the corner plate rule rejects the raw page-top anchors it targets", () => {
  assert.deepEqual(rawPageTopLines("fn bar() {\n    let top = page.y + FIND_TOP;\n}\n"), [2]);
  assert.deepEqual(rawPageTopLines(".top(px(self.page.y + panel::POPOVER_MARGIN))"), [1]);
  assert.deepEqual(rawPageTopLines(".top(px(pane.y + space::L))"), [1]);
  assert.deepEqual(rawPageTopLines(".top(px(page.y + 12.0))"), [1]);
  assert.deepEqual(rawPageTopLines("let edge = top_below_corner_plate(plate, left, width, page.y);\nedge + FIND_TOP"), []);
  assert.deepEqual(rawPageTopLines("page.y + page.h - space::S"), []);
  assert.deepEqual(rawPageTopLines("#[cfg(test)]\nmod tests {\n    fn probe() { page.y + 130.0; }\n}\n"), []);
});

function unbudgetedRows(source, horizontalByDefault = false) {
  const code = production(source).replace(/"(?:\\[\s\S]|[^"\\])*"/g, '""');
  return [...code.matchAll(/\bdiv\(\)/g)].flatMap((match) => {
    let end = match.index + match[0].length;
    const methods = new Set();
    for (;;) {
      const method = /\s*\.(\w+)\(/y;
      method.lastIndex = end;
      const call = method.exec(code);
      if (!call) break;
      const args = expressionAt(code, method.lastIndex - 1);
      if (!args) break;
      methods.add(call[1]);
      end = method.lastIndex + args.length - 1;
    }
    const horizontal = methods.has("flex_row") ||
      (horizontalByDefault && methods.has("flex") && methods.has("children") && !methods.has("flex_col"));
    const bounded = ["w", "w_full", "max_w", "overflow_hidden", "overflow_x_hidden", "overflow_x_scroll"].some((name) => methods.has(name));
    return methods.has("flex_none") && horizontal && !bounded ? [code.slice(0, match.index).split("\n").length] : [];
  });
}

test("sidebar and toolbar rows reserve width or clip horizontal overflow", () => {
  const filesToCheck = [...rust(`${ui}/sidebar`), ...rust(`${ui}/content`)];
  const violations = filesToCheck.flatMap((path) => {
    const header = /\/(?:header|toolbar)\.rs$/.test(path);
    return unbudgetedRows(read(path), header).map((line) => `${path}:${line}`);
  });
  assert.deepEqual(violations, []);
});

const opaqueWhite = new RegExp(String.raw`^(?:(?:(?:::)?gpui::)?(?:(?:Hsla::)?white\(\)|rgb\(\s*0x[fF]{6}\s*\)|rgba\(\s*0x[fF]{8}\s*\))|(?:(?:crate::primitives::theme_bridge::)?hsla\(\s*)?(?:(?:ardia_theme::)?RgbaColor::WHITE)(?:\s*,?\s*\))?)(?:\.into\(\))?$`);
const surfaceCalls = /\.(?:bg|attach|set_background)\s*\(/g;
const rustLiterals = /\bb?r(#*)"[\s\S]*?"\1|b?"(?:\\[\s\S]|[^"\\])*"|b?'(?:\\.|[^'\\\n])'/g;
const letHeads = /\blet\s+(?:mut\s+)?(\w+)\s*(?::[^=;]*)?=(?![=>])/g;
const assignments = /(?<![\w.:])(\w+)\s*=(?![=>])/g;

const maskLiteralsCache = new Map();
const maskLiterals = (code) => {
  let masked = maskLiteralsCache.get(code);
  if (masked === undefined) {
    masked = code.replace(rustLiterals, (token) => token.replace(/[^\n]/g, " "));
    maskLiteralsCache.set(code, masked);
  }
  return masked;
};

function checkTargetOs(paths, limits, source = read) {
  const counts = new Map();
  for (const path of paths) {
    if (path.startsWith(`${ui}/`)) continue;
    const text = source(path);
    const code = path.endsWith(".rs") ? maskLiterals(withoutComments(text.replace(/\\(?=\r?\n)/g, " "))) : text;
    const count = code.match(/^.*\btarget_os\b.*$/gm)?.length ?? 0;
    if (count) counts.set(path, count);
  }
  const problems = [];
  for (const path of new Set([...counts.keys(), ...Object.keys(limits)])) {
    const count = counts.get(path) ?? 0;
    const limit = limits[path] ?? 0;
    if (count > limit) problems.push(`${path} has ${count} target_os lines, allowed ${limit}`);
    if (count < limit) problems.push(`${path} dropped to ${count}, lower targetOsLines in scripts/gpui-invariants-baseline.json`);
  }
  assert.deepEqual(problems, [], "Route OS behavior through platform/{macos,linux,windows}.rs or ardia_platform::OsKind");
}

test("target_os stays confined to existing platform routers and dependency tables", () => {
  const paths = execFileSync("git", ["grep", "--untracked", "-Ilz", "-e", "target_os", "--", "crates/"], { cwd: root, encoding: "utf8" })
    .split("\0").filter(Boolean).sort();
  checkTargetOs(paths, baseline.targetOsLines);
});

test("the target_os ratchet rejects new and growing routers and requires shrinking stale limits", () => {
  const path = "crates/demo/tests/integration.rs";
  const gate = '#[cfg(target_os = "macos")]\n';
  const check = (text, limit = 0) => checkTargetOs([path], limit ? { [path]: limit } : {}, () => text);
  const fixture = `const TEXT: &str = "a\\\nb";\nconst SAMPLE: &str = r#"${gate}"#;`;
  check(fixture);
  check(fixture + gate, 1);
  check(gate, 1);
  assert.throws(() => check(gate), /1 target_os lines, allowed 0/);
  assert.throws(() => check(gate + 'let mac = cfg!(target_os = "macos");', 1), /2 target_os lines, allowed 1/);
  assert.throws(() => checkTargetOs([], { [path]: 1 }), /lower targetOsLines/);
});

function chromeSymbols(path, code) {
  const names = new Set();
  const collect = (expr) => {
    for (const name of quoted(expr)) if (/^[a-zA-Z0-9_.-]+$/.test(name)) names.add(name);
  };
  const masked = maskLiterals(code);
  const positions = {
    symbol: [0, 1], sf_symbol: [0, 1], sf: [0, 1], sym: [1], sf_semibold: [1], sym_weight: [1],
    symbol_icon: [0], symbol_name: [0], card_symbol: [0], from_symbol: [0], fallback_icon: [0],
    glyph: [0], drawn_glyph: [0], over_glyph: [0], icon: [0], prompt_icon: [1], notice: [1],
    capture_toast: [2], capture_sticky_toast: [2], notify_toast: [4], push_busy_toast: [2],
    join_chip: [5], status_line: [1], action_tile: [2], setting_row: [2], "NativeMenuItem::new": [2],
  };
  if (path.includes("/bookmarks_bar/")) Object.assign(positions, { chip: [3], action_row: [2] });
  if (path.endsWith("/site/model.rs")) Object.assign(positions, { ask: [0], noun: [0] });
  if (path.endsWith("/sidebar/app_menu.rs")) positions.item = [2];
  if (path.endsWith("/shared_folders/actions.rs")) positions.toast = [4];
  for (const match of masked.matchAll(/\b(NativeMenuItem::new|\w+)\s*\(/g)) {
    const name = match[1];
    if (!Object.hasOwn(positions, name)) continue;
    const open = match.index + match[0].length - 1;
    const end = closingParen(masked, open) + 1;
    const args = topLevelArgs(masked.slice(open, end), code.slice(open, end));
    for (const i of positions[name]) collect(args[i] ?? "");
  }
  for (const match of code.matchAll(/\b(?:icon|symbol|badge)\s*[:=]\s*(?:Some\(\s*)?"[^"]+"/g)) collect(match[0]);
  for (const match of code.matchAll(/\bconst ((?:\w+_)?(?:ICON|SYMBOL)):\s*&str\s*=\s*"([^"]+)"/g)) {
    if (match[1].endsWith("_SYMBOL") || match[2].includes(".") || code.includes(`icon: Some(${match[1]}`)) collect(match[0]);
  }
  for (const match of code.matchAll(/\bicons:\s*(?:if [^{]+\{[^}]*\}\s*else\s*\{\s*)?vec!\[([^\]]*)\]/g)) collect(match[1]);
  for (const match of code.matchAll(/\b(?:\w+_SYMBOLS|symbols): &\[\(&str, &[^)]+\)\] = &\[([\s\S]*?)\];/g)) {
    collect(match[1].replace(/\(\s*"[^"]+",/g, ""));
  }
  for (const match of masked.matchAll(/\bfn (?:(?:\w+_)?symbol|autofill_icon)\([^)]*\) -> &'static str\s*\{/g)) {
    const open = match.index + match[0].length - 1;
    collect(code.slice(open, closingBrace(masked, open)).replace(/(?:==|!=)\s*"[^"]+"|"[^"]+"\s*=>/g, ""));
  }
  for (const match of code.matchAll(/=>\s*\(\s*"[^"]+",\s*colors\./g)) collect(match[0]);
  for (const match of code.matchAll(/\blet \(message, icon, action\) = ([^;]+);/g)) {
    for (const [, icon] of match[1].matchAll(/\(\s*"[^"]+",\s*"([^"]+)"/g)) names.add(icon);
  }
  return names;
}

test("chrome symbol scan distinguishes names from labels, menu keys and custom icons", () => {
  const code = production(`
    chip(host, "overflow", None, Some("chevron.right.2"), Some("label"));
    sf_symbol("arrow.right", size);
    symbol_icon(if muted { "speaker.slash" } else { "speaker.wave.2" }, Icon::Speaker, size, ink);
    symbol(host.as_ref(), "folder", size, frame, weight, color);
    button.symbol(Arc::clone(host), "ellipsis.circle");
    NativeMenuItem::new("open", "Open (a, b)", "arrow.up.forward.app");
    const TAB_SYMBOLS: &[(&str, &str)] = &[("copy", "link")];
    symbol_icon(profile.icon.clone(), Icon::Person, size, ink);
    #[cfg(test)]
    mod tests { fn rejects_unknown() { symbol_icon("no.such.symbol"); } }
  `);
  assert.deepEqual([...chromeSymbols(`${ui}/bookmarks_bar/mod.rs`, code)].sort(), [
    "arrow.right", "arrow.up.forward.app", "chevron.right.2", "ellipsis.circle",
    "folder", "link", "speaker.slash", "speaker.wave.2",
  ]);
});

test("desktop chrome symbols have bundled SVGs without system symbols", () => {
  const bundled = new Set(matches(production(read(`${ui}/primitives/icons.rs`)), /^\s*\w+\s*=>\s*"([^"]+)",/gm));
  const suffixes = matches(production(read(`${ui}/icon_picker/symbols.rs`)), /name\.strip_suffix\("([^"]+)"\)/g);
  const missing = [];
  for (const path of [...rust(ui), ...rust(app)]) {
    const names = chromeSymbols(path, production(read(path)));
    for (const name of names) {
      if (bundled.has(name) || suffixes.some((suffix) => name.endsWith(suffix) && bundled.has(name.slice(0, -suffix.length)))) continue;
      missing.push(`${path}: ${name}`);
    }
  }
  assert.deepEqual(missing, [], "add missing chrome symbols to primitives/icons.rs");
});

function topLevelArgs(call, raw = call) {
  const args = [];
  let depth = 0;
  let from = 1;
  for (let at = 1; at < call.length - 1; at++) {
    if ("([{".includes(call[at])) depth++;
    else if (")]}".includes(call[at])) depth--;
    else if (call[at] === "," && depth === 0) {
      args.push(raw.slice(from, at).trim());
      from = at + 1;
    }
  }
  args.push(raw.slice(from, call.length - 1).trim());
  return args;
}

function valueAt(code, from) {
  let depth = 0;
  for (let at = from; at < code.length; at++) {
    if ("([{".includes(code[at])) depth++;
    else if (")]}".includes(code[at]) && --depth < 0) return code.slice(from, at).trim();
    else if (code[at] === ";" && depth === 0) return code.slice(from, at).trim();
  }
  return code.slice(from).trim();
}

function closingBrace(text, open) {
  for (let depth = 0, at = open; at < text.length; at++) {
    if (text[at] === "{") depth++;
    else if (text[at] === "}" && --depth === 0) return at;
  }
  return text.length;
}

function lastExpression(block) {
  let depth = 0;
  let from = 0;
  for (let at = 0; at < block.length; at++) {
    if ("([{".includes(block[at])) depth++;
    else if (")]}".includes(block[at])) depth--;
    else if (block[at] === ";" && depth === 0) from = at + 1;
  }
  return block.slice(from).trim();
}

function ifArms(value) {
  const head = /^if\b([^{]*)\{/.exec(value);
  if (!head) return undefined;
  const open = head[0].length - 1;
  const close = closingBrace(value, open);
  const arms = [lastExpression(value.slice(open + 1, close))];
  const rest = value.slice(close + 1).trim();
  const otherwise = /^else\b\s*/.exec(rest);
  if (otherwise) {
    const tail = rest.slice(otherwise[0].length);
    arms.push(tail.startsWith("{") ? lastExpression(tail.slice(1, closingBrace(tail, 0))) : tail);
  }
  return { condition: head[1], arms };
}

function unthemedSurfaces(source) {
  const code = maskLiterals(production(source));
  const heads = [...code.matchAll(letHeads)].map((match) => ({ match, end: match.index + match[0].length }));
  const insideHead = (at) => heads.some(({ match, end }) => match.index <= at && at < end);
  const events = [
    ...heads.map(({ match, end }) => ({ at: match.index, kind: "let", name: match[1], value: valueAt(code, end) })),
    ...[...code.matchAll(assignments)].filter((match) => !insideHead(match.index))
      .map((match) => ({ at: match.index, kind: "assign", name: match[1], value: valueAt(code, match.index + match[0].length) })),
    ...[...code.matchAll(surfaceCalls)].map((match) => ({
      at: match.index,
      kind: "call",
      args: topLevelArgs(expressionAt(code, match.index + match[0].length - 1)),
    })),
    ...[...code.matchAll(/[{}]/g)].map((match) => ({ at: match.index, kind: match[0] })),
  ].sort((a, b) => a.at - b.at);
  const scopes = [new Map()];
  const holder = (name) => scopes.findLast((scope) => scope.has(name));
  const branches = (value) => {
    const parsed = ifArms(value);
    if (!parsed) return [];
    const { condition, arms } = parsed;
    const flag = /^\s*(!\s*)?(?:[A-Za-z_]\w*\s*\.\s*)*([A-Za-z_]\w*)\s*$/.exec(condition);
    const appearance = flag && /(?:^|_)(dark|night|light)(?:_|$)/i.exec(flag[2])?.[1];
    if (!appearance || arms.length !== 2) return arms;
    const darkFirst = /dark|night/i.test(appearance) !== Boolean(flag[1]);
    return [arms[darkFirst ? 0 : 1]];
  };
  const fallback = (value) => /\.unwrap_or\(([\s\S]*)\)$/.exec(value)?.[1].trim();
  const isWhite = (value) => opaqueWhite.test(value) || holder(value)?.get(value) === true
    || branches(value).some(isWhite) || (fallback(value) !== undefined && isWhite(fallback(value)));
  return events.flatMap((event) => {
    if (event.kind === "{") scopes.push(new Map());
    else if (event.kind === "}" && scopes.length > 1) scopes.pop();
    else if (event.kind === "let") scopes.at(-1).set(event.name, isWhite(event.value));
    else if (event.kind === "assign") {
      const scope = holder(event.name);
      const white = isWhite(event.value);
      if (scope && (white || scope === scopes.at(-1))) scope.set(event.name, white);
    }
    else if (event.kind === "call" && event.args.some(isWhite)) return [code.slice(0, event.at).split("\n").length];
    return [];
  });
}


const paperSurfaces = {
  [`${ui}/ntp/extras.rs::postage_stamp`]: { hits: 1, why: "a stamp printed on the release notes page, which is light paper in both appearances" },
  [`${ui}/settings/sync_sheets.rs::recovery_kit_sheet`]: { hits: 1, why: "the recovery kit preview is a picture of a printed white page" },
  [`${ui}/settings/sync_sheets.rs::connect_sheet`]: { hits: 1, why: "a QR code needs a light quiet zone to scan in either appearance" },
};

test("UI surfaces paint the theme, never a hard-coded white", () => {
  const found = rust(ui).flatMap((path) => {
    const source = read(path);
    const code = maskLiterals(production(source));
    const fns = fnBodies(code);
    const offsets = [0, ...[...code.matchAll(/\n/g)].map((match) => match.index + 1)];
    return unthemedSurfaces(source).map((line) => ({ at: `${path}:${line}`, owner: `${path}::${enclosingFn(fns, offsets[line - 1])}` }));
  });
  assert.deepEqual(found.filter(({ owner }) => !paperSurfaces[owner]).map(({ at }) => at), [], "paint a palette token, or add a reasoned paperSurfaces entry for a surface that is white in both appearances");
  const hits = Object.fromEntries(Object.keys(paperSurfaces).map((owner) => [owner, found.filter((hit) => hit.owner === owner).length]));
  assert.deepEqual(hits, Object.fromEntries(Object.entries(paperSurfaces).map(([owner, { hits: count }]) => [owner, count])), "each paperSurfaces entry names exactly the white surfaces it allows; paint any new one from the palette and drop entries no surface matches");
});

test("hard-coded white surfaces are caught however they reach the paint call", () => {
  assert.deepEqual(unthemedSurfaces("div().size_full().bg(gpui::white()).children(body)"), [1]);
  assert.deepEqual(unthemedSurfaces("div()\n    .bg(\n        white(),\n    )"), [2]);
  assert.deepEqual(unthemedSurfaces("div().bg(rgb(0xFFFFFF))\ndiv().bg(gpui::rgba(0xffffffff))"), [1, 2]);
  assert.deepEqual(unthemedSurfaces("natives.attach(&slot, false, handle, gpui::white(), window, cx)"), [1]);
  assert.deepEqual(unthemedSurfaces("let background = gpui::white();\nnatives\n    .attach(&slot, false, handle, background, window, cx)"), [3]);
  assert.deepEqual(unthemedSurfaces("let fill: Hsla = white();\nview.set_background(fill, cx);"), [2]);
  assert.deepEqual(unthemedSurfaces("div().bg(Hsla::white())\ndiv().bg(gpui::Hsla::white().into())\nview.set_background(rgb(0xffffff).into(), cx);"), [1, 2, 3]);
  assert.deepEqual(unthemedSurfaces("div().bg(Hsla::white().opacity(0.15))"), []);
  assert.deepEqual(unthemedSurfaces("div().bg(hsla(RgbaColor::WHITE))\ndiv().bg(crate::primitives::theme_bridge::hsla(\n    ardia_theme::RgbaColor::WHITE,\n))"), [1, 2]);
  assert.deepEqual(unthemedSurfaces("div().bg(rgba(0xFFFFFF))\ndiv().bg(rgb(0xffffff))\ndiv().bg(rgba(0xFFFFFFFF))"), [2, 3]);
  assert.deepEqual(unthemedSurfaces("let bg = gpui::white();\n{\n    let bg = p.card;\n    view.set_background(bg, cx);\n}\nview.set_background(bg, cx);"), [6]);
  assert.deepEqual(unthemedSurfaces("let sample = r#\"div().bg(gpui::white())\"#;\nlet note = \"natives.attach(&s, false, h, gpui::white(), w, cx)\";\ndiv().bg(p.card)"), []);
  assert.deepEqual(unthemedSurfaces("fn f() {\n    let bg = gpui::white();\n    let brace = '}';\n    let text = \"x\ny\";\n    view.set_background(bg, cx);\n}"), [6]);
  assert.deepEqual(unthemedSurfaces("let mut bg = gpui::white();\nbg = p.card;\nview.set_background(bg, cx);"), []);
  assert.deepEqual(unthemedSurfaces("let mut bg = p.card;\nif a == b {\n    bg = gpui::white();\n}\nview.set_background(bg, cx);"), [5]);
  assert.deepEqual(unthemedSurfaces("let mut bg = gpui::white();\nif dark {\n    bg = p.card;\n}\nview.set_background(bg, cx);"), [5]);
  assert.deepEqual(unthemedSurfaces("fn a() { let background = p.card; natives.attach(&t, false, h, background, w, cx); }\nfn b() { let background = gpui::white(); }\nfn c() { let background = p.card; natives.attach(&t, false, h, background, w, cx); }"), []);
  assert.deepEqual(unthemedSurfaces("let background = gpui::white();\nlet background = p.card;\nview.set_background(background, cx);"), []);
  assert.deepEqual(unthemedSurfaces("let body = {\n    let background = gpui::white();\n    natives.attach(&t, false, h, background, w, cx)\n};\nview.set_background(background, cx);"), [3]);
  assert.deepEqual(unthemedSurfaces("div().bg(p.card)\nnatives.attach(&slot, false, handle, self.look.p.card, window, cx)"), []);
  assert.deepEqual(unthemedSurfaces("Icon::new(glyph).color(if active { gpui::white() } else { p.icon })"), []);
  assert.deepEqual(unthemedSurfaces("div().bg(rgba(0xFFFFFF14))\ndiv().bg(blend(gpui::white(), p.card))"), []);
  assert.deepEqual(unthemedSurfaces("// div().bg(gpui::white())\n#[cfg(test)]\nmod tests {\n    fn t() { div().bg(gpui::white()); }\n}"), []);
  assert.deepEqual(unthemedSurfaces("div().bg(if on { gpui::white() } else { p.control })"), [1]);
  assert.deepEqual(unthemedSurfaces("div().bg(thumb.unwrap_or(gpui::white()))"), [1]);
  assert.deepEqual(unthemedSurfaces("let fill = if shown { white() } else { p.group_fill };\nview.set_background(fill, cx);"), [2]);
  assert.deepEqual(unthemedSurfaces("div().bg(if on { p.form_accent } else { p.control })\ndiv().bg(thumb.unwrap_or(p.card))"), []);
  assert.deepEqual(unthemedSurfaces("div().bg(if highlighted { gpui::white() } else { p.row })\ndiv().bg(if is_dark { p.card } else { gpui::white() })"), [1]);
  assert.deepEqual(unthemedSurfaces("div().bg(if is_dark { gpui::white() } else { p.card })\ndiv().bg(if !ink.dark { p.card } else { gpui::white() })\ndiv().bg(if light { p.card } else { gpui::white() })"), [1, 2, 3]);
  assert.deepEqual(unthemedSurfaces("div().bg(if on { let _ = 1; gpui::white() } else { p.control })"), [1]);
  assert.deepEqual(unthemedSurfaces("div().bg(if ink.dark { if active { p.card } else { gpui::white() } } else { p.light })"), [1]);
  assert.deepEqual(unthemedSurfaces("div().bg(if ink.light || active { gpui::white() } else { p.card })\ndiv().bg(if is_dark && hover { p.card } else { gpui::white() })\ndiv().bg(if appearance == Appearance::Light { gpui::white() } else { p.card })"), [1, 2, 3]);
  assert.deepEqual(unthemedSurfaces("div().bg(if ink.light { gpui::white() } else { p.card })\ndiv().bg(if !self.night { gpui::white() } else { p.card })\ndiv().bg(if tokens_dark { p.card } else { gpui::white() })"), []);
  assert.deepEqual(unthemedSurfaces("div().bg(if ink.dark { if active { p.card } else { p.row } } else { gpui::white() })"), []);
  assert.deepEqual(unthemedSurfaces("div().bg(if ink.dark { gpui::black() } else { gpui::white() })\nlet fill: Hsla = if tokens_dark { rgb(0x141617).into() } else { Hsla::white() };\ndiv().bg(fill)"), []);
  assert.deepEqual(unthemedSurfaces("mod settings {\n    fn sheet() -> Div { div().bg(gpui::white()) }\n}\nmod ntp {\n    fn card() -> Div { div().rounded(px(6.)).bg(gpui::white()) }\n}"), [2, 5]);
});

function divChains(code) {
  return [...code.matchAll(/\bdiv\(\)/g)].map((match) => {
    const calls = [];
    for (let at = match.index + match[0].length; ;) {
      const call = /^\s*\.\s*([A-Za-z_]\w*)\s*\(/.exec(code.slice(at));
      if (!call) break;
      let end = at + call[0].length;
      for (let depth = 1; end < code.length && depth; end++) {
        if (code[end] === "(") depth++;
        else if (code[end] === ")") depth--;
      }
      calls.push({ name: call[1], args: code.slice(at + call[0].length, end - 1) });
      at = end;
    }
    return { at: match.index, calls };
  });
}

function squareHoverOverlays(source) {
  const code = blankLiterals(production(source));
  return divChains(code).filter(({ calls }) => {
    const names = new Set(calls.map(({ name }) => name));
    const covers = names.has("absolute") && ["inset_0", "size", "size_full"].some((name) => names.has(name));
    const lit = calls.some(({ name, args }) => ["hover", "group_hover"].includes(name) && /\bbg\s*\(/.test(args))
      || (names.has("group_hover") && names.has("bg"));
    return covers && lit && ![...names].some((name) => name.startsWith("rounded"));
  }).map(({ at }) => code.slice(0, at).split("\n").length);
}

test("hover overlays that cover a tile round their corners with it", () => {
  const found = rust(ui).flatMap((path) => squareHoverOverlays(read(path)).map((line) => `${path}:${line}`));
  assert.deepEqual(found, [], "GPUI's overflow_hidden clips to a rectangle, so a hover scrim or fill over a rounded tile needs its own .rounded(...) to keep the tile's corners");
});

test("the hover overlay corner rule rejects the square scrim it targets", () => {
  const scrim = "div()\n    .absolute()\n    .left_0()\n    .top_0()\n    .size(px(ART))\n    .bg(rgba(ART_HOVER_SCRIM))\n    .opacity(0.0)\n    .group_hover(group, |s| s.opacity(1.0))";
  assert.deepEqual(squareHoverOverlays(scrim), [1]);
  assert.deepEqual(squareHoverOverlays(scrim.replace(".bg(", ".rounded(px(radius::tile()))\n    .bg(")), []);
  assert.deepEqual(squareHoverOverlays("let x = 1;\ndiv().absolute().inset_0().hover(|s| s.bg(p.toolbar_hover))"), [2]);
  assert.deepEqual(squareHoverOverlays("div().absolute().inset_0().rounded_full().hover(|s| s.bg(p.toolbar_hover))"), []);
  assert.deepEqual(squareHoverOverlays("div().absolute().top_0().bottom_0().w(px(2.0)).hover(|s| s.bg(p.divider))"), []);
  assert.deepEqual(squareHoverOverlays("div().absolute().inset_0().bg(p.panel)"), []);
  assert.deepEqual(squareHoverOverlays("#[cfg(test)]\nmod tests {\n    fn t() { div().absolute().inset_0().hover(|s| s.bg(p.row)); }\n}"), []);
});

function functionBody(code, name) {
  const start = new RegExp(`\\bfn ${name}\\b`).exec(code);
  if (!start) return null;
  const open = code.indexOf("{", start.index);
  for (let at = open, depth = 0; at < code.length; at++) {
    if (code[at] === "{") depth++;
    else if (code[at] === "}" && --depth === 0) return code.slice(open, at + 1);
  }
  return null;
}

const floatingCards = { [`${ui}/sidebar/mod.rs`]: "floating_sidebar" };

function driftingFloatingCard(source, name) {
  const body = functionBody(blankLiterals(withoutComments(source)), name);
  if (!body) return [`${name} is missing`];
  return [
    ...(/\bfloating_card\s*\(/.test(body) ? [] : ["skips peek_backdrop::floating_card"]),
    ...(/\.rounded\s*\(\s*px\s*\(\s*[\d.]+/.test(body) ? ["hard-codes its corner radius"] : []),
    ...(/\b(?:left|top|right)\s*\(\s*px\s*\(\s*[\d.]+/.test(body) ? ["hard-codes its edge inset"] : []),
    ...(/\bPEEK_(?:LEFT|TOP)\b/.test(body) ? ["places itself with a private inset constant"] : []),
  ].map((problem) => `${name} ${problem}`);
}

test("floating sidebar and strip cards take their inset, corner and surface from PageFrame", () => {
  const problems = Object.entries(floatingCards).flatMap(([path, name]) => driftingFloatingCard(read(path), name));
  assert.deepEqual(problems, []);
});

test("the floating card rule rejects the drift it targets", () => {
  const shared = "fn strip_peek(c: &Chrome) -> AnyElement { floating_card(div(), c.look, card, body) }";
  assert.deepEqual(driftingFloatingCard(shared, "strip_peek"), []);
  assert.deepEqual(driftingFloatingCard("fn strip_peek() { page_hole_shell(div(), 12.).left(px(PEEK_LEFT)).rounded(px(12.)) }", "strip_peek"), [
    "strip_peek skips peek_backdrop::floating_card",
    "strip_peek hard-codes its corner radius",
    "strip_peek places itself with a private inset constant",
  ]);
  assert.deepEqual(driftingFloatingCard("fn strip_peek() { floating_card(div().top(px(4.0)), look, card, body) }", "strip_peek"), [
    "strip_peek hard-codes its edge inset",
  ]);
  assert.deepEqual(driftingFloatingCard("fn other() {}", "strip_peek"), ["strip_peek is missing"]);
});

const releaseSmoke = ".claude/skills/release/scripts";
const shell = (line) => line.replace(/(?:^|\s)#.*$/, "");
const scriptFiles = () => [
  ...files(".github/workflows", (path) => /\.ya?ml$/.test(path)),
  ...files(releaseSmoke, (path) => /(?:smoke|check)\.(?:mjs|sh)$/.test(path)),
  ...files("scripts", (path) => /(?:smoke|ux-invariants)(?:\.[^.]+)*\.(?:sh|mjs|py)$/.test(path) && !path.includes(".test.")),
];

function hiddenOpen(args) {
  const end = args.findIndex((arg) => arg === "--args" || arg === "--");
  const options = end === -1 ? args : args.slice(0, end);
  const background = options.filter((arg, i) => options[i - 1] === "--env" && arg.startsWith("ARDIA_BACKGROUND=")).at(-1);
  return background === "ARDIA_BACKGROUND=1" && options.some((arg) => /^-[a-z]*g[a-z]*$/.test(arg));
}

function unsafeLaunches(source) {
  const code = source.split("\n").map(shell).join("\n");
  const violations = new Set();
  const lineAt = (index) => code.slice(0, index).split("\n").length;
  for (const command of code.matchAll(/(?:[^;&|\n"'\\]|\\(?:\r?\n|.)|'[^']*'|"(?:\\[\s\S]|[^"\\])*")+/g)) {
    const joined = command[0].replace(/\\\r?\n/g, " ");
    const launch = /^\s*(?:run:\s+)?(?:env\s+)?(?:\/usr\/bin\/)?open(?=\s|$)/.exec(joined);
    if (!launch) continue;
    const args = [...joined.slice(launch[0].length).matchAll(/'([^']*)'|"((?:\\.|[^"\\])*)"|([^\s"']+)/g)]
      .map(([, single, double, plain]) => single ?? double ?? plain);
    if (!hiddenOpen(args)) violations.add(lineAt(command.index));
  }
  const scripted = withoutComments(code);
  const calls = /\b(?:execFile(?:Sync)?|spawn(?:Sync)?)\s*\(\s*(["'])(?:\/usr\/bin\/)?open\1\s*,/g;
  for (const call of scripted.matchAll(calls)) {
    const argv = /^\s*\[((?:[^[\]"']|"(?:(?:\\.)|[^"\\])*"|'(?:(?:\\.)|[^'\\])*')*)\]/.exec(scripted.slice(call.index + call[0].length))?.[1];
    const args = argv === undefined ? [] : [...argv.matchAll(/\s*(?:"((?:\\.|[^"\\])*)"|'((?:\\.|[^'\\])*)'|([^,"']+?))\s*(?:,|$)/g)]
      .map(([, double, single, plain]) => double ?? single ?? plain);
    if (!hiddenOpen(args)) violations.add(lineAt(call.index));
  }
  for (const [i, line] of code.split("\n").entries()) {
    const clipboard = /(?:^|[\s"'])(?:pbpaste|pbcopy|NSPasteboard\.general|kAXPasteboard)(?=$|[\s"'.])/.test(line);
    const profile = /(?:~|\$HOME|\$\{HOME\})\/Library\/(?:Application Support|Documents)\/(?:Ardia|Netnyahoo)(?=[/"'\s]|$)/.test(line);
    if (clipboard || profile) violations.add(i + 1);
  }
  return [...violations].sort((a, b) => a - b);
}

test("smoke scripts never launch in the foreground or touch live profiles or the pasteboard", () => {
  const violations = scriptFiles().flatMap((path) => unsafeLaunches(read(path)).map((line) => `${path}:${line}`));
  assert.deepEqual(violations, []);
});

function localPaths(source, path) {
  const repo = /(?:^|[\s"'=`(])((?:\.\/)?(?:scripts|\.github\/(?:workflows|release|actions)|\.claude\/skills)\/[\w./-]+\.(?:mjs|cjs|js|sh|ps1|py|swift|ya?ml|json|plist|html|png|svg|icns))(?=[\s"'\x60;),:|]|$)/gm;
  const paths = matches(source, repo);
  for (const action of matches(source, /\buses:\s*\.\/([^\s#"']+)/g)) {
    if (!action.endsWith(".yml") && !action.endsWith(".yaml")) {
      paths.push(existsSync(join(root, action, "action.yaml")) ? `${action}/action.yaml` : `${action}/action.yml`);
    } else {
      paths.push(action);
    }
  }
  if (!path.startsWith(".github/workflows/")) {
    paths.push(...matches(source, /(?:\bfrom\s+|\bnew URL\()"((?:\.\.\/|\.\/)[^"\n]+\.(?:mjs|js|swift|json|html|png|svg))"/g)
      .map((name) => posix.join(dirname(path), name)));
    paths.push(...matches(source, /\$\{?here\}?\/([\w./-]+\.(?:mjs|sh|py|swift|json|html|png|svg))(?=[\s"';)|]|$)/gm)
      .map((name) => posix.join(dirname(path), name)));
  }
  return paths;
}

test("workflow and smoke commands reference existing repository files", () => {
  const missing = scriptFiles().flatMap((path) => {
    const source = read(path).split("\n").map(shell).join("\n");
    return localPaths(source, path).filter((target) => !existsSync(join(root, target))).map((target) => `${path} → ${target}`);
  });
  assert.deepEqual([...new Set(missing)], []);
});

const editableTextFields = [
  /\bclass!\(\s*NSTextField\s*\)\s*,\s*(new|alloc|textFieldWithString)\b/g,
  /\bNSTextField::(new|alloc|textFieldWithString)\s*\(/g,
  /\[\s*NSTextField\s+(new|alloc|textFieldWithString)\b/g,
  /\bNSTextField\s*\(\s*(\)|frame\s*:|string\s*:)/g,
];
const singleLineSetting = /\b(?:setUsesSingleLineMode\s*[:(]|usesSingleLineMode\s*=[^=])/;
const scrollingSetting = /\b(?:setScrollable\s*[:(]|(?:isS|s)crollable\s*=[^=])/;
const readOnlySetting = /\b(?:setEditable\s*[:(]\s*(?:false|NO|Bool::NO)\b|(?:isE|e)ditable\s*=\s*(?:false|NO)\b)/;
const blankLiteralsCache = new Map();
const blankLiterals = (code) => {
  let blanked = blankLiteralsCache.get(code);
  if (blanked === undefined) {
    blanked = code.replace(/\bb?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.|[^'\\\n])'/g,
      (token) => token.replace(/[^\n]/g, " "));
    blankLiteralsCache.set(code, blanked);
  }
  return blanked;
};

function enclosingBlock(blank, at) {
  let start = -1;
  for (let i = at - 1, depth = 0; i >= 0; i--) {
    if (blank[i] === "}") depth++;
    else if (blank[i] === "{" && depth-- === 0) { start = i; break; }
  }
  if (start < 0) return [0, blank.length];
  for (let i = start, depth = 0; i < blank.length; i++) {
    if (blank[i] === "{") depth++;
    else if (blank[i] === "}" && --depth === 0) return [start, i + 1];
  }
  return [start, blank.length];
}

function macForkLines(source) {
  const code = withoutComments(source);
  const blank = maskLiterals(code);
  const excluded = [];
  const gated = /#\s*\[\s*cfg\s*\(\s*(?:test|target_os\s*=\s*"linux"|not\s*\(\s*target_os\s*=\s*"macos"\s*\))\s*\)\s*\]\s*(?:#\[[^\]]*\]\s*)*(?:(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+)?(?:fn|mod)\s+[^;{}]*|unsafe\s*)?\{/g;
  for (const match of code.matchAll(gated)) {
    if (blank[match.index] !== "#") continue;
    excluded.push(enclosingBlock(blank, match.index + match[0].length));
  }
  return [...blank.matchAll(/(?:(?:\.|::)\s*pre_exec|\blibc\s*::\s*fork)\s*\(/g)]
    .filter(({ index }) => !excluded.some(([from, to]) => from < index && index < to))
    .map(({ index }) => code.slice(0, index).split("\n").length);
}

function mountedPaths(sourcePath, source) {
  const base = posix.dirname(sourcePath);
  return matches(withoutComments(source), /#\s*\[\s*(?:cfg_attr\s*\([^,\]]*,\s*)?path\s*=\s*"([^"]+)"\s*\)?\s*\]/g)
    .map((rel) => posix.normalize(posix.join(base, rel)));
}

function nonMacPlatformFiles(allFiles, readSource) {
  const lib = withoutComments(readSource(`${app}/lib.rs`));
  if (!/#\s*\[\s*cfg_attr\s*\(\s*target_os\s*=\s*"macos"\s*,\s*path\s*=\s*"platform\/macos\.rs"\s*\)\s*\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+platform\s*;/.test(lib)) {
    return new Set();
  }
  const nonMacEntry = new Set([
    `${app}/platform/mod.rs`,
    `${app}/platform/linux.rs`,
    `${app}/platform/windows.rs`,
    `${app}/platform/backend.rs`,
  ]);
  const candidates = new Set();
  for (const entry of nonMacEntry) {
    if (!allFiles.includes(entry)) continue;
    candidates.add(entry);
    for (const target of mountedPaths(entry, readSource(entry))) candidates.add(target);
  }
  for (const path of allFiles) {
    if (nonMacEntry.has(path)) continue;
    const source = withoutComments(readSource(path));
    for (const target of mountedPaths(path, source)) candidates.delete(target);
    const dir = path.endsWith("/mod.rs") || path.endsWith("/lib.rs")
      ? posix.dirname(path)
      : path.slice(0, -3);
    for (const name of matches(source, /\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;/g)) {
      candidates.delete(`${dir}/${name}.rs`);
      candidates.delete(`${dir}/${name}/mod.rs`);
    }
  }
  return candidates;
}

test("the macOS fork guard only exempts the gated block", () => {
  const hook = "unsafe { command.pre_exec(setup); }";
  assert.deepEqual(macForkLines(`#[cfg(target_os = "linux")]\n${hook}\n${hook}`), [3]);
  assert.deepEqual(macForkLines(`#[cfg(not(target_os = "macos"))]\nfn pty() { ${hook} }`), []);
  assert.deepEqual(macForkLines(`#[cfg(test)] mod tests { ${hook} }\nfn live() { libc::fork(); }`), [2]);
  assert.deepEqual(macForkLines(`#[cfg(any(target_os = "linux", target_os = "macos"))]\n${hook}`), [2]);
  assert.deepEqual(macForkLines('let s = "cmd.pre_exec(f)";\ncmd\n .pre_exec (f);'), [3]);
  const sample = new Map([
    [`${app}/lib.rs`, '#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]\nmod platform;'],
    [`${app}/platform/mod.rs`, '#[path = "../x/posix.rs"]\nmod p;\n#[path = "../x/shared.rs"]\nmod s;'],
    [`${app}/platform/linux.rs`, '#[path = "../x/linux.rs"]\nmod l;'],
    [`${app}/platform/macos.rs`, '#[path = "../x/shared.rs"]\nmod s;'],
    [`${app}/x/posix.rs`, hook],
    [`${app}/x/linux.rs`, hook],
    [`${app}/x/shared.rs`, hook],
  ]);
  const nonMac = nonMacPlatformFiles([...sample.keys()], (p) => sample.get(p));
  assert.equal(nonMac.has(`${app}/x/posix.rs`), true);
  assert.equal(nonMac.has(`${app}/x/linux.rs`), true);
  assert.equal(nonMac.has(`${app}/x/shared.rs`), false);
});

test("macOS app spawns stay off fork and pre_exec in the Chromium process", () => {
  const appFiles = files(app, (path) => path.endsWith(".rs") && !path.endsWith("/tests.rs"));
  const nonMac = nonMacPlatformFiles(appFiles, read);
  const offenders = appFiles
    .filter((path) => !nonMac.has(path))
    .flatMap((path) => macForkLines(read(path)).map((line) => `${path}:${line}`));
  assert.deepEqual(offenders, [], "pre_exec forces fork in a multithreaded macOS process. Use posix_spawn-compatible commands");
});

function dynamicTextFields(code, blank) {
  const bound = new Set(matches(code, /\blet\s+(?:mut\s+)?(\w+)\s*(?::[^=;]+)?=\s*(?:[\w:]+::)?(?:class|get)\(\s*c"NSTextField"\s*\)/g));
  return [...bound].flatMap((name) =>
    [...blank.matchAll(new RegExp(`\\bmsg_send!\\[\\s*&?\\*?${name}\\s*,\\s*(new|alloc|textFieldWithString)\\b`, "g"))]);
}

function wrappingTextFields(source) {
  if (!source.includes("NSTextField")) return [];
  const code = withoutComments(source);
  const blank = blankLiterals(code);
  const constructions = [...editableTextFields.flatMap((pattern) => [...blank.matchAll(pattern)]), ...dynamicTextFields(code, blank)];
  return constructions.flatMap((match) => {
    const [from, to] = enclosingBlock(blank, match.index);
    const body = blank.slice(from, to);
    if (readOnlySetting.test(body)) return [];
    const missing = [
      ...(singleLineSetting.test(body) ? [] : ["usesSingleLineMode"]),
      ...(/^(?:textFieldWithString|string\s*:)/.test(match[1]) || scrollingSetting.test(body) ? [] : ["scrollable"]),
    ];
    return missing.length ? [{ line: code.slice(0, match.index).split("\n").length, missing }] : [];
  }).sort((a, b) => a.line - b.line);
}

test("editable AppKit text fields stay on one horizontally scrolling line", () => {
  const sources = execFileSync("git", ["ls-files", "-z", "--", "*.rs", "*.m", "*.mm", "*.swift"], { cwd: root, encoding: "utf8" })
    .split("\0").filter((path) => path && existsSync(join(root, path)));
  const offenders = sources.flatMap((path) => wrappingTextFields(read(path)).map(({ line, missing }) => `${path}:${line} needs ${missing.join(" + ")}`));
  assert.deepEqual(offenders, [], "build editable NSTextFields with textFieldWithString: and usesSingleLineMode = YES so long text scrolls instead of wrapping");
});

test("the text field rule rejects the wrapping prompt fields it targets", () => {
  const before8394 = "if (spec) {\n  NSTextField *text = [[NSTextField alloc] initWithFrame:NSMakeRect(0, 0, 260, 24)];\n  alert.accessoryView = text;\n}";
  const after8394 = "if (spec) {\n  NSTextField *text = [NSTextField textFieldWithString:value];\n  text.usesSingleLineMode = YES;\n}";
  const before8471 = "let field = request.map(|value| {\n    let field: Retained<AnyObject> = msg_send![objc2::class!(NSTextField), new];\n    let _: () = msg_send![&*field, setStringValue: &*ns(value)];\n    field\n});";
  const after8471 = "let field = request.map(|value| {\n    let field: Retained<AnyObject> =\n        msg_send![objc2::class!(NSTextField), textFieldWithString: &*ns(value)];\n    let _: () = msg_send![&*field, setUsesSingleLineMode: true];\n    field\n});";
  assert.deepEqual(wrappingTextFields(before8394), [{ line: 2, missing: ["usesSingleLineMode", "scrollable"] }]);
  assert.deepEqual(wrappingTextFields(after8394), []);
  assert.deepEqual(wrappingTextFields(before8471), [{ line: 2, missing: ["usesSingleLineMode", "scrollable"] }]);
  assert.deepEqual(wrappingTextFields(after8471), []);
  assert.deepEqual(wrappingTextFields("fn f() { let f = NSTextField::new(mtm); f.setUsesSingleLineMode(true); }"), [{ line: 1, missing: ["scrollable"] }]);
  assert.deepEqual(wrappingTextFields("fn f() { let f = NSTextField::new(mtm); f.setUsesSingleLineMode(true); f.cell().unwrap().setScrollable(true); }"), []);
  assert.deepEqual(wrappingTextFields("func make() {\n  let field = NSTextField(frame: .zero)\n}"), [{ line: 2, missing: ["usesSingleLineMode", "scrollable"] }]);
  assert.deepEqual(wrappingTextFields("func make() {\n  let field = NSTextField(string: url)\n  field.usesSingleLineMode = true\n}"), []);
  assert.deepEqual(wrappingTextFields("fn f() -> Option<()> {\n    let fields = class(c\"NSTextField\")?;\n    let field: Retained<AnyObject> = msg_send![fields, new];\n    None\n}"), [{ line: 3, missing: ["usesSingleLineMode", "scrollable"] }]);
  assert.deepEqual(wrappingTextFields("fn f() -> Option<()> {\n    let fields = AnyClass::get(c\"NSTextField\")?;\n    let field: Retained<AnyObject> = msg_send![fields, textFieldWithString: &*s];\n    let _: () = msg_send![&*field, setUsesSingleLineMode: true];\n    None\n}"), []);
  assert.deepEqual(wrappingTextFields("fn label() -> Option<()> {\n    let fields = class(c\"NSTextField\")?;\n    let field: Option<Retained<AnyObject>> = msg_send![fields, labelWithString: &*s];\n    None\n}"), []);
});

test("the text field rule ignores labels, read-only fields, comments and strings", () => {
  assert.deepEqual(wrappingTextFields("fn f() { let l: Retained<AnyObject> = msg_send![class!(NSTextField), labelWithString: &*s]; }"), []);
  assert.deepEqual(wrappingTextFields("{ NSTextField *l = [NSTextField labelWithString:@\"\"]; }"), []);
  assert.deepEqual(wrappingTextFields("{ NSTextField *t = [[NSTextField alloc] initWithFrame:r]; t.editable = NO; }"), []);
  assert.deepEqual(wrappingTextFields("{ /* [NSTextField new] */ let s = \"[NSTextField new]\"; }"), []);
  assert.deepEqual(wrappingTextFields("{ NSTextField *t = [NSTextField new]; /* t.usesSingleLineMode = YES; t.cell.scrollable = YES; */ }"), [{ line: 1, missing: ["usesSingleLineMode", "scrollable"] }]);
  assert.deepEqual(wrappingTextFields("{ NSTextField *t = [NSTextField textFieldWithString:v]; if (t.usesSingleLineMode == YES) {} }"), [{ line: 1, missing: ["usesSingleLineMode"] }]);
  assert.deepEqual(wrappingTextFields("{ { NSTextField *t = [NSTextField textFieldWithString:v]; } { other.usesSingleLineMode = YES; } }"), [{ line: 1, missing: ["usesSingleLineMode"] }]);
});

test("the lint rules reject the nightly regressions they target", () => {
  assert.deepEqual(threadTimers("std::thread::spawn(move || loop { std::thread::sleep(t); });"), [{ owner: "<module>", line: 1 }]);
  assert.deepEqual(threadTimers("thread::Builder::new().name(name).spawn(move || dispatch_once());"), []);
  assert.equal(threadSleeps("fn pause() { std::thread::sleep(t); }\nfn f() { std::thread::spawn(pause); }"), 1);
  assert.equal(threadSleeps("#[cfg(test)]\nmod tests;\nfn f() { std::thread::spawn(|| std::thread::sleep(t)); }"), 1);
  assert.equal(threadSleeps("#[cfg(test)]\nmod tests {\n    fn t() { let _ = \"}\"; }\n}\nfn pause() { std::thread::sleep(t); }\nfn f() { std::thread::spawn(pause); }"), 1);
  assert.equal(threadSleeps("fn f() { std::thread::spawn(g); }\n#[cfg(test)]\nmod tests {\n    fn t() { std::thread::sleep(t); }\n}"), 0);
  assert.equal(unbudgetedRows("div().flex().flex_row().flex_none().child(action),").length, 1);
  assert.equal(unbudgetedRows("div().flex_row().child(action).flex_none(),").length, 1);
  assert.equal(unbudgetedRows("div().flex().flex_none().children(actions),", true).length, 1);
  assert.equal(unbudgetedRows("div().flex_row().flex_none().max_w(width).child(action),").length, 0);
  assert.deepEqual(unsafeLaunches('open "$bundle"\npbpaste\nopen -ng --env ARDIA_BACKGROUND=1 "$bundle"'), [1, 2]);
  assert.deepEqual(localPaths('node scripts/missing.mjs\n"$here/gone.sh"', "scripts/release/smoke.sh"), ["scripts/missing.mjs", "scripts/release/gone.sh"]);
});

test("a worker with an ordinary while condition is detected", () => {
  assert.deepEqual(threadTimers("thread::spawn(move || { while running.load(Ordering::Relaxed) { poll_once(); } });"),
    [{ owner: "<module>", line: 1 }]);
  assert.deepEqual(threadTimers("thread::spawn(move || dispatch_once());"), []);
  assert.deepEqual(
    threadTimers("use std::{thread::sleep as pause, thread::spawn as start};\nfn f() { start(move || { pause(t); }); }"),
    [{ owner: "f", line: 2 }],
  );
  assert.deepEqual(
    threadTimers("use {crate::Settings, std::thread::{sleep as pause, spawn as start}};\nfn f() { start(move || { pause(t); }); }"),
    [{ owner: "f", line: 2 }],
  );
  assert.deepEqual(
    threadTimers("use {std::time::Duration, crate::thread::{sleep as pause, spawn as start}};\nfn f() { start(move || { pause(Duration::from_millis(1)); }); }"),
    [],
  );
  assert.deepEqual(
    threadTimers("use self::std::thread::{sleep as pause, spawn as start};\nfn f() { start(move || { pause(t); }); }"),
    [],
  );
  assert.deepEqual(
    threadTimers("use std::thread::{self as worker};\nfn f() { worker::spawn(move || { worker::sleep(t); }); }"),
    [{ owner: "f", line: 2 }],
  );
});

test("JavaScript open calls are checked across line boundaries", () => {
  assert.deepEqual(unsafeLaunches('const bundle = getBundle();\nspawn(\n  "open",\n  [bundle]\n);'), [2]);
  assert.deepEqual(unsafeLaunches('execFile(\n  "/usr/bin/open",\n  ["-g", "--env", "ARDIA_BACKGROUND=1", bundle]\n);'), []);
  assert.deepEqual(unsafeLaunches('spawn("open", ["-g", bundle]); spawn("other", ["--env", "ARDIA_BACKGROUND=1"]);'), [1]);
});

test("background mode belongs to the shell open command", () => {
  assert.deepEqual(unsafeLaunches('open -g "$bundle"\nARDIA_BACKGROUND=1'), [1]);
  assert.deepEqual(unsafeLaunches('open -g "$bundle"; ARDIA_BACKGROUND=1'), [1]);
  assert.deepEqual(unsafeLaunches('open -g "$bundle" --args --env ARDIA_BACKGROUND=1'), [1]);
  assert.deepEqual(unsafeLaunches('open -g -n \\\n  --env "ARDIA_BACKGROUND=1" "$bundle"'), []);
});

function requiresTest(predicate, negated = false) {
  if (predicate === "test") return !negated;
  const call = /^(all|any|not)\s*(\(.*\))$/.exec(predicate);
  if (!call) return false;
  const args = topLevelArgs(call[2]).filter(Boolean);
  if (call[1] === "not") return requiresTest(args[0], !negated);
  const required = (arg) => requiresTest(arg, negated);
  return (call[1] === "all") !== negated ? args.some(required) : args.length > 0 && args.every(required);
}

function outOfLineTestRoots(path, text, code) {
  const dir = /\/(?:lib|main|mod)\.rs$/.test(path) ? posix.dirname(path) : path.slice(0, -3);
  const roots = [];
  const parents = [];
  for (const match of code.matchAll(/\b(?:pub(?:\([^)]*\))?\s+)?mod\s+(?:r#)?(\w+)\s*([;{])/g)) {
    while (parents.at(-1)?.end < match.index) parents.pop();
    const parent = parents.at(-1);
    const attributes = attributesBefore(text.slice(0, match.index));
    const gated = parent?.gated || attributes.some((attribute) => {
      const cfg = /^#\[\s*cfg\s*\((.*)\)\s*\]$/.exec(attribute);
      return cfg && requiresTest(maskLiterals(cfg[1]).replace(/,\s*$/, "").trim());
    });
    const file = attributes.join(" ").match(/#\[\s*path\s*=\s*"([^"]+)"\s*\]/)?.[1];
    const base = parent?.dir ?? (file ? posix.dirname(path) : dir);
    const target = posix.join(base, file ?? match[1]);
    if (match[2] === "{") {
      parents.push({ dir: target, gated, end: closingBrace(code, match.index + match[0].length - 1) });
    } else if (gated) {
      roots.push(target.replace(/(?:\/mod)?\.rs$/, ""));
    }
  }
  return roots;
}

function structBodyStart(code, from) {
  let angle = 0;
  for (let at = from; at < code.length; at++) {
    const ch = code[at];
    if (ch === "<") angle++;
    else if (ch === ">") angle = Math.max(0, angle - 1);
    else if (angle === 0 && ch === "{") return at;
    else if (angle === 0 && ch === ";") return -1;
  }
  return -1;
}

function checkRustStructure(paths, ceilings, source = read) {
  const changes = [];
  const testRoots = [];
  const lineLimit = 600;
  const oversized = new Map();
  const productionLines = { ...ceilings.productionLines };
  const structBools = { ...ceilings.structBools };
  const structs = new Set();
  function check(remaining, key, count, limit) {
    if (count <= limit) return;
    const allowed = remaining[key] ?? limit;
    if (count > allowed) changes.push(`${key} ${count} exceeds ${allowed}`);
  }
  for (const path of paths) {
    const text = source(path);
    const uncommented = withoutComments(text);
    const code = maskLiterals(uncommented);
    if (!/\/(?:tests|race_lab|fixtures)\/|[/_]tests?\.rs$/.test(path) && !/^\s*#!\[cfg\(test\)\]/.test(text)) {
      const lines = production(text).split("\n").filter((line) => line.trim()).length;
      if (lines > lineLimit) oversized.set(path, lines);
      testRoots.push(...outOfLineTestRoots(path, uncommented, code));
    }
    for (const match of code.matchAll(/\bstruct\s+((?:r#)?\w+)/g)) {
      structs.add(`${path}::${match[1]}`);
      const open = structBodyStart(code, match.index + match[0].length);
      if (open < 0) continue;
      const fields = topLevelArgs(code.slice(open, closingBrace(code, open) + 1));
      const bools = fields.filter((field) => /\b\w+\s*:\s*bool$/.test(field)).length;
      check(structBools, `${path}::${match[1]}`, bools, 3);
    }
  }
  for (const [path, lines] of oversized) {
    if (!testRoots.some((root) => path === `${root}.rs` || path.startsWith(`${root}/`))) {
      check(productionLines, path, lines, lineLimit);
    }
  }
  assert.deepEqual(changes, [], "split growing files or structs so they stay within scripts/gpui-structure-baseline.json");
  const gone = [...Object.keys(productionLines).filter((path) => !paths.includes(path)), ...Object.keys(structBools).filter((name) => !structs.has(name))];
  assert.deepEqual(gone, [], "delete the scripts/gpui-structure-baseline.json entries of files and structs that no longer exist");
}

const crateRustPaths = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "crates/*.rs"], { cwd: root, encoding: "utf8" })
  .split("\0").filter(Boolean).sort();

test("release builds can't read the debug switches (#12100)", () => {
  const switched = crateRustPaths.filter((path) => /"ARDIA_DEBUG_/.test(read(path)));
  assert.deepEqual(switched, ["crates/ardia-engine/src/events/loss/debug_switch.rs"], "read an ARDIA_DEBUG_ variable only in a debug_switch.rs module");
  for (const path of crateRustPaths.filter((path) => read(path).includes("debug_switch"))) {
    const uses = withoutComments(read(path)).matchAll(/([^\n]*)\n[^\n]*\bdebug_switch(?:;|::)/g);
    for (const [, before] of uses) assert.equal(before.trim(), "#[cfg(debug_assertions)]", `${path} must put #[cfg(debug_assertions)] right above each use of debug_switch`);
  }
  assert.match(read("crates/ardia-engine/src/events/loss.rs"), /^#\[cfg\(debug_assertions\)\]\nmod debug_switch;/m);
});

test("AppKit's shared clear colour exists before Chromium replaces dealloc (#13505)", () => {
  const boot = production(read(`${app}/boot/macos.rs`));
  const run = block(boot, /\nfn run\(config: LaunchConfig[^{]*\{([\s\S]*?)\n\}/, "boot run");
  const made = run.indexOf("crate::platform::symbols::make_shared_clear_color();");
  assert.ok(made >= 0, "boot must make the shared clear colour: two threads making the first one crash in Chromium's ZombieDealloc");
  for (const later of ["register_icon_symbols()", "install_hosted_window_hooks(", "warm_from_last_launch(", "engine.launch("]) {
    assert.ok(run.indexOf(later) > made, `the shared clear colour must be made before ${later}`);
  }
  const launches = crateRustPaths.filter((path) => read(path).includes("engine.launch(") && /\bengine\.launch\(/.test(production(read(path))));
  assert.deepEqual(launches, [`${app}/boot/macos.rs`], "a second way to start Chromium must make the shared clear colour first");
});

const rawFileMatch = /\.file\s*\(\s*\)\s*\.\s*(?:contains|starts_with|ends_with|rsplit)\s*\(\s*(?:(?:r#*)?"[^"]*\/|\w+\s*[,)])/;

test("Location::file() paths use portable separators in Rust sources and tests", () => {
  const violations = crateRustPaths.filter((path) => rawFileMatch.test(withoutComments(read(path))));
  assert.deepEqual(violations, [], "normalize Windows separators before matching Location::file() paths");
});

test("the source path guard catches slash literals and variable paths but allows bare filenames", () => {
  for (const method of ["contains", "starts_with", "ends_with", "rsplit"]) {
    assert.match('site.file()\n    .' + method + '("live/card.rs")', rawFileMatch);
  }
  assert.match("site.file().contains(path)", rawFileMatch);
  assert.match('site.file().rsplit(r#"/src/"#)', rawFileMatch);
  assert.doesNotMatch('site.file().ends_with("marquee.rs")', rawFileMatch);
  assert.doesNotMatch("site.file().replace('\\\\', \"/\").contains(path)", rawFileMatch);
});

test("a caught GPU call catches every kind of error, since any other kind ends the app (#14034)", () => {
  const scopes = "third_party/gpui/gpui_wgpu/src/fast/error_scopes.rs";
  const caught = [...production(read(scopes)).matchAll(/ErrorFilter::(\w+)/g)].map(([, kind]) => kind).sort();
  assert.deepEqual(caught, ["Internal", "OutOfMemory", "Validation"]);
  for (const path of [...rust("third_party/gpui"), ...crateRustPaths].filter((path) => path !== scopes)) {
    assert.doesNotMatch(read(path), /\bpush_error_scope\b/, `${path} must catch GPU errors with ErrorScopes`);
  }
});

test("Rust files stay within 600 production lines and structs within three bool fields", () => {
  checkRustStructure(crateRustPaths, JSON.parse(read("scripts/gpui-structure-baseline.json")));
});

test("the Rust ratchet catches new and growing files and structs at their exact boundaries", () => {
  const path = "crates/demo/src/lib.rs";
  const clean = { productionLines: {}, structBools: {} };
  const check = (text, ceilings = clean) => checkRustStructure([path], ceilings, () => text);
  const lines = "const _: () = ();\n".repeat(600);
  const flags = "struct Flags<'a> { label: &'a str, pub a: bool, pub(crate) b: bool, c: bool,";
  const large = lines + flags + " d: bool }\n";
  const ceilings = { productionLines: { [path]: 601 }, structBools: { [`${path}::Flags`]: 4 } };
  check(lines + "\n#[cfg(test)]\nmod tests { fn test() {} }");
  check(flags + " nested: Option<bool>, callback: fn(arg: bool) }");
  check(`const S: &str = r#"${flags} d: bool }"#;`);
  assert.throws(() => check(lines + "fn one_more() {}"), /601 exceeds 600/);
  assert.throws(() => check(flags + " d: bool }"), /4 exceeds 3/);
  assert.throws(() => check("struct Flags<const N: usize = { 1 }> { a: bool, b: bool, c: bool, d: bool }"), /4 exceeds 3/);
  check(large, ceilings);
  assert.throws(() => check(large + "fn one_more() {}", ceilings), /602 exceeds 601/);
  assert.throws(() => check(large.replace("d: bool", "d: bool, e: bool"), ceilings), /5 exceeds 4/);
  check(large, { ...ceilings, productionLines: { [path]: 602 } });
  check(`${lines}struct Flags;`, ceilings);
  assert.throws(() => check(lines, ceilings), /lib\.rs::Flags/);
  assert.throws(() => check(flags + " }", { ...clean, productionLines: { "crates/demo/src/deleted.rs": 700 } }), /deleted\.rs/);
});

test("the Rust ratchet only exempts out-of-line modules that require test", () => {
  const path = "crates/demo/src/lib.rs";
  const large = "const _: () = ();\n".repeat(601);
  const check = (text, suite) => checkRustStructure([suite, path], {}, (file) => file === path ? text : large);
  const suite = "crates/demo/src/suite.rs";
  check("#[cfg(test)]\nmod suite;", "crates/demo/src/suite/case.rs");
  check("#[path = \"custom.rs\"]\n#[cfg(test)]\nmod suite;", "crates/demo/src/custom.rs");
  check("#[cfg(all(unix, test))] mod suite;", suite);
  check("#[cfg(all(any(unix, windows), test, debug_assertions))]\npub(crate) mod suite;", suite);
  const nested = "mod outer {\n    mod inner {\n        #[cfg(test)]\n        mod suite;\n    }\n}";
  check(nested, "crates/demo/src/outer/inner/suite/mod.rs");
  check(nested.replace("mod suite;", '#[path = "cases.rs"] mod suite;'), "crates/demo/src/outer/inner/cases.rs");
  check('#[path = "cases.rs"]\n#[cfg(test)] mod suite;', "crates/demo/src/cases.rs");
  check("#[cfg(test)] mod outer { mod suite; }", "crates/demo/src/outer/suite.rs");
  check("mod outer {}\n#[cfg(test)] mod suite;", suite);
  assert.throws(() => check(nested, suite), /601 exceeds 600/);
  assert.throws(() => check("#[cfg(any(unix, test))] mod suite;", suite), /601 exceeds 600/);
  assert.throws(() => check("#[cfg(not(test))] mod suite;", suite), /601 exceeds 600/);
});

function unwiredClippyKeys(config, manifest) {
  const lints = block(manifest, /^\[workspace\.lints\.clippy\]\s*\n([^[]+)/m, "workspace Clippy lints");
  const enabled = new Set(matches(lints, /^\s*(\w+)\s*=\s*(?:\{\s*level\s*=\s*)?"(?:warn|deny|forbid)"/gm));
  const lintFor = new Map([
    ["too-many-arguments-threshold", "too_many_arguments"],
    ["type-complexity-threshold", "type_complexity"],
  ]);
  return config.split("\n").map((line) => line.trim().split("=")[0].trim()).filter((key) => key && !enabled.has(lintFor.get(key)));
}

test("every clippy.toml key configures an enabled workspace lint", () => {
  assert.deepEqual(unwiredClippyKeys(read("clippy.toml"), read("Cargo.toml")), []);
});

test("unknown thresholds and disabled or missing Clippy lints fail the wiring check", () => {
  const manifest = '[workspace.lints.clippy]\ntype_complexity = "allow"\n[other]\ntoo_many_arguments = "warn"';
  const keys = ["type-complexity-threshold", "too-many-arguments-threshold", "max-struct-bools"];
  assert.deepEqual(unwiredClippyKeys(keys.map((key) => `${key} = 1`).join("\n"), manifest), keys);
});

const ratchetedClippyLints = ["too_many_arguments", "missing_safety_doc"];

function clippySuppressionCounts(source, lints = ratchetedClippyLints) {
  const code = maskLiterals(production(source));
  const counts = Object.fromEntries(lints.map((lint) => [lint, 0]));
  for (const match of code.matchAll(/#!?\[/g)) {
    let depth = 0;
    let at = match.index + match[0].length - 1;
    for (; at < code.length; at++) {
      if (code[at] === "[") depth++;
      else if (code[at] === "]" && --depth === 0) break;
    }
    const body = code.slice(match.index + match[0].length, at);
    for (const call of body.matchAll(/\b(?:allow|expect)\s*\(/g)) {
      const list = expressionAt(body, call.index + call[0].length - 1);
      for (const lint of lints) {
        counts[lint] += list.match(new RegExp(String.raw`\bclippy\s*::\s*${lint}\b`, "g"))?.length ?? 0;
      }
    }
  }
  return counts;
}

function checkClippySuppressions(paths, ceilings, source = read) {
  const testRoots = [];
  const candidates = [];
  for (const path of paths) {
    if (/^crates\/ardia-mobile(?:[-/]|$)/.test(path)) continue;
    if (/\/(?:tests|race_lab|fixtures)\/|[/_]tests?\.rs$/.test(path)) continue;
    const text = source(path);
    if (/^\s*#!\[cfg\(test\)\]/.test(text)) continue;
    const uncommented = withoutComments(text);
    testRoots.push(...outOfLineTestRoots(path, uncommented, maskLiterals(uncommented)));
    candidates.push({ path, text });
  }
  const violations = [];
  for (const { path, text } of candidates) {
    if (testRoots.some((root) => path === `${root}.rs` || path.startsWith(`${root}/`))) continue;
    const counts = clippySuppressionCounts(text);
    for (const lint of ratchetedClippyLints) {
      const allowed = ceilings[lint]?.[path] ?? 0;
      if (counts[lint] > allowed) {
        violations.push(`${path} clippy::${lint} ${counts[lint]} exceeds ${allowed}`);
      }
    }
  }
  assert.deepEqual(
    violations,
    [],
    "refactor long parameter lists into typed structs instead of adding clippy::too_many_arguments or clippy::missing_safety_doc suppressions",
  );
}

test("desktop crates never add clippy::too_many_arguments or clippy::missing_safety_doc suppressions", () => {
  checkClippySuppressions(crateRustPaths, baseline.clippySuppressions);
});

test("the Clippy suppression ratchet rejects new allows, expects and cfg_attr suppressions while ignoring tests and literals", () => {
  const path = "crates/demo/src/lib.rs";
  const empty = { too_many_arguments: {}, missing_safety_doc: {} };
  const check = (text, ceilings = empty) => checkClippySuppressions([path], ceilings, () => text);
  check("fn clean(a: i32) {}\n");
  check('const S: &str = "#[allow(clippy::too_many_arguments)]";\n#[cfg(test)]\nmod tests {\n    #[allow(clippy::too_many_arguments)]\n    fn t() {}\n}\n');
  checkClippySuppressions(
    [path, "crates/demo/src/suite.rs"],
    empty,
    (file) => file === path ? "#[cfg(test)]\nmod suite;\n" : "#[allow(clippy::too_many_arguments)]\nfn t() {}\n",
  );
  checkClippySuppressions(
    ["crates/ardia-mobile/src/lib.rs"],
    empty,
    () => "#[allow(clippy::too_many_arguments)]\nfn m() {}\n",
  );
  assert.throws(() => check("#[allow(clippy::too_many_arguments)]\nfn f() {}\n"), /clippy::too_many_arguments 1 exceeds 0/);
  assert.throws(() => check("#[expect(clippy::too_many_arguments)]\nfn f() {}\n"), /clippy::too_many_arguments 1 exceeds 0/);
  assert.throws(
    () => check('#[cfg_attr(target_os = "macos", allow(dead_code, clippy::too_many_arguments))]\nfn f() {}\n'),
    /clippy::too_many_arguments 1 exceeds 0/,
  );
  assert.throws(() => check("#![allow(non_snake_case, clippy::missing_safety_doc)]\n"), /clippy::missing_safety_doc 1 exceeds 0/);
  const capped = { too_many_arguments: { [path]: 1 }, missing_safety_doc: {} };
  check("#[allow(clippy::too_many_arguments)]\nfn f() {}\n", capped);
  check("fn f() {}\n", capped);
  assert.throws(
    () => check("#[allow(clippy::too_many_arguments)]\nfn a() {}\n#[allow(clippy::too_many_arguments)]\nfn b() {}\n", capped),
    /clippy::too_many_arguments 2 exceeds 1/,
  );
});

const tracked = (...paths) => execFileSync("git", ["ls-files", "-z", "--", ...paths], { cwd: root, encoding: "utf8", maxBuffer: 1 << 30 }).split("\0").filter(Boolean);
const wholesaleDeadCode = (text) => /#!\[\s*(?:allow|expect|cfg_attr\s*\([^\]]*?\b(?:allow|expect))\s*\([^)\]]*\bdead_code\b/.test(withoutComments(text));
const publicItem = /^[ \t]*pub(?:\((?:crate|super)\))?\s+(?:(?:const|async|unsafe)\s+)*(?:fn|struct|enum|const|static|type|trait)\s+([A-Za-z_]\w*)/gm;

function unnamedPublicItems(sources, corpus) {
  const defined = sources.flatMap(([path, text]) => [...production(text).matchAll(publicItem)].map((match) => [path, match[1]]));
  const remaining = new Map();
  for (const [, name] of defined) remaining.set(name, (remaining.get(name) ?? 1) + 1);
  for (const text of corpus) {
    if (!remaining.size) break;
    const pattern = /[A-Za-z_]\w*/g;
    let match;
    while ((match = pattern.exec(text)) !== null) {
      const word = match[0];
      const need = remaining.get(word);
      if (need === undefined) continue;
      if (need <= 1) {
        remaining.delete(word);
        if (!remaining.size) break;
      } else {
        remaining.set(word, need - 1);
      }
    }
  }
  return defined.filter(([, name]) => remaining.has(name)).map(([path, name]) => `${path} ${name}`);
}

test("crate roots never allow dead code wholesale", () => {
  const roots = tracked("crates/*/src/lib.rs", "crates/*/src/main.rs");
  assert.ok(roots.includes("crates/ardia-app/src/lib.rs"), "cannot read the crate roots");
  assert.deepEqual(roots.filter((path) => wholesaleDeadCode(read(path))), [], "gate the platform-only items with #[cfg] instead");
});

test("every pub item in crates is named somewhere besides its own definition", () => {
  const sources = tracked("crates/*/src/*.rs", "crates/*/src/**/*.rs").map((path) => [path, read(path)]);
  const corpusPaths = tracked("crates", "engine", "packages", "apps", "scripts", "third_party/gpui")
    .filter((path) => /\.(?:rs|mm|m|h|hh|c|cc|cpp|swift|kt|java|toml|json|ya?ml|js|cjs|mjs|ts|tsx|py|sh)$/.test(path) && existsSync(join(root, path)));
  const corpus = (function* () {
    for (const path of corpusPaths) yield readCache.get(path) ?? readFileSync(join(root, path), "utf8");
  })();
  assert.deepEqual(unnamedPublicItems(sources, corpus), [], "delete each unused item, or use it");
});

const testGatedItem = /#\[cfg\((?:any\()?test\b[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*pub[^\n]*/g;
const shippedCode = (text) => production(text).replace(testGatedItem, "");

function testOnlyItems(sources, corpus) {
  const roots = sources.flatMap(([path, text]) => {
    const uncommented = withoutComments(text);
    return outOfLineTestRoots(path, uncommented, maskLiterals(uncommented));
  });
  const isTest = (path, text) => /\/(?:tests|benches|race_lab|fixtures)\/|[/_]tests?\.rs$|\/src\/mock(?:\.rs$|\/)/.test(path)
    || roots.some((root) => path === `${root}.rs` || path.startsWith(`${root}/`))
    || /^\s*#!\[cfg\(test\)\]/.test(text);
  const shipped = sources.filter(([path, text]) => !isTest(path, text)).map(([path, text]) => [path, shippedCode(text)]);
  return unnamedPublicItems(shipped, [...shipped.map(([, text]) => text), ...corpus]);
}

test("a pub item in ardia-ui or ardia-theme that only tests use is on the shrinking list", () => {
  const sources = tracked("crates/*/src/*.rs", "crates/*/src/**/*.rs", "crates/*/examples/*.rs").map((path) => [path, read(path)]);
  const other = tracked("apps", "engine", "scripts", "third_party/gpui")
    .filter((path) => /\.(?:rs|mm|m|h|cc|cpp|swift|kt|toml|json|mjs|py|sh)$/.test(path) && !/\.test\.mjs$|-baseline\.json$/.test(path) && existsSync(join(root, path)))
    .map((path) => readCache.get(path) ?? readFileSync(join(root, path), "utf8"));
  const found = testOnlyItems(sources, other).filter((item) => /^crates\/ardia-(?:ui|theme)\//.test(item)).sort();
  assert.deepEqual(found, baseline.testOnlyItems,
    "delete an item only tests use, along with the test of it, or put #[cfg(test)] on a test helper; the testOnlyItems list in scripts/gpui-invariants-baseline.json only shrinks");
});

test("the dead code rules reject the leftovers they target", () => {
  assert.ok(wholesaleDeadCode('#![cfg_attr(\n    not(target_os = "macos"),\n    allow(dead_code, unused_imports)\n)]\npub mod a;'));
  assert.ok(wholesaleDeadCode("#![allow(unused, dead_code)]"));
  assert.ok(wholesaleDeadCode("#![expect(dead_code)]"));
  assert.ok(!wholesaleDeadCode("#![cfg_attr(not(test), forbid(unsafe_code))]\n#[allow(dead_code)]\nfn f() {}"));
  const source = "pub fn used() {}\npub(crate) struct Unused;\n#[cfg(test)]\nmod tests {\n    pub fn helper() {}\n}\n";
  assert.deepEqual(unnamedPublicItems([["a.rs", source]], [source, "used();"]), ["a.rs Unused"]);
  const lib = "mod suite_tests;\npub fn shipped() {}\npub fn probed() {}\npub fn leftover() {}\n#[cfg(test)]\npub fn helper() {}\nfn main() { shipped(); }\n#[cfg(test)]\nmod tests {\n    fn t() { leftover(); helper(); }\n}\n";
  assert.deepEqual(testOnlyItems([["crates/a/src/lib.rs", lib], ["crates/a/src/suite_tests.rs", "fn t() { super::probed(); }"]], []), ["crates/a/src/lib.rs probed", "crates/a/src/lib.rs leftover"]);
  assert.deepEqual(testOnlyItems([["crates/a/src/lib.rs", lib]], ["probed(); leftover();"]), []);
});

const minMacos = () => block(read("version.env"), /^ARDIA_MIN_MACOS=["']?([\d.]+)/m, "ARDIA_MIN_MACOS in version.env");
const newerMacos = (version, floor) => {
  const [wanted, base] = [version, floor].map((text) => text.split(".").map(Number));
  const at = [...Array(Math.max(wanted.length, base.length)).keys()].find((index) => (wanted[index] ?? 0) !== (base[index] ?? 0));
  return at !== undefined && (wanted[at] ?? 0) > (base[at] ?? 0);
};
const runtimeAvailabilityChecks = (text, floor) => {
  const code = withoutComments(text);
  return [...code.matchAll(/(?:@available|__builtin_available)\s*\([^)]*?\bmacosx?\s+([\d.]+)/gi)]
    .filter((match) => newerMacos(match[1], floor))
    .map((match) => `${code.slice(0, match.index).split("\n").length} macOS ${match[1]}`);
};
const linksClangRuntime = (buildScript) => /cargo:rustc-link-lib=static(?::[-+][\w-]+(?:,[-+][\w-]+)*)?=clang_rt\.osx\b/.test(withoutComments(buildScript));

function unlinkedAvailabilityChecks(crates, floor) {
  return crates
    .filter(({ buildScript }) => /\bcc::Build\b/.test(withoutComments(buildScript)) && !linksClangRuntime(buildScript))
    .flatMap(({ sources }) => sources.flatMap(([path, text]) => runtimeAvailabilityChecks(text, floor).map((check) => `${path}:${check}`)));
}

test("crates that build Objective-C or C with cc link the clang runtime behind @available checks above ARDIA_MIN_MACOS", () => {
  const present = (path) => existsSync(join(root, path));
  const crates = tracked("crates", "third_party/gpui").filter((path) => /(?:^|\/)build\.rs$/.test(path) && present(path)).map((buildPath) => {
    const dir = posix.dirname(buildPath);
    const sources = tracked(dir).filter((path) => /\.(?:m|mm|c|cc|cpp|h|hh)$/.test(path) && !path.slice(dir.length).includes("/tests/") && present(path));
    return { buildScript: read(buildPath), sources: sources.map((path) => [path, read(path)]) };
  });
  assert.ok(crates.some(({ sources }) => sources.some(([path]) => path === "crates/ardia-engine/src/macos/bridge.mm")), "cannot read the cc-built crates");
  assert.deepEqual(unlinkedAvailabilityChecks(crates, minMacos()), [],
    "link clang_rt.osx from the compiler's -print-runtime-dir in that crate's build.rs: release thin LTO drops the weak ___isPlatformVersionAtLeast in std, so only --release links fail");
});

test("the clang runtime rule rejects the unlinked @available checks it targets", () => {
  const source = ["a.mm", "if (@available(macOS 13.0, *)) {}\nif (@available(macOS 15, iOS 18, *)) {}\nif (__builtin_available(macos 14.1, *)) {}\nif (@available(macOS 14.0.0, *)) {}"];
  const crate = (buildScript) => [{ buildScript, sources: [source] }];
  assert.deepEqual(unlinkedAvailabilityChecks(crate('cc::Build::new().compile("x");'), "14.0"), ["a.mm:2 macOS 15", "a.mm:3 macOS 14.1"]);
  assert.deepEqual(unlinkedAvailabilityChecks(crate('cc::Build::new().compile("x");\nprintln!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");'), "14.0"), []);
  assert.deepEqual(unlinkedAvailabilityChecks(crate("fn main() {}"), "14.0"), []);
  const multiline = [{ buildScript: 'cc::Build::new().compile("x");', sources: [["b.mm", "int x;\nif (@available(\n  macOS 15.0, *)) {}\nif (__builtin_available(\n    iOS 18,\n    macOS 13.0, *)) {}"]] }];
  assert.deepEqual(unlinkedAvailabilityChecks(multiline, "14.0"), ["b.mm:2 macOS 15.0"]);
});

function fnBodies(code) {
  return [...code.matchAll(/\bfn\s+(\w+)\b/g)].flatMap((match) => {
    let start = match.index + match[0].length;
    for (let depth = 0; start < code.length; start++) {
      if ("([".includes(code[start])) depth++;
      else if (")]".includes(code[start])) depth--;
      else if (depth === 0 && code[start] === ";") return [];
      else if (depth === 0 && code[start] === "{") break;
    }
    let at = start;
    for (let depth = 0; at < code.length; at++) {
      if (code[at] === "{") depth++;
      else if (code[at] === "}" && --depth === 0) break;
    }
    return [{ name: match[1], at: match.index, signature: code.slice(match.index, start), start, end: at + 1, body: code.slice(start, at + 1) }];
  });
}

const innermostFn = (fns, at) => fns.filter((fn) => fn.start <= at && at < fn.end).sort((a, b) => a.body.length - b.body.length)[0];
const enclosingFn = (fns, at) => innermostFn(fns, at)?.name ?? "<module>";

function splitTopLevel(text) {
  const parts = [];
  let depth = 0;
  let from = 0;
  for (let at = 0; at < text.length; at++) {
    if ("([{<".includes(text[at])) depth++;
    else if (")]}>".includes(text[at]) && text[at - 1] !== "-") depth--;
    else if (text[at] === "," && depth === 0) {
      parts.push(text.slice(from, at));
      from = at + 1;
    }
  }
  return [...parts, text.slice(from)].map((part) => part.trim()).filter(Boolean);
}

function paramNames(fn) {
  const open = fn.signature.indexOf("(");
  if (open < 0) return [];
  let close = open;
  for (let depth = 0; close < fn.signature.length; close++) {
    if (fn.signature[close] === "(") depth++;
    else if (fn.signature[close] === ")" && --depth === 0) break;
  }
  return splitTopLevel(fn.signature.slice(open + 1, close))
    .map((param) => /^&?\s*(?:'\w+\s+)?(?:mut\s+)?self\b/.test(param) ? "self" : /^(?:mut\s+)?(\w+)\s*:/.exec(param)?.[1])
    .filter((name) => name && name !== "self");
}

function enclosingCall(body, at) {
  let depth = 0;
  let commas = 0;
  for (let back = at - 1; back >= 0; back--) {
    const c = body[back];
    if (")]}".includes(c)) depth++;
    else if ("([{".includes(c)) {
      if (depth > 0) depth--;
      else if (c !== "(") return undefined;
      else {
        const name = /(\w+)\s*(?:::<[^>]*>)?\s*$/.exec(body.slice(0, back))?.[1];
        return name ? { name, index: commas } : undefined;
      }
    } else if (c === "," && depth === 0) commas++;
  }
  return undefined;
}

function acceptedBindings(body, at, end) {
  const segment = body.slice(Math.max(body.lastIndexOf(";", at), body.lastIndexOf("{", at), body.lastIndexOf("}", at)) + 1, at);
  const bound = /\blet\s+(?:\w+\s*\(\s*)?\(\s*(?:mut\s+)?(\w+)\s*,/.exec(segment) ?? /\bfor\s+\(?\s*(?:mut\s+)?(\w+)\b/.exec(segment);
  if (bound) return [{ name: bound[1], from: end }];
  if (!/\bmatch\b/.test(segment)) return [];
  const open = body.indexOf("{", end);
  if (open < 0) return [];
  const arms = body.slice(open, closingBrace(body, open) + 1);
  return [...arms.matchAll(/\bOk\s*\(\s*\(\s*(?:mut\s+)?(\w+)\s*,[^)]*\)\s*\)/g)]
    .map((arm) => ({ name: arm[1], from: open + arm.index + arm[0].length }));
}

function nonblockingAccepts(source) {
  const code = maskLiterals(production(source));
  if (!/\.set_nonblocking\(\s*true\s*\)/.test(code)) return [];
  const fns = fnBodies(code);
  const testOnly = (fn) => /#\[(?:cfg\(test\)|(?:\w+::)?test)\]\s*(?:#\[[^\]]*\]\s*)*$/.test(code.slice(0, fn.at));
  const restoredFirst = (body, name, from, depth) => {
    const use = new RegExp(String.raw`(?<![\w.])${name}\b`, "g");
    use.lastIndex = from;
    const hit = use.exec(body);
    if (!hit) return true;
    if (new RegExp(String.raw`^${name}\s*\.\s*set_nonblocking\(\s*false\s*\)`).test(body.slice(hit.index))) return true;
    const call = enclosingCall(body, hit.index);
    const callee = call && depth < 4 && fns.find((fn) => fn.name === call.name);
    const param = callee && paramNames(callee)[call.index];
    return Boolean(param) && restoredFirst(callee.body, param, 0, depth + 1);
  };
  return [...code.matchAll(/\.(?:accept|incoming)\(\s*\)/g)].flatMap((match) => {
    const owner = innermostFn(fns, match.index);
    if (owner && testOnly(owner)) return [];
    const at = match.index - (owner?.start ?? 0);
    const body = owner?.body ?? code;
    const bindings = acceptedBindings(body, at, at + match[0].length);
    const safe = bindings.length > 0 && bindings.every(({ name, from }) => restoredFirst(body, name, from, 0));
    return safe ? [] : [code.slice(0, match.index).split("\n").length];
  });
}

test("streams accepted from a non-blocking listener go back to blocking before their first read or write", () => {
  const crates = readdirSync(join(root, "crates"), { withFileTypes: true }).filter((entry) => entry.isDirectory() && existsSync(join(root, "crates", entry.name, "src")));
  const found = crates.flatMap((entry) => rust(`crates/${entry.name}/src`)).flatMap((path) => nonblockingAccepts(read(path)).map((line) => `${path}:${line}`));
  assert.deepEqual(found, [], "macOS and Windows hand an accepted stream the listener's O_NONBLOCK; call set_nonblocking(false) on it before it is read, written or refused");
});

test("the accept rule rejects a polled listener whose accepted stream stays non-blocking", () => {
  assert.deepEqual(nonblockingAccepts("fn serve(listener: &TcpListener) {\n    listener.set_nonblocking(true).unwrap();\n    let (stream, _) = listener.accept().unwrap();\n    reply(&stream);\n}"), [3]);
  assert.deepEqual(nonblockingAccepts("fn serve(listener: &TcpListener) {\n    listener.set_nonblocking(true).unwrap();\n    let (stream, _) = listener.accept().unwrap();\n    stream.set_nonblocking(false).unwrap();\n    reply(&stream);\n}"), []);
  assert.deepEqual(nonblockingAccepts("fn ready(s: &TcpStream) { s.set_nonblocking(false).unwrap(); }\nfn answer(s: TcpStream) { ready(&s); }\nfn serve(l: &TcpListener) {\n    l.set_nonblocking(true).unwrap();\n    if let Ok((s, _)) = l.accept() { answer(s); }\n}"), []);
  assert.deepEqual(nonblockingAccepts("fn serve(l: &TcpListener) {\n    let (s, _) = l.accept().unwrap();\n    reply(&s);\n}"), []);
  assert.deepEqual(nonblockingAccepts("fn serve(l: &TcpListener) {\n    l.set_nonblocking(true).unwrap();\n    let note = \"s.set_nonblocking(false)\";\n    let (s, _) = l.accept().unwrap();\n    reply(&s, note);\n}"), [4]);
  assert.deepEqual(nonblockingAccepts("fn serve(l: &TcpListener) {\n    l.set_nonblocking(true).unwrap();\n    let (s, _) = l.accept().unwrap();\n    l.set_nonblocking(false).unwrap();\n    reply(&s);\n}"), [3]);
  assert.deepEqual(nonblockingAccepts("fn poll(l: &TcpListener, buf: [u8; 4]) -> Option<TcpStream> {\n    l.set_nonblocking(true).ok()?;\n    let (s, _) = l.accept().ok()?;\n    s.set_nonblocking(false).ok()?;\n    Some(s)\n}"), []);
  assert.deepEqual(nonblockingAccepts("fn serve(l: &TcpListener) {\n    l.set_nonblocking(true).unwrap();\n    let (s, _) = l.accept().unwrap();\n    reply(&s);\n    s.set_nonblocking(false).unwrap();\n}"), [3]);
  assert.deepEqual(nonblockingAccepts("fn serve(l: &TcpListener, other: &TcpStream) {\n    l.set_nonblocking(true).unwrap();\n    let (s, _) = l.accept().unwrap();\n    other.set_nonblocking(false).unwrap();\n    reply(&s);\n}"), [3]);
  assert.deepEqual(nonblockingAccepts("fn ready(x: u8, s: &TcpStream) { s.set_nonblocking(false).unwrap(); }\nfn answer(id: u8, mut s: TcpStream) { s.write_all(b\"x\").unwrap(); ready(id, &s); }\nfn serve(l: &TcpListener) {\n    l.set_nonblocking(true).unwrap();\n    match l.accept() {\n        Ok((s, _)) => answer(1, s),\n        Err(_) => {}\n    }\n}"), [5]);
  assert.deepEqual(nonblockingAccepts("fn ready(x: u8, s: &TcpStream) { s.set_nonblocking(false).unwrap(); }\nfn answer(id: u8, mut s: TcpStream) { ready(id, &s); s.write_all(b\"x\").unwrap(); }\nfn serve(l: &TcpListener) {\n    l.set_nonblocking(true).unwrap();\n    match l.accept() {\n        Ok((s, _)) if busy() => answer(1, s),\n        Ok((s, _)) => { std::thread::spawn(move || answer(2, s)); }\n        Err(_) => {}\n    }\n}"), []);
  assert.deepEqual(nonblockingAccepts("fn serve(l: &UnixListener) {\n    l.set_nonblocking(true).unwrap();\n    for s in l.incoming().flatten() { reply(&s); }\n}"), [3]);
  assert.deepEqual(nonblockingAccepts("fn serve(l: &TcpListener) {\n    l.set_nonblocking(true).unwrap();\n}\n#[cfg(test)]\nmod tests {\n    fn t(l: &TcpListener) { let _ = l.accept(); }\n}"), []);
});

const slotSource = (source) => maskLiterals(production(source));

function composedSlots(declared, code) {
  const composed = new Set(matches(code, /\bcompose(?:_covered)?\(\s*(?:(?:crate::)?chrome_slots::)?SlotId::(\w+)/g));
  const bodies = fnBodies(code);
  const composesDock = bodies.some(({ body }) => matches(body, /\blet\s+(\w+)\s*=\s*(?:(?:crate::)?chrome_slots::)?SlotId::dock\(/g)
    .some((name) => new RegExp(String.raw`\bcompose(?:_covered)?\(\s*${name}\b`).test(body)));
  if (composesDock) for (const slot of declared.filter((name) => /^Dock[A-Z]/.test(name))) composed.add(slot);
  const routes = bodies.find(({ name }) => name === "menu_slot");
  const placesMenu = bodies.some(({ body }) => /target\.and_then\(menu_slot\)/.test(body) && /\bcompose\(slot,/.test(body));
  if (routes && placesMenu) for (const slot of matches(routes.body, /SlotId::(Menus\w+|ProfileSwitcher)/g)) composed.add(slot);
  return composed;
}

test("every declared chrome slot is composed where its chrome renders", () => {
  const declared = matches(block(read(`${ui}/chrome_slots.rs`), /\bslots!\s*\{([\s\S]*?)\n\}/, "the slots! list"), /^\s*(\w+)\s*=/gm);
  const composed = composedSlots(declared, rust(ui).map((path) => slotSource(read(path))).join("\n"));
  requireParity(declared, composed);
});

test("the chrome slot rule rejects a declared slot nothing composes", () => {
  const declared = ["WindowRoot", "SidebarFooter", "DockLeft", "DockRight"];
  const code = "fn a() { compose(SlotId::WindowRoot, w, None, d) }\nfn b() { let slot = SlotId::dock(edge); crate::chrome_slots::compose(slot, w, key, d) }";
  assert.deepEqual([...composedSlots(declared, code)].sort(), ["DockLeft", "DockRight", "WindowRoot"]);
  assert.throws(() => requireParity(declared, composedSlots(declared, code)), /missing GPUI equivalents/);
  assert.deepEqual([...composedSlots(declared, "fn f() { crate::chrome_slots::compose(\n    SlotId::SidebarFooter,\n    w, None, d) }")], ["SidebarFooter"]);
  assert.deepEqual([...composedSlots(declared, slotSource("fn f() { let note = \"compose(SlotId::SidebarFooter, w, None, d)\"; let raw = r#\"compose(SlotId::WindowRoot, w, None, d)\"#; }"))], []);
  assert.deepEqual([...composedSlots(declared, slotSource("fn f() { let label = \"footer\"; compose(SlotId::SidebarFooter, label, None, d) }"))], ["SidebarFooter"]);
  assert.deepEqual([...composedSlots(declared, "fn dock(edge: E) -> SlotId { SlotId::dock(edge) }\npub fn compose(slot: SlotId) -> El { compose_covered(slot, w, None, d, None) }")], []);
});

test("menu slots require a target route and a renderer that consumes it", () => {
  const route = "fn menu_slot(target: &MenuTarget) { (SlotId::MenusTab, None) }";
  const place = "fn placed_menu() { if let Some((slot, key)) = target.and_then(menu_slot) { compose(slot, window, key, stock) } }";
  assert.deepEqual([...composedSlots([], route)], []);
  assert.deepEqual([...composedSlots([], place)], []);
  assert.deepEqual([...composedSlots([], route + place)], ["MenusTab"]);
});

const extensionTabHosts = {
  mac: "engine/ardiacore/src/ardia/core/ardiacore_window.mm",
  macStrip: "engine/ardiacore/src/ardia/core/ac_window_host_tabs.mm",
  windows: "scripts/windows/engine/src/ardia/win/host.cc",
  linux: "engine/ardiacore-linux/src/ardia/linux/ac_linux_app_host.cc",
};

function hostBody(code, signature) {
  const head = signature.exec(code);
  if (!head) return "";
  const open = code.indexOf("{", head.index + head[0].length - 1);
  return code.slice(open, closingBrace(code, open) + 1);
}

test("Little Ardia refreshes pending web modals on desktop host reveal", () => {
  const core = "engine/ardiacore/src/ardia/core";
  const hosts = [
    `${core}/ac_host_visibility.mm`,
    "engine/ardiacore-linux/src/ardia/linux/ac_linux_host_shown.cc",
    "scripts/windows/engine/src/ardia/win/host_visibility.cc",
  ];
  for (const path of hosts) {
    const note = hostBody(withoutComments(read(path)), /void NoteTabShownByHost\([^)]*\) \{/);
    assert.match(note, /if \(shown\) \{\s*ardia::RefreshWebModalDialogs\(contents\);/, path);
  }
  const tab = hostBody(read(`${core}/ac_modal_dialog_host.mm`), /ACTabDialogHost::GetHostView\(\) const \{/);
  assert.match(tab, /host->GetHostView\(\)/, "tab dialogs use the window's synchronized widget level");
  const dialogs = withoutComments(read(`${core}/ac_window_host_dialogs.mm`));
  const level = hostBody(dialogs, /WindowHost::GetZOrderLevel\(\) const \{/);
  assert.match(level, /NSFloatingWindowLevel\s*\? ui::ZOrderLevel::kFloatingWindow\s*: ui::ZOrderLevel::kNormal/);
  const view = hostBody(dialogs, /WindowHost::GetHostView\(\) const \{/);
  assert.match(view, /level = GetZOrderLevel\(\);[\s\S]*widget_->SetZOrderLevel\(level\);[\s\S]*return gfx::NativeView\(host_view_\)/);
  const browser = hostBody(read(`${core}/ac_browser_window.mm`), /ACBrowserWindow::GetZOrderLevel\(\) const \{/);
  assert.match(browser, /host_->GetZOrderLevel\(\)/, "floating browser windows cannot always report kNormal");
  for (const path of ["engine/ardiacore-linux/src/ardia/linux/ac_linux_host.cc", "scripts/windows/engine/src/ardia/win/webui/webui_host_view.cc"]) {
    const attach = hostBody(withoutComments(read(path)), /void ShellHostView::ReattachViewports\(\) \{/);
    assert.match(attach, /page->SetWebContents\(contents\);\s*ardia::RefreshWebModalDialogs\(contents\);/, path);
  }
  const companion = read("engine/patches/chromium-linux-companion-browsers.patch");
  for (const name of ["GetWebContentsModalDialogHost", "GetWebContentsModalDialogHostFor"]) {
    const hook = companion.split(`BrowserView::${name}(`)[1]?.split("@@")[0];
    assert.match(hook, /g_ardia_linux_companion_owner\(browser_\.get\(\)\)[\s\S]*return view->/, name);
  }
});

function earlyReturns(body, value) {
  return [...body.matchAll(/\bif \(/g)].flatMap((match) => {
    let at = match.index + match[0].length;
    for (let depth = 1; at < body.length && depth; at++) {
      if (body[at] === "(") depth++;
      else if (body[at] === ")") depth--;
    }
    const after = body.slice(at).match(/^ ?(?:\{ ?)?return ([^;]+);/);
    return after && after[1].trim() === value ? [{ condition: body.slice(match.index + match[0].length, at - 1), at: match.index }] : [];
  });
}

function topLevelJoins(condition) {
  const joins = new Set();
  for (let at = 0, depth = 0; at < condition.length; at++) {
    if (condition[at] === "(") depth++;
    else if (condition[at] === ")") depth--;
    else if (depth === 0 && ["&&", "||"].includes(condition.slice(at, at + 2))) joins.add(condition.slice(at, at + 2));
  }
  return joins;
}

const guardsBefore = (body, value, parts, before, joinedBy = "&&") => {
  const stop = body.indexOf(before);
  return stop >= 0 && earlyReturns(body, value).some(({ condition, at }) => at < stop &&
    parts.every((part) => condition.includes(part)) && [...topLevelJoins(condition)].every((join) => join === joinedBy));
};

function extensionTabHomeBreaks(sources) {
  const code = Object.fromEntries(Object.entries(sources).map(([os, text]) => [os, withoutComments(text).replace(/\s+/g, " ")]));
  const linuxCreate = hostBody(code.linux, /\bvoid CreateTab\(base::DictValue args, uint64_t parent, AppReply reply\) \{/);
  const linuxAdopt = linuxCreate.slice(linuxCreate.indexOf("content::WebContents* offered = FindOffered(adopt);"), linuxCreate.indexOf("core_.EraseOffer(*adopt_id);"));
  const linuxStays = hostBody(code.linux, /\bbool StaysWhereOpened\(content::WebContents\* contents, uint64_t parent\) \{/);
  const linuxPlace = hostBody(code.linux, /\bbool PlaceTabInParent\(content::WebContents\* contents, uint64_t parent, const std::string& key\) \{/);
  const windowsPlace = hostBody(code.windows, /\bbool Host::PlaceTab\(content::WebContents\* contents, HWND parent\) \{/);
  const windowsCreate = hostBody(code.windows, /\bvoid Host::CreateTab\(base::DictValue args, HWND parent, Reply reply\) \{/);
  const windowsAdopt = windowsCreate.slice(windowsCreate.indexOf("existing = FindOffered(adopt);"), windowsCreate.indexOf("std::string profile_name"));
  const windowsBinding = windowsAdopt.split('result.Set("tab", TabState::TabIdOf(existing));');
  const macAdopt = hostBody(code.mac, /- \(ArdiaCoreAdoption\)adoptTab:\(ArdiaCoreTab\*\)tab \{/);
  const macCanAdopt = hostBody(code.mac, /- \(ArdiaCoreAdoption\)canAdoptTab:\(ArdiaCoreTab\*\)tab \{/);
  const macStrip = hostBody(code.macStrip, /\bvoid WindowHost::OnTabStripModelChanged\([^)]*\) \{/);
  const rules = {
    "linux: an offered tab first stays where it opened": /\bif \( ?!StaysWhereOpened\(offered, parent\) && !PlaceTabInParent\(offered, parent, key\) ?\)/.test(linuxAdopt),
    "linux: an adopted offer keeps the id Chromium gave it":
      /^content::WebContents\* offered = FindOffered\(adopt\);.*\bcore_\.SetTab\(key, offered\); .*result\.Set\("tab", AppTabObserver::TabIdOf\(offered\)\);/.test(linuxAdopt + linuxCreate.slice(linuxCreate.indexOf("core_.EraseOffer(*adopt_id);"), linuxCreate.indexOf("reply.SendDict", linuxCreate.indexOf("core_.EraseOffer(*adopt_id);")))),
    "linux: StaysWhereOpened keeps a tab only in a hosted Browser of its window and profile":
      guardsBefore(linuxStays, "false", ["found == hosted_.end()", "found->second.parent != parent", "found->second.profile != Profile::FromBrowserContext(contents->GetBrowserContext())"], "GetTabStripModel()", "||"),
    "linux: PlaceTabInParent leaves a tab already in its window and profile's Browser":
      guardsBefore(linuxPlace, "true", ["current->second.profile == profile", "current->second.parent == parent", "(current->second.owner_key == key || (bound && bound->key() == key))"], "NewPage(parent, profile)"),
    "windows: PlaceTab leaves a tab already in its window and profile's Browser":
      guardsBefore(windowsPlace, "true", ["current->second.parent == parent", "current->second.profile == profile"], "BrowserFor(parent, profile)"),
    "windows: an adopted offer keeps the id Chromium gave it":
      windowsBinding.length === 2 && windowsBinding[0].startsWith("existing = FindOffered(adopt);") &&
      windowsBinding[0].includes("core_.SetTab(key, existing);") && windowsBinding[0].includes("if (!PlaceTab(existing, parent))"),
    "windows: PlaceTab never moves a tab into the Browser it lives in":
      guardsBefore(windowsPlace, "true", ["from == target"], "MoveTab(contents, from, target)"),
    "macos: adoptTab never moves a tab out of the Browser it lives in":
      guardsBefore(macAdopt, "ArdiaCoreAdoptionAdopted", ["from == to"], "DetachTabAtForInsertion("),
    "macos: canAdoptTab accepts a tab already in its window's Browser for its profile":
      guardsBefore(macCanAdopt, "ArdiaCoreAdoptionAdopted", ["_host->ExistingBrowserFor(profile) == from"], "AdmitTabsFor(profile)"),
    "macos: a tab Chromium inserts is reported where it is, never re-homed":
      macStrip.includes("didInsertTab:bridge->tab()") && !/\b(?:DetachTabAtForInsertion|InsertDetachedTabAt|DetachAndDeleteWebContentsAt|MoveTabTo|adoptTab|placeTab)\b/.test(macStrip),
  };
  return Object.entries(rules).filter(([, kept]) => !kept).map(([rule]) => rule);
}

const extensionTabReverts = [
  ["linux", "linux: an offered tab first stays where it opened", /!StaysWhereOpened\(offered, parent\) &&\s*/],
  ["linux", "linux: an adopted offer keeps the id Chromium gave it", /result\.Set\("tab", AppTabObserver::TabIdOf\(offered\)\);/, 'result.Set("tab", 0);'],
  ["linux", "linux: StaysWhereOpened keeps a tab only in a hosted Browser of its window and profile", /found->second\.parent != parent \|\|\s*/],
  ["linux", "linux: PlaceTabInParent leaves a tab already in its window and profile's Browser", /current->second\.parent == parent &&\s*\(current->second\.owner_key == key \|\| \(bound && bound->key\(\) == key\)\)/, "current->second.owner_key == key"],
  ["windows", "windows: PlaceTab leaves a tab already in its window and profile's Browser", /current->second\.parent == parent &&\s*/],
  ["windows", "windows: an adopted offer keeps the id Chromium gave it", /core_\.SetTab\(key, existing\);/],
  ["windows", "windows: an adopted offer keeps the id Chromium gave it", /!PlaceTab\(existing, parent\)/, "false"],
  ["windows", "windows: an adopted offer keeps the id Chromium gave it", /result\.Set\("tab", TabState::TabIdOf\(existing\)\);(\s*std::move\(reply\)\.Run\(std::move\(result\)\);\s*return;\s*\}\s*std::string profile_name)/, 'result.Set("tab", 0);$1'],
  ["windows", "windows: PlaceTab never moves a tab into the Browser it lives in", /if \(from == target\) \{\s*return true;\s*\}\s*/],
  ["mac", "macos: adoptTab never moves a tab out of the Browser it lives in", /if \(from == to\) \{\s*return ArdiaCoreAdoptionAdopted;\s*\}\s*/],
  ["mac", "macos: canAdoptTab accepts a tab already in its window's Browser for its profile", /if \(_host->ExistingBrowserFor\(profile\) == from\) \{\s*return ArdiaCoreAdoptionAdopted;\s*\}\s*/],
  ["macStrip", "macos: a tab Chromium inserts is reported where it is, never re-homed", /(\[delegate window:owner\s*didInsertTab:)/, "tab_strip_model->DetachTabAtForInsertion(inserted.index);\n        $1"],
];

test("a tab an extension opens stays in the hosted Browser of its window and profile on macOS, Windows and Linux", () => {
  const sources = Object.fromEntries(Object.entries(extensionTabHosts).map(([os, path]) => [os, read(path)]));
  assert.deepEqual(extensionTabHomeBreaks(sources), [], "an extension's tab that already lives in its window and profile's Browser must stay there, or the extension sees onDetached, windows.onCreated and onAttached and its tab id's windowId goes stale (#8357, #8326)");
});

test("the extension tab home rule rejects every guard it targets when that guard is reverted", () => {
  const sources = Object.fromEntries(Object.entries(extensionTabHosts).map(([os, path]) => [os, read(path)]));
  for (const [os, rule, guard, replacement = ""] of extensionTabReverts) {
    assert.match(sources[os], guard, `the ${rule} guard moved; update its revert`);
    assert.deepEqual(extensionTabHomeBreaks({ ...sources, [os]: sources[os].replace(guard, replacement) }), [rule]);
  }
  const bind = "core_.SetTab(key, existing);";
  const afterPlacement = sources.windows.replace(bind, "").replace('result.Set("tab", TabState::TabIdOf(existing));', (result) => bind + " " + result);
  assert.notEqual(afterPlacement, sources.windows);
  assert.deepEqual(extensionTabHomeBreaks({ ...sources, windows: afterPlacement }), []);
  const either = sources.windows.replace(/current->second\.parent == parent &&/, "current->second.parent == parent ||");
  assert.deepEqual(extensionTabHomeBreaks({ ...sources, windows: either }), ["windows: PlaceTab leaves a tab already in its window and profile's Browser"]);
  const bothKeys = sources.linux.replace(/current->second\.owner_key == key \|\| \(bound && bound->key\(\) == key\)/, "current->second.owner_key == key && (bound && bound->key() == key)");
  assert.notEqual(bothKeys, sources.linux, "the PlaceTabInParent key choice moved; update its flip");
  assert.deepEqual(extensionTabHomeBreaks({ ...sources, linux: bothKeys }), ["linux: PlaceTabInParent leaves a tab already in its window and profile's Browser"]);
  const anyMismatch = sources.linux.replace(/found->second\.parent != parent \|\|/, "found->second.parent != parent &&");
  assert.deepEqual(extensionTabHomeBreaks({ ...sources, linux: anyMismatch }), ["linux: StaysWhereOpened keeps a tab only in a hosted Browser of its window and profile"]);
  const commented = sources.windows.replace(/(if \(from == target\) \{\s*return true;\s*\})/, "/* $1 */");
  assert.deepEqual(extensionTabHomeBreaks({ ...sources, windows: commented }), ["windows: PlaceTab never moves a tab into the Browser it lives in"]);
});

const waylandClient = "third_party/gpui/gpui_linux/src/linux/wayland/client.rs";

test("Wayland external links forward the launch token to the routed surface", () => {
  const linux = "engine/ardiacore-linux/src/ardia/linux";
  const fn = (path, name) => rustFns(production(read(path))).find((item) => item.name === name)?.body ?? "";
  const launch = withoutComments(read(`${linux}/ac_linux_launch_urls.cc`));
  assert.match(launch, /LinkActivation\([\s\S]*kXdgActivationTokenSwitch[\s\S]*kDesktopStartupIdSwitch[\s\S]*Pending\(\)\.Add\(launch.urls, std::move\(activation\)\)/);
  assert.match(read(`${linux}/ac_linux_app_host.cc`), /payload\.Set\("activationToken", std::move\(batch.activation.token\)\)/);
  assert.match(read(`${linux}/ac_linux_hand_off.cc`), /LinksRequest\(1, plan\.takeable\.urls, launch\.activation\)/);
  assert.match(fn(`${app}/instance/mod.rs`, "hand_off_with"), /launch_activation\([^]*?platform::forward_recording\([^]*?wait,\s*activation,/);
  assert.match(fn(`${app}/instance/mod.rs`, "send_link"), /request\["activationToken"\] = Value::String\(token\)/);
  assert.match(fn(`${app}/control_protocol.rs`, "parse_request"), /LinkActivation::from_wire\(doc.get\("activationToken"\)/);
  assert.match(fn(`${app}/ipc_wire.rs`, "answer_parsed"), /answer_control_with_activation\(\s*connection,\s*&method,\s*&params,\s*activation/);
  assert.match(fn(`${app}/ipc.rs`, "answer_control_with_activation"), /open_url_activated\(url, crate::links::Batch::SINGLE, activation\)/);
  assert.match(production(read("crates/ardia-engine/src/bridge_event.rs")), /"openUrls" => EngineEvent::OpenUrls \{\s*activation: LinkActivation::from_wire\(\s*event.get\("activationToken"\)/);
  assert.match(fn(`${app}/events_pump.rs`, "apply_event"), /EngineEvent::OpenUrls[^]*?activation\.take_for_link\(\)/);
  const links = (name) => fn(`${app}/coordinator/links.rs`, name);
  const planned = links("open_planned_link");
  assert.match(planned, /origin\.activation != LinkActivation::Background[^]*?target\.activation = origin\.activation\.clone\(\)[^]*?self\.activate_link_tab\(target\)/);
  assert.match(planned, /self\.create_planned_link\(url, plan, &opened, private_window, origin\)/);
  assert.match(links("finish_link_activation"), /self\.focus_existing_link_window\(window, target\.activation\.clone\(\)\)/);
  const routed = links("create_planned_link");
  assert.match(routed, /self\.focus_existing_link_window\(window, origin\.activation\)/);
  assert.match(links("focus_existing_link_window"), /self\.focus_link_window\(window, activation, false\)/);
  assert.match(routed, /self\.focus_link_window\(window, origin\.activation, true\)/);
  assert.match(fn(`${app}/coordinator/links.rs`, "focus_link_window"), /if self.config.background \{\s*return;[^]*?LinkActivation::Token\(token\)[^]*?FocusWindowWithToken \{ window, token \}/);
  assert.match(routed, /LinkPlan::NewWindow[^]*?if origin\.activation == LinkActivation::Background \{\s*Action::OpenBackgroundWindow/);
  assert.match(fn(`${state}/actions/mod.rs`, "run"), /Action::OpenBackgroundWindow[^]*?\.open_window_with_focus\(kind, Some\(profile\), Some\(url\), None, false\)/);
  assert.match(fn(`${state}/actions/window_ops.rs`, "open_bare_window"), /if focus \{\s*Arc::make_mut\(&mut self\.s\.focus_order\)\.insert/);
  assert.match(fn(`${app}/shell/mod.rs`, "open_browser_window"), /let background = !self\.coordinator\.should_focus_browser_window\(&window\)/);
  const request = fn(`${app}/shell/effects.rs`, "request_focus");
  assert.match(request, /if background \{[^]*?else \{\s*Self::focus_window\(handle, token.as_deref\(\), cx\)/);
  assert.match(request, /pending_focus\.take\(\)\.filter\(\|\(id, _\)\| id == &window\)[^]*?token\.or_else\(\|\| pending\.and_then\(\|\(_, token\)\| token\)\)[^]*?pending_focus = Some\(\(window, token\)\)/);
  const focus = fn(`${app}/shell/utility.rs`, "focus_window");
  assert.match(focus, /window\.activate_window_with_token\(token\)/);
  assert.doesNotMatch(focus, /window\.activate_window\(\)/);
  const wayland = fn(waylandClient.replace("client.rs", "window.rs"), "activate_with_token");
  assert.match(wayland, /activate_surface\(\s*state.globals.activation.as_ref\(\),\s*token.to_owned\(\),\s*&state.surface/);
  assert.doesNotMatch(wayland, /get_activation_token|self\.activate\(/);
  assert.match(fn(waylandClient, "activate_surface"), /activation\.activate\(token, surface\)/);
});

test("the Wayland smoke gets its keyboard acknowledgement only after GPUI dispatches modifiers to the focused window", () => {
  const source = withoutComments(read(waylandClient));
  const modifiers = source.slice(source.indexOf("wl_keyboard::Event::Modifiers"), source.indexOf("wl_keyboard::Event::Key {"));
  assert.match(modifiers, /update_keyboard_modifiers\([\s\S]*if let Some\(focused_window\) = focused_window \{\s*focused_window\.handle_input\(input\);\s*log::debug!\(target: "gpui_wayland_keyboard", "focused keyboard received modifiers"\);/);
});

function sharedSeatDeviceBreaks(source) {
  const code = withoutComments(source.split(/#\[cfg\(test\)\]\s*mod tests \{/)[0]).replace(/\s+/g, " ");
  const helper = code.match(/\bfn seat_selection_devices\([^)]*\) -> SeatSelectionDevices \{(.*?)\n?\} (?:fn|pub|impl|struct|enum|type|const|static)\b/)?.[1] ?? "";
  const rest = code.replace(helper, "");
  const write = code.match(/\bpub\(crate\) fn write_to_clipboard\(&self, item: gpui::ClipboardItem\) \{(.*?)pub\(crate\) fn read_from_primary/)?.[1] ?? "";
  const rules = {
    "GPUI asks for a seat's data or primary selection device only in seat_selection_devices":
      !/\.get_data_device\(|primary_selection_manager[^;]*\.get_device\(|manager\.get_device\(/.test(rest) && /\.get_data_device\(/.test(helper),
    "seat_selection_devices makes no device on a display GPUI shares with Chromium":
      /^ ?if shares_host_display \{ return \(None, None\); \}/.test(helper),
    "GPUI says it shares the display when it attaches to Chromium's":
      /\bseat_selection_devices\( ?host\.is_some\(\),/.test(code),
    "GPUI offers a drag to the platform only while it has a data device to start it on":
      /\bpub fn can_start_external_drag\(&self\) -> bool \{ self\.0\.upgrade\(\)\.is_some_and\(\|client\| \{ let state = client\.borrow\(\); state\.globals\.data_device_manager\.is_some\(\) && state\.data_device\.is_some\(\) \}\) \}/.test(code),
    "a copy on a shared display goes to the host that owns the data device":
      write.indexOf("if write_clipboard_through_host(host, &item) { return; }") >= 0 &&
      write.indexOf("if write_clipboard_through_host(host, &item) { return; }") < write.indexOf(".set_selection("),
  };
  return Object.entries(rules).filter(([, kept]) => !kept).map(([rule]) => rule);
}

const sharedSeatReverts = [
  ["GPUI asks for a seat's data or primary selection device only in seat_selection_devices", /let \(data_device, primary_selection\) = seat_selection_devices\(/, "let stray = globals.data_device_manager.as_ref().map(|m| m.get_data_device(&seat, &qh, ()));\n        let (data_device, primary_selection) = seat_selection_devices("],
  ["seat_selection_devices makes no device on a display GPUI shares with Chromium", /if shares_host_display \{\s*return \(None, None\);\s*\}\s*/],
  ["GPUI says it shares the display when it attaches to Chromium's", /seat_selection_devices\(\s*host\.is_some\(\),/, "seat_selection_devices(\n            false,"],
  ["GPUI offers a drag to the platform only while it has a data device to start it on", /&& state\.data_device\.is_some\(\)/, ""],
  ["a copy on a shared display goes to the host that owns the data device", /if write_clipboard_through_host\(host, &item\) \{\s*return;\s*\}\s*/],
];

test("Wayland tab drags start on the host device while the pointer is grabbed", () => {
  const client = read(waylandClient);
  assert.match(client, /get_pointer_window\(&mut state, &origin\)/);
  assert.match(client, /host\.start_tab_drag\(\s*surface\.id\(\)\.as_ptr\(\)[^,]+,\s*origin\.as_ptr\(\)/);
  assert.doesNotMatch(client, /refresh_hyprland_pointer|pointer_after_release/);
});

test("GPUI on Chromium's shared Wayland display leaves the seat one data device, Chromium's, and copies through it", () => {
  assert.deepEqual(sharedSeatDeviceBreaks(read(waylandClient)), [], "mutter keeps only a client's last wl_data_device and Hyprland only its first, so a second device in the shared connection starves one side of every selection (#8794, #7658)");
});

test("the shared seat device rule rejects every guard it targets when that guard is reverted", () => {
  const source = read(waylandClient);
  for (const [rule, guard, replacement = ""] of sharedSeatReverts) {
    assert.match(source, guard, `the ${rule} guard moved; update its revert`);
    assert.deepEqual(sharedSeatDeviceBreaks(source.replace(guard, replacement)), [rule]);
  }
});

const linuxPageInputRoutes = ["routes_native_view_input", "set_native_view_input"];

function unroutedLinuxPageInput(source) {
  const code = maskLiterals(production(source));
  const backend = /\bimpl\s+(?:gpui::)?PlatformWindow\s+for\s+(\w+)/.exec(code)?.[1];
  const fns = fnBodies(code);
  if (!backend || !fns.some(({ name }) => name === "attach_native_view")) return [];
  return linuxPageInputRoutes
    .filter((route) => !fns.some(({ name, body }) => name === route && /\w/.test(body.slice(1, -1))))
    .map((route) => `${backend} never implements ${route}`);
}

test("every Linux window that hosts a page routes clicks between the page and what GPUI draws over it", () => {
  const hosts = rust("third_party/gpui/gpui_linux/src").filter((path) => /\bfn\s+attach_native_view\b/.test(production(read(path))));
  assert.ok(hosts.length >= 2, `expected the X11 and Wayland windows to host pages, found ${hosts}`);
  const unrouted = hosts.flatMap((path) => unroutedLinuxPageInput(read(path)).map((miss) => `${path}: ${miss}`));
  assert.deepEqual(unrouted, [], "a Linux page is another client's window or surface, so only the input shape or region GPUI sets from its native-view input steps lets a menu's outside-click catcher over the page take the click (#7595)");
});

test("the Linux page input rule rejects a page host that leaves the input steps unrouted", () => {
  const host = "impl PlatformWindow for X11Window {\n    unsafe fn attach_native_view(&self) -> Option<()> { None }\n";
  assert.deepEqual(unroutedLinuxPageInput(`${host}}\n`), [
    "X11Window never implements routes_native_view_input",
    "X11Window never implements set_native_view_input",
  ]);
  assert.deepEqual(unroutedLinuxPageInput(`${host}    fn routes_native_view_input(&self) -> bool { self.0.routes() }\n    fn set_native_view_input(&self, _steps: &[NativeViewInputStep]) {}\n}\n`), [
    "X11Window never implements set_native_view_input",
  ]);
  assert.deepEqual(unroutedLinuxPageInput(`${host}    fn routes_native_view_input(&self) -> bool { self.0.routes() }\n    fn set_native_view_input(&self, steps: &[NativeViewInputStep]) { self.0.set_input(steps); }\n}\n`), []);
  assert.deepEqual(unroutedLinuxPageInput("impl PlatformWindow for HeadlessWindow {\n    fn bounds(&self) {}\n}\n"), []);
});

const classAppId = /\bapp_id:\s*Some\(\s*(?:[\w:]*\bWindowClass::\w+|spec\.class)\.app_id\(\)\s*\)/;

function windowOptionBodies(code) {
  return [...code.matchAll(/(?<!->\s*(?:gpui::)?)\bWindowOptions\s*\{/g)].map((match) => {
    let at = match.index + match[0].length - 1;
    for (let depth = 0; at < code.length; at++) {
      if (code[at] === "{") depth++;
      else if (code[at] === "}" && --depth === 0) break;
    }
    return code.slice(match.index, at + 1);
  });
}

function unclassedWindows(source) {
  const code = production(source);
  const misses = windowOptionBodies(maskLiterals(code))
    .filter((body) => /\btitlebar:\s*Some\(/.test(body) && !classAppId.test(body))
    .map((body) => body.split("\n")[0]);
  const literals = [...code.matchAll(/\bapp_id:\s*Some\(\s*"[^"]*"/g)].map((match) => match[0]);
  return [...misses, ...literals];
}

test("every titled GPUI window advertises the app id its Linux package installs a desktop entry for", () => {
  const sources = [...rust(ui), ...rust(app)];
  const unclassed = sources.flatMap((path) => unclassedWindows(read(path)).map((miss) => `${path}: ${miss}`));
  assert.deepEqual(unclassed, [], "a hardcoded or missing app id leaves Wayland's xdg_toplevel app id and X11's WM_CLASS matching no installed desktop entry, so docks lose Ardia's name, icon and grouping (#9000)");
  const bundleIds = rust(ui).filter((path) => production(read(path)).includes('"dev.ardia.browser"'));
  assert.deepEqual(bundleIds, [], "dev.ardia.browser is the macOS dev bundle id, never a window's app id");
});

test("the window classes match the packaged desktop entries and the Chromium host's classes", () => {
  const classes = matches(read(`${ui}/window/mod.rs`), /WindowClass::\w+ => "([^"]+)"/g).sort();
  const formats = read("scripts/linux/linux_formats.py");
  const packaged = [
    ...matches(block(formats, /^MAIN_DESKTOP_ENTRY = ([\s\S]*?)\nWINDOW_CLASSES/m, "MAIN_DESKTOP_ENTRY"), /StartupWMClass=([\w-]+)\\n/g),
    ...matches(block(formats, /^WINDOW_CLASSES = \{(.*)\}$/m, "WINDOW_CLASSES"), /'([\w-]+)':/g),
  ].sort();
  const host = matches(read("engine/ardiacore-linux/src/ardia/linux/ac_linux_window_lifecycle.h"), /k\w+WindowClass\[\] = "([^"]+)"/g);
  assert.deepEqual(classes, packaged, "each GPUI window class needs a desktop entry with that StartupWMClass");
  assert.deepEqual([...host, "ardia"].sort(), classes, "GPUI and the Chromium host give the same windows the same class");
});

test("the window app id rule rejects a hardcoded, missing or bundle app id", () => {
  const titled = (field) => `fn options() -> WindowOptions {\n    WindowOptions {\n        titlebar: Some(TitlebarOptions::default()),\n${field}        ..WindowOptions::default()\n    }\n}\n`;
  assert.deepEqual(unclassedWindows(titled('        app_id: Some("dev.ardia.browser".into()),\n')), ["WindowOptions {", 'app_id: Some("dev.ardia.browser"']);
  assert.deepEqual(unclassedWindows(titled("")), ["WindowOptions {"]);
  assert.deepEqual(unclassedWindows(titled("        app_id: Some(crate::window::WindowClass::Main.app_id()),\n")), []);
  assert.deepEqual(unclassedWindows(titled("        app_id: Some(spec.class.app_id()),\n")), []);
  assert.deepEqual(unclassedWindows("fn pill() -> WindowOptions {\n    WindowOptions {\n        titlebar: None,\n        ..WindowOptions::default()\n    }\n}\n"), []);
});

function occludingHoverCardBodies(source) {
  const code = maskLiterals(production(source));
  return [...code.matchAll(/\b(?:glass_panel|popover|(?:popover|command|control|sheet|solid)_panel)\s*\(|\.\s*occlude\s*\(/g)].map((m) => m[0].replace(/\s+/g, ""));
}

test("hover card bodies never occlude the hover_card shell that dismisses them on leave", () => {
  const groupPanel = read(`${ui}/sidebar/group_list/panel.rs`);
  assert.deepEqual(
    occludingHoverCardBodies(groupPanel),
    [],
    "GroupPanel renders inside hover_card::card_shell, so an inner .occlude() or glass_panel() blocks card_hover and leaves the collapsed folder preview stuck on screen (#9302); use Palette::hover_panel",
  );
  assert.match(
    production(groupPanel),
    /\.hover_panel\s*\(/,
    "GroupPanel renders its glass/fallback shell through Palette::hover_panel",
  );
  const bodies = [
    { path: `${ui}/media/mini_player.rs`, fn: "hover_player" },
    { path: `${ui}/live/views.rs`, fn: "calendar_card" },
  ];
  for (const { path, fn } of bodies) {
    const body = fnBodies(maskLiterals(production(read(path)))).find(({ name }) => name === fn)?.body;
    assert.ok(body, `expected ${fn} in ${path}`);
    assert.match(body, /\.hover_panel\s*\(/, `${path}#${fn} shares the tab hover card's Palette::hover_panel material and fallback`);
    assert.deepEqual(
      occludingHoverCardBodies(body),
      [],
      `${path}#${fn} renders inside hover_card::card_for and must not occlude its parent's card_hover`,
    );
  }
});

test("the hover card occlusion rule rejects glass_panel, popover and .occlude inside a hover card body", () => {
  assert.deepEqual(occludingHoverCardBodies('glass_panel("group-panel", p.glass, r, &p)'), ["glass_panel("]);
  assert.deepEqual(occludingHoverCardBodies('popover("p", p.glass, w, &p)'), ["popover("]);
  assert.deepEqual(occludingHoverCardBodies('div().occlude()'), [".occlude("]);
  assert.deepEqual(occludingHoverCardBodies('p.popover_panel("p", r)'), ["popover_panel("]);
  assert.deepEqual(occludingHoverCardBodies('p.hover_panel("group-panel", r)'), []);
});

const designBaselinePath = "scripts/gpui-design-baseline.json";
const designNumber = String.raw`-?\d[\d_]*(?:\.\d*)?(?:_?f(?:32|64))?`;
const designLength = String.raw`(?:gpui::)?(?:px|rems)\(\s*${designNumber}\s*\)`;
const rawRadius = new RegExp(String.raw`\.rounded(?:_(?:t|b|l|r|tl|tr|bl|br))?\(\s*${designLength}\s*\)|\.rounded_(?:xs|sm|md|lg|xl|[2-9]xl)\(\)`, "g");
const spacingCall = String.raw`\.(?:gap(?:_x|_y)?|p[xytblr]?|m[xytblr]?)`;
const rawSpacing = new RegExp(String.raw`${spacingCall}\(\s*(?:gpui::)?(?:px|rems)\(\s*(${designNumber})\s*\)\s*\)|${spacingCall}_(?!0\(\))\d+(?:p5)?\(\)`, "g");
const badgeCorner = /\.rounded(?:_\w+)?\(\s*(?:gpui::)?px\(\s*(?:(?:crate|ardia_theme|tokens|primitives|::)\s*::\s*)*(?:\w+\s*::\s*)*radius\s*::\s*badge\(\)\s*\)\s*\)/g;
const stateFillCall = /\.(?:hover|active|group_hover|group_active)\s*\(/g;
const washCall = /\.(?:opacity|with_alpha)\s*\(|(?<![.\w])(?:white|black)\s*\(/g;
const washNumber = String.raw`-?\d[\d_]*(?:\.\d*)?(?:_?f(?:32|64))?`;
const washLiteral = new RegExp(String.raw`^(?:(${washNumber})|if\s[^{}]+\{\s*(${washNumber})\s*\}\s*else\s*\{\s*(${washNumber})\s*\})$`);
function activates({ name, args }) {
  return /^(?:on_click|on_mouse_down|on_mouse_up|cursor_pointer|a11y_button)$/.test(name) ||
    (/^a11y(?:_raw)?$/.test(name) && /^\s*Role::(?:Button|MenuItem|Tab|Link|Checkbox|Switch)\b/.test(args));
}

const designRules = {
  "raw-radius": "a raw corner radius; use a role radius from crate::primitives::tokens (radius::control(), radius::field(), radius::card(), radius::sheet(), capsule(h), concentric(outer, inset)) or the control primitive that owns the corner",
  "badge-radius-on-control": "a clickable element with radius::badge(); a pressable control gets its corner from PushButton, IconButton, PillButton, ListRow or radius::control(), radius::badge() is for static badges",
  "hand-state-fill": "a hand-written hover or press fill (.hover/.active/.group_hover with .bg); use ListRow, IconButton (.fills), PushButton, PillButton, or hover_fill_layer(p.row_hover, ..) so the fill, motion and press state stay shared",
  "raw-spacing": "a raw padding, margin or gap; use px(spacing(space::XXS..HUGE)) from crate::primitives::tokens or the primitive's own padding",
  "literal-wash": "a literal alpha (.opacity(0.4), .with_alpha(0.3), white(0.1)); use DISABLED_OPACITY or the opacity scale in crate::primitives::tokens, or a semantic wash role on Palette, so washes stay shared across light, dark and High Contrast",
  "restyled-primitive": "a shared primitive restyled through a variable, a helper, a builder closure, or a conditional state style; pick a variant or size, or add the look to the primitive as a variant, so one fix reaches every caller",
  "hand-text-style": "a text_size chain whose size and weight (or size and line height) equal a TextRole; use TextRole::<Role>.apply(el) from crate::primitives::tokens::typography",
  "hand-text-pair": "a text_size and font_weight pair built by hand; use a TextRole, or add the role to TextRole when no role fits",
  "hand-built-card-or-pill": "a hand-built group card, pill or empty line (warning-level heuristic); use list::group_box (or group_well) for a bordered group card, Badge for a text pill, list::empty_line for a quiet empty message",
};

function washSpans(code) {
  const spans = [];
  for (const match of code.matchAll(/\.(?:with_animation|when)\s*\(/g)) {
    const open = match.index + match[0].length - 1;
    const close = closingParen(code, open);
    const args = code.slice(open + 1, close);
    if (match[0].includes("when") && !/^[^,]*\bhidden\b/.test(args)) continue;
    spans.push([open, close]);
  }
  return spans;
}

function literalWash(code, open) {
  const literal = washLiteral.exec(code.slice(open + 1, closingParen(code, open)).trim());
  if (!literal) return false;
  return literal.slice(1).some((value) => value !== undefined && ![0, 1].includes(Number(value.replace(/_?f(?:32|64)$|_/g, ""))));
}

function chainAround(code, start, end) {
  const [from, to] = chainBounds(code, start, end);
  return code.slice(from, to);
}

function chainBounds(code, start, end) {
  let from = start - 1;
  for (let depth = 0; from >= 0; from--) {
    const c = code[from];
    if (")]}".includes(c)) depth++;
    else if ("([{".includes(c)) {
      if (depth === 0) break;
      depth--;
    } else if (depth === 0 && (c === ";" || c === "," || (c === "=" && !"=!<>".includes(code[from - 1]) && code[from + 1] !== "="))) {
      if (code[from + 1] === ">") from++;
      break;
    }
  }
  let to = end;
  for (let depth = 0; to < code.length; to++) {
    const c = code[to];
    if ("([{".includes(c)) depth++;
    else if (")]}".includes(c)) {
      if (depth === 0) break;
      depth--;
    } else if (depth === 0 && (c === ";" || c === ",")) break;
  }
  return [from + 1, to];
}

function closingParen(code, open) {
  for (let depth = 0, at = open; at < code.length; at++) {
    if (code[at] === "(") depth++;
    else if (code[at] === ")" && --depth === 0) return at;
  }
  return code.length;
}

const primitiveType = String.raw`(?:PushButton|IconButton|CloseButton|PillButton|MenuRow|ListRow|Select|PopUp|Toggle|Segmented|Checkbox|Slider|StepperButton|TabControl|ActionTile)`;
const primitiveCtor = String.raw`(?:\w+::)*${primitiveType}::(?!layer\b)[a-z]\w*`;
const restyleMethod = /^(?:bg|rounded\w*|text_color|text_size|font_weight|line_height|border\w*|shadow\w*|hover|active|p|px|py|pt|pb|pl|pr)$/;
const branchMethod = /^(?:when|when_some|when_none|when_else|map)$/;
const chainLead = /^(?:(?:move\s+)?\|[^|]*\|\s*)?(?:return\s+|break\s+)?$/;
const primitiveHelper = new RegExp(String.raw`->\s*(?:\w+::)*${primitiveType}\s*$`);

function chainCalls(chain) {
  const calls = [];
  for (let at = 0, depth = 0; at < chain.length; at++) {
    const c = chain[at];
    if ("([{".includes(c)) depth++;
    else if (")]}".includes(c)) depth--;
    else if (depth === 0 && c === ".") {
      const call = /^\.\s*(\w+)\s*(?:::\s*<[^()]*>\s*)?\(/.exec(chain.slice(at));
      if (!call) continue;
      const open = at + call[0].length - 1;
      const close = closingParen(chain, open);
      calls.push({ name: call[1], at, argsAt: open + 1, args: chain.slice(open + 1, close) });
      at = close;
    }
  }
  return calls;
}

function closureCalls(calls, base = 0) {
  const hits = [];
  for (const call of calls) {
    if (!branchMethod.test(call.name)) continue;
    let end = 0;
    for (const head of call.args.matchAll(/\|\s*(?:mut\s+)?(\w+)\s*(?::[^|,]*)?(?:,[^|]*)?\|\s*\{?\s*/g)) {
      if (head.index < end) continue;
      const from = head.index + head[0].length;
      const [, to] = chainBounds(call.args, from, from + head[1].length);
      end = to;
      if (!new RegExp(String.raw`^${head[1]}\b`).test(call.args.slice(from))) continue;
      const inner = chainCalls(call.args.slice(from, to));
      const at = base + call.argsAt + from;
      hits.push(...inner.map((hit) => ({ ...hit, at: at + hit.at })));
      hits.push(...closureCalls(inner, at));
    }
  }
  return hits;
}

function primitiveHelpers(code) {
  return fnBodies(code).filter(({ signature }) => primitiveHelper.test(signature.trim())).map(({ name }) => name);
}

function conditionalStateStyle({ name, args }) {
  if (!/^(?:active|hover|group_active|group_hover|focus|in_focus|focus_visible|drag_over|group_drag_over)$/.test(name)) return false;
  const start = name.startsWith("group_") ? chainBounds(args, 0, 0)[1] + 1 : 0;
  return /^\s*(?:move\s+)?\|[^|]*\|[\s\S]*\b(?:if|match)\b/.test(args.slice(start));
}

function restyledPrimitives(code, helpers = primitiveHelpers(code)) {
  const helper = helpers.length ? `|${helpers.join("|")}` : "";
  const root = new RegExp(String.raw`(?<![\w:.])(?:(${primitiveCtor})${helper})\s*\(`, "g");
  const hits = new Set();
  const restyles = (from, to, ownChain) => {
    const calls = chainCalls(code.slice(from, to));
    for (const call of calls) {
      if ((!ownChain && restyleMethod.test(call.name)) || conditionalStateStyle(call)) hits.add(from + call.at);
    }
    for (const call of closureCalls(calls, from)) {
      if (restyleMethod.test(call.name) || conditionalStateStyle(call)) hits.add(call.at);
    }
  };
  const fns = fnBodies(code);
  for (const match of code.matchAll(root)) {
    if (/\bfn\s+$/.test(code.slice(Math.max(0, match.index - 8), match.index))) continue;
    const [from, to] = chainBounds(code, match.index, closingParen(code, match.index + match[0].length - 1) + 1);
    if (!chainLead.test(code.slice(from, match.index).trim())) continue;
    restyles(match.index, to, match[1] !== undefined);
    const bound = /\blet\s+(?:mut\s+)?(\w+)\s*(?::[^=;]*)?=\s*$/.exec(code.slice(Math.max(0, from - 120), from + 1).replace(/\s+$/, " "));
    if (!bound) continue;
    const name = bound[1];
    const scope = innermostFn(fns, match.index);
    const end = scope ? scope.end : code.length;
    const rebound = new RegExp(String.raw`\blet\s+(?:mut\s+)?${name}\b`, "g");
    rebound.lastIndex = to;
    const until = Math.min(end, rebound.exec(code)?.index ?? end);
    const use = new RegExp(String.raw`(?<![\w.:])${name}\b(?=\s*\.)`, "g");
    use.lastIndex = to;
    for (let at = use.exec(code); at && at.index < until; at = use.exec(code)) {
      const [start, stop] = chainBounds(code, at.index, at.index + name.length);
      if (chainLead.test(code.slice(start, at.index).trim())) restyles(at.index, stop, false);
    }
  }
  return [...hits].sort((a, b) => a - b);
}

const sizeToken = /^px\(\s*(?:(?:crate|ardia_theme|primitives|tokens|::)\s*::\s*)*(?:type_size\s*::\s*(\w+)\s*\(\s*\)|TypeSize\s*::\s*(\w+)\s*\.\s*points\s*\(\s*\))\s*\)$/;
const heightToken = /^px\(\s*(?:(?:crate|ardia_theme|primitives|tokens|::)\s*::\s*)*(?:line_height\s*::\s*(\w+)\s*\(\s*\)|TypeSize\s*::\s*(\w+)\s*\.\s*line_height\s*\(\s*\)|(DISPLAY_LINE_HEIGHT))\s*\)$/;
const weightToken = /^(?:(?:gpui|crate)\s*::\s*)*FontWeight\s*::\s*(\w+)$/;
const textRoles = {
  "large SEMIBOLD": "Heading", "title SEMIBOLD": "Title",
  "body SEMIBOLD": "Label", "body MEDIUM": "BodyEmphasis", "body NORMAL": "Body",
  "small SEMIBOLD": "SupportingStrong", "small MEDIUM": "SupportingEmphasis", "small NORMAL": "Supporting",
  "caption SEMIBOLD": "CaptionStrong", "caption MEDIUM": "CaptionEmphasis", "caption NORMAL": "Caption",
  "tiny MEDIUM": "Tiny", "badge SEMIBOLD": "Badge", "display SEMIBOLD": "Display", "hero BOLD": "Hero",
};
const roleHeight = { display: "display", hero: "display" };

function handTextStyles(code) {
  const role = [];
  const pair = [];
  const seen = new Set();
  for (const match of code.matchAll(/\.\s*text_size\s*\(/g)) {
    const [from, to] = chainBounds(code, match.index, closingParen(code, match.index + match[0].length - 1) + 1);
    if (seen.has(from)) continue;
    seen.add(from);
    const calls = chainCalls(code.slice(from, to));
    const arg = (name) => calls.filter((call) => call.name === name).map((call) => call.args.trim());
    const sizes = arg("text_size");
    if (sizes.length !== 1 || arg("font_family").some((family) => /mono/.test(family))) continue;
    const size = sizeToken.exec(sizes[0]);
    if (!size) continue;
    const scale = (size[1] ?? size[2]).toLowerCase();
    const weights = arg("font_weight");
    const heights = arg("line_height");
    if (weights.length > 1 || heights.length > 1 || (!weights.length && !heights.length)) continue;
    const weight = weights.length ? weightToken.exec(weights[0])?.[1] : "NORMAL";
    if (!weight) continue;
    const height = heights.length ? heightToken.exec(heights[0]) : undefined;
    const heightScale = height && (height[3] ? "display" : (height[1] ?? height[2]).toLowerCase());
    const matchingHeight = !heights.length || heightScale === (roleHeight[scale] ?? scale);
    const at = from + calls.find((call) => call.name === "text_size").at;
    if (textRoles[`${scale} ${weight}`] && matchingHeight && (weights.length || heights.length)) role.push(at);
    else if (weights.length) pair.push(at);
  }
  return { role, pair };
}

const groupCorner = /^px\(\s*(?:\w+\s*::\s*)*radius\s*::\s*(?:card|control)\s*\(\s*\)\s*\)$/;
const quietInk = /\btext_(?:secondary|tertiary)$/;
const quietSize = /^px\(\s*(?:\w+\s*::\s*)*(?:type_size\s*::\s*(?:body|small)\s*\(\s*\)|TypeSize\s*::\s*(?:Body|Small)\s*\.\s*points\s*\(\s*\))\s*\)$/;
const emptyCopy = /^(?:(?:crate\s*::\s*)?i18n\s*::\s*)?(?:t|shared)\s*\(\s*"(?:No |Empty|Nothing )/;
const textChild = /^(?:"|(?:(?:crate\s*::\s*)?i18n\s*::\s*)?(?:t|shared|tr)\s*\(|format!\s*\(|SharedString\s*::\s*from\s*\(|(?:title|label|text|name)\w*(?:\.clone\(\))?(?:\.into\(\))?$)/;

function handBuiltCardsAndPills(code, prose) {
  const hits = [];
  const seen = new Set();
  for (const match of code.matchAll(/(?<![\w:.])(?:TextRole\s*::\s*(\w+)\s*\.\s*apply\s*\(\s*(?:gpui\s*::\s*)?(?:div|h_flex|v_flex)\s*\(\s*\)\s*\)|(?<!apply\s*\(\s*)(?:gpui\s*::\s*)?(?:div|h_flex|v_flex)\s*\(\s*\))/g)) {
    const [from, to] = chainBounds(code, match.index, match.index + match[0].length);
    if (seen.has(from) || !chainLead.test(code.slice(from, match.index).trim())) continue;
    seen.add(from);
    const calls = chainCalls(code.slice(match.index, to));
    const names = new Set(calls.map((call) => call.name));
    if (["on_click", "on_mouse_down", "on_mouse_up", "absolute"].some((name) => names.has(name))) continue;
    const args = (name) => calls.filter((call) => call.name === name).map((call) => call.args.trim());
    const children = calls.filter((call) => call.name === "child").map((call) => prose.slice(match.index + call.argsAt, match.index + call.argsAt + call.args.length).trim());
    const role = match[1];
    const sized = role !== undefined || names.has("text_size");
    const card = args("rounded").some((corner) => groupCorner.test(corner)) &&
      args("bg").some((fill) => /\bgroup_fill$/.test(fill)) && args("border_color").some((edge) => /\bgroup_border$/.test(edge));
    const pill = (names.has("rounded_full") || args("rounded").some((corner) => /\bcapsule\s*\(|\bradius\s*::\s*badge\s*\(/.test(corner))) &&
      names.has("bg") && sized && children.some((child) => textChild.test(child));
    const empty = (/^(?:Body|BodyEmphasis|Supporting|SupportingEmphasis)$/.test(role ?? "") || args("text_size").some((size) => quietSize.test(size))) &&
      args("text_color").some((ink) => quietInk.test(ink)) && children.some((child) => emptyCopy.test(child));
    if (card || pill || empty) hits.push(match.index);
  }
  return hits;
}

function designFindings(source) {
  const prose = production(source);
  const code = maskLiterals(prose);
  const line = (at) => code.slice(0, at).split("\n").length;
  const found = Object.fromEntries(Object.keys(designRules).map((rule) => [rule, []]));
  for (const match of code.matchAll(rawRadius)) found["raw-radius"].push(line(match.index));
  for (const match of code.matchAll(rawSpacing)) {
    if (match[1] === undefined || Number(match[1].replace(/_?f(?:32|64)$|_/g, "")) !== 0) found["raw-spacing"].push(line(match.index));
  }
  for (const match of code.matchAll(badgeCorner)) {
    const chain = chainAround(code, match.index, match.index + match[0].length);
    const calls = chainCalls(chain);
    if (calls.some(activates) || closureCalls(calls).some(activates)) found["badge-radius-on-control"].push(line(match.index));
  }
  for (const match of code.matchAll(stateFillCall)) {
    const open = match.index + match[0].length - 1;
    if (/\.bg\s*\(/.test(code.slice(open, closingParen(code, open) + 1))) found["hand-state-fill"].push(line(match.index));
  }
  const animated = washSpans(code);
  for (const match of code.matchAll(washCall)) {
    const open = match.index + match[0].length - 1;
    if (animated.some(([from, to]) => from < match.index && match.index < to)) continue;
    if (literalWash(code, open)) found["literal-wash"].push(line(match.index));
  }
  found["restyled-primitive"] = restyledPrimitives(code).map(line);
  const text = handTextStyles(code);
  found["hand-text-style"] = text.role.map(line);
  found["hand-text-pair"] = text.pair.map(line);
  found["hand-built-card-or-pill"] = handBuiltCardsAndPills(code, prose).map(line);
  return found;
}

function designCounts(paths = rust(ui).filter((path) => !path.startsWith(`${ui}/primitives/`)), source = read) {
  const counts = Object.fromEntries(Object.keys(designRules).map((rule) => [rule, {}]));
  const lines = Object.fromEntries(Object.keys(designRules).map((rule) => [rule, {}]));
  for (const path of paths) {
    const text = source(path);
    if (/^\s*#!\[cfg\(test\)\]/.test(text)) continue;
    for (const [rule, at] of Object.entries(designFindings(text))) {
      if (!at.length) continue;
      counts[rule][path] = at.length;
      lines[rule][path] = at;
    }
  }
  return { counts, lines };
}

function designDrift(current, ceilings) {
  const problems = [];
  for (const [rule, why] of Object.entries(designRules)) {
    const now = current.counts[rule];
    const allowed = ceilings[rule] ?? {};
    for (const path of new Set([...Object.keys(now), ...Object.keys(allowed)])) {
      const count = now[path] ?? 0;
      const limit = allowed[path] ?? 0;
      if (count > limit) {
        problems.push(`${rule}: ${path} has ${count}, the baseline allows ${limit} (lines ${current.lines[rule][path].join(", ")}): ${why}`);
      } else if (count < limit) {
        problems.push(`${rule}: ${path} dropped to ${count} from ${limit}; lower the baseline with node scripts/gpui-invariants.test.mjs --update-design-baseline`);
      }
    }
  }
  return problems;
}

function sortedBaseline(counts) {
  return Object.fromEntries(Object.entries(counts).map(([rule, files]) =>
    [rule, Object.fromEntries(Object.entries(files).sort(([a], [b]) => a.localeCompare(b)))]));
}

const heldTextRoleFiles = /^crates\/ardia-ui\/src\/(?:sidebar\/(?:tab_strip|header|tab_row|mod)\.rs|sidebar\/drag|sidebar\/pinned_grid|content\/|window\/|popovers\/|omnibox\/|site\/|report\/sheet\.rs)/;

function designRegressions(current, changes) {
  const problems = [];
  for (const [rule, files] of Object.entries(current.lines)) {
    if (!design.rules.has(rule)) continue;
    for (const [path, lines] of Object.entries(files)) {
      const fresh = lines.filter((line) => design.regression({ ruleId: rule, file: path, range: { start: { line: line - 1 }, end: { line: line - 1 } } }, changes));
      if (fresh.length) problems.push(`${rule}: ${path} lines ${fresh.join(", ")} changed since ARDIA_DESIGN_BASE: ${designRules[rule]}`);
    }
  }
  return problems;
}

test("native popovers receive the shared style fields and use role-based corners", () => {
  const swift = "crates/ardia-app/swift/popovers";
  const payload = read(ui + "/native_popover/style.rs").split("struct PopoverStyle {")[1].split("}")[0];
  const style = read(swift + "/PopoverStyle.swift").split("struct PopoverStyle:")[1].split("static func fallback")[0];
  const rustFields = matches(payload, /^\s+(\w+):/gm).map((key) => key.replace(/_(\w)/g, (_, letter) => letter.toUpperCase()));
  const swiftFields = matches(style, /^\s+let ([\w, ]+):/gm).flatMap((names) => names.split(/,\s*/));
  assert.ok(rustFields.length > 0);
  assert.deepEqual(swiftFields.sort(), rustFields.sort(), "the Swift decoder and Rust popover style must agree");
  const fixedCorner = /(?:\b(?:radius|cornerRadius)\s*[:=]\s*)(?:[1-9]\d*|0\.\d*[1-9])\b/;
  assert.match("FlatButton(radius: 9)", fixedCorner);
  assert.match("layer?.cornerRadius = 12", fixedCorner);
  assert.doesNotMatch("FilledView(fill: rule, radius: 0)", fixedCorner);
  for (const path of files(swift, (path) => path.endsWith(".swift"))) {
    const code = withoutComments(read(path));
    assert.doesNotMatch(code, fixedCorner, path + " must resolve positive corners through PopoverStyle");
  }
});

test("badge corners count conditional activation on the same element only", () => {
  const found = designFindings([
    "div().rounded(px(radius::badge())).when(enabled, |this| this.on_click(handler));",
    "div().rounded(px(radius::badge())).when_some(action, |row, act| { row.id(id).on_click(act) });",
    "div().rounded(px(radius::badge())).when(ready, |el| el.when(active, |e| e.a11y(Role::Button)));",
    "div().rounded(px(radius::badge())).when(enabled, |el| el.child(div().on_click(handler)));",
    "div().rounded(px(radius::badge())).when(enabled, |el| other.on_click(handler));",
    "div().rounded(px(radius::badge())).child(div().when(enabled, |el| el.on_click(handler)));",
    "div().rounded(px(radius::badge())).when(show, |el| el.child(div().when(enabled, |child| child.on_click(handler))));",
  ].join("\n"));
  assert.deepEqual(found["badge-radius-on-control"], [1, 2, 3]);
});

test("UI controls take radius, spacing and state fills from the design system, ratcheted by scripts/gpui-design-baseline.json", () => {
  const ceilings = JSON.parse(read(designBaselinePath));
  assert.deepEqual(Object.keys(ceilings).sort(), Object.keys(designRules).sort(), "the design baseline names every rule");
  assert.deepEqual(
    Object.keys(ceilings["hand-text-style"]).filter((path) => !heldTextRoleFiles.test(path)),
    [],
    "a chain that equals a TextRole is an error; the baseline holds only files other branches are editing, so apply TextRole::<Role>.apply(el) everywhere else",
  );
  const current = designCounts();
  assert.deepEqual(designDrift(current, ceilings), [], "keep hand-built styling out of ardia-ui; when a count drops, run node scripts/gpui-invariants.test.mjs --update-design-baseline");
  if (process.env.ARDIA_DESIGN_BASE) {
    assert.deepEqual(designRegressions(current, design.changedLines(root)), [], "findings on changed lines fail even under the baseline");
  }
});

test("the design ratchet catches hand-built controls and ignores tokens, primitives and tests", () => {
  const sample = [
    "fn chip() -> Div {",
    "    let base = div().rounded(px(radius::badge())).gap(px(0.)).cursor_pointer();",
    "    let tag = div().rounded(px(ardia_theme::tokens::radius::badge())).bg(fill);",
    "    div().rounded(px(6.)).rounded_t(px(4)).rounded_md()",
    "        .gap(px(3.)).px(px(spacing(space::M))).py(px(5_f32)).gap_2().p_0()",
    "        .hover(|s| s.bg(ink.hover)).active(|s| s.opacity(0.5)).group_hover(\"g\", |s| s.bg(x))",
    "        .rounded(px(radius::control()))",
    "        .on_click(|_, _, _| {})",
    "        .border_color(c.p.accent.opacity(0.45)).bg(white(0.1)).opacity(1.0).opacity(0.)",
    "        .bg(SPECULAR.with_alpha(if dark { 0.06 } else { 0.24 })).opacity(0.2 * fade).bg(Hsla::white())",
    "        .with_animation(\"a\", anim, |d, t| d.opacity(0.4)).when(self.hidden, |t| t.opacity(0.3))",
    "        .when(open, |t| t.opacity(0.5))",
    "}",
    "#[cfg(test)]",
    "mod tests {",
    "    fn t() { div().rounded(px(9.)).hover(|s| s.bg(x)); }",
    "}",
  ].join("\n");
  const found = designFindings(sample);
  assert.deepEqual(found["raw-radius"], [4, 4, 4]);
  assert.deepEqual(found["raw-spacing"], [5, 5, 5]);
  assert.deepEqual(found["hand-state-fill"], [6, 6]);
  assert.deepEqual(found["badge-radius-on-control"], [2]);
  assert.deepEqual(found["literal-wash"], [6, 9, 9, 10, 12]);
  const files = { "a.rs": sample, "b.rs": "fn ok() { div().rounded(px(radius::control())); }" };
  const current = designCounts(Object.keys(files), (path) => files[path]);
  assert.deepEqual(current.counts["raw-radius"], { "a.rs": 3 });
  const grown = designDrift(current, { "raw-radius": { "a.rs": 2 }, "raw-spacing": { "a.rs": 3 }, "hand-state-fill": { "a.rs": 2 }, "badge-radius-on-control": { "a.rs": 1 }, "literal-wash": { "a.rs": 5 } });
  assert.equal(grown.length, 1);
  assert.match(grown[0], /raw-radius: a\.rs has 3, the baseline allows 2 \(lines 4, 4, 4\): .*radius::control\(\)/);
  const shrunk = designDrift(current, { "raw-radius": { "a.rs": 4 }, "raw-spacing": { "a.rs": 3 }, "hand-state-fill": { "a.rs": 2, "gone.rs": 1 }, "badge-radius-on-control": { "a.rs": 1 }, "literal-wash": { "a.rs": 5 } });
  assert.deepEqual(shrunk.map((problem) => problem.split(" dropped")[0]), ["raw-radius: a.rs", "hand-state-fill: gone.rs"]);
  assert.match(shrunk[0], /--update-design-baseline/);
  const washed = designDrift(current, { "raw-radius": { "a.rs": 3 }, "raw-spacing": { "a.rs": 3 }, "hand-state-fill": { "a.rs": 2 }, "badge-radius-on-control": { "a.rs": 1 }, "literal-wash": { "a.rs": 4 } });
  assert.equal(washed.length, 1);
  assert.match(washed[0], /literal-wash: a\.rs has 5, the baseline allows 4 \(lines 6, 9, 9, 10, 12\): .*opacity scale/);
});

test("the design ratchet catches conditional state styles on the primitive's own chain", () => {
  const found = designFindings([
    "TabControl::action(id, label, h, radius)",
    "    .active(move |s| if on { pressed_scale(s, press_scale::ICON) } else { s })",
    "    .hover(|s| { match tone { Hot => s.bg(fill), _ => s } })",
    "    .group_hover(group, move |s| if let Some(ink) = ink { s.text_color(ink) } else { s })",
    "    .group_active(group, |s| match mode { On => press(s), _ => s })",
    "    .focus(|s| s.border_color(if on { accent } else { muted }))",
    "    .in_focus(|s| if on { s.shadow_sm() } else { s })",
    "    .focus_visible(|s: StyleRefinement| if on { ring(s) } else { s })",
    "    .drag_over::<Paths>(move |s, paths, _, _| if accepts(paths) { highlight(s) } else { s })",
    "    .group_drag_over::<Paths>(group, |s| { if on { highlight(s) } else { s } });",
    "TabControl::action(id, label, h, radius).when(ready, |t| t.group_hover(group, |s| if on { glow(s) } else { s }));",
    "PushButton::card_face(div(), false, &p).drag_over::<Paths>(move |s, _, _, _| s.bg(selected));",
    "TabControl::action(id, label, h, radius).group_hover(if on { a } else { b }, |s| s);",
    "TabControl::action(id, label, h, radius).hover(|s| paint(s, \"if match\"));",
    "TabControl::action(id, label, h, radius).on_hover(|on, _, _| if *on { notify() });",
    "TabControl::action(id, label, h, radius).child(div().active(|s| if on { press(s) } else { s }));",
  ].join("\n"));
  assert.deepEqual(found["restyled-primitive"], [2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
});

test("the design ratchet catches restyled primitives, hand-built text styles, cards, pills and empty lines", () => {
  const sample = [
    "fn chip(c: &Chrome) -> IconButton {",
    "    IconButton::new(id, icon, p)",
    "}",
    "fn rows(p: &Palette, hovered: bool, busy: bool) -> Div {",
    "    let option = ListRow::option_surface(id, label, selected, fill, hover);",
    "    let quiet = ListRow::new(id, p).px(px(space::M));",
    "    option.rounded(px(radius::control())).px(px(space::ML)).flex_none();",
    "    chip(c).bg(p.control).size(px(20.));",
    "    TabControl::action(id, title, h, r).w(px(w)).when_some(fill, |this, fill| this.bg(fill)).when(busy, |t| t.opacity(0.5).child(spinner()));",
    "    IconButton::toolbar_chip_on(div(), id, label).when(ring, |this| this.border(px(1.)).when(hovered, |t| t.bg(p.hover)));",
    "    div().child(TextRole::Label.apply(div()).text_color(p.text).child(title));",
    "    div().text_size(px(type_size::body())).font_weight(FontWeight::SEMIBOLD).child(title);",
    "    div().text_size(px(crate::primitives::tokens::type_size::small())).line_height(px(crate::primitives::tokens::line_height::small())).child(note);",
    "    div().text_size(px(TypeSize::Caption.points())).line_height(px(line_height::body())).font_weight(FontWeight::MEDIUM).child(note);",
    "    div().text_size(px(type_size::title())).font_weight(gpui::FontWeight::MEDIUM).child(name);",
    "    div().font_family(mono_font()).text_size(px(type_size::small())).font_weight(FontWeight::SEMIBOLD).child(code);",
    "    div().text_size(px(c.points(type_size::body()))).font_weight(FontWeight::SEMIBOLD).child(title);",
    "    match row { Row::Title(t) => placed.text_size(px(type_size::caption())).font_weight(FontWeight::SEMIBOLD).child(t), _ => placed };",
    "    div().mt(px(space::L)).rounded(px(radius::card())).bg(p.group_fill).border(px(THICK_HAIRLINE)).border_color(p.group_border).child(rows);",
    "    div().rounded(px(radius::card())).bg(p.group_fill).border_color(p.group_border).on_click(open);",
    "    div().h(px(20.)).px(px(space::M)).rounded_full().bg(p.toolbar_hover).text_size(px(type_size::caption())).child(i18n::t(\"Incognito\"));",
    "    TextRole::CaptionStrong.apply(div()).rounded(px(capsule(20.))).bg(ink.fill).child(title.into());",
    "    div().rounded_full().bg(p.accent).size(px(8.));",
    "    div().text_size(px(type_size::body())).text_color(p.text_secondary).child(crate::i18n::t(\"No downloads yet\"));",
    "    TextRole::Body.apply(div()).text_color(p.text_tertiary).child(i18n::t(\"Empty\"));",
    "    div().text_size(px(type_size::body())).text_color(p.text_secondary).child(i18n::t(\"Downloads\"));",
    "}",
    "#[cfg(test)]",
    "mod tests {",
    "    fn t() { let row = ListRow::new(id, p); row.bg(x); div().text_size(px(type_size::body())).font_weight(FontWeight::SEMIBOLD); }",
    "}",
  ].join("\n");
  const found = designFindings(sample);
  assert.deepEqual(found["restyled-primitive"], [7, 7, 8, 9, 10, 10]);
  assert.deepEqual(found["hand-text-style"], [12, 13, 18]);
  assert.deepEqual(found["hand-text-pair"], [14, 15]);
  assert.deepEqual(found["hand-built-card-or-pill"], [19, 21, 22, 24, 25]);
  const files = { "crates/ardia-ui/src/a.rs": sample };
  const current = designCounts(Object.keys(files), (path) => files[path]);
  const ceilings = Object.fromEntries(Object.keys(designRules).map((rule) => [rule, { ...current.counts[rule] }]));
  assert.deepEqual(designDrift(current, ceilings), []);
  ceilings["hand-text-style"]["crates/ardia-ui/src/a.rs"] = 2;
  assert.match(designDrift(current, ceilings)[0], /hand-text-style: crates\/ardia-ui\/src\/a\.rs has 3, the baseline allows 2 \(lines 12, 13, 18\): .*TextRole::<Role>\.apply/);
  assert.ok(!heldTextRoleFiles.test("crates/ardia-ui/src/live/card.rs"));
  assert.ok(heldTextRoleFiles.test("crates/ardia-ui/src/sidebar/tab_row.rs") && heldTextRoleFiles.test("crates/ardia-ui/src/content/toolbar/pane.rs"));
  const changes = new Map([["crates/ardia-ui/src/a.rs", [[11, 12]]]]);
  assert.deepEqual(designRegressions(current, changes), [
    "hand-text-style: crates/ardia-ui/src/a.rs lines 12 changed since ARDIA_DESIGN_BASE: " + designRules["hand-text-style"],
  ]);
});

if (process.argv.includes("--update-design-baseline")) {
  const { counts } = designCounts();
  writeFileSync(join(root, designBaselinePath), `${JSON.stringify(sortedBaseline(counts), null, 2)}\n`);
  for (const [rule, files] of Object.entries(counts)) {
    const total = Object.values(files).reduce((sum, count) => sum + count, 0);
    console.log(`${rule}: ${total} in ${Object.keys(files).length} files`);
  }
  console.log(`wrote ${designBaselinePath}`);
  process.exit(0);
}

function nonAtomicPluginSwaps(source) {
  const publish = /\b(?:symlink(?:at|_file|_dir)?|write_launcher|replace_launcher|replace_checked|replace_at|swap_link|swap_pointer|pointer::swap|write_atomic(?:_if)?)\s*\(/;
  const remove = /\b(?:remove_file|remove_holding|unlink(?:at|_at)?|delete_regular|pointer::remove)\s*\(/;
  const removeLive = /\b(?:remove_file|unlink|delete_regular)\s*\(\s*&?(?:entry|current|previous|launcher|path|shim)\b/;
  const moveAside = /\b(?:rename|moved_without_replacing|exclusive_rename_path)\s*\(\s*&?(?:entry|current|previous|launcher|path|shim)\b/;
  return rustFns(maskLiterals(production(source))).filter(({ body, test }) => {
    const calls = body.slice(body.indexOf("{") + 1).replace(/\s*::\s*/g, "::");
    return !test && publish.test(calls) && (moveAside.test(calls) || removeLive.test(calls) || remove.test(calls.slice(0, calls.search(publish))));
  }).map(({ name }) => name);
}

test("plugin pointers and CLI PATH shims stay live during atomic replacement", () => {
  const paths = [...rust(`${app}/plugins`), ...rust(`${app}/cli`)];
  assert.deepEqual(paths.flatMap((path) => nonAtomicPluginSwaps(read(path)).map((name) => `${path}#${name}`)), [],
    "publish a staged sibling over the live entry without unlinking or moving it aside");
});

test("Windows launcher transactions never require ktmw32.dll at app startup", () => {
  const direct = /\b(?:Create|Commit|Rollback)Transaction\s*\(/;
  assert.deepEqual(rust(app).filter((path) => direct.test(maskLiterals(production(read(path))))), [],
    "resolve optional transaction functions at runtime so the Windows app has no static KTM import");
  const source = production(read(`${app}/plugins/programs/os.rs`));
  assert.match(source, /load_with_flags\(\s*"ktmw32\.dll"\s*,\s*LOAD_LIBRARY_SEARCH_SYSTEM32\s*,?\s*\)/);
});

test("a Windows launcher update checks and writes the same file inside one transaction", () => {
  const code = maskLiterals(production(read(`${app}/plugins/programs/os.rs`)));
  const publish = rustFns(code).filter(({ name }) => name === "replace_launcher");
  assert.ok(publish.some(({ body }) => /\breplace_checked\s*\(/.test(body)));
  const checked = functionBody(code, "replace_checked");
  assert.match(checked, /CreateFileTransactedW\b[\s\S]*file\.read_exact\b[\s\S]*file\.write_all\b[\s\S]*commit_transaction\s*\(/);
  assert.doesNotMatch(checked, /\b(?:write_atomic(?:_if)?|rename(?:_entry)?|replace)\s*\(/);
});

test("Unix pointer creation is exclusive and rollback verifies the displaced link before cleanup", () => {
  const swap = functionBody(maskLiterals(production(read(`${app}/plugins/os_fs/unix.rs`))), "replace_at");
  assert.match(swap, /\brename_excl_at\s*\(/);
  assert.doesNotMatch(swap, /\brename_at\s*\(/);
  assert.match(swap, /\bpublish_staged\([^)]*\)\s*==\s*Published::Exchanged\s*&&\s*identity\(&staged\)\s*==\s*ours/);
  assert.match(swap, /Published::Replaced\s*=>\s*return\s+Swapped::Done/);
});

test("macOS publishes a live plugin pointer with one rename over it, never RENAME_SWAP", () => {
  const publish = functionBody(maskLiterals(production(read(`${app}/plugins/os_fs/macos.rs`))), "publish_staged");
  assert.match(publish, /\blibc::renameat\s*\(/);
  assert.match(publish, /Published::Replaced/);
  assert.doesNotMatch(publish, /RENAME_SWAP|Published::Exchanged/);
});

test("Linux exchanges a live link only in its adapter and frees the displaced link after in-flight path walks", () => {
  const linux = maskLiterals(production(read(`${app}/plugins/os_fs/linux.rs`)));
  assert.match(
    functionBody(linux, "discard_staged"),
    /open_at\([^;]*libc::O_PATH\s*\|\s*libc::O_NOFOLLOW[^;]*;\s*let _ = ardia_fs::atomic::unlink_at\([^;]*;[\s\S]*PATH_WALK_GRACES_STARTED\.load\([\s\S]*schedule_under\([\s\S]*release_after_path_walks\(needed,\s*displaced\)/,
  );
  const release = functionBody(linux, "release_after_path_walks");
  assert.match(release, /PATH_WALK_GRACES_PASSED\.load\([^)]*\)\s*<\s*needed/);
  assert.match(release, /PATH_WALK_GRACES_STARTED\.fetch_add\([\s\S]*wait_out_path_walks\(\)[\s\S]*PATH_WALK_GRACES_PASSED\.fetch_max\(started/);
  assert.match(release, /\}\s*drop\(link\);\s*\}$/);
  assert.match(functionBody(linux, "wait_out_path_walks"), /libc::SYS_membarrier,\s*MEMBARRIER_CMD_GLOBAL\b/);
  assert.match(linux, /const MEMBARRIER_CMD_GLOBAL: libc::c_int = 1;/);
  const swap = functionBody(maskLiterals(production(read(`${app}/plugins/os_fs/unix.rs`))), "replace_at");
  assert.match(swap, /\bdiscard_staged\(dir\.as_fd\(\),\s*&staged\)/);
  assert.doesNotMatch(swap, /\b(?:unlink_at|unlinkat|remove_file)\s*\(/);
  const exchangers = execFileSync(
    "git",
    ["grep", "-l", "RENAME_EXCHANGE", "--", "*.rs", "*.c", "*.cc", "*.h", "*.m", "*.mm", "*.swift", "*.kt"],
    { cwd: root, encoding: "utf8" },
  )
    .split("\n")
    .filter(Boolean);
  assert.deepEqual(exchangers, [`${app}/plugins/os_fs/linux.rs`]);
});

test("a confirmed download replacement renames over the live name and never leaves it missing", () => {
  const place = functionBody(maskLiterals(production(read(`${webkit}/downloads/macos/destination.rs`))), "place_result");
  assert.match(place, /\bstd::fs::rename\(file,\s*final_path\)/);
  assert.match(place, /identity\(final_path\)\s*!=\s*replacing/);
  assert.doesNotMatch(place, /RENAME_SWAP|renamex_np|renameatx_np|remove_file|unlink/);
});

test("the atomic replacement guard rejects both unlink and claim gaps", () => {
  for (const body of [
    "fs::remove_file(&current)?; symlink(next, &current)?;",
    "libc::unlinkat(dir, previous, 0); libc::symlinkat(next, dir, previous);",
    "pointer::remove(folder, CURRENT); pointer::swap(folder, CURRENT, version);",
    "os::write_launcher(&staged, target, store); std::fs::rename(&entry, &claimed)?;",
    "std::fs::remove_file(entry)?; os::write_launcher(entry, target, store);",
    "symlink(next, &temp)?; fs::remove_file(&current)?; fs::rename(&temp, &current)?;",
  ]) assert.deepEqual(nonAtomicPluginSwaps(`fn update() { ${body} }`), ["update"]);
  assert.deepEqual(nonAtomicPluginSwaps("fn update() { symlink(next, &temp)?; fs::rename(&temp, &entry)?; }"), []);
});

const pluginUpdatePaths = [
  `${app}/plugins/v3/manager_updates.rs`,
  `${app}/plugins/v3/manager_upgrade.rs`,
  `${app}/plugins/v3/manager_catalog.rs`,
  `${app}/plugins/v3/manager_delivery.rs`,
  `${app}/plugins/v3/official.rs`,
  `${app}/plugins/v3/migrate.rs`,
  `${app}/plugins/after_update.rs`,
];
const turnsPluginOff = /\bturn_off\s*\(|\.disable\s*\(\s*\)|Activation::Disabled|\bset_toggle\s*\(|\bset_grant\s*\(|AccessToggle::Enabled\s*,\s*false|\bforget\s*\(\s*name\s*\)/;
const pluginOffExemptions = { uninstall_official_locked: /\bforget\s*\(\s*name\s*\)/ };

function pluginUpdateTurnOffs(source) {
  const code = maskLiterals(production(source));
  return rustFns(code).flatMap(({ name, body }) => body.split("\n").flatMap((line) => {
    const hit = turnsPluginOff.exec(line);
    if (!hit || pluginOffExemptions[name]?.test(hit[0])) return [];
    return [`${name}: ${line.trim()}`];
  }));
}

function callersOf(paths, call, source = read) {
  const pattern = new RegExp(String.raw`(?<!fn\s)\b${call}\s*\(`);
  return paths.flatMap((path) => rustFns(maskLiterals(production(source(path))))
    .filter(({ body }) => pattern.test(body.replace(new RegExp(String.raw`^\s*${rustFnQualifiers}fn\s+${call}\b`), "")))
    .map(({ name }) => `${path.replace(`${app}/`, "")}#${name}`));
}

test("browser-update plugin updates never turn an enabled plugin off", () => {
  assert.deepEqual(pluginUpdatePaths.flatMap((path) => pluginUpdateTurnOffs(read(path)).map((hit) => `${path}: ${hit}`)), [],
    "a plugin update keeps every enabled plugin enabled; only the user's toggle or an uninstall turns one off");
});

test("an intact official copy Ardia installed keeps running after a browser update moves its pin", () => {
  const trusted = functionBody(production(read(`${app}/plugins/v3/official.rs`)), "trusted_copy");
  assert.ok(trusted, "trusted_copy exists");
  assert.doesNotMatch(trusted, /\.trusts\s*\(/, "a pin bump must not stop the copy that still matches its receipt before its update lands");
});

test("the plugin turn-off rule rejects every way an update could switch a plugin off", () => {
  const offenders = [
    "fn a() { book.turn_off(id); }",
    "fn b() { grants.disable(); }",
    "fn c() { let x = Activation::Disabled; }",
    "fn d() { self.set_toggle(id, AccessToggle::Enabled, false, \"\"); }",
    "fn e() { self.set_grant(id, AccessToggle::Enabled, false); }",
    "fn f() { self.write_book(|book| book.forget(name)); }",
  ];
  for (const source of offenders) assert.equal(pluginUpdateTurnOffs(source).length, 1, source);
  assert.deepEqual(pluginUpdateTurnOffs("fn uninstall_official_locked() { book.forget(name); }"), []);
  assert.deepEqual(pluginUpdateTurnOffs("async fn h() { book.turn_off(id); }"), ["h: async fn h() { book.turn_off(id); }"]);
  assert.deepEqual(pluginUpdateTurnOffs("pub(super) async unsafe fn i() {\n    grants.disable();\n}"), ["i: grants.disable();"]);
  assert.deepEqual(pluginUpdateTurnOffs("pub async fn uninstall_official_locked() {\n    book.forget(name);\n    book.turn_off(id);\n}"), ["uninstall_official_locked: book.turn_off(id);"]);
  assert.deepEqual(pluginUpdateTurnOffs("async fn uninstall_official() {\n    book.forget(name);\n}"), ["uninstall_official: book.forget(name);"]);
  assert.deepEqual(pluginUpdateTurnOffs("fn g() { book.turn_on_with_access(&manifest); }"), []);
});

test("browser-update plugin updates run once from the plugin start thread under consent", () => {
  const paths = rust(app);
  assert.deepEqual(callersOf(paths, "update_plugins_for_browser"), ["plugins/v3/manager.rs#start"]);
  assert.deepEqual(callersOf(paths, "update_officials_at_start"), ["plugins/v3/manager_upgrade.rs#update_plugins_for_browser"]);
  assert.deepEqual(callersOf(paths, "upgrade_legacy_officials"), ["plugins/v3/manager_updates.rs#update_officials_at_start"]);
  const background = functionBody(production(read(`${app}/plugins/v3/mod.rs`)), "start_in_background");
  assert.ok(background, "start_in_background exists");
  assert.match(background, /crate::counted::thread_under\(\s*"ardia-plugins-v3-start",\s*crate::counted::token\(\),\s*move \|\| \{[^}]*\}\s*manager\.start\(\)\s*\},\s*\);/);
  assert.match(background, /manager\.start\(\)/);
  const starts = paths.flatMap((path) => (production(read(path)).match(/\bmanager\.start\(\)/g) ?? []).map(() => path));
  assert.deepEqual(starts, [`${app}/plugins/v3/mod.rs`], "the v3 manager starts only on its counted background thread");
});

test("the plugin update caller rule sees direct calls and ignores the definition", () => {
  const sources = {
    "a.rs": "fn start() { self.update_plugins_for_browser(v); }\nfn update_plugins_for_browser() {}\n",
    "b.rs": "fn elsewhere() { manager.update_plugins_for_browser(v); }\n",
    "c.rs": "async fn extra() { manager.update_plugins_for_browser(v); }\npub(crate) async fn update_plugins_for_browser() {}\n",
  };
  assert.deepEqual(callersOf(Object.keys(sources), "update_plugins_for_browser", (path) => sources[path]), ["a.rs#start", "b.rs#elsewhere", "c.rs#extra"]);
});

const appActivations = /"(?:NSWorkspaceDidActivateApplicationNotification|NSApplicationWillBecomeActiveNotification|NSApplicationDidBecomeActiveNotification)"(?:\s*,\s*(\w+))?/g;
const launchServicesQueries = /\b(?:activationPolicy|processIdentifier|bundleIdentifier|bundleURL|executableURL|localizedName|isTerminated|ownsMenuBar|LSCopy\w*|URLs?ForApplications?ToOpenURL|runningApplications\w*|frontmostApplication|CFPreferences\w*|NSUserDefaults|standardUserDefaults|initWithSuiteName)\b|\.(?:pid|regular|latest_other\w*)\(\)/;

function joinModulePath(head, tail) {
  return head ? `${head}/${tail}` : tail;
}

function moduleSubfileCandidates(filePath, name) {
  const normalized = filePath.replaceAll("\\", "/");
  const slash = normalized.lastIndexOf("/");
  const dir = slash === -1 ? "" : normalized.slice(0, slash);
  const base = slash === -1 ? normalized : normalized.slice(slash + 1);
  const prefix = base === "mod.rs" || base === "lib.rs" || base === "main.rs"
    ? dir
    : joinModulePath(dir, base.replace(/\.rs$/, ""));
  return [joinModulePath(prefix, `${name}.rs`), joinModulePath(prefix, `${name}/mod.rs`)];
}

function declaredSubmodulePaths(filePath, uncommented) {
  const normalized = filePath.replaceAll("\\", "/");
  const slash = normalized.lastIndexOf("/");
  const dir = slash === -1 ? "" : normalized.slice(0, slash);
  const paths = new Set();
  const attrMod = /((?:#\[[^\]]*\]\s*)*)(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;/g;
  for (const match of uncommented.matchAll(attrMod)) {
    const [, attrs, name] = match;
    let hadPath = false;
    for (const pathMatch of attrs.matchAll(/\bpath\s*=\s*"([^"]+)"/g)) {
      hadPath = true;
      paths.add(joinModulePath(dir, pathMatch[1].replaceAll("\\", "/")));
    }
    if (!hadPath) {
      for (const candidate of moduleSubfileCandidates(normalized, name)) {
        paths.add(candidate);
      }
    }
  }
  return paths;
}

function moduleParentPaths(filePath) {
  const normalized = filePath.replaceAll("\\", "/");
  const slash = normalized.lastIndexOf("/");
  if (slash === -1) return [];
  const dir = normalized.slice(0, slash);
  const base = normalized.slice(slash + 1);
  if (base === "mod.rs") {
    const parentSlash = dir.lastIndexOf("/");
    if (parentSlash === -1) return [];
    const parentDir = dir.slice(0, parentSlash);
    return [`${parentDir}/mod.rs`, `${parentDir}/lib.rs`, `${parentDir}.rs`];
  }
  return [`${dir}.rs`, `${dir}/mod.rs`];
}

function fnBodiesWithImpl(code) {
  const implRanges = [];
  for (const match of code.matchAll(/\bimpl(?:\s*<[^>]*>)?\s+(?:[^{};]*?\bfor\s+)?(\w+)[^{};]*\{/g)) {
    const start = match.index + match[0].length - 1;
    let at = start;
    for (let depth = 0; at < code.length; at++) {
      if (code[at] === "{") depth++;
      else if (code[at] === "}" && --depth === 0) break;
    }
    implRanges.push({ type: match[1], start, end: at + 1 });
  }
  return fnBodies(code).map((fn) => ({
    ...fn,
    implType: implRanges.find((range) => range.start < fn.at && fn.at < range.end)?.type ?? null,
  }));
}

function collectModuleBodies(entryPath, entryUncommented, entryCode, files) {
  const fns = fnBodiesWithImpl(entryCode);
  if (!files) return fns;
  const startPath = entryPath.replaceAll("\\", "/");
  const visited = new Set([startPath]);
  const queue = [[startPath, entryUncommented, entryCode]];
  while (queue.length) {
    const [currentPath, currentUncommented, currentCode] = queue.shift();
    for (const candidate of declaredSubmodulePaths(currentPath, currentUncommented)) {
      if (visited.has(candidate) || !files.has(candidate)) continue;
      visited.add(candidate);
      const subUncommented = withoutComments(files.get(candidate));
      const subCode = maskLiterals(subUncommented);
      fns.push(...fnBodiesWithImpl(subCode));
      queue.push([candidate, subUncommented, subCode]);
    }
    if (/\bsuper::/.test(currentCode)) {
      for (const parentPath of moduleParentPaths(currentPath)) {
        if (visited.has(parentPath) || !files.has(parentPath)) continue;
        const parentUncommented = withoutComments(files.get(parentPath));
        if (!declaredSubmodulePaths(parentPath, parentUncommented).has(currentPath)) continue;
        visited.add(parentPath);
        const parentCode = maskLiterals(parentUncommented);
        fns.push(...fnBodiesWithImpl(parentCode));
      }
    }
  }
  return fns;
}

function launchServicesOnActivation(path, source, files = null) {
  const uncommented = withoutComments(source);
  const code = maskLiterals(uncommented);
  const entryFns = fnBodiesWithImpl(code);
  const allFns = collectModuleBodies(path, uncommented, code, files);
  const byName = Map.groupBy(allFns, (fn) => fn.name);
  const found = [];
  for (const match of uncommented.matchAll(appActivations)) {
    const start = byName.get(match[1])?.[0] ?? innermostFn(entryFns, match.index);
    if (!start) continue;
    const seen = new Set([start]);
    const queue = [start];
    while (queue.length) {
      const fn = queue.shift();
      if (launchServicesQueries.test(fn.body)) found.push(`${path}: ${start.name} reaches ${fn.name}`);
      for (const token of fn.body.matchAll(/\b\w+\b/g)) {
        const qual = fn.body.slice(0, token.index).match(/(\w+)\s*::\s*$/)?.[1] ?? null;
        for (const callee of byName.get(token[0]) ?? []) {
          if (callee.implType && qual && qual !== "Self" && qual !== callee.implType) continue;
          if (!seen.has(callee)) {
            seen.add(callee);
            queue.push(callee);
          }
        }
      }
    }
  }
  return [...new Set(found)];
}

const readsOnlyWhenPipHandsFocusBack = ["crates/ardia-app/src/pip_activation/macos.rs: became_active reaches gives_focus_back"];

test("app activation observers never read LaunchServices or cfprefsd on the main thread", () => {
  const files = new Map([app, webkit, ui].flatMap((dir) => rust(dir)).map((path) => [path.replaceAll("\\", "/"), production(read(path))]));
  const found = [...files.entries()].flatMap(([path, source]) => launchServicesOnActivation(path, source, files));
  assert.deepEqual(found.filter((hit) => !readsOnlyWhenPipHandsFocusBack.includes(hit)), [], "keep the activated app in little_handoff::recent::RecentApps, read Stage Manager from link_activation's stage_manager watcher, match window managers by proc_pidpath, and read LaunchServices only when a link or hand-back needs it");
  assert.deepEqual(readsOnlyWhenPipHandsFocusBack.filter((hit) => !found.includes(hit)), [], "drop the PiP hand-back exception once it no longer reads LaunchServices");
});

test("the activation LaunchServices rule follows observers into helpers and ignores unrelated code", () => {
  const observer = (handler) => `fn observe() {\n    let block = RcBlock::new(|note| ${handler});\n    observe_forever(Center::Workspace, "NSWorkspaceDidActivateApplicationNotification", Queue::Main, &block);\n}\n`;
  const policy = "fn is_other(app: &AnyObject) -> bool {\n    let policy: isize = unsafe { msg_send![app, activationPolicy] };\n    policy == 0\n}\n";
  assert.deepEqual(launchServicesOnActivation("a.rs", observer("note_active(note)") + "fn note_active(app: &AnyObject) {\n    if is_other(app) {}\n}\n" + policy), ["a.rs: observe reaches is_other"]);
  assert.deepEqual(launchServicesOnActivation("b.rs", observer("h.recent.latest_other_regular()")), ["b.rs: observe reaches observe"]);
  assert.deepEqual(launchServicesOnActivation("e.rs", observer("if app.pid() > 0 { h.recent.activated(app) }")), ["e.rs: observe reaches observe"]);
  assert.deepEqual(launchServicesOnActivation("c.rs", observer("h.recent.activated(app, now)") + "fn app_for_link() {\n    is_other(app);\n}\n" + policy), []);
  assert.deepEqual(launchServicesOnActivation("d.rs", observer("note_active(note)") + "fn note_active(app: Retained<AnyObject>) {\n    with(|h| h.recent.activated(app));\n}\n// activationPolicy processIdentifier\n"), []);
  const own = (name, handler) => `fn install() {\n    observe(\n        "${name}",\n        ${handler},\n    );\n    observe("NSApplicationDidResignActiveNotification", resigned);\n}\nfn resigned() {\n    frontmost();\n}\nfn frontmost() {\n    unsafe { msg_send![workspace, frontmostApplication] }\n}\n`;
  const prefs = "fn stage_manager_on() -> bool {\n    unsafe { CFPreferencesAppSynchronize(domain) };\n    true\n}\n";
  const pids = "fn pids_of(bundle: &NSString) {\n    unsafe { msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: bundle] };\n}\n";
  assert.deepEqual(launchServicesOnActivation("f.rs", own("NSApplicationWillBecomeActiveNotification", "will_become_active") + "fn will_become_active() {\n    stage_manager_on();\n}\n" + prefs), ["f.rs: will_become_active reaches stage_manager_on"]);
  assert.deepEqual(launchServicesOnActivation("g.rs", own("NSApplicationDidBecomeActiveNotification", "became_active") + "fn became_active() {\n    pids_of(bundle);\n}\n" + pids), ["g.rs: became_active reaches pids_of"]);
  assert.deepEqual(launchServicesOnActivation("h.rs", own("NSApplicationWillBecomeActiveNotification", "will_become_active") + "fn will_become_active() {\n    stage_manager::on();\n}\n"), []);
  const multiFiles = new Map([
    ["mac/mod.rs", "mod order;\n" + own("NSApplicationWillBecomeActiveNotification", "will_become_active") + "fn will_become_active() {\n    order::placements();\n}\n"],
    ["mac/order.rs", "pub(super) fn placements() {\n    frontmost_query();\n}\nfn frontmost_query() {\n    unsafe { msg_send![workspace, frontmostApplication] }\n}\nfn unrelated() {\n    unsafe { msg_send![workspace, frontmostApplication] }\n}\n"],
  ]);
  assert.deepEqual(launchServicesOnActivation("mac/mod.rs", multiFiles.get("mac/mod.rs"), multiFiles), ["mac/mod.rs: will_become_active reaches frontmost_query"]);
  const multiUnrelated = new Map([
    ["mac/mod.rs", "mod order;\n" + own("NSApplicationWillBecomeActiveNotification", "will_become_active") + "fn will_become_active() {\n    order::placements();\n}\n"],
    ["mac/order.rs", "pub(super) fn placements() {}\nfn unrelated() {\n    unsafe { msg_send![workspace, frontmostApplication] }\n}\n"],
  ]);
  assert.deepEqual(launchServicesOnActivation("mac/mod.rs", multiUnrelated.get("mac/mod.rs"), multiUnrelated), []);
  const parentFacade = new Map([
    ["pip_activation.rs", "#[cfg_attr(target_os = \"macos\", path = \"pip_activation/macos.rs\")]\nmod platform;\nfn browser_to_focus() {\n    unsafe { msg_send![defaults, initWithSuiteName: name] };\n}\nfn unrelated_facade() {\n    unsafe { msg_send![workspace, frontmostApplication] };\n}\n"],
    ["pip_activation/macos.rs", "use super::browser_to_focus;\n" + own("NSApplicationDidBecomeActiveNotification", "became_active") + "fn became_active() {\n    browser_to_focus();\n}\n"],
  ]);
  assert.deepEqual(launchServicesOnActivation("pip_activation/macos.rs", parentFacade.get("pip_activation/macos.rs"), parentFacade), ["pip_activation/macos.rs: became_active reaches browser_to_focus"]);
  const parentFacadeClean = new Map([
    ["pip_activation.rs", "#[cfg_attr(target_os = \"macos\", path = \"pip_activation/macos.rs\")]\nmod platform;\nfn browser_to_focus() {}\nfn unrelated_facade() {\n    unsafe { msg_send![workspace, frontmostApplication] };\n}\n"],
    ["pip_activation/macos.rs", "use super::browser_to_focus;\n" + own("NSApplicationDidBecomeActiveNotification", "became_active") + "fn became_active() {\n    browser_to_focus();\n}\n"],
  ]);
  assert.deepEqual(launchServicesOnActivation("pip_activation/macos.rs", parentFacadeClean.get("pip_activation/macos.rs"), parentFacadeClean), []);
  const parentMethod = new Map([
    ["pip_activation.rs", "#[cfg_attr(target_os = \"macos\", path = \"pip_activation/macos.rs\")]\nmod platform;\nimpl Leaving {\n    fn hand_back(&mut self) {\n        unsafe { msg_send![defaults, initWithSuiteName: name] };\n    }\n    fn unrelated_method(&self) {\n        unsafe { msg_send![workspace, frontmostApplication] };\n    }\n}\n"],
    ["pip_activation/macos.rs", "use super::Leaving;\n" + own("NSApplicationDidBecomeActiveNotification", "became_active") + "fn became_active(leaving: &mut Leaving) {\n    leaving.hand_back();\n}\n"],
  ]);
  assert.deepEqual(launchServicesOnActivation("pip_activation/macos.rs", parentMethod.get("pip_activation/macos.rs"), parentMethod), ["pip_activation/macos.rs: became_active reaches hand_back"]);
});

const eventMonitors = /\badd(?:Local|Global)MonitorForEventsMatchingMask/g;
const ioKitRegistryWalks = /\bIO(?:RegistryEntry\w*|ServiceGetMatchingServices?|ServiceMatching|ServiceNameMatching|IteratorNext|ObjectGetClass|ObjectCopyClass|HIDManager\w*|HIDDevice\w*|ServiceAddMatchingNotification)\s*\(/;
const backgroundHandOffs = /\b(?:exec_async|exec_async_f|dispatch_async_f|thread::spawn|background_spawn|spawn_blocking|unblock)\s*\(|\bthread::Builder::new\(\)[^;]*?\.spawn\s*\(/g;

function withoutBackgroundHandOffs(body) {
  let out = body;
  for (const match of body.matchAll(backgroundHandOffs)) {
    const open = match.index + match[0].length - 1;
    let close = open;
    for (let depth = 0; close < body.length; close++) {
      if (body[close] === "(") depth++;
      else if (body[close] === ")" && --depth === 0) break;
    }
    out = out.slice(0, open + 1) + out.slice(open + 1, close).replace(/[^\n]/g, " ") + out.slice(close);
  }
  return out;
}

function ioKitWalksFromEventMonitors(path, source, files = null) {
  const uncommented = withoutComments(source);
  const code = maskLiterals(uncommented);
  const entryFns = fnBodiesWithImpl(code);
  const byName = Map.groupBy(collectModuleBodies(path, uncommented, code, files), (fn) => fn.name);
  const found = [];
  for (const match of code.matchAll(eventMonitors)) {
    const start = innermostFn(entryFns, match.index);
    if (!start) continue;
    const seen = new Set([start]);
    const queue = [start];
    while (queue.length) {
      const fn = queue.shift();
      const body = withoutBackgroundHandOffs(fn.body);
      if (ioKitRegistryWalks.test(body)) found.push(`${path}: ${start.name} reaches ${fn.name}`);
      for (const token of body.matchAll(/\b\w+\b/g)) {
        for (const callee of byName.get(token[0]) ?? []) {
          if (!seen.has(callee)) {
            seen.add(callee);
            queue.push(callee);
          }
        }
      }
    }
  }
  return [...new Set(found)];
}

test("event monitors never walk the IOKit registry on the main thread", () => {
  const dirs = [app, webkit, ui, "third_party/gpui/gpui_macos/src"];
  const files = new Map(dirs.flatMap((dir) => rust(dir)).map((path) => [path.replaceAll("\\", "/"), production(read(path))]));
  const found = [...files.entries()].flatMap(([path, source]) => ioKitWalksFromEventMonitors(path, source, files));
  assert.deepEqual(found, [], "an NSEvent monitor runs on the main thread for every matching event: classify HID devices from a cache filled on a background queue (platform::scroll_zoom_device_kinds) and hand misses to exec_async, never walk IORegistry inline (#11945)");
});

test("the IOKit event-monitor rule follows handlers into helpers and exempts background hand-offs", () => {
  const monitor = (handler) => `fn install() {\n    let handler = RcBlock::new(move |event| { ${handler}; event });\n    let _m: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler] };\n}\n`;
  const walk = "fn walk(sender: u64) -> bool {\n    let matching = unsafe { IORegistryEntryIDMatching(sender) };\n    unsafe { IOServiceGetMatchingService(0, matching) } != 0\n}\n";
  assert.deepEqual(ioKitWalksFromEventMonitors("a.rs", monitor("classify(event)") + "fn classify(event: &NSEvent) -> bool {\n    walk(sender_of(event))\n}\n" + walk), ["a.rs: install reaches walk"]);
  assert.deepEqual(ioKitWalksFromEventMonitors("b.rs", monitor("unsafe { IORegistryEntryGetParentEntry(entry, plane, &mut parent) }")), ["b.rs: install reaches install"]);
  assert.deepEqual(ioKitWalksFromEventMonitors("c.rs", monitor("classify(event)") + "fn classify(event: &NSEvent) -> bool {\n    cached(sender_of(event), || queue().exec_async(move || { remember(walk(sender)); }))\n}\n" + walk), []);
  assert.deepEqual(ioKitWalksFromEventMonitors("d.rs", monitor("classify(event)") + "fn classify(event: &NSEvent) -> bool {\n    std::thread::Builder::new().name(n).spawn(move || walk(sender)).ok();\n    false\n}\n" + walk), []);
  assert.deepEqual(ioKitWalksFromEventMonitors("e.rs", monitor("classify(event)") + "fn classify(event: &NSEvent) -> bool {\n    queue().exec_sync(|| { walk(sender); });\n    false\n}\n" + walk), ["e.rs: install reaches walk"]);
  assert.deepEqual(ioKitWalksFromEventMonitors("f.rs", monitor("scrolled(event)") + walk), []);
  const multi = new Map([
    ["mac/mod.rs", "mod hid;\n" + monitor("hid::classify(event)")],
    ["mac/hid.rs", "pub(super) fn classify(event: &NSEvent) -> bool {\n    unsafe { IOIteratorNext(services) } != 0\n}\n"],
  ]);
  assert.deepEqual(ioKitWalksFromEventMonitors("mac/mod.rs", multi.get("mac/mod.rs"), multi), ["mac/mod.rs: install reaches classify"]);
});

function rawViewportDockCalls(source) {
  const page = functionBody(maskLiterals(production(source)), "page");
  if (!page) return ["missing fn page"];
  const issues = [];
  if (/\bdock_during\s*\([^;]*\bspan\.viewport\b/.test(page)) {
    issues.push("dock_during reads live span.viewport instead of resting_list_viewport");
  }
  if (!/\bresting_list_viewport\s*\(\s*span\.viewport\s*,\s*[^)]*slot_expansion\b/.test(page)) {
    issues.push("page does not restore sidebar_player::slot_expansion before dock_during");
  }
  return issues;
}

test("sidebar docking uses the resting viewport so hover-expanded footer slots cannot oscillate New Tab", () => {
  const sidebarMod = read(`${ui}/sidebar/mod.rs`);
  assert.deepEqual(rawViewportDockCalls(sidebarMod), []);
  const player = maskLiterals(production(read(`${ui}/media/sidebar_player.rs`)));
  const slotFrame = functionBody(player, "slot_frame");
  assert.ok(slotFrame && /\bplayer_slot_probe\s*\([^)]*docked\b/.test(slotFrame), "slot_frame probes docked resting expansion for both single-profile and shared cards");
  assert.deepEqual(rawViewportDockCalls("fn page() { dock_during(was_docked, span.viewport - measured_room, height, folding); }"), [
    "dock_during reads live span.viewport instead of resting_list_viewport",
    "page does not restore sidebar_player::slot_expansion before dock_during",
  ]);
  assert.deepEqual(rawViewportDockCalls("fn page() { let resting = resting_list_viewport(span.viewport, slot_expansion(w, p)); dock_during(was_docked, resting - measured_room, height, folding); }"), []);
});

test("only a worker asks a folder watcher whether it is live, because the answer waits for the watcher's own queue", () => {
  const askers = rust(app).filter((path) => !/\/(?:folder_watch|round_tests)\//.test(path) && /\.watching\(\)/.test(production(read(path))));
  assert.deepEqual(
    askers.sort(),
    [`${app}/plugins/v3/host/fs.rs`, `${app}/sync_engine/folder_watch.rs`, `${app}/user_scripts/worker.rs`],
    "move the question to the worker that owns the watcher, and let the main thread only leave a request, as sync_engine/folder_watch.rs does",
  );
  const sync = production(read(`${app}/sync_engine/folder_watch.rs`));
  for (const name of ["follow_folder", "sync_coordinator", "stop"]) {
    const body = functionBody(sync, name);
    assert.ok(body, `SyncFolderWatch::${name} exists`);
    assert.doesNotMatch(body, /watcher|\.follow\(|\.watch\(|\.stop\(/, `SyncFolderWatch::${name} runs on the main thread, so it only leaves a request`);
  }
  assert.match(functionBody(sync, "start_with"), /\bserve\([^;]*\bengine\.note_folder_changed_paths\(&\[\]\)/, "start_with hands serve the engine's own look at the folder, so a change made before the watch was live isn't missed");
});

test("folder_watch only attaches RecursiveMode::Recursive through streams::watches on existing roots", () => {
  const recursiveSites = rust(app).filter((path) => /\bRecursiveMode::Recursive\b/.test(production(read(path))));
  assert.deepEqual(
    recursiveSites,
    [`${app}/folder_watch/backend.rs`],
    "do not attach RecursiveMode::Recursive directly; route watches through folder_watch::streams::watches so missing ancestors stay NonRecursive",
  );
  const backend = production(read(`${app}/folder_watch/backend.rs`));
  const restart = functionBody(backend, "restart");
  assert.ok(restart, "backend::restart exists");
  assert.match(restart, /super::streams::watches\(&state\.roots\)/, "backend::restart must plan watches through streams::watches");
  assert.match(restart, /watcher\.watch\(&watch\.path,\s*recursive_mode\(watch\.mode\)\)/, "backend::restart must translate WatchMode via recursive_mode");
  assert.doesNotMatch(restart, /\bRecursiveMode::Recursive\b/, "backend::restart must never hardcode RecursiveMode::Recursive");
  const streams = production(read(`${app}/folder_watch/streams.rs`));
  const streamMode = functionBody(streams, "stream_mode");
  assert.ok(streamMode, "streams::stream_mode exists");
  assert.match(streamMode, /root\.real == root\.stream/, "stream_mode must require root.real == root.stream before selecting WatchMode::Recursive");
  const ancestors = functionBody(streams, "ancestor_paths");
  assert.ok(ancestors, "streams::ancestor_paths exists");
  assert.doesNotMatch(ancestors, /WatchMode::Recursive\s*,/, "ancestor watches stay NonRecursive");
  assert.match(restart, /state\.gaps = plan\.len\(\)/, "backend::restart must count every planned watch as a gap until it is registered");
  assert.match(functionBody(backend, "watching"), /state\.covered\(\)/, "watching() must report false while any planned root or ancestor watch is missing");
  assert.match(functionBody(backend, "set_roots"), /!state\.covered\(\)/, "set_roots must retry the same roots while any planned watch is missing");
});

test("Linux ardia-launch agrees with the Rust plugin store and legacy CLI install paths", () => {
  const launcher = read("scripts/linux/ardia-launch");
  const v3Programs = production(read(`${app}/plugins/v3/programs.rs`));
  const programs = production(read(`${app}/plugins/programs.rs`));
  const linuxCli = production(read(`${app}/cli/platform.rs`));
  const legacy = production(read(`${app}/plugins/legacy_install.rs`));
  const official = JSON.parse(read("apps/browser/official-plugins.json"));

  const store = block(v3Programs, /pub const STORE:\s*&str\s*=\s*"([^"]+)";/, "ProgramsV3 store constant");
  const current = block(programs, /pub const CURRENT:\s*&str\s*=\s*"([^"]+)";/, "program current pointer constant");
  const xdgFallback = block(linuxCli, /home\.join\("([^"]+)"\)/, "Linux XDG_DATA_HOME fallback");
  const linuxDataFolder = block(linuxCli, /home\.join\("[^"]+"\)\)\s*\.join\("([^"]+)"\)/, "Linux default data folder");
  const legacyRelative = block(legacy, /Some\(data_home\)\s*=>\s*Some\(\(data_home\.to_path_buf\(\),\s*"([^"]+)"\.to_owned\(\)\)\)/, "Linux legacy CLI relative folder");
  const cliPlugin = official.plugins.find((entry) => entry.name === "cli");
  assert.ok(cliPlugin, "official-plugins.json lists cli");
  assert.ok(cliPlugin.reservedPrograms.includes("ardia"), "cli reserves ardia");

  const pluginTail = `/${store}/${cliPlugin.name}/${current}/bin/ardia`;
  const legacyTail = `/${legacyRelative}/${current}/bin/ardia`;
  assert.ok(launcher.includes(`gpui_data_home=\${XDG_DATA_HOME:-\${HOME:-}/${xdgFallback}}`), `ardia-launch matches Linux XDG_DATA_HOME fallback ${xdgFallback}`);
  assert.ok(launcher.includes(`"\${ARDIA_CLI_HOME%/}/${current}/bin/ardia"`), `ardia-launch checks ARDIA_CLI_HOME/${current}/bin/ardia`);
  assert.ok(launcher.includes(`"\${ARDIA_DATA_DIR%/}${pluginTail}"`), `ardia-launch checks ARDIA_DATA_DIR${pluginTail}`);
  assert.ok(launcher.includes(`"$data_home${legacyTail}"`), `ardia-launch checks data_home${legacyTail}`);
  assert.ok(launcher.includes(`"$gpui_data_home/${linuxDataFolder}${pluginTail}"`), `ardia-launch checks default ${linuxDataFolder}${pluginTail}`);
  assert.match(programs, /fn withdraw_locked\([\s\S]*?for link in \[CURRENT, PREVIOUS\]\s*\{\s*pointer::remove\(&plugin_store, link\);/, "withdrawing a plugin always clears current and previous pointers");
  assert.doesNotMatch(programs, /pub fn withdraw[\s\S]*?if keep_copy\s*\{\s*unlink_plugin\(plugin, places\);\s*return;\s*\}/, "keep_copy withdraw must not return before clearing current");
});

test("extension popups carry the still-selected action tab to the desktop host", () => {
  const popup = functionBody(production(read(`${app}/extensions.rs`)), "open_extension_popup");
  assert.match(popup, /if self\.shown_tab\(window\)\.as_ref\(\) != Some\(tab\)\s*\{\s*return;\s*\}[\s\S]*?engine\.open_extension_view\(\s*engine_window,\s*engine_tab,/);
  const open = functionBody(production(read(`${engine}/desktop_ops.rs`)), "open_extension_view_op");
  assert.match(open, /"source"\s*:\s*source\b/);
});

test("inline New Tab search and command bar overlays stay properly ordered against extension popups and popovers", () => {
  const layers = production(read(`${ui}/window/overlay_layers.rs`));
  assert.match(layers, /\bpub const HERO_PANEL_PRIORITY:\s*usize\s*=\s*0;/);
  assert.match(layers, /\bpub const OVERLAY_CATCHER_PRIORITY:\s*usize\s*=\s*1;/);
  assert.match(layers, /\bpub const POPOVER_PRIORITY:\s*usize\s*=\s*2;/);
  assert.match(layers, /\bpub const fn command_panel_priority\b/);

  const browserWindow = production(read(`${ui}/window/browser_window.rs`));
  assert.match(browserWindow, /overlay_layers::command_panel_priority\(/);
  assert.doesNotMatch(browserWindow, /self\.panel\.is_hero\(\)\s*&&\s*popup\.is_some\(\)/);
  assert.match(browserWindow, /overlay_layers::close_extension_popup\(/);

  const littleArdia = production(read(`${ui}/little_ardia/mod.rs`));
  assert.match(littleArdia, /overlay_layers::command_panel_priority\(/);

  const dispatch = functionBody(production(read(`${app}/coordinator/dispatch.rs`)), "dispatch_action");
  assert.ok(dispatch, "dispatch_action exists");
  assert.match(dispatch, /Action::SetPopover\s*\{[\s\S]*?popover:\s*Some\(_\)[\s\S]*?self\.close_popup\(window\)/);
  assert.match(dispatch, /Action::SetCommandBar\s*\{[\s\S]*?state\.open[\s\S]*?self\.close_popup\(window\)/);

  const openPopup = functionBody(production(read(`${app}/extensions.rs`)), "open_extension_popup");
  assert.ok(openPopup, "open_extension_popup exists");
  assert.match(openPopup, /Action::SetCommandBar\s*\{/);
  assert.match(openPopup, /Action::SetPopover\s*\{[\s\S]*?popover:\s*None/);
});

function pageFirstWindowProblems({ pump, reconcile, pageFirst }) {
  const problems = [];
  const adopt = functionBody(pump, "adopt_engine_window") ?? "";
  const waits = adopt.indexOf("wait_for_first_page(");
  const opens = adopt.indexOf("open_gpui_window(");
  if (waits < 0 || opens < 0 || waits > opens) problems.push("adopt_engine_window waits for the first page before it builds the chrome");
  const request = functionBody(reconcile, "request_gpui_window") ?? "";
  const held = request.indexOf("holds_chrome_for_page(");
  const effect = request.indexOf("OpenBrowserWindow");
  if (held < 0 || effect < 0 || held > effect) problems.push("request_gpui_window asks holds_chrome_for_page before it emits OpenBrowserWindow");
  const committed = /EngineEvent::DocumentCommitted\s*\{[^}]*\}\s*=>\s*\{([\s\S]*?)\n {12}\}/.exec(pump)?.[1] ?? "";
  if (!committed.includes("page_committed_in_waiting_window(")) problems.push("a document commit releases the chrome held for its page");
  const inserted = /EngineEvent::TabInserted\s*\{[^}]*\}\s*=>\s*\{([\s\S]*?)\n {12}\}/.exec(pump)?.[1] ?? "";
  if (!inserted.includes("note_page_of_waiting_window(")) problems.push("a tab inserted into a waiting window is noted as its page");
  const wait = /const PAGE_COMMIT_WAIT:\s*Duration\s*=\s*Duration::from_(millis|secs)\(([\d_]+)\)/.exec(pageFirst);
  if (!wait || durationMs(wait[1], wait[2]) > 48) problems.push("PAGE_COMMIT_WAIT stays within 48 ms");
  const waiting = functionBody(pageFirst, "wait_for_first_page") ?? "";
  if (!/self\s*\.clock\(\)\s*\.sleep\(/.test(waiting) || /later_under|thread::sleep|Instant::now\(\)/.test(waiting)) problems.push("the page wait sleeps on the injected clock");
  return problems;
}

test("engine-made page windows build their chrome only after their page commits or the page wait ends", () => {
  const sources = {
    pump: maskLiterals(production(read(`${app}/events_pump.rs`))),
    reconcile: maskLiterals(production(read(`${app}/reconcile.rs`))),
    pageFirst: production(read(`${app}/page_first.rs`)),
  };
  assert.deepEqual(pageFirstWindowProblems(sources), []);
});

test("the page-first window check rejects a chrome build that runs ahead of the page", () => {
  const sources = {
    pump: maskLiterals(production(read(`${app}/events_pump.rs`))),
    reconcile: maskLiterals(production(read(`${app}/reconcile.rs`))),
    pageFirst: production(read(`${app}/page_first.rs`)),
  };
  const broken = (key, from, to) => {
    assert.ok(sources[key].includes(from), `${key} has ${from}`);
    return pageFirstWindowProblems({ ...sources, [key]: sources[key].replace(from, to) });
  };
  assert.equal(broken("pump", "self.wait_for_first_page(&state_window, kind, window);", "").length, 1);
  assert.equal(broken("reconcile", "self.holds_chrome_for_page(window, kind, host)", "false").length, 1);
  assert.equal(broken("pump", "self.page_committed_in_waiting_window(page);", "").length, 1);
  assert.equal(broken("pump", "self.note_page_of_waiting_window(window, tab);", "").length, 1);
  assert.equal(broken("pageFirst", "Duration::from_millis(48)", "Duration::from_millis(120)").length, 1);
  assert.equal(broken("pageFirst", ".clock()", ".later_clock()").length, 1);
});

test("GPUI tests look up PushButton bounds only through registered debug selectors", () => {
  const buttons = new Set();
  const selectors = new Set();
  for (const path of rust(ui)) {
    const source = production(read(path));
    for (const id of matches(source, /\bPushButton::new\s*\(\s*"([^"]+)"/g)) buttons.add(id);
    for (const id of matches(source, /\.debug_selector\s*\(\s*(?:move\s*)?\|\|\s*"([^"]+)"/g)) selectors.add(id);
  }
  const missing = files(`${ui}/tests`, (path) => path.endsWith(".rs")).flatMap((path) =>
    matches(withoutComments(read(path)), /\.(?:bounds|drawn|click|click_with)\s*\(\s*cx\s*,\s*"([^"]+)"/g)
      .filter((id) => buttons.has(id) && !selectors.has(id))
      .map((id) => `${path}: ${id}`));
  assert.deepEqual(missing, [], "PushButton IDs are not debug selectors. Use the accessible button label or register a debug selector.");
});

function checkRestartFlags(source) {
  const file = (path) => production(source(`${app}/${path}.rs`));
  const core = file("relaunch/mod");
  const flags = functionBody(core, "from_launch") ?? "";
  for (const flag of ["--no-ipc", "--safe-mode", "--user-data-dir="]) {
    assert.ok(flags.includes(flag), `restart must preserve ${flag}`);
  }
  assert.match(flags, /Self\(args\)\s*}$/);
  assert.match(file("cli/mod"), /named_engine_dir:\s*named_engine,/);
  for (const name of ["hosted_coordinator", "run_standalone"]) {
    assert.match(functionBody(file("boot"), name), /relaunch_flags:\s*crate::relaunch::RelaunchFlags::from_launch\(&?config\)/);
  }
  assert.match(functionBody(core, "current"), /Self::new\([\s\S]*&config\.relaunch_flags,?\s*\)/);
  assert.match(functionBody(core, "new"), /flags:\s*flags\.clone\(\)/);
  assert.match(functionBody(file("updater/desktop/mod"), "attach_desktop"), /relaunch_flags:\s*crate::platform::update_flags\(config\)/);
  assert.match(functionBody(file("platform/linux"), "update_flags"), /config\.relaunch_flags\.clone\(\)/);
  assert.match(functionBody(file("linux_update_kind"), "finish_install"), /RelaunchTarget::new\([^;]*&attached\.relaunch_flags,?\s*\)/);
  assert.match(functionBody(file("relaunch/bundle"), "open_args"), /args\.extend_from_slice\(&self\.flags\.0\)/);
  assert.match(file("relaunch/linux"), /waiter\(lifeline,\s*&self\.program,\s*&self\.flags\.0\)/);
  const windows = file("relaunch/windows");
  assert.match(functionBody(windows, "reopen_waiter"), /\.env\(\s*REOPEN_ARGS_ENV,\s*target\s*\.flags\s*\.0/);
  assert.match(windows, /\$arguments = \$env:ARDIA_REOPEN_ARGS;[\s\S]*\$start\.Arguments = \$arguments;/);
}

test("desktop restart preserves launch flags through each target and waiter", () => {
  checkRestartFlags(read);
  for (const [file, dropped] of [
    ...["--no-ipc", "--safe-mode", "--user-data-dir=", "Self(args)", "&config.relaunch_flags", "flags.clone()"].map((text) => ["relaunch/mod", text]),
    ["cli/mod", "named_engine_dir: named_engine,"],
    ["boot", "RelaunchFlags::from_launch(config)"],
    ["boot", "RelaunchFlags::from_launch(&config)"],
    ["updater/desktop/mod", "crate::platform::update_flags(config)"],
    ["platform/linux", "config.relaunch_flags.clone()"],
    ["linux_update_kind", "&attached.relaunch_flags"],
    ["relaunch/bundle", "args.extend_from_slice(&self.flags.0)"],
    ["relaunch/linux", "waiter(lifeline, &self.program, &self.flags.0)"],
    ["relaunch/windows", "REOPEN_ARGS_ENV,"],
    ["relaunch/windows", "$start.Arguments = $arguments;"],
  ]) {
    assert.throws(() => checkRestartFlags((path) => path === `${app}/${file}.rs`
      ? read(path).replace(dropped, "Default::default()")
      : read(path)), assert.AssertionError, dropped);
  }
});

function checkDesktopRestart(source) {
  const body = (path, name) => {
    const code = functionBody(production(source(path)), name);
    assert.ok(code, `${path} needs ${name}`);
    assert.doesNotMatch(code, /\bcfg!?\s*\([^)]*(?:target_os|windows|unix)/, `${name} must use restart availability on every desktop`);
    return code;
  };
  assert.match(body(`${app}/boot.rs`, "hosted_coordinator"), /RelaunchTarget::current\(/);
  assert.match(body(`${app}/page_overlays.rs`, "page_overlay_of"), /\*can_restart\s*=\s*bridge\.relaunch\.is_some\(\)/);
  assert.match(body(`${ui}/window/page_overlays.rs`, "crashed_page"), /LaunchFailed\s*\{\s*can_restart:\s*true\s*\}[\s\S]*"Restart Ardia"/);
  for (const [path, name] of [["boot/shutdown", "shut_down_or_exit"], ["hosted_desktop/mod", "let_go"]]) {
    assert.match(body(`${app}/${path}.rs`, name), /relaunch::if_chosen\(/);
  }
  for (const path of rust(app)) {
    const code = production(source(path));
    if (code.includes("RelaunchTarget")) {
      const builders = code.match(/\bRelaunchTarget\s*::\s*new\s*\(/g) ?? [];
      assert.equal(builders.length, Number(path === `${app}/linux_update_kind.rs`), `${path} must use the current restart target`);
      assert.doesNotMatch(code, /(?<!struct |impl )\bRelaunchTarget\s*\{/, `${path} must use the shared restart constructor`);
    }
    if (path.startsWith(`${app}/relaunch/`)) continue;
    assert.doesNotMatch(code, /"ardia-relaunch"|ARDIA_REOPEN_(?:AFTER_HANDLE|PROGRAM|ARGS)/, path);
    if (!/restart|relaunch|reopen/i.test(code) || !/Command::new|spawn\s*\(/.test(code)) continue;
    for (const fn of rustFns(maskLiterals(code))) {
      if (/restart|relaunch|reopen/i.test(fn.name) || /\bRelaunchTarget\b|\.relaunch\b/.test(fn.body)) {
        assert.doesNotMatch(fn.body, /Command::new|(?:spawn::|\.)spawn\s*\(/, `${path}::${fn.name} must use the shared restart waiter`);
      }
    }
  }
}

test("desktop restart follows the shared target and has no private launchers", () => {
  checkDesktopRestart(read);
  assert.throws(() => checkDesktopRestart((path) => path === `${app}/boot.rs`
    ? `${read(path)}\nfn restart() { RelaunchTarget::new(program, dir, false, false, &Default::default()); }`
    : read(path)), /current restart target/);
  const card = `${ui}/window/page_overlays.rs`;
  assert.throws(() => checkDesktopRestart((path) => path === card
    ? read(path).replace("if gone ==", 'if cfg!(target_os = "macos") && gone ==')
    : read(path)), /every desktop/);
  for (const [file, launcher] of [
    ["gpu_access", "fn relaunch() { Command::new(program).spawn(); }"],
    ["system_setup/macos", "fn launch(target: &RelaunchTarget) { Command::new(&target.program).spawn(); }"],
  ]) {
    assert.throws(() => checkDesktopRestart((path) => path === `${app}/${file}.rs`
      ? `${read(path)}\n${launcher}`
      : read(path)), /shared restart waiter/);
  }
});

test("large engine library replies build and serialize away from the UI thread", () => {
  const engine = (name) => withoutComments(read(`engine/chromium/src/chrome/browser/ardia/ac_${name}.cc`));
  const query = block(engine("history"), /AC_PROFILE_CALL\(ac_history_query\) \{([\s\S]*?)\n\}/, "history query");
  assert.match(query, /BuildAndSend\(base::BindOnce\(&ardia::HistoryEntries,/);
  assert.doesNotMatch(query, /\b(?:for|while)\s*\(|\.Send\(|WriteJson|ToJSON/);
  const reply = engine("engine");
  const worker = block(reply, /void Reply::BuildAndSend\([^{]*\{([\s\S]*?)\n\}/, "reply worker");
  assert.match(worker, /ThreadPool::PostTaskAndReplyWithResult\([\s\S]*std::move\(build\)\.Then\(base::BindOnce\(&ToJSON\)\)[\s\S]*reply\.SendJSON\(/);
  assert.match(reply, /void Reply::SendLarge\([^{]*\{\s*BuildAndSend\(/);
  for (const name of ["bookmarks_tree", "bookmarks_apply"]) {
    const body = block(engine(name.split("_")[0]), new RegExp(`AC_PROFILE_CALL\\(ac_${name}\\) \\{([\\s\\S]*?)\\n\\}`), name);
    assert.match(body, /\.SendLarge\(/);
    assert.doesNotMatch(body, /\.Send\(/);
  }
  const downloads = engine("downloads");
  const listed = block(downloads, /AC_PROFILE_CALL\(ac_downloads_list\) \{([\s\S]*?)\n\}/, "downloads list");
  assert.match(listed, /\.List\(call\.TakeReply\(\)\)/);
  assert.doesNotMatch(listed, /\.Send(?:Large)?\(/);
  assert.match(block(downloads, /void List\(Reply reply\) \{([\s\S]*?)\n  \}/, "downloads list ask"), /Answer\(gate_\.Ask\(std::move\(reply\)\)\)/);
  assert.match(block(downloads, /void WatchLoaded\(Watch\* watch\) \{([\s\S]*?)\}/, "downloads list loaded"), /Answer\(gate_\.Loaded\(watch\)\)/);
  const answer = block(downloads, /void Answer\(std::vector<Reply> replies\) \{([\s\S]*?)\n  \}/, "downloads list answer");
  assert.match(answer, /\.SendLarge\(/);
  assert.doesNotMatch(answer, /\.Send\(/);
});

test("history changes coalesce before publication and queries decode on workers", () => {
  const sync = withoutComments(read("crates/ardia-app/src/history_sync.rs"));
  const changes = block(sync, /fn engine_history_changed\([^{]*\{([\s\S]*?)\n    \}/, "history events");
  assert.doesNotMatch(changes, /dispatch_quietly|\.dispatch\(/);
  assert.match(changes, /\.dispatch_batch\(/);
  assert.match(sync, /history_worker\(app, move \|\| prepare\(base.as_deref\(\)\)\)/);
  for (const path of rust(app)) {
    const source = production(read(path));
    assert.doesNotMatch(source, /\.history\(\)\s*\.query\(/, path);
    if (!path.endsWith("/history_sync.rs")) assert.doesNotMatch(source, /history_sync::merged_history\(/, path);
  }
  const search = production(read("crates/ardia-app/src/control_ops/history.rs"));
  assert.match(search, /history_worker\([^{]*\{\s*ardia_engine::services::parse_service_reply/);
  const adapter = production(read("crates/ardia-sync/src/adapters/history.rs"));
  assert.doesNotMatch(adapter, /data_engine::edit_state\(/);
  assert.match(adapter, /\.update_state\(\|state\|[\s\S]*?merged_state\(/);
  assert.match(adapter, /plan\.add\.chunks\(ENGINE_BATCH\)/);
  assert.match(adapter, /plan\.remove\.chunks\(ENGINE_BATCH\)/);
  assert.ok(Number(adapter.match(/const ENGINE_BATCH: usize = (\d+)/)?.[1]) <= 128);
  const watcher = read("engine/chromium/src/chrome/browser/ardia/ac_history.cc");
  assert.ok(Number(watcher.match(/constexpr size_t kBatchMax = (\d+)/)?.[1]) <= 256);
  assert.match(watcher, /pending_rows_ \+ count > kBatchMax/);
  assert.match(watcher, /batch\.size\(\) < kBatchMax/);
  assert.match(watcher, /AddRows\(info\.deleted_rows\(\),/);
  assert.match(watcher, /AddRows\(changed,/);
});

test("product strings reuse the resource bundle result for unchanged text", () => {
  const source = read("engine/ardiacore/src/ardia/core/ac_strings.cc");
  const lookup = block(source, /bool GetLocalizedString\([^{]*\{([\s\S]*?)\n  \}/, "localized strings");
  assert.match(lookup, /RenameProduct\(\*value\);\s*return true;/);
});

test("every SwipeOverlay owner dismisses a stuck history list on Escape, page press, tab or profile change and window blur", () => {
  const holds = /^\s*(?:pub(?:\([a-z]+\))?\s+)?\w+:\s*(?:crate::window::swipe_overlay::)?SwipeOverlay,$/m;
  const owners = {
    "crates/ardia-ui/src/window/browser_window.rs": {
      abandon: "abandon_swipe",
      escape: /pub\(crate\) fn dismiss\(&mut self, window: &mut Window, cx: &mut Context<Self>\) \{\s*if self\.abandon_swipe\(cx\) \{\s*return;/,
      press: /take_page_press\(&self\.window_id\)\s*&& \(self\.overlay_state\.occludes_page \|\| self\.swipe\.engaged\(\)\)/,
    },
    "crates/ardia-ui/src/little_ardia/mod.rs": {
      abandon: "abandon_history_swipe",
      escape: /Msg::CloseOverlays => \{\s*if self\.abandon_history_swipe\(cx\)/,
      press: /HostTopics::PAGE_PRESSED\)\s*&& self\.host\.take_page_press\(&self\.window_id\)\s*\{\s*self\.abandon_history_swipe\(cx\);/,
    },
  };
  const holders = files("crates/ardia-ui/src", (path) => path.endsWith(".rs") && !path.endsWith("swipe_overlay.rs"))
    .filter((path) => holds.test(withoutComments(read(path))));
  assert.deepEqual(holders, Object.keys(owners).sort(), "every view holding a SwipeOverlay is checked for dismissal");
  for (const [path, { abandon, escape, press }] of Object.entries(owners)) {
    const swipes = path.replace(/(?:\/mod)?\.rs$/, "/swipes.rs");
    const text = withoutComments(read(path)) + withoutComments(read(swipes));
    assert.match(text, new RegExp(`fn ${abandon}\\(&mut self, cx: &mut Context<Self>\\) -> bool \\{[^}]*?\\.abandon\\(`), `${path} abandons through SwipeOverlay::abandon`);
    assert.match(text, escape, `${path} dismisses the swipe on Escape`);
    assert.match(text, press, `${path} dismisses the swipe on a page press`);
    const activation = block(text, /observe_window_activation\(window, \|this, window, cx\| \{([\s\S]*?)\n            \}\),/, `${path} activation observer`);
    assert.match(activation, new RegExp(`if !window\\.is_window_active\\(\\) \\{\\s*this\\.${abandon}\\(cx\\);`), `${path} dismisses the swipe when the window resigns key`);
    assert.match(text, new RegExp(`let swipe_outlived = self\\s*\\.(?:history_)?swipe\\s*\\.input_stale\\(&self\\.state, &next, &self\\.window_id\\);\\s*self\\.state = next;\\s*if swipe_outlived \\{\\s*self\\.${abandon}\\(cx\\);`), `${path} dismisses the swipe when the tab or profile changes`);
  }
  const tracker = withoutComments(read("crates/ardia-ui/src/window/swipe_tracker.rs"));
  assert.match(tracker, /pub fn scroll\([^)]*\) -> Handled \{\s*if self\.state == State::Tracking && Self::outlives_gesture\(input\) \{\s*self\.dropped = self\.emit\(SwipePhase::Cancelled/, "a dropped Ended or Cancelled is replaced by a Cancelled on the next input");
  const pageSwipe = withoutComments(read("crates/ardia-app/src/page_swipe/mod.rs"));
  assert.match(pageSwipe, /let dropped = dropped\.map\([^\n]*\n\s*let emitted = emitted\.map/, "the stale Cancelled is queued ahead of the new gesture");
});

test("sync retention windows handle the full range of millisecond clocks", () => {
  for (const path of ["crates/ardia-sync-merge/src/scope.rs", "crates/ardia-sync-protocol/src/history.rs", `${sync}/adapters/history.rs`, "crates/ardia-mobile-sync/src/companion/adapters.rs"]) {
    assert.doesNotMatch(production(read(path)), /\b(?:now\s*-\s*(?:HISTORY_(?:KEPT|WINDOW)_MS|since|at|wall|f\.at|state\.snapshot_at)|wall\s*-\s*now)\b/, path);
  }
});

test("ardia-webkit does not depend on ardia-import-readers", () => {
  const manifest = read("crates/ardia-webkit/Cargo.toml");
  assert.doesNotMatch(manifest, /\bardia-import-readers\b/, "crates/ardia-webkit/Cargo.toml must depend on ardia-fs directly, not ardia-import-readers");
  const offenders = rust("crates/ardia-webkit/src").filter((path) => /\bardia_import_readers\b/.test(withoutComments(read(path))));
  assert.deepEqual(offenders, [], "crates/ardia-webkit must import filesystem helpers from ardia_fs directly");
});

test("the browser window root is spliced around nested views and every nested write it reads wakes it", () => {
  const strict = rust(ui).filter((path) => /\.splice_only_around_isolated_views\(/.test(production(read(path))));
  assert.deepEqual(strict, [`${ui}/window/browser_window.rs`], "only the browser window may splice strictly");
  const root = production(read(`${ui}/window/browser_window.rs`));
  assert.equal(root.match(/\.splice_only_around_isolated_views\(/g).length, 1, "the browser window splices strictly in one place");
  const viewportsOnly = functionBody(root, "splice_unless_viewports_mounted");
  assert.match(viewportsOnly ?? "", /if crate::window::viewports::idle\(self\.gpui_window\) \{\s*window\.splice_around_every_view\(cx\.entity_id\(\)\);\s*\} else \{\s*window\.splice_only_around_isolated_views\(cx\.entity_id\(\)\);/, "the root is strict only while tab viewports are mounted");
  const constructor = functionBody(root, "new");
  assert.match(constructor ?? "", /crate::window::root_wake::register\(\s*view\.window_id\.as_str\(\),\s*view\.gpui_window,\s*&view\.root_draw,?\s*\);/, "the root registers the marker nested writers wake");
  assert.match(constructor ?? "", /window\.splice_unless\(cx\.entity_id\(\), move \|\| \{\s*crate::window::root_wake::touched\(&touched_key\)/, "the root is rebuilt when a nested writer touched what it reads");
  assert.match(root, /fn render\(&mut self, window: &mut Window, cx: &mut Context<Self>\) -> impl IntoElement \{\s*self\.root_draw\.read\(cx\);\s*crate::window::root_wake::settle\(self\.window_id\.as_str\(\)\);/, "a root render reads its marker and settles its touches first");
  const panes = production(read(`${ui}/window/panes.rs`));
  for (const name of ["redraw_keeping_parts", "invalidate"]) {
    assert.match(functionBody(panes, name) ?? "", /self\.replace\(cx\);/, `PaneSlot::${name} re-places the pane from the root's state`);
  }
  assert.match(functionBody(panes, "place_inner") ?? "", /^\{\s*self\.placement\.read\(cx\);/, "the root reads each pane's placement while placing it");
  const nestedWriters = [
    [`${ui}/sidebar/hover_card.rs`, "interrupt_deferred", /PENDING_LEAVES\.with\([^;]*\);\s*crate::window::root_wake::touch\(window_key\);/],
    [`${ui}/window/viewports.rs`, "build", /if fresh \{\s*window\.request_animation_frame\(\);\s*crate::window::root_wake::wake_next_frame\(window\);/],
  ];
  for (const [path, name, wakes] of nestedWriters) {
    assert.match(functionBody(production(read(path)), name) ?? "", wakes, `${path} ${name} wakes the root it changes`);
  }
  const sidebar = production(read(`${ui}/sidebar/mod.rs`));
  const pagerRedraws = [...sidebar.matchAll(/with_pager\([^)]*\)[\s\S]{0,900}?redraw\.run\(window, cx\);\s*(crate::window::root_wake::wake\([^;]*\);)?/g)];
  assert.ok(pagerRedraws.length >= 2, "the sidebar pager redraws are found");
  assert.deepEqual(pagerRedraws.filter((found) => !found[1]).map((found) => found[0].slice(0, 80)), [], "every pager move redrawn in the sidebar wakes the root, which tints the backdrop from it");
});

function hostedKeyboardProblems({ views, window, hosted, platform, host, appHost, observers }) {
  const problems = [];
  const sendEvent = functionBody(views, "route_send_event") ?? "";
  const reclaims = sendEvent.indexOf("reclaim_root_input_before_key_down(");
  const routes = sendEvent.indexOf("key_down_for_native_view(");
  if (reclaims < 0 || routes < 0 || reclaims > routes) problems.push("route_send_event hands a key press held by the window root back to GPUI before routing it");
  const reclaim = functionBody(views, "reclaim_root_input_before_key_down") ?? "";
  if (!/reclaims_before_key_down\(/.test(reclaim) || !/reconcile_first_responder\(/.test(reclaim)) problems.push("reclaim_root_input_before_key_down reconciles when the root holds keyboard input");
  const makeFirst = functionBody(views, "route_make_first_responder") ?? "";
  if (/views\.is_empty\(\)/.test(makeFirst)) problems.push("route_make_first_responder reconciles windows that have no native views");
  if (!/reconcile_first_responder\(/.test(makeFirst)) problems.push("route_make_first_responder reconciles after every request");
  const holder = functionBody(views, "holder") ?? "";
  if (!/encloses_gpui_view\([^)]*\)\s*\{\s*Responder::EnclosingGpuiView/.test(holder)) problems.push("holder counts a view around the GPUI view as the window root");
  const keyStatus = functionBody(window, "window_did_change_key_status") ?? "";
  const becomesKey = /windowDidBecomeKey:\)\s*&&\s*is_active\s*\{([\s\S]*?)\n    \}/.exec(keyStatus)?.[1] ?? "";
  if (!/native_views::reconcile_first_responder\(&window_state\)/.test(becomesKey)) problems.push("a window that becomes key reconciles its first responder");
  const active = functionBody(window, "active_window") ?? "";
  const key = active.indexOf("keyWindow");
  const main = active.indexOf("mainWindow");
  if (key < 0 || main < 0 || !/normal_window_state\(key_window\)\s*\.or_else\(\|\| normal_window_state\(main_window\)\)/.test(active)) problems.push("MacWindow::active_window reads the key window before the main window");
  const windows = functionBody(hosted, "key_and_main_windows") ?? "";
  if (!/\[key, main\]/.test(windows)) problems.push("hosted_input lists the key window before the main window");
  if (!/hosted_input::key_and_main_windows\(\)/.test(functionBody(platform, "app_key_window") ?? "")) problems.push("platform_window follows the key window");
  if (!/fn window_activation_changed\(&self\)\s*\{\s*\}/.test(host)) problems.push("UiHost::window_activation_changed exists");
  if (!/fn window_activation_changed\(&self\)\s*\{\s*self\.wake\(\);\s*\}/.test(appHost)) problems.push("the coordinator wakes its pump when a window's activation changes");
  for (const [name, source] of Object.entries(observers)) {
    const observed = /observe_window_activation\(window,[\s\S]{0,40}?\{\s*this\.host\.window_activation_changed\(\);/.test(source)
      || /fn on_activation\([^)]*\)\s*\{\s*self\.host\.window_activation_changed\(\);/.test(source);
    if (!observed) problems.push(`${name} tells the coordinator when its activation changes`);
  }
  return problems;
}

function hostedKeyboardSources() {
  return {
    views: maskLiterals(production(read("third_party/gpui/gpui_macos/src/window/native_views.rs"))),
    window: production(read("third_party/gpui/gpui_macos/src/window.rs")),
    hosted: production(read(`${app}/hosted_input.rs`)),
    platform: production(read(`${app}/coordinator/platform/macos.rs`)),
    host: production(read(`${ui}/host.rs`)),
    appHost: production(read(`${app}/coordinator/ui_host.rs`)),
    observers: {
      browser: production(read(`${ui}/window/browser_window.rs`)),
      little: production(read(`${ui}/little_ardia/mod.rs`)),
      settings: production(read(`${ui}/settings/mod.rs`)),
      search: production(read(`${ui}/little_search.rs`)),
    },
  };
}

test("hosted windows give key presses to GPUI's focus and Ardia follows the key window", () => {
  assert.deepEqual(hostedKeyboardProblems(hostedKeyboardSources()), []);
});

test("the hosted keyboard check rejects each way a window can drop typing or lose the key window", () => {
  const sources = hostedKeyboardSources();
  const broken = (key, from, to, nested) => {
    const source = nested ? sources[key][nested] : sources[key];
    assert.ok(source.includes(from), `${nested ?? key} has ${from}`);
    const changed = source.replace(from, to);
    const next = nested ? { ...sources, [key]: { ...sources[key], [nested]: changed } } : { ...sources, [key]: changed };
    return hostedKeyboardProblems(next);
  };
  assert.equal(broken("views", "reclaim_root_input_before_key_down(&window_state, this, event);", "").length, 1);
  assert.equal(broken("views", "Responder::EnclosingGpuiView\n", "Responder::Unrelated\n").length, 1);
  assert.equal(broken("views", "let views = &lock.native_views;\n        let gpui_view", "if lock.native_views.views.is_empty() {\n            return call_super();\n        }\n        let views = &lock.native_views;\n        let gpui_view").length, 1);
  assert.equal(broken("window", "native_views::reconcile_first_responder(&window_state);\n        let mut lock", "let mut lock").length, 1);
  assert.equal(broken("window", "normal_window_state(key_window)\n                .or_else(|| normal_window_state(main_window))", "normal_window_state(main_window)\n                .or_else(|| normal_window_state(key_window))").length, 1);
  assert.equal(broken("hosted", "[key, main]", "[main, key]").length, 1);
  assert.equal(broken("appHost", "self.wake();", "").length, 1);
  assert.equal(broken("observers", "this.host.window_activation_changed();\n                crate::keybindings", "crate::keybindings", "browser").length, 1);
});

test("every parking queue the watchdog ages holds an ardia_profile gate for each waiter", () => {
  const holds = [
    ["crates/ardia-ui/src/omnibox/index.rs", "OmniboxIndex", /pending\.held\.get_or_insert_with\(\|\| hold\(Gate::OmniboxIndex\)\);/],
    ["crates/ardia-webkit/src/content_rules/macos.rs", "ContentRules", /pub fn when_ready\(seconds: f64, then: Box<dyn FnOnce\(\)>\) \{\s*let held = ardia_profile::gate::hold\(ardia_profile::gate::Gate::ContentRules\);/],
    ["crates/ardia-app/src/page_first.rs", "PageFirst", /_held: ardia_profile::gate::hold\(ardia_profile::gate::Gate::PageFirst\)/],
    ["crates/ardia-app/src/coordinator/profile_waits.rs", "ProfileWaits", /\.insert\(profile, \(wait, hold\(Gate::ProfileWaits\)\)\)/],
    ["crates/ardia-ui/src/window/switch_hold.rs", "SwitchHold", /held: ardia_profile::gate::hold\(ardia_profile::gate::Gate::SwitchHold\)/],
  ];
  for (const [path, gate, wired] of holds) {
    assert.match(production(read(path)), wired, `${path} holds Gate::${gate} for each waiter it parks`);
  }
  assert.match(read("crates/ardia-ui/src/omnibox/index.rs"), /use ardia_profile::gate::\{Gate, Held, hold\};/, "the omnibox queue's hold is ardia_profile's gate");
  const gates = read("crates/ardia-profile/src/expect/gates.rs");
  const named = [...(/pub const ALL: \[Gate; GATES\] = \[([^\]]*)\]/.exec(gates)?.[1] ?? "").matchAll(/Gate::(\w+)/g)].map((m) => m[1]);
  assert.deepEqual(named.sort(), holds.map(([, gate]) => gate).sort(), "every gate the watchdog reports is wired to the queue it names, and no queue is left unnamed");
  assert.match(read("crates/ardia-app/src/coordinator/bridge.rs"), /pub profile_waits: super::profile_waits::ProfileWaits,/, "the bridge keeps profile waits in the gate-holding map");
  assert.doesNotMatch(read("crates/ardia-webkit/src/content_rules/macos.rs"), /pub use mac::\{[^}]*\bwhen_ready\b/, "content rule waiters reach the engine only through the gated when_ready");
});

test("private windows register dead-click watching, not only regular ones", () => {
  const sites = [
    ["crates/ardia-ui/src/lib.rs", "open_browser_window"],
    ["crates/ardia-ui/src/lib.rs", "open_little_ardia_window"],
    ["crates/ardia-ui/src/little_search.rs", "open"],
  ];
  for (const [path, name] of sites) {
    const body = functionBody(production(read(path)), name) ?? "";
    assert.match(body, /dead_click::watch\(/, `${path} ${name} watches dead clicks`);
    assert.doesNotMatch(body, /if regular \{[^}]*dead_click::watch\(/, `${path} ${name} watches dead clicks in private windows too`);
  }
});

test("every window Ardia opens and tracks feeds its presented frames to the watchdog", () => {
  const builders = [
    "crates/ardia-ui/src/lib.rs",
    "crates/ardia-ui/src/little_search.rs",
    "crates/ardia-ui/src/onboarding/intro_window.rs",
    "crates/ardia-app/src/shell/mod.rs",
  ];
  let opened = 0;
  for (const path of builders) {
    const code = production(read(path));
    for (const open of code.matchAll(/cx\.open_window\(/g)) {
      opened += 1;
      const builder = code.slice(open.index, open.index + 400);
      assert.match(builder, /window_health::watch_frames\(window\);/, `${path} installs the frame-health hook inside the window builder at offset ${open.index}`);
    }
  }
  assert.ok(opened >= 9, "every tracked window builder is checked");
  assert.doesNotMatch(production(read("crates/ardia-profile/src/record/frames.rs")), /expect::presented/, "frames reach the watchdog only through window_health::watch_frames, so profiled windows aren't counted twice");
});


function lastCallArgument(code, open) {
  let depth = 0;
  let start = open + 1;
  const args = [];
  for (let i = open; i < code.length; i++) {
    const ch = code[i];
    if (ch === "(" || ch === "[" || ch === "{") depth++;
    else if (ch === ")" || ch === "]" || ch === "}") {
      depth--;
      if (depth === 0) {
        args.push(code.slice(start, i));
        break;
      }
    } else if (ch === "," && depth === 1) {
      args.push(code.slice(start, i));
      start = i + 1;
    }
  }
  return args.map((arg) => arg.trim()).filter(Boolean).at(-1) ?? "";
}

function blockingWindowAnimations(text) {
  const code = withoutComments(text);
  const found = [];
  const lineOf = (index) => code.slice(0, index).split("\n").length;
  for (const match of code.matchAll(/\banimate:\s*(?:YES|true|Bool::YES)\b/g)) found.push(lineOf(match.index));
  for (const match of code.matchAll(/setFrame_display_animate\(/g)) {
    if (lastCallArgument(code, match.index + match[0].length - 1) === "true") found.push(lineOf(match.index));
  }
  return found.sort((a, b) => a - b);
}

test("no window frame change runs AppKit's blocking animation loop on the main thread", () => {
  const sources = execFileSync("git", ["ls-files", "-z", "--", "*.rs", "*.m", "*.mm"], { cwd: root, encoding: "utf8" })
    .split("\0").filter((path) => path && !path.startsWith("third_party/") && existsSync(join(root, path)));
  const offenders = sources.flatMap((path) => blockingWindowAnimations(read(path)).map((line) => `${path}:${line}`));
  assert.deepEqual(offenders, [], "setFrame:display:animate:YES spins NSMoveHelper's nested run loop and blocks every frame until it ends; move windows with animate:NO and drive motion from the frame clock");
});

test("the blocking animation rule rejects animated frame changes in both languages", () => {
  assert.deepEqual(blockingWindowAnimations("[window setFrame:frame display:YES animate:YES];"), [1]);
  assert.deepEqual(blockingWindowAnimations("let _: () = msg_send![&*w, setFrame: f, display: true, animate: true];"), [1]);
  assert.deepEqual(blockingWindowAnimations("unsafe {\n  window.setFrame_display_animate(frame, true, true);\n}"), [2]);
  assert.deepEqual(blockingWindowAnimations("[window setFrame:frame display:YES animate:NO];"), []);
  assert.deepEqual(blockingWindowAnimations("window.setFrame_display_animate(frame, true, true,\n);"), [1]);
  assert.deepEqual(blockingWindowAnimations("window.setFrame_display_animate(frame, true, false);"), []);
  assert.deepEqual(blockingWindowAnimations("window.setFrame_display_animate(frame, true, false,);"), []);
  assert.deepEqual(blockingWindowAnimations("window.setFrame_display_animate(frame, std::cmp::max(false, true,), false);"), []);
  assert.deepEqual(blockingWindowAnimations("window.setFrame_display_animate(frame, false, std::cmp::max(false, true));"), []);
});

test("a save dialog whose window closes asks again, and no popover covers a dialog (#14015)", () => {
  const bridge = withoutComments(read("crates/ardia-engine/src/macos/bridge.mm"));
  const panels = bridge.slice(bridge.indexOf("int gOwnPanels"), bridge.lastIndexOf("namespace guard {"));
  assert.match(panels, /if \(!Answered\(panel, window, &response\)\)\s*return kept_panels::Begin\(panel, window, handler, PanelDesk\(\),/);
  assert.equal(panels.match(/\boriginal\(panel, sheet,/g)?.length, 1, "AppKit's sheet call runs only inside kept_panels::Begin");
  assert.match(panels, /Desk PanelDesk\(\)[\s\S]*core\.activeProfile\)\s*return kept_panels::Session\{ProfileIdent\(core\.activeProfile\), bool\(core\.activeProfile\.offTheRecord\)\};[\s\S]*return kept_panels::Session\{\};/, "each window names its session, and an unknown one stays unknown");
  const kept = withoutComments(read("crates/ardia-engine/src/macos/sheets/kept_panels.mm"));
  assert.match(kept, /if \(!MayAskAgain\(question\.session, desk\)\) return;/, "a private dialog never outlives its session or reopens outside it");
  assert.match(kept, /Dismiss\(panel\);[\s\S]*AskAgain\(question, panel, parent, desk\)[\s\S]*watch\(NSWindowWillCloseNotification, recover\);[\s\S]*watch\(NSWindowDidEndSheetNotification[\s\S]*recover\(\)/);
  const popovers = withoutComments(read("crates/ardia-app/swift/popovers/Popovers.swift"));
  assert.match(popovers, /anchorWindow\.sheetParent == nil, anchorWindow\.attachedSheet == nil,[\s\S]*?else \{\s*Self\.send\("closed"/);
});

test("opening or closing a sheet never spins AppKit's slide animation on the main thread", () => {
  const bridge = withoutComments(read("crates/ardia-engine/src/macos/bridge.mm"));
  const install = bridge.slice(bridge.indexOf('extern "C" ArdiaBridgeStatus ardia_bridge_install(const ArdiaBridgeHost *host) {'));
  assert.match(install.slice(0, install.indexOf("\n}\n")), /instant_sheets::Install\(\);/, "ardia_bridge_install skips NSSheetMoveHelper's slide animation, a nested run loop that held the main thread ~270-650ms on every file panel and alert sheet open and close");
  const hook = withoutComments(read("crates/ardia-engine/src/macos/sheets/instant_sheets.mm"));
  assert.match(hook, /NSClassFromString\(@"NSSheetMoveHelper"\)/);
  assert.match(hook, /@selector\(shouldSkipAnimation\)/);
  assert.match(withoutComments(read("crates/ardia-engine/build.rs")), /\.files\(&sheets_sources\)/, "build.rs compiles src/macos/sheets into the bridge");
  assert.match(read("crates/ardia-engine/tests/integration/macos/mod.rs"), /^mod instant_sheets;$/m);
});

const metricsAdapters = "crates/ardia-app/src/telemetry_events/platform";
const adapterFunctions = (code) => new Map([
  ...[...code.matchAll(/\bpub(?:\([^)]*\))?\s+fn\s+(\w+)/g)].map((m) => [m[1], (functionBody(code, m[1]) ?? "").replace(/\s+/g, "")]),
  ...[...code.matchAll(/\bpub(?:\([^)]*\))?\s+use\s+[\w:]+\s+as\s+(\w+)\s*;/g)].map((m) => [m[1], "reexport"]),
]);

test("every macOS telemetry adapter has a Linux and Windows twin, and each one that answers nothing is a named gap", () => {
  const gaps = JSON.parse(read("crates/ardia-telemetry/os-gaps.json"));
  const mac = adapterFunctions(production(read(`${metricsAdapters}/macos.rs`)));
  const other = adapterFunctions(production(read(`${metricsAdapters}/native.rs`)));
  assert.deepEqual([...other.keys()].sort(), [...mac.keys()].sort(), "native.rs answers every question macos.rs does, so shared code never needs an OS branch");
  const answersNothing = (body) => /^\{(?:return)?None;?\}$/.test(body);
  const stubs = [...other].filter(([, body]) => answersNothing(body)).map(([name]) => name).sort();
  assert.deepEqual(stubs, Object.keys(gaps.adapters).sort(), "a Linux and Windows adapter that answers None is listed in os-gaps.json adapters with the fields it leaves empty, and a filled one leaves the list");
  for (const [name, body] of mac) assert.ok(!answersNothing(body), `macos.rs ${name} is the reference and answers`);
  for (const usage of ["unix.rs", "windows.rs"]) {
    const answers = adapterFunctions(production(read(`${metricsAdapters}/${usage}`)));
    for (const name of ["process_cpu_us", "resource_usage"]) {
      assert.ok(answers.has(name), `${usage} reads ${name}`);
      assert.ok(!answersNothing(answers.get(name)), `${usage} ${name} reads the OS instead of answering None`);
    }
  }
  const shared = functionBody(production(read(`${metricsAdapters}/mod.rs`)), "process_work") ?? "";
  assert.match(shared, /cpu_us:\s*usage::process_cpu_us\(\)\?/, "perf_memory's CPU share reads one shared process CPU clock on every OS");
  assert.match(shared, /wakeups:\s*native::wakeups\(\)/, "only the wakeup counter is an OS adapter");
});

test("perf_memory's CPU share and perf_launch's marks come from one shared builder on every desktop entry", () => {
  const memory = production(read("crates/ardia-app/src/telemetry_events/memory.rs"));
  const work = functionBody(memory, "main_process_work") ?? "";
  assert.match(work, /platform::process_work\(\)/, "the CPU share reads the OS through the platform adapter");
  assert.match(work, /work_fields\(.*work_share\(/s, "the CPU share is computed by the shared work_share");
  const beforeTests = (code) => {
    const cut = code.search(testModule);
    return cut < 0 ? code : code.slice(0, cut);
  };
  const owners = rust("crates").filter((path) => /"browser_(?:cpu_pct|wakeups_per_s)"/.test(beforeTests(withoutComments(read(path)))));
  assert.deepEqual(owners, ["crates/ardia-app/src/telemetry_events/process_work.rs"], "only the shared builder names the CPU share fields");
  const entries = [
    ["crates/ardia-app/src/boot.rs", "run", /telemetry_events::mark_main_entry\(\)/],
    ["crates/ardia-app-host/src/platform.rs", "start", /telemetry_events::mark_main_entry\(\)/],
    ["crates/ardia-app/src/boot.rs", "launch", /launch_journey::mark_startup\(\)/],
    ["crates/ardia-app/src/hosted_desktop/mod.rs", "prepare_profile", /launch_journey::mark_startup\(\)/],
    ["crates/ardia-app/src/boot.rs", "run_standalone", /telemetry_events::mark_engine_started\(\)/],
    ["crates/ardia-app/src/hosted_desktop/mod.rs", "start", /telemetry_events::mark_engine_started\(\)/],
  ];
  for (const [path, name, mark] of entries) {
    const body = functionBody(production(read(path)), name) ?? "";
    assert.match(body, mark, `${path} ${name} records ${mark.source.replace(/\\/g, "")} so perf_launch is filled on that entry`);
  }
  const prepare = functionBody(production(read("crates/ardia-app/src/hosted_desktop/mod.rs")), "prepare_profile") ?? "";
  const at = (call) => prepare.search(call);
  const marked = at(/launch_journey::mark_startup\(\)/);
  assert.ok(at(/other_app_holding\(/) >= 0 && at(/other_app_holding\(/) < marked, "the hosted startup mark follows the instance claim and the other-app check, as boot::launch's does");
  for (const later of [/adopt::decide\(/, /take_adoption\(/, /import_for_start\(/]) {
    assert.ok(at(later) > marked, `the hosted startup mark comes before ${later.source.replace(/\\/g, "")}, which macOS leaves out of startup_ms`);
  }
  const start = functionBody(production(read("crates/ardia-app-host/src/platform.rs")), "start") ?? "";
  assert.match(start, /^\{\s*ardia_app::telemetry_events::mark_main_entry\(\);/, "the Linux and Windows entry records main before any other app work, as boot::run does on macOS");
});

function checkProfiledLaunches(source) {
  const body = (path, name) => {
    const code = functionBody(production(source(path)), name);
    assert.ok(code, `${path} needs ${name}`);
    return code;
  };
  for (const [path, name] of [[`${app}/boot.rs`, "launch"], [`${app}/hosted_desktop/mod.rs`, "start"]]) {
    assert.match(body(path, name), /\bprofiling::start\s*\(/, `${path}::${name} must start profiling, or that launch never sends app_freeze or perf_gpui (#12391)`);
  }
  const profileOwned = (code, claim) => code.search(claim) >= 0 && code.search(claim) < code.search(/\bprofiling::start\s*\(/);
  assert.ok(profileOwned(body(`${app}/boot.rs`, "launch"), /instance::claim\(/) && profileOwned(body(`${app}/hosted_desktop/mod.rs`, "start"), /prepare_profile\(/)
    && /instance::claim\(/.test(body(`${app}/hosted_desktop/mod.rs`, "prepare_profile")), "profiling must start after the instance lock is held, or a second instance sends and erases the running one's freeze note");
  const quit = body(`${app}/boot/shutdown.rs`, "persist_and_stop_by");
  assert.ok(quit.search(/profiling::stop\(/) >= 0 && quit.search(/profiling::stop\(/) < quit.lastIndexOf("done.send("), "a quit must stop profiling before it lets the process end, or a slow clean quit leaves a freeze note");
  const turn = /main_loop::main_loop_turn\s*\(/;
  assert.match(body("third_party/gpui/gpui_linux/src/linux/platform.rs", "dispatch_attached"), turn, "an attached Linux dispatch must be a main-loop turn for the freeze watcher");
  assert.match(production(source("third_party/gpui/gpui_linux/src/linux/wayland/client.rs")), /\.set_display_dispatch\(Some\(main_loop_turn_around\(/, "the host's direct Wayland display dispatch must be a main-loop turn");
  assert.match(body("third_party/gpui/gpui_linux/src/linux/wayland/client.rs", "main_loop_turn_around"), turn, "main_loop_turn_around must take a main-loop turn");
  for (const path of ["third_party/gpui/gpui_windows/src/platform.rs", "third_party/gpui/gpui_windows/src/window.rs"]) {
    assert.match(body(path, "window_procedure"), turn, `${path}::window_procedure must be a main-loop turn, including the messages a native modal loop runs`);
  }
  assert.match(body("third_party/gpui/gpui_windows/src/platform.rs", "pre_translate_message"), turn, "a key the attached Windows app handles before DispatchMessage must still be a main-loop turn");
  assert.match(body("third_party/gpui/gpui_windows/src/platform.rs", "run"), turn, "each message the Windows run loop dispatches must be a main-loop turn");
  const events = "third_party/gpui/gpui_windows/src/events.rs";
  assert.match(body(events, "handle_size_move_loop"), /main_loop::modal_loop_entered\s*\(/, "entering a native size/move or menu loop must hand turn accounting to the messages it runs");
  assert.match(body(events, "handle_size_move_loop_exit"), /main_loop::modal_loop_exited\s*\(/, "leaving a native modal loop must restore the turns outside it");
}

function checkReturnedChoicesAtQuit(source) {
  const quit = functionBody(production(source), "persist_and_stop_by") ?? "";
  const again = quit.search(/save_returned_choices_by\(coordinator, deadline\)/);
  assert.ok(quit.search(/stop_before_returned_choices_by\(/) >= 0 && again > quit.search(/end_state_files_by\(/) && again < quit.search(/\.close_files_by\(/), "a quit must try the sync choices the disk refused once more, after the other saves and before the folder closes, or they are lost (#14051)");
  assert.match(quit, /\.and\(returned_choices\)/, "a sync choice refused twice must count as a failed save at quit (#14051)");
}

test("a quit tries refused sync choices once more before the folder closes (#14051)", () => {
  const source = read(`${app}/boot/shutdown.rs`);
  checkReturnedChoicesAtQuit(source);
  assert.throws(() => checkReturnedChoicesAtQuit(source.replace("save_returned_choices_by(coordinator, deadline)", "Settled::DONE")), assert.AssertionError);
  assert.throws(() => checkReturnedChoicesAtQuit(source.replace(".and(returned_choices)", "")), assert.AssertionError);
});

test("every desktop launch starts profiling and attached loops report their turns", () => {
  checkProfiledLaunches(read);
  assert.throws(() => checkProfiledLaunches((path) => path === `${app}/hosted_desktop/mod.rs`
    ? read(path).replace(/crate::profiling::start\(&config\.data_dir\);/, "")
    : read(path)), assert.AssertionError);
  assert.throws(() => checkProfiledLaunches((path) => path === `${app}/hosted_desktop/mod.rs`
    ? read(path).replace("crate::instance::claim(", "crate::instance::peek(")
    : read(path)), assert.AssertionError);
  assert.throws(() => checkProfiledLaunches((path) => path === `${app}/boot/shutdown.rs`
    ? read(path).replace(/(\s*crate::profiling::stop\(\);)([\s\S]*?stop_extras\(\);)/, "$2$1")
    : read(path)), assert.AssertionError);
  assert.throws(() => checkProfiledLaunches((path) => path === "third_party/gpui/gpui_windows/src/events.rs"
    ? read(path).replace("gpui::main_loop::modal_loop_entered();", "gpui::main_loop::main_loop_waiting();")
    : read(path)), assert.AssertionError);
  assert.throws(() => checkProfiledLaunches((path) => path === "third_party/gpui/gpui_linux/src/linux/wayland/client.rs"
    ? read(path).replace("set_display_dispatch(Some(main_loop_turn_around(", "set_display_dispatch(Some(Box::new(")
    : read(path)), assert.AssertionError);
});

test("every uBlock Origin bridge answers once uBO filters, never only when its start sequence settles", () => {
  const knownSiblings = { "engine/ardiacore-linux/content-blocker/ardia-linux-bridge.js": "#12436" };
  const bridges = ["crates", "engine/ardiacore", "engine/ardiacore-desktop", "engine/ardiacore-linux"]
    .flatMap((dir) => files(dir, (path) => /\.(?:rs|js|mjs|cc|mm)$/.test(path)))
    .filter((path) => {
      const text = read(path);
      return text.includes("isReadyPromise") && text.includes("dashboard");
    });
  assert.ok(bridges.includes("crates/ardia-app/src/content_blocker/scripts.rs"), "the GPUI bridge is scanned");
  const waitsOnStartOnly = (text) => {
    const firstWait = text.indexOf("isReadyPromise");
    const filtering = /readyToFilter\)\s*return\b/.exec(text);
    return !filtering || filtering.index > firstWait;
  };
  const offenders = bridges.filter((path) => waitsOnStartOnly(read(path)));
  assert.deepEqual(offenders.filter((path) => !knownSiblings[path]), [], "a bridge must return on µBlock.readyToFilter before waiting on isReadyPromise, which can stall after uBO already filters");
  assert.deepEqual(Object.keys(knownSiblings).filter((path) => !offenders.includes(path)), [], "remove fixed bridges from knownSiblings");
  for (const path of ["crates/ardia-app/resources/ubo.sh", "packages/ardiacore/scripts/ubo.sh"]) {
    const ubo = read(path);
    assert.match(ubo, /"    µb\.readyToFilter = true;\\n"\n\s+"    ardiaFilteringReady\(\);\\n"\)/, `${path} resolves µb.ardiaFilteringReady the moment uBO starts filtering`);
    assert.match(ubo, /"        return µb\.isReadyPromise\.then\(\( \) => \{\\n",\n\s+"    case 'getLists':\\n"\n\s+"        return µb\.ardiaFilteringReady\.then\(\( \) => \{\\n"\)/, `${path} answers uBO's dashboard getLists once uBO filters, not when its whole start sequence settles`);
  }
});

test("a desktop engine serves page views exactly when its host answers the nativeView op, so page focus never waits on a view that cannot come", () => {
  const coordinator = withoutComments(read("crates/ardia-app/src/coordinator.rs"));
  const serves = coordinator.match(/pub fn engine_serves_page_views\(&self\) -> bool \{\s*matches!\(self\.backend,([^)]*)\)/);
  assert.ok(serves, "coordinator.rs names the engines that serve page views in engine_serves_page_views");
  const named = new Set(matches(serves[1], /EngineBackend::(\w+)/g));
  assert.ok(named.has("Mac"), "the Mac engine serves page views through its bridge");
  const hosts = { Linux: "engine/ardiacore-linux/src", Windows: "scripts/windows/engine/src" };
  for (const [backend, dir] of Object.entries(hosts)) {
    const registers = files(dir, (path) => /\.(cc|h|mm)$/.test(path))
      .some((path) => /\bhooks\.native_view\s*=/.test(withoutComments(read(path))));
    assert.equal(named.has(backend), registers,
      `${backend}: engine_serves_page_views says ${named.has(backend)} but its host ${registers ? "registers" : "never registers"} hooks.native_view`);
  }
  const view = withoutComments(read("crates/ardia-ui/src/window/browser_window.rs"));
  assert.match(view, /page_views_never_attach\(\)\s*\{[\s\S]*?focus_engine_page/,
    "refocus_page asks a viewless engine for page focus instead of waiting for a native view");
  const refocusers = files("crates/ardia-ui/src", (path) => path.endsWith(".rs") && !path.includes("/tests/"))
    .filter((path) => /\bfn refocus_page\s*\(/.test(withoutComments(read(path))));
  assert.ok(refocusers.includes("crates/ardia-ui/src/little_ardia/page_focus.rs"), "Little Ardia's refocus_page is scanned");
  for (const path of refocusers) {
    const bodies = withoutComments(read(path)).split(/\bfn (?=refocus_page\w*\s*\()/).slice(1)
      .map((rest) => rest.split(/\n    (?:pub(?:\([^)]*\))?\s+)?fn /)[0]).join("\n");
    assert.match(bodies, /page_views_never_attach\(\)/,
      `${path}: refocus_page must ask a viewless engine for page focus instead of waiting for a native view that never comes`);
  }
  for (const path of refocusers) {
    const owner = path.replace(/\/page_focus\.rs$/, "/mod.rs");
    assert.match(withoutComments(read(owner)), /self\.keyboard\.follow\(&self\.focus, &self\.host, window, cx\)/,
      `${owner}: a window that hands a viewless page the keyboard must claim it back when one of its own controls takes focus, or typing goes to the page (#12968)`);
  }
  assert.match(withoutComments(read("crates/ardia-ui/src/window/keyboard_claim.rs")), /fn focus_field\([\s\S]*?take_keyboard_from_page\([\s\S]*?focus_input\(/);
  for (const path of ["crates/ardia-ui/src/window/browser_window.rs", "crates/ardia-ui/src/little_ardia/find.rs"]) {
    const code = withoutComments(read(path));
    assert.match(code, /keyboard_claim::focus_field\(\s*&self\.find(?:_input|\.input)\b/,
      `${path}: Find pressed again over a page finds its field already focused, so it must take the keyboard itself`);
    assert.doesNotMatch(code, /focus_input\(&self\.find(?:_input|\.input)\b/);
  }
});

function checkWindowsA11yReleasedOnDestroy(source) {
  const windows = "third_party/gpui/gpui_windows/src";
  const destroy = functionBody(production(source(`${windows}/events.rs`)), "handle_destroy_msg") ?? "";
  assert.match(destroy, /^\{\s*release_a11y\(&self\.state\.a11y,\s*handle\);/,
    "WM_DESTROY must drop the AccessKit adapter before anything else, or UI Automation reaches accesskit_windows' ClientToScreen unwrap on a dead HWND and aborts the app (#12842)");
  const window = production(source(`${windows}/window.rs`));
  const release = functionBody(window, "release_a11y") ?? "";
  assert.match(release, /\.take\(\)/, "release_a11y must take the adapter out of the window state so its Context drops");
  const dropped = release.indexOf("drop(released);");
  const providersReleased = release.search(/UiaReturnRawElementProvider\(\s*hwnd,\s*WPARAM\(0\),\s*LPARAM\(0\),\s*None/);
  assert.ok(providersReleased >= 0, "release_a11y must tell UI Automation to release the window's providers");
  assert.ok(dropped >= 0 && dropped < providersReleased,
    "release_a11y must drop the adapter before UI Automation releases the providers, or a late UIA call still reaches the dead HWND (#12842)");
  const constructions = files(windows, (path) => path.endsWith(".rs"))
    .flatMap((path) => [...production(source(path)).matchAll(/accesskit_windows::Adapter::new\(/g)].map(() => path));
  assert.deepEqual(constructions, [`${windows}/window.rs`], "exactly one accesskit_windows adapter is built, in the window that WM_DESTROY releases");
  const fields = files(windows, (path) => path.endsWith(".rs"))
    .flatMap((path) => [...production(source(path)).matchAll(/:\s*(?:Option<\s*)?accesskit_windows::Adapter\b/g)].map(() => path));
  assert.deepEqual(fields, [`${windows}/window.rs`], "only A11yState holds an accesskit_windows adapter");
  assert.match(window, /struct A11yState\s*\{\s*pub\(crate\) adapter: accesskit_windows::Adapter,/, "A11yState owns the adapter");
  const init = functionBody(window, "a11y_init") ?? "";
  assert.match(init, /let adapter = accesskit_windows::Adapter::new\([\s\S]*\*self\.state\.a11y\.borrow_mut\(\) = Some\(A11yState \{\s*adapter,/,
    "a11y_init must move the adapter it builds into the a11y slot that release_a11y empties");
}

test("a Windows window releases its AccessKit adapter as WM_DESTROY begins", () => {
  checkWindowsA11yReleasedOnDestroy(read);
  const events = "third_party/gpui/gpui_windows/src/events.rs";
  assert.throws(() => checkWindowsA11yReleasedOnDestroy((path) => path === events
    ? read(path).replace("release_a11y(&self.state.a11y, handle);", "")
    : read(path)), assert.AssertionError);
  assert.throws(() => checkWindowsA11yReleasedOnDestroy((path) => path.endsWith("gpui_windows/src/window.rs")
    ? read(path).replace("None::<&windows::Win32::UI::Accessibility::IRawElementProviderSimple>", "&provider")
    : read(path)), assert.AssertionError);
  const inWindow = (edit) => (path) => path.endsWith("gpui_windows/src/window.rs") ? edit(read(path)) : read(path);
  assert.throws(() => checkWindowsA11yReleasedOnDestroy(inWindow((text) => text
    .replace("    drop(released);\n    unsafe {\n        windows::Win32::UI::Accessibility::UiaReturnRawElementProvider(", "    unsafe {\n        windows::Win32::UI::Accessibility::UiaReturnRawElementProvider(")
    .replace("            None::<&windows::Win32::UI::Accessibility::IRawElementProviderSimple>,\n        );\n    }\n    true", "            None::<&windows::Win32::UI::Accessibility::IRawElementProviderSimple>,\n        );\n    }\n    drop(released);\n    true"))), assert.AssertionError);
  assert.throws(() => checkWindowsA11yReleasedOnDestroy(inWindow((text) => text
    .replace("        let activation_handler = A11yActivationHandler {\n            callback: callbacks.activation,", "        let kept = accesskit_windows::Adapter::new(accesskit_windows::HWND(self.0.hwnd.0), is_focused, A11yActionHandler(Box::new(|_| {})));\n        std::mem::forget(kept);\n        let activation_handler = A11yActivationHandler {\n            callback: callbacks.activation,"))), assert.AssertionError);
  assert.throws(() => checkWindowsA11yReleasedOnDestroy(inWindow((text) => text
    .replace("pub(crate) struct A11yActivationHandler {", "pub(crate) struct KeptAdapter {\n    adapter: accesskit_windows::Adapter,\n}\n\npub(crate) struct A11yActivationHandler {"))), assert.AssertionError);
});

test("every DirectWrite glyph run is placed by its bidi level, so right-to-left text runs from its end (#12818)", () => {
  const renderers = execFileSync("git", ["ls-files", "*.rs"], { cwd: root, encoding: "utf8" })
    .split("\n")
    .filter((path) => path && /fn DrawGlyphRun\(/.test(read(path)));
  assert.ok(renderers.length, "a DirectWrite text renderer implements DrawGlyphRun");
  for (const path of renderers) {
    const draw = block(withoutComments(read(path)), /fn DrawGlyphRun\(([\s\S]*?)\n    fn Draw(?!GlyphRun)/, `${path} DrawGlyphRun`);
    assert.match(draw, /glyphrun\.bidiLevel % 2 == 1/, `${path}: an odd bidi level runs right to left`);
    assert.match(draw, /if pen\.right_to_left \{\s*glyphs\.reverse\(\);/, `${path}: right-to-left glyphs come out in visual order`);
  }
});

test("the Mac Peek's Genie plays the numbers spec/peek-motion.md gives it", () => {
  const genie = readFileSync(join(root, "crates/ardia-ui/src/content/peek_genie.rs"), "utf8");
  const motion = readFileSync(join(root, "crates/ardia-ui/src/content/peek_motion.rs"), "utf8");
  const spec = readFileSync(join(root, "spec/peek-motion.md"), "utf8");
  const constant = (source, name) => {
    const found = source.match(new RegExp(`pub const ${name}: [a-z0-9]+ = ([0-9.]+);`));
    assert.ok(found, `${name} is defined`);
    return Number(found[1]);
  };
  const percent = (value) => String(Math.round(value * 100));
  const says = [
    `${constant(genie, "GENIE_ROWS")} rows, ${constant(genie, "GENIE_COLUMNS")} columns`,
    `${constant(genie, "GENIE_RESPONSE")} s at the middle row (${constant(genie, "GENIE_CLOSE_RESPONSE")} s closing)`,
    `widened to ${percent(constant(genie, "GENIE_NECK_WIDTH"))} % of the card`,
    `${percent(constant(genie, "BOTTOM_LINK_STAGGER"))} % strength below it`,
    `a ${constant(motion, "SCRIM_RESPONSE")} s spring`,
    `${constant(motion, "SOURCE_WIDTH")} × ${constant(motion, "SOURCE_HEIGHT")} pt`,
  ];
  assert.deepEqual(says.filter((text) => !spec.includes(text)), []);
});

test("promised files and bare images reach both GPUI's hosted view and the page's web view, which receives each promise before it drops (#12928)", () => {
  const series = read("engine/patches/series").split("\n");
  assert.ok(series.includes("chromium chromium-promised-file-drops.patch mac"), "the promised-file drop patch is in the mac series");
  const added = read("engine/patches/chromium-promised-file-drops.patch")
    .split("\n")
    .filter((line) => /^[+ ]/.test(line) && !line.startsWith("+++"))
    .map((line) => line.slice(1))
    .join("\n");
  const engineTypes = added.split("NSArray<NSString*>* ArdiaPromisedFileAndImageDragTypes() {")[1]?.split("\n}\n")[0];
  assert.ok(engineTypes, "the web view names the promised file and image types it registers");
  assert.match(engineTypes, /NSFilePromiseReceiver\.readableDraggedTypes/);
  assert.match(engineTypes, /NSPasteboardTypePNG, NSPasteboardTypeTIFF/);
  assert.match(added, /registerForDraggedTypes:\[@\[[\s\S]*?\] arrayByAddingObjectsFromArray:ArdiaPromisedFileAndImageDragTypes\(\)\]\]/);
  const enter = added.split("[self ardiaPlacePromisedFilesInDropData:dropData")[1];
  assert.match(enter ?? "", /^\s*fromPasteboard:sender\.draggingPasteboard\];\n\s*_host->SetDropData\(dropData\);/, "placeholders are in the drop data before the page sees the drag");
  const receive = added.split("- (BOOL)ardiaReceivePromisedFiles:")[1]?.split("\n- (")[0] ?? "";
  assert.match(receive, /receivePromisedFilesAtDestination:/);
  assert.doesNotMatch(receive, /PerformDragOperation/, "the drop waits for every promised file");
  assert.match(receive, /receivePromisedFilesAtDestination:staging/, "every receiver of a drag writes into the one staging folder");
  const pin = added.split("bool ArdiaPinPromisedFile(NSURL* written, NSURL* delivered) {")[1]?.split("\n}\n")[0] ?? "";
  assert.match(pin, /O_RDONLY \| O_NOFOLLOW[\s\S]*fstat\(from, &status\) != 0 \|\| !S_ISREG\(status\.st_mode\)[\s\S]*O_CREAT \| O_EXCL \| O_NOFOLLOW[\s\S]*fcopyfile\(from, to/,
    "a promised file reaches the page only as a private copy of a regular file opened without following links");
  const answered = added.split("- (void)ardiaPromisedFile:(NSUInteger)index")[1]?.split("\n- (")[0] ?? "";
  assert.match(answered, /std::max<NSUInteger>\(1, drop\.receivers\[each\]\.fileNames\.count\)[\s\S]*return;[\s\S]*\[self ardiaFinishPromisedDrop:generation\]/,
    "a drop waits for every file each receiver promised");
  assert.match(added, /if \(dropData\.did_originate_from_renderer \|\| !dropData\.filenames\.empty\(\)\) \{\s*return;\s*\}/,
    "a promise or bare image wins over file contents, which Chromium strips from a drag no renderer started");
  assert.match(added, /bool ArdiaWriteDroppedImage\(NSData\* data, NSURL\* delivered\) \{[\s\S]*?O_CREAT \| O_EXCL \| O_NOFOLLOW/,
    "bare image data reaches the page only as its own private file");
  const finish = added.split("- (void)ardiaFinishPromisedDrop:(uint64_t)generation {")[1]?.split("\n- (")[0] ?? "";
  assert.match(finish, /if \(!complete \|\| !current\) \{\s*ArdiaRemoveDropFolders\(@\[ drop\.folder \]\);[\s\S]*_host->DraggingExited\(\);[\s\S]*return;\s*\}[\s\S]*@"staging"[\s\S]*_host->PerformDragOperation/,
    "a drop goes to the page only when every promise arrived, staging goes once it ends, and a failed or abandoned one is removed");
  assert.match(added, /\[self cancelDelayedSetWebContentsOccluded\];\n  \[self ardiaRemoveDropFolders\];\n\}/, "the view removes the folders it delivered when it goes away");
  assert.match(added, /preferredFilenameExtension/, "a fallback name takes its extension from the promised type");

  const gpui = withoutComments(read("third_party/gpui/gpui_macos/src/window/external_drop.rs"));
  const registered = gpui.split("pub(super) fn dragged_types()")[1]?.split("\n}\n")[0] ?? "";
  assert.match(registered, /NSPasteboardTypePNG,\s*NSPasteboardTypeTIFF,/);
  assert.match(registered, /types\.extend\(IMAGE_DRAG_TYPES\.iter\(\)/);
  assert.match(registered, /types\.extend\(promised_file_drag_types\(\)\)/);
  assert.match(gpui, /msg_send!\[class!\(NSFilePromiseReceiver\), readableDraggedTypes\]/);
  const gpuiImages = quoted(gpui.split("const IMAGE_DRAG_TYPES")[1]?.split("];")[0] ?? "");
  const engineImages = matches(engineTypes, /@"([^"]+)"/g);
  assert.deepEqual(gpuiImages, engineImages, "GPUI forwards every image type the web view takes");
});

test("every sync cycle drains what Cocoa hands back to the sync thread (#13720)", () => {
  const loop = functionBody(production(read("crates/ardia-sync/src/folder_news.rs")), "run_loop");
  assert.match(loop, /ardia_platform::scheduling::drained\(\|\| me\.cycle\(false, job\)\);/);
  assert.equal(matches(loop, /\b(cycle)\b/g).length, 1, "no cycle runs outside the pool, however it is called");
  const once = functionBody(production(read("crates/ardia-sync/src/lib.rs")), "run_cycle_now");
  assert.match(once, /ardia_platform::scheduling::drained\(\|\| self\.cycle\(retiring, force_passwords\)\);/);
  assert.equal(matches(once, /\b(cycle)\b/g).length, 1, "no cycle runs outside the pool, however it is called");
  assert.match(functionBody(production(read("crates/ardia-platform/src/scheduling.rs")), "drained"), /crate::native::drained\(work\)/);
  assert.match(functionBody(production(read("crates/ardia-platform/src/macos/mod.rs")), "drained"), /objc2::rc::autoreleasepool\(\|_\| work\(\)\)/);
});

test("typed text reaches a suggestion endpoint only as a SuggestRequest", () => {
  const callers = [...rust("crates")].filter((path) => /"ac_search_suggest"/.test(production(read(path))));
  assert.deepEqual(callers, [`${app}/ntp_extras.rs`], "one function talks to the engine's suggestion service");
  assert.match(production(read(callers[0])), /pub fn fetch_search_suggestions\(\s*&self,\s*profile: &ProfileId,\s*request: SuggestRequest,/);
  const type = production(read("crates/ardia-omnibox/src/suggest_request.rs"));
  assert.match(type, /pub struct SuggestRequest\(String\);/, "the address stays private to the module that checks it");
  assert.doesNotMatch(type, /pub(?:\([^)]*\))?\s+fn new\b|impl\s+(?:From|FromStr|TryFrom|Deserialize)/, "nothing outside the module builds one from an address");
  assert.doesNotMatch(type, /\bDeserialize\b/);
});

const windowListRead = /(?<!\b(?:self|bridge|closed|held|update|changes|windows)\s*)\.(?:window_order|focus_order)\b|(?<!\b(?:self|bridge|closed|held|changes|content|engine)\s*)\.windows\s*\.\s*(?:values|keys|iter|is_empty|len)\(|(?<!\bfn |\.)\b(?:focused_window|primary_browser_window)\(|\.main_window_for\(|(?<!\b(?:self|bridge)\s*)\.tabs\s*\.\s*(?:values|iter)\(/g;
const takesShownState = (fn) => /\bshown_state\(\)/.test(fn.body);
const productionFns = (source) => {
  const code = maskLiterals(production(source));
  return { code, fns: fnBodies(code).filter((fn) => !/#\[test\]\s*(?:pub\s+)?$/.test(code.slice(0, fn.at))) };
};

function windowListReaders(source) {
  const { code, fns } = productionFns(source);
  const readers = [...code.matchAll(windowListRead)].map((match) => innermostFn(fns, match.index)).filter((fn) => fn && !takesShownState(fn));
  return [...new Set(readers.map((fn) => fn.name))].sort();
}

function checkWindowReaders(paths, listed, source = read) {
  const reasons = Object.values(listed);
  const entries = (files) => Object.entries(files).flatMap(([path, names]) => names.map((name) => `${path}::${name}`));
  const allowed = reasons.flatMap(entries);
  const found = paths.flatMap((path) => windowListReaders(source(path)).map((name) => `${path}::${name}`));
  const given = new Set(entries(listed.givenShownState).map((entry) => entry.split("::")[1]));
  const calls = paths.flatMap((path) => {
    const { code, fns } = productionFns(source(path));
    return [...code.matchAll(/(?<!\bfn )\b(\w+)\(/g)].filter((call) => given.has(call[1]))
      .map((call) => ({ path, name: call[1], caller: innermostFn(fns, call.index) })).filter((call) => call.caller);
  });
  const handedRawState = calls.filter(({ caller }) => !takesShownState(caller) && !given.has(caller.name)).map(({ path, name, caller }) => `${path}::${caller.name} calls ${name}`);
  found.push(...new Set(calls.filter(({ caller }) => given.has(caller.name)).map(({ path, caller }) => `${path}::${caller.name}`).filter((entry) => !found.includes(entry))));
  return {
    unlisted: found.filter((entry) => !allowed.includes(entry)),
    gone: allowed.filter((entry, at) => !found.includes(entry) || allowed.indexOf(entry) !== at),
    handedRawState,
  };
}

test("app code that shows, loads or acts on windows asks which ones the person can see (#12877)", () => {
  const paths = crateRustPaths.filter((path) => path.startsWith(`${app}/`)
    && !/\/(?:tests|race_lab|fixtures|regressions)\/|[/_](?:tests?|cases|conformance|regressions)\.rs$/.test(path)
    && !/^\s*#!\[cfg\(test\)\]/.test(read(path)));
  const { unlisted, gone, handedRawState } = checkWindowReaders(paths, windowReaders);
  assert.deepEqual(unlisted, [], "a private launch keeps regular windows in the state but off screen: use AppCoordinator::shown_state(), or list the function in scripts/gpui-window-readers.json if it is right for a window nobody sees");
  assert.deepEqual(handedRawState, [], "these functions act on what the person sees, so hand them shown_state()");
  assert.deepEqual(gone, [], "delete these entries of scripts/gpui-window-readers.json: the function no longer reads the window list, or is listed twice");
});

test("the window reader check rejects raw reads and accepts the shown state", () => {
  const check = (code, listed = {}) => checkWindowReaders(["a.rs"], { givenShownState: {}, ...listed }, () => code);
  const raw = "fn load(&self) { for id in self.store().snapshot().window_order.iter() {} }";
  assert.deepEqual(check(raw).unlisted, ["a.rs::load"]);
  for (const read of ["state.focus_order.first()", "state\n.windows\n.values()", "focused_window(&state)", "state.main_window_for(None)", "state.tabs.values()"]) {
    assert.deepEqual(check(`fn act(state: &BrowserState) { ${read}; }`).unlisted, ["a.rs::act"], read);
  }
  assert.deepEqual(check(raw.replace("self.store().snapshot()", "self.shown_state()")).unlisted, []);
  assert.deepEqual(check("fn a() { bridge.windows.iter(); state.closed.windows.iter(); self.focused_window(); }\n#[cfg(test)]\nmod tests { fn b() { s.window_order.len(); } }").unlisted, []);
  assert.deepEqual(check(raw, { rightWhileHeld: { "a.rs": ["load"] } }), { unlisted: [], gone: [], handedRawState: [] });
  assert.deepEqual(check("fn load() {}", { rightWhileHeld: { "a.rs": ["load"] } }).gone, ["a.rs::load"]);
  const given = { givenShownState: { "a.rs": ["open"] } };
  const open = "fn open(state: &BrowserState) { state.window_order.len(); }\n";
  assert.deepEqual(check(`${open}fn go(&self) { open(&self.store().snapshot()); }`, given).handedRawState, ["a.rs::go calls open"]);
  assert.deepEqual(check(`${open}fn go(&self) { open(&self.shown_state()); }`, given).handedRawState, []);
});

test("nothing between the engine and the first window waits for the control pipe list or the crash guard to reach the disk (#13496)", () => {
  const pipes = production(read(`${app}/ipc_pipe.rs`));
  const publish = pipes.split("fn publish_slots(")[1]?.split("\n}\n")[0] ?? "";
  assert.match(publish, /File::create_new\([\s\S]*std::fs::rename\(/, "the list is staged under a new name and renamed in");
  assert.doesNotMatch(publish, /sync_(?:all|data)|write_atomic|durable/, "it is remade on every launch, so it is never flushed");
  assert.doesNotMatch(pipes, /write_atomic\(/, "the pipe server publishes only through publish_slots");

  const plugins = production(read(`${app}/plugins/v3/mod.rs`));
  const decide = plugins.split("pub fn launch_safe_mode(")[1]?.split("\n}\n")[0] ?? "";
  assert.match(decide, /safe_mode::decide_at_launch\(/);
  assert.doesNotMatch(decide, /save_launch|\.save\(|schedule_under/, "deciding on Safe Mode writes nothing");
  const start = plugins.split("pub fn start_in_background(")[1]?.split("\n}\n")[0] ?? "";
  assert.match(start, /thread_under\([\s\S]*if !begin_launch\(&manager, decision\) \{\s*return;\s*\}\s*manager\.start\(\)/, "the launch is saved on the start thread, before any plugin starts");
  const shutdown = production(read(`${app}/plugins/v3/manager_ops.rs`)).split("pub fn shutdown(")[1]?.split("\n    }\n")[0] ?? "";
  assert.match(shutdown, /self\.clear_launches_by\(deadline\)/, "quitting waits for that save only within its own budget");
  const visible = production(read(`${app}/coordinator/launch.rs`)).split("fn start_plugins_v3(")[1]?.split("\n    }\n")[0] ?? "";
  assert.match(visible, /manager\.hold_until_launch_is_saved\(\);[\s\S]*\.replace\(Arc::clone\(&manager\)\)/, "no plugin can start before the launch is saved, however early the app reaches the manager (#13770)");
  assert.match(start, /if spawned\.is_err\(\) \{\s*waiting\.release_launch\(\);/, "a start thread that never ran doesn't keep plugins waiting");
  assert.match(plugins.split("fn begin_launch(")[1]?.split("\n}\n")[0] ?? "", /if !manager\.save_launch\(&launch\) \{\s*return false;/);
});

test("the content blocker's state read asks uBlock for its version and never opens a file", () => {
  const blocker = "crates/ardia-app/src/content_blocker";
  for (const [path, name] of [["mod.rs", "read_content_blocker"], ["launch.rs", "read_content_blocker_at_launch"], ["launch.rs", "publish_launch_read_timed_out"]]) {
    assert.doesNotMatch(functionBody(read(`${blocker}/${path}`), name), /\bfs::|File::open|manifest\.json|bundled_version/, `${name} runs on the main thread`);
  }
  assert.match(read(`${blocker}/scripts.rs`), /pub const STATE: &str = [\s\S]*?chrome\.runtime\.getManifest\(\)[\s\S]*?version: versionName \|\| version/);
});

test("finding an X11 screen never waits for the X server", () => {
  const display = read("third_party/gpui/gpui_linux/src/linux/x11/display.rs");
  assert.doesNotMatch(functionBody(display, "new"), /\.reply(_unchecked)?\(|check_reply|get_reply/, "every draw in full screen and every new window looks a screen up");
  assert.match(functionBody(display, "refresh_interval"), /randr_get_screen_resources_current/);
});

test("X11 pointer icons are read from disk by a worker, never inside mouse handling or drawing", () => {
  const folder = "third_party/gpui/gpui_linux/src/linux/x11";
  const client = read(`${folder}/client.rs`);
  assert.doesNotMatch(client, /\bload_cursor\b|\bcursor::|^\s*cursor(,|::)/m, "client.rs runs on the main thread, so it never reads a pointer theme itself, under any name");
  assert.match(client, /pointer_icons::\{self, PointerIcons\}/, "the loaders are only reachable by their full name");
  for (const [loader, only] of [["icon_for", "get_cursor_icon"], ["open_theme", "pointer_icons_arrived"]]) {
    const uses = (text) => withoutComments(text).split(loader).length - 1;
    assert.equal(uses(client), 1, `client.rs reads the pointer theme on the main thread, so ${loader} may be used only in ${only}`);
    assert.equal(uses(functionBody(client, only)), 1, `${loader} belongs in ${only}, for a worker that failed`);
  }
  assert.match(functionBody(read(`${folder}/pointer_icons.rs`), "load"), /thread::Builder::new\(\)[\s\S]*read\(&display\)/);
  assert.match(functionBody(client, "get_cursor_icon"), /PointerIcons::Synchronous\(Some\(handle\)\)[\s\S]*icon_for/, "only a failed worker leaves the reading to the main thread");
  assert.match(functionBody(client, "restore_cursor_after_hide"), /PointerIcons::Loading\) \{\s*self\.cursor_styles\.insert\(hidden_window, style\);\s*self\.show_cursor\(hidden_window, x11rb::NONE\);/, "a pointer hidden while typing comes back even before the shapes are loaded");
  assert.match(client, /if \*current_style != style \{\s*state\.cursor_styles\.insert\(window\.x_window, style\);\s*if let Some\(cursor\) = state\.get_cursor_icon\(style\)/, "a blocked window remembers its arrow even before the shapes are loaded");
  assert.doesNotMatch(functionBody(client, "show_cursor"), /check_reply|\.reply\(|\.check\(/);
});
