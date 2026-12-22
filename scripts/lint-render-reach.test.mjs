import { after, test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const scratch = mkdtempSync(join(tmpdir(), "render-reach-"));
after(() => rmSync(scratch, { recursive: true, force: true }));

const searchPath = [astGrepFolder(), process.env.PATH].filter(Boolean).join(delimiter);
const app = `crates/${"ardia-app"}/src`;
const coordinator = (body) => `pub struct AppCoordinator { pub count: usize }\nimpl AppCoordinator {\n${body}\n}\n`;
const reads = `std::fs::read_to_string("a").ok();`;

function astGrepFolder() {
  if (spawnSync("ast-grep", ["--version"]).status === 0) return "";
  const version = /@ast-grep\/cli@([\d.]+)/.exec(readFileSync(join(root, ".github/workflows/gpui.yml"), "utf8"))[1];
  const prefix = join(scratch, "ast-grep");
  mkdirSync(prefix);
  const install = spawnSync("npm", ["install", "--no-save", "--no-package-lock", "--prefix", prefix, `@ast-grep/cli@${version}`], { encoding: "utf8" });
  assert.equal(install.status, 0, install.stderr);
  return join(prefix, "node_modules", ".bin");
}

let trees = 0;

function tree(files, accepted = "") {
  const folder = join(scratch, `tree-${(trees += 1)}`);
  mkdirSync(join(folder, "scripts"), { recursive: true });
  cpSync(join(root, "scripts/lint-render-reach.mjs"), join(folder, "scripts", "lint-render-reach.mjs"));
  cpSync(join(root, "tools/lint-rules"), join(folder, "tools", "lint-rules"), { recursive: true });
  writeFileSync(join(folder, "tools", "lint-rules", "reach-allow.txt"), accepted);
  for (const [path, text] of Object.entries({ [`${app}/lib.rs`]: "", ...files })) {
    mkdirSync(dirname(join(folder, path)), { recursive: true });
    writeFileSync(join(folder, path), text);
  }
  return folder;
}

function check(files, { accepted = "", args = [], path = searchPath } = {}) {
  const run = spawnSync(process.execPath, [join(tree(files, accepted), "scripts", "lint-render-reach.mjs"), "--json", ...args], { encoding: "utf8", env: { ...process.env, PATH: path } });
  const report = run.stdout.startsWith("{") ? JSON.parse(run.stdout) : { findings: [], stale: [] };
  return { ...report, status: run.status, stderr: run.stderr, functions: [...new Set(report.findings.map((finding) => finding.function))].sort() };
}

function finds(files, functions, options) {
  const result = check(files, options);
  assert.deepEqual(result.functions, functions, result.stderr);
  assert.equal(result.status, functions.length > 0 ? 1 : 0, result.stderr);
  return result;
}

test("blind spot: coordinator methods run on the main thread though they take no App, Window or Context", () => {
  finds({ [`${app}/history.rs`]: `use crate::coordinator::AppCoordinator;\nimpl AppCoordinator {\n    pub(crate) fn restore(&self) { ${reads} }\n}\n`, [`${app}/coordinator.rs`]: coordinator("") }, ["restore"]);
});

test("functions that draw or open a window are starting points by name alone", () => {
  finds({ [`${app}/window.rs`]: `fn render() { drawn() }\nfn render_root() { drawn_root() }\nfn open_settings_window() { opened() }\nfn reopen_window_later() { missed() }\nfn drawn() { ${reads} }\nfn drawn_root() { ${reads} }\nfn opened() { ${reads} }\nfn missed() { ${reads} }\n` }, ["drawn", "drawn_root", "opened"]);
  finds({ [`${app}/generic.rs`]: `fn on_click<V: 'static>(cx: &mut Context<V>) { ${reads} }\n` }, ["on_click"]);
});

test("blind spot: methods are followed on fields, parameters, variables, closure and match bindings, and returned values", () => {
  finds({
    [`${app}/manager.rs`]: `pub struct Manager;\npub struct Other;\nimpl Manager {\n    pub fn field(&self) { ${reads} }\n    pub fn parameter(&self) { ${reads} }\n    pub fn variable(&self) { ${reads} }\n    pub fn returned(&self) { ${reads} }\n    pub fn borrowed(&self) { ${reads} }\n    pub fn matched(&self) { ${reads} }\n    pub fn load(&self) { ${reads} }\n}\nimpl Other {\n    pub fn load(&self) {}\n    pub fn borrowed(&self) {}\n    pub fn matched(&self) {}\n}\n`,
    [`${app}/view.rs`]: `use crate::manager::Manager;\nstruct View { manager: Option<Arc<Manager>> }\nimpl View {\n    fn manager(&self) -> Option<Arc<Manager>> { self.manager.clone() }\n    fn on_click(&self, given: &Manager, cx: &mut App) {\n        self.manager.as_ref().unwrap().field();\n        given.parameter();\n        if let Some(held) = self.manager.clone() {\n            held.variable();\n        }\n        self.manager().map(Arc::clone)?.returned();\n        given.load();\n        let lent = self.manager().map(|lent| lent.borrowed());\n        match self.manager() {\n            Some(found) => found.matched(),\n            None => {}\n        }\n    }\n}\n`,
    [`${app}/plugins/mod.rs`]: "mod host;\npub use host::Host;\nfn on_click(cx: &mut App) { Host::prepare(); }\n",
    [`${app}/plugins/host.rs`]: `pub struct Host;\nimpl Host {\n    pub fn prepare() { ${reads} }\n}\n`,
  }, ["borrowed", "field", "load", "matched", "parameter", "prepare", "returned", "variable"]);
});

test("blind spot: calls into other crates are followed, through re-exports and platform modules too", () => {
  finds({
    [`crates/${"ardia-fs"}/src/lib.rs`]: `pub mod text;\n#[cfg_attr(target_os = "macos", path = "macos.rs")]\nmod platform;\npub use platform::sync;\npub mod backend;\npub use backend::*;\n`,
    [`crates/${"ardia-fs"}/src/backend/keys.rs`]: `pub fn secret() { ${reads} }\n`,
    [`crates/${"ardia-fs"}/src/backend.rs`]: "use crate::platform as host;\npub use host::*;\npub mod nested {\n    pub use super::host::folder::*;\n}\npub mod keys;\ninclude!(\"shared/extra.rs\");\npub fn uses_included() { beside() }\nuse crate::platform::folder::flush_private;\n",
    [`crates/${"ardia-fs"}/src/backend/child.rs`]: "use super::*;\npub fn borrows() { flush_private() }\n",
    [`crates/${"ardia-fs"}/src/shared/extra.rs`]: `pub fn included() { host::folder::flush_included() }\npub fn beside() { ${reads} }\n`,
    [`crates/${"ardia-fs"}/src/text.rs`]: `pub fn read_lossy() { ${reads} }\n`,
    [`crates/${"ardia-fs"}/src/platform.rs`]: "pub fn sync() {}\n",
    [`crates/${"ardia-fs"}/src/macos.rs`]: `#[path = "folder/macos.rs"]\npub mod folder;\npub fn sync() { ${reads} }\n`,
    [`crates/${"ardia-fs"}/src/folder/macos.rs`]: `pub fn flush() { ${reads} }\npub fn flush_again() { ${reads} }\npub fn flush_included() { ${reads} }\npub fn flush_nested() { ${reads} }\npub fn flush_private() { ${reads} }\n`,
    [`crates/${"ardia-fs"}/src/user.rs`]: "pub fn tidy() { crate::platform::folder::flush() }\n",
    [`crates/${"ardia-app"}/Cargo.toml`]: "[dependencies]\nardia-fs.workspace = true\n",
    [`crates/${"ardia-fs"}/src/engine.rs`]: `pub struct Engine;\nimpl Engine { pub fn stop(&self) { ${reads} } }\n`,
    [`crates/${"ardia-phone"}/src/lib.rs`]: "pub struct Engine;\nimpl Engine { pub fn stop(&self) {} }\n",
    [`${app}/view.rs`]: "use ardia_fs::text;\nfn on_click(cx: &mut App, engine: &crate::shared::Engine) {\n    text::read_lossy();\n    ardia_fs::sync();\n    ardia_fs::user::tidy();\n    ardia_fs::keys::secret();\n    ardia_fs::backend::folder::flush_again();\n    ardia_fs::included();\n    ardia_fs::uses_included();\n    ardia_fs::backend::child::borrows();\n    ardia_fs::backend::nested::flush_nested();\n    engine.stop();\n}\n",
  }, ["beside", "flush", "flush_again", "flush_included", "flush_nested", "flush_private", "read_lossy", "secret", "stop", "sync"]);
});

test("blind spot: a call more than four deep is reported with every step", () => {
  const steps = Array.from({ length: 9 }, (_, index) => `fn step${index}() { ${index === 8 ? reads : `step${index + 1}()`} }`).join("\n");
  const { findings } = finds({ [`${app}/deep.rs`]: `fn on_click(cx: &mut App) { step0() }\n${steps}\n` }, ["step8"]);
  assert.deepEqual(findings[0].chain.map((step) => step.split(" ")[0]), ["on_click", ...Array.from({ length: 9 }, (_, index) => `step${index}`)]);
  finds({ [`${app}/deep.rs`]: `fn on_click(cx: &mut App) { step0() }\n${steps}\n` }, [], { args: ["--depth", "4"] });
});

test("blind spot: every shape of blocking call is reported", () => {
  const shapes = {
    exists: "path.exists();",
    is_file: "path.is_file();",
    is_dir: "path.is_dir();",
    metadata: "file.metadata();",
    symlink: "path.symlink_metadata();",
    folder: "path.read_dir();",
    canonical: "path.canonicalize();",
    link: "path.read_link();",
    write: "file.write_all(bytes);",
    read_end: "file.read_to_end(&mut bytes);",
    read_some: "file.read_exact(&mut bytes);",
    wait: "child.wait();",
    join: "thread.join();",
    output: "let mut command = Command::new(\"ls\"); command.output();",
    status: "command.status();",
    options: "let mut options = std::fs::OpenOptions::new(); options.open(path);",
    full_path: "std::fs::File::open(path);",
    database: "Connection::open(path);",
    scope: "std::thread::scope(|s| {});",
  };
  const source = Object.entries(shapes).map(([name, body]) => `fn shape_${name}(cx: &mut App) { ${body} }`).join("\n");
  finds({ [`${app}/shapes.rs`]: source }, Object.keys(shapes).map((name) => `shape_${name}`).sort());
});

test("guard: calls that only look blocking are left alone", () => {
  finds({
    [`${app}/quiet.rs`]: `fn quiet(cx: &mut App, response: &Response, phase: &Phase) {
    response.status();
    phase.status();
    folder.join("name");
    receiver.recv().await;
    child.wait().await;
}
fn checked(cx: &mut App) {
    let meta = std::fs::metadata("a").ok();
    meta.is_file();
    let found = std::fs::symlink_metadata("a").ok();
    found.is_dir();
    entry.file_type().is_symlink();
}
fn named(cx: &mut App) { Path::new("metadata.json").is_file(); }
fn builds(cx: &mut App) {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
}
`,
  }, ["checked", "named"]);
  const { findings } = check({ [`${app}/quiet.rs`]: `fn checked(cx: &mut App) {\n    let found = std::fs::metadata("a").ok();\n    found.is_file();\n    std::fs::OpenOptions::new().read(true).open("a");\n    let mut options = std::fs::OpenOptions::new();\n    options.open("b");\n    options.open("c");\n    private_file().open("d");\n}\nfn private_file() -> std::fs::OpenOptions { todo() }\n` });
  assert.deepEqual(findings.map((finding) => finding.name), ["metadata", "open", "open", "open", "open"]);
});

test("guard: work handed to another thread is not main-thread work", () => {
  finds({
    [`${app}/worker.rs`]: coordinator(`    fn only_on_a_worker(&self) { ${reads} }
    fn starts(&self) {
        std::thread::spawn(move || self.only_on_a_worker());
        std::thread::Builder::new().name("a".into()).spawn({
            let copy = 1;
            move || slow()
        });
        crate::counted::thread_under("a", token, move || slow());
        self.lane.push(Box::new(move || slow()));
        let job = move || slow();
        crate::counted::utility_under("a", token, job);
        cx.background_spawn(async move { slow() });
    }`) + `fn slow() { ${reads} }\n`,
  }, []);
  finds({ [`${app}/worker.rs`]: `fn on_click(cx: &mut App) {\n    let executor = cx.foreground_executor().clone();\n    executor.spawn(async move { ${reads} });\n}\nfn runs_first(cx: &mut App) {\n    let job = || { ${reads} };\n    job();\n    std::thread::spawn(job);\n}\nfn previews(cx: &mut App, engine: &SyncEngine) {\n    engine.queue_setting_edit(move |shown| { ${reads} }, move |engine, ack| true, None);\n}\n` }, ["on_click", "previews", "runs_first"]);
  finds({
    [`${app}/worker.rs`]: coordinator(`    fn on_both(&self) { ${reads} }\n    fn starts(&self) {\n        std::thread::spawn(move || self.on_both());\n        self.on_both();\n    }`),
  }, ["on_both"]);
});

test("guard: a name shared with another type, crate, module or variable is not followed", () => {
  finds({
    [`crates/${"ardia-sync"}/src/lib.rs`]: `pub struct Session;\nimpl Session { pub fn send(&self) { ${reads} } }\npub struct Tidy;\nimpl Default for Tidy { fn default() -> Self { ${reads} Tidy } }\n`,
    [`${app}/fs.rs`]: `pub fn write() { ${reads} }\n`,
    [`${app}/names.rs`]: `use std::fs;
struct Session;
impl Session { fn send(&self) {} }
fn helper() { ${reads} }
fn on_click(cx: &mut App, session: &Session, helper: impl Fn(), peer: &UnixStream) {
    session.send();
    peer.send();
    let options = Options { ..Default::default() };
    helper();
    elsewhere();
}
fn accepted_write(cx: &mut App) { fs::write("a", "b"); }
`,
    [`${app}/elsewhere.rs`]: `pub fn elsewhere() { ${reads} }\n`,
  }, ["accepted_write"]);
});

test("guard: test code and links between two operating systems are not followed", () => {
  finds({
    [`${app}/view.rs`]: `#[cfg(test)]\nmod fake;\nuse crate::plan::settle;\nfn on_click(cx: &mut App) { crate::view::fake::load(); settle(); }\n#[cfg(test)]\nmod tests {\n    use super::fake::settle;\n    fn in_a_test(cx: &mut App) { ${reads} }\n}\n#[cfg(any(test, feature = "test-hooks"))]\nfn hook(cx: &mut App) { ${reads} }\n`,
    [`${app}/view/fake.rs`]: `pub fn load() { ${reads} }\npub fn settle() { ${reads} }\n`,
    [`${app}/plan.rs`]: `pub fn settle() {}\nmod inner {\n    pub fn settle() { ${reads} }\n}\npub fn both() { crate::keys::linux::watch() }\n`,
    [`${app}/keys/macos.rs`]: "fn on_key(cx: &mut App) { crate::keys::linux::watch(); crate::plan::both(); }\n",
    [`${app}/keys/linux.rs`]: `pub fn watch() { ${reads} }\n`,
  }, []);
});

const listed = { [`${app}/listed.rs`]: `fn on_click(cx: &mut App) {\n    std::fs::metadata("a").ok();\n    std::fs::read("a").ok();\n    std::fs::read("b").ok();\n}\n` };
const entry = (calls) => `${app}/listed.rs::on_click ${calls} a test entry\n`;

test("an accepted function passes only while its blocking calls are exactly the listed ones", () => {
  finds(listed, [], { accepted: entry("metadata+read*2") });
  const more = check(listed, { accepted: entry("metadata+read") });
  assert.deepEqual([more.status, more.functions, more.stale], [1, ["on_click"], []]);
  assert.match(more.findings[0].entry, /::on_click metadata\+read\*2$/);
  const fewer = check(listed, { accepted: entry("metadata+read*3") });
  assert.deepEqual([fewer.status, fewer.findings.length, fewer.stale.length], [1, 0, 1]);
  const swapped = check(listed, { accepted: entry("metadata+write+read") });
  assert.deepEqual([swapped.status, swapped.functions, swapped.stale.length], [1, ["on_click"], 1]);
});

test("an entry that matches nothing or gives no reason fails", () => {
  const stale = check(listed, { accepted: `${entry("metadata+read*2")}${app}/gone.rs::old_name read it was fixed\n` });
  assert.deepEqual([stale.status, stale.findings.length, stale.stale.length], [1, 0, 1]);
  assert.match(stale.stale[0], /gone\.rs::old_name matches nothing/);
  assert.equal(check(listed, { accepted: `${app}/listed.rs::on_click metadata+read*2\n` }).status, 2);
});

test("--from shows what one function reaches, accepted or not", () => {
  finds({ ...listed, [`${app}/other.rs`]: `fn quiet() { loud() }\nfn loud() { ${reads} }\n` }, ["loud"], { accepted: entry("metadata+read*2"), args: ["--from", "quiet"] });
});

test("a scan that stops early fails instead of passing", () => {
  const folder = mkdtempSync(join(scratch, "broken-"));
  writeFileSync(join(folder, "ast-grep"), `#!/bin/sh\necho '{"range":{"byteOffset":{"start":0,"end":1},"start":{"line":0}},"file":"${app}/lib.rs","ruleId":"reach-item"}'\nexit 1\n`);
  chmodSync(join(folder, "ast-grep"), 0o755);
  assert.equal(check({}, { path: `${folder}${delimiter}${process.env.PATH}` }).status, 2);
});
