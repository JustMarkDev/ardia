import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { check } from "./design-tokens-check.mjs";
import { generate, outputs, render, root, source } from "./generate-design-tokens.mjs";

const read = path => readFileSync(join(root, path), "utf8");
const tokens = JSON.parse(read(source));

test("the four committed token files match the canonical source byte for byte", () => {
  check();
  assert.deepEqual(Object.keys(outputs()).map(path => path.split(".").pop()), ["rs", "swift", "kt", "css"]);
});

test("each renderer preserves units, names, and the two color modes", () => {
  const changed = structuredClone(tokens);
  changed.spacing.page = 17;
  changed.colors.formAccent = { dark: "#00ABCD", light: "#FEE101" };
  const [rust, swift, kotlin, css] = Object.values(render(changed));
  assert.match(rust, /XL: f32 = 17\.0;/);
  assert.match(rust, /FORM_ACCENT_LIGHT: RgbaColor = RgbaColor::hex\(0xFEE101\);\npub const FORM_ACCENT_DARK: RgbaColor = RgbaColor::hex\(0x00ABCD\);/);
  assert.match(swift, /page: CGFloat = 17\n/);
  assert.ok(swift.includes("formAccent = SchemeColor(light: RGBA(hex: 0xFEE101), dark: RGBA(hex: 0x00ABCD))"));
  assert.match(kotlin, /page = 17\.dp\n/);
  assert.ok(kotlin.includes("formAccent = adaptive(ardiaColor(0xFEE101), ardiaColor(0x00ABCD))"));
  assert.ok(css.includes("--ardia-space-page: 17px;"));
  assert.ok(css.includes("--ardia-form-accent-light: #FEE101;\n  --ardia-form-accent-dark: #00ABCD;"));
  changed.spacing = Object.fromEntries(Object.entries(changed.spacing).reverse());
  assert.deepEqual(Object.values(render(changed)), [rust, swift, kotlin, css]);
});

test("missing, ambiguous and unsafe values are rejected before generation", () => {
  for (const change of [
    t => { delete t.colors.destructive.dark; },
    t => { t.colors.formAccent.light = "#FFF;"; },
    t => { t.colors.formAccent.dark = ["#ABABAB"]; },
    t => { t.spacing.page = 12; },
    t => { t.spacing.tight = 10; },
    t => { t.spacing.none = -1; },
    t => { t.spacing.large = 21.5; },
    t => { t.spacing.large = "24"; },
    t => { t.spacing.large = Infinity; },
    t => { t.spacing.extra = 40; },
    t => { t.unknown = {}; },
  ]) {
    const changed = structuredClone(tokens);
    change(changed);
    assert.throws(() => render(changed), /Invalid|must contain/);
  }
});

test("removing or changing any generated platform fails without rewriting the checkout", t => {
  const directory = mkdtempSync(join(tmpdir(), "ardia-tokens-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const write = (path, contents) => {
    const file = join(directory, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, contents);
  };
  write(source, read(source));
  const files = outputs(directory);
  generate(directory);
  check(directory);
  const first = join(directory, Object.keys(files)[0]);
  utimesSync(first, 1, 1);
  generate(directory);
  assert.equal(statSync(first).mtimeMs, 1000);
  for (const [path, text] of Object.entries(files)) {
    for (const stale of [text.trimEnd(), undefined]) {
      if (stale === undefined) rmSync(join(directory, path));
      else write(path, stale);
      assert.throws(() => check(directory), error => error.message.endsWith(path));
    }
    generate(directory);
  }
  check(directory);
});

test("platform defaults consume the generated tokens", () => {
  const rust = read("crates/ardia-theme/src/tokens.rs");
  for (const mode of ["LIGHT", "DARK"]) {
    const palette = rust.split(`pub const ${mode}: ColorRoles = ColorRoles {`)[1].split("};")[0];
    assert.ok(palette.includes(`form_accent: shared::FORM_ACCENT_${mode},`));
    assert.ok(palette.includes(`destructive: shared::DESTRUCTIVE_${mode},`));
  }
  assert.ok(read("crates/ardia-theme/src/tokens/space.rs").includes("pub use super::shared::space::*;"));
  const swift = read("apps/iphone/ArdiaUI/Sources/ArdiaDesign/Color/ColorRoles.swift");
  assert.ok(swift.includes("let formAccent = SharedColors.formAccent"));
  assert.ok(swift.includes("let notSecure = SharedColors.destructive"));
  const kotlin = read("packages/phone/android/ardia-design/src/main/java/com/ardia/design/Tokens.kt");
  assert.ok(kotlin.includes("val formAccent = SharedColors.formAccent"));
  assert.ok(kotlin.includes("val red = SharedColors.destructive"));
  const css = read("apps/site/src/styles/global.css");
  assert.ok(css.includes('@import "./design-tokens.css";'));
  assert.ok(css.includes("var(--ardia-space-page)"));
});

test("symlinked commands generate and detect drift in the repository containing the scripts", t => {
  const directory = mkdtempSync(join(tmpdir(), "ardia-token-cli-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  mkdirSync(join(directory, "scripts"));
  mkdirSync(dirname(join(directory, source)), { recursive: true });
  writeFileSync(join(directory, source), read(source));
  for (const name of ["design-tokens-check.mjs", "generate-design-tokens.mjs"]) {
    const script = join(directory, "scripts", name);
    writeFileSync(script, read("scripts/" + name));
    symlinkSync(script, join(directory, name));
  }
  const run = name => spawnSync(process.execPath, [join(directory, name)], { encoding: "utf8" });
  const missing = run("design-tokens-check.mjs");
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /design-tokens.css/);
  assert.equal(run("generate-design-tokens.mjs").status, 0);
  check(directory);
  assert.equal(run("design-tokens-check.mjs").status, 0);
});
