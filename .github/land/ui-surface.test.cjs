const test = require("node:test");
const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const uiSurface = require("./ui-surface.cjs");

const CLI = path.join(__dirname, "ui-surface.cjs");

test("isDesktopUiSurfaceFile matches non-test desktop UI and theme Rust files only", () => {
  const included = [
    "crates/ardia-ui/src/omnibox/view.rs",
    "crates/ardia-ui/src/settings/rows.rs",
    "crates/ardia-theme/src/profile_theme.rs",
    "crates/ardia-theme/src/tokens.rs",
  ];
  for (const file of included) assert.equal(uiSurface.isDesktopUiSurfaceFile(file), true, file);

  const excluded = [
    "crates/ardia-ui/src/tests/command_bar_theme.rs",
    "crates/ardia-ui/src/test/foo.rs",
    "crates/ardia-ui/src/onboarding/tests.rs",
    "crates/ardia-ui/src/sidebar/row_test.rs",
    "crates/ardia-theme/src/command_bar_theme_tests.rs",
    "crates/ardia-ui/src/i18n/mod.rs",
    "crates/ardia-ui/src/i18n/zh_hans.json",
    "crates/ardia-ui/src/settings/whats_sent.json",
    "crates/ardia-state/src/tabs.rs",
    "apps/site/src/components/Hero.astro",
    null,
    "",
  ];
  for (const file of excluded) assert.equal(uiSurface.isDesktopUiSurfaceFile(file), false, String(file));
});

test("PR #9499 fixture: adding suggestion-selection vertical pill triggers new_element and new_chrome_shape", () => {
  const omniboxPatch = [
    "@@ -582,7 +580,23 @@ fn suggestion_row(",
    "         .flex()",
    "         .items_center()",
    "-        .when(selected, |this| this.bg(selected_fill(c)))",
    "+        .when(selected, |this| {",
    "+            let fill = theme.command_bar_selected();",
    "+            this.bg(hsla(fill)).child(",
    "+                div()",
    "+                    .debug_selector(|| \"suggestion-selection\".into())",
    "+                    .w(px(3.0))",
    "+                    .h(px(18.0))",
    "+                    .rounded_full()",
    "+                    .bg(hsla(ink)),",
    "+            )",
    "+        })",
  ].join("\n");
  const themePatch = [
    "@@ -42,4 +42,4 @@ fn derive_selection(",
    "-    let lightness = base.l.max(0.12);",
    "+    let lightness = base.l.max(0.18);",
  ].join("\n");
  const testPatch = [
    "@@ -1,3 +1,5 @@",
    "+    let _ = div().rounded_full();",
  ].join("\n");
  const result = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/omnibox/view.rs", patch: omniboxPatch, changes: 15, additions: 14, deletions: 1 },
    { filename: "crates/ardia-theme/src/profile_theme.rs", patch: themePatch, changes: 2, additions: 1, deletions: 1 },
    { filename: "crates/ardia-ui/src/tests/command_bar_theme.rs", patch: testPatch, changes: 1, additions: 1, deletions: 0 },
  ]);
  assert.equal(result.state, "needs_approval");
  assert.deepEqual(result.files, ["crates/ardia-ui/src/omnibox/view.rs"]);
  assert.deepEqual(result.signals, ["new_element", "new_chrome_shape"]);
});

test("PR #9913 fixture: adding a new Settings toggle triggers new_settings_control and settings_row_changed", () => {
  const patch = [
    "@@ -1198,6 +1184,10 @@ pub const ROWS: &[Row] = &[",
    "     row(\"shortcuts.mouseGestures\", Shortcuts, \"Clicks\", \"Mouse gestures\", Toggle(\"mouseGestures\"))",
    "+    row(\"shortcuts.middleClickAutoscroll\", Shortcuts, \"Clicks\", \"Middle-click autoscroll\", Toggle(\"middleClickAutoscroll\"))",
    "+        .explains(\"Press the middle button on a page, then move the pointer to scroll.\")",
    "+        .keys(\"autoscroll middle click\")",
  ].join("\n");
  const result = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/settings/rows.rs", patch, changes: 3, additions: 3, deletions: 0 },
  ]);
  assert.equal(result.state, "needs_approval");
  assert.deepEqual(result.files, ["crates/ardia-ui/src/settings/rows.rs"]);
  assert.deepEqual(result.signals, ["new_settings_control", "settings_row_changed"]);
});

test("PR #9819 fixture: moving Settings rows between panes triggers settings_row_changed even with net zero rows", () => {
  const patch = [
    "@@ -900,3 +900,6 @@ pub const ROWS: &[Row] = &[",
    "+    row(\"tabs.ctrlTab\", Tabs, \"Switching tabs\", \"Ctrl+Tab goes to\", CardChoice(\"tabSwitcherOrder\", SWITCHER_ORDERS))",
    "+    row(\"tabs.afterClosingTab\", Tabs, \"Switching tabs\", \"After closing a tab\", Control::Custom(C::AfterClosing))",
    "@@ -1054,6 +1057,3 @@ pub const ROWS: &[Row] = &[",
    "-    row(\"appearance.ctrlTab\", Appearance, \"Switching tabs\", \"Ctrl+Tab goes to\", CardChoice(\"tabSwitcherOrder\", SWITCHER_ORDERS))",
    "-    row(\"appearance.afterClosingTab\", Appearance, \"Switching tabs\", \"After closing a tab\", Control::Custom(C::AfterClosing))",
  ].join("\n");
  const result = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/settings/rows.rs", patch, changes: 4, additions: 2, deletions: 2 },
  ]);
  assert.equal(result.state, "needs_approval");
  assert.deepEqual(result.files, ["crates/ardia-ui/src/settings/rows.rs"]);
  assert.deepEqual(result.signals, ["settings_row_changed"]);
});

test("adding an icon, shadow, border or explicit Control variant triggers its signal", () => {
  const icon = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/toolbar/view.rs", patch: "@@ -1,1 +1,2 @@\n+    icon(Icon::Sparkles)" },
  ]);
  assert.equal(icon.state, "needs_approval");
  assert.deepEqual(icon.signals, ["new_icon"]);

  const shadow = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/primitives/glass.rs", patch: "@@ -1,1 +1,2 @@\n+    el.shadow_outside_only().border_1()" },
  ]);
  assert.equal(shadow.state, "needs_approval");
  assert.deepEqual(shadow.signals, ["new_chrome_shape"]);

  const control = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/settings/view.rs", patch: "@@ -1,1 +1,2 @@\n+    let c = Control::Segmented(\"mode\", OPTIONS);" },
  ]);
  assert.equal(control.state, "needs_approval");
  assert.deepEqual(control.signals, ["new_settings_control"]);
});

test("pure removals and reverts pass cleanly", () => {
  const revertPill = [
    "@@ -580,15 +580,3 @@ fn suggestion_row(",
    "-                div()",
    "-                    .debug_selector(|| \"suggestion-selection\".into())",
    "-                    .rounded_full()",
    "-                    .bg(hsla(ink)),",
    "+                this.bg(selected_fill(c))",
  ].join("\n");
  assert.equal(uiSurface.analyzeFiles([{ filename: "crates/ardia-ui/src/omnibox/view.rs", patch: revertPill }]).state, "clean");

  const revertRow = [
    "@@ -1184,4 +1184,1 @@ pub const ROWS: &[Row] = &[",
    "-    row(\"shortcuts.middleClickAutoscroll\", Shortcuts, \"Clicks\", \"Middle-click autoscroll\", Toggle(\"middleClickAutoscroll\"))",
  ].join("\n");
  assert.equal(uiSurface.analyzeFiles([{ filename: "crates/ardia-ui/src/settings/rows.rs", patch: revertRow }]).state, "clean");
});

test("moving helper div and chrome shape across two UI files is net zero and passes cleanly", () => {
  const fromPatch = [
    "@@ -10,5 +10,1 @@",
    "-    div().rounded_full().child(svg())",
  ].join("\n");
  const toPatch = [
    "@@ -1,1 +1,5 @@",
    "+    div()",
    "+        .rounded_full()",
    "+        .child(svg())",
  ].join("\n");
  const result = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/sidebar/row.rs", patch: fromPatch },
    { filename: "crates/ardia-ui/src/sidebar/badge.rs", patch: toPatch },
  ]);
  assert.equal(result.state, "clean");
});

test("pure color, math, layout and copy bug fixes pass cleanly", () => {
  const colorAndMath = [
    "@@ -40,6 +40,6 @@",
    "-    .border_color(hsla(theme.border()))",
    "-    .px(px(8.0))",
    "+    .border_color(hsla(theme.border_strong()))",
    "+    .px(px(10.0))",
  ].join("\n");
  const copyFix = [
    "@@ -1198,2 +1198,2 @@",
    "-    row(\"tabs.foo\", Tabs, \"General\", \"Old label\", Toggle(\"foo\"))",
    "+    row(\"tabs.foo\", Tabs, \"General\", \"New label\", Toggle(\"foo\"))",
  ].join("\n");
  const wrapFix = [
    "@@ -10,1 +10,2 @@",
    "-    div().child(div())",
    "+    div()",
    "+        .child(div())",
  ].join("\n");
  const result = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/omnibox/view.rs", patch: colorAndMath },
    { filename: "crates/ardia-ui/src/settings/rows.rs", patch: copyFix },
    { filename: "crates/ardia-ui/src/sidebar/row.rs", patch: wrapFix },
  ]);
  assert.equal(result.state, "clean");
});

test("test-only and non-desktop changes are unneeded", () => {
  const result = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/tests/a11y.rs", patch: "@@ -1,1 +1,2 @@\n+    div().rounded_full()" },
    { filename: "crates/ardia-theme/src/tokens_tests.rs", patch: "@@ -1,1 +1,2 @@\n+    Icon::Gear" },
    { filename: "crates/ardia-ui/src/i18n/mod.rs", patch: "@@ -1,1 +1,2 @@\n+    div()" },
    { filename: "crates/ardia-state/src/tabs.rs", patch: "@@ -1,1 +1,2 @@\n+    div()" },
  ]);
  assert.equal(result.state, "unneeded");
});

test("truncated or missing patches on modified qualifying UI files fail closed as unknown", () => {
  const truncated = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/omnibox/view.rs", status: "modified", changes: 500, additions: 400, deletions: 100 },
  ]);
  assert.equal(truncated.state, "unknown");
  assert.match(truncated.detail, /GitHub omitted the patch for crates\/ardia-ui\/src\/omnibox\/view\.rs/);

  const noAdditions = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/omnibox/old.rs", status: "removed", changes: 200, additions: 0, deletions: 200 },
  ]);
  assert.equal(noAdditions.state, "clean");

  const pureRename = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/omnibox/renamed.rs", status: "renamed", changes: 0, additions: 0, deletions: 0 },
  ]);
  assert.equal(pureRename.state, "clean");
});

test("adding an img(source), .rounded(...) or .border(...) triggers its signal while moves, radius edits and border_color stay clean", () => {
  const addedImg = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/content/toolbar.rs", patch: "@@ -1225,1 +1225,2 @@\n+        .child(img(image_source))" },
  ]);
  assert.equal(addedImg.state, "needs_approval");
  assert.deepEqual(addedImg.signals, ["new_element"]);

  const movedImg = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/content/toolbar.rs", patch: "@@ -1225,1 +1225,0 @@\n-        .child(img(image_source))" },
    { filename: "crates/ardia-ui/src/content/header.rs", patch: "@@ -10,0 +10,1 @@\n+        .child(gpui::img(image_source))" },
  ]);
  assert.equal(movedImg.state, "clean");

  const addedRounded = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/alert.rs", patch: "@@ -220,1 +220,2 @@\n+        .rounded(px(8.))" },
  ]);
  assert.equal(addedRounded.state, "needs_approval");
  assert.deepEqual(addedRounded.signals, ["new_chrome_shape"]);

  const addedBorder = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/alert.rs", patch: "@@ -220,1 +220,2 @@\n+        .border(px(1.))" },
  ]);
  assert.equal(addedBorder.state, "needs_approval");
  assert.deepEqual(addedBorder.signals, ["new_chrome_shape"]);

  const adjusted = uiSurface.analyzeFiles([
    {
      filename: "crates/ardia-ui/src/alert.rs",
      patch: [
        "@@ -220,2 +220,3 @@",
        "-        .rounded(px(6.))",
        "-        .border(px(1.))",
        "+        .rounded(px(8.))",
        "+        .border(px(2.))",
        "+        .border_color(hsla(theme.border()))",
      ].join("\n"),
    },
  ]);
  assert.equal(adjusted.state, "clean");
});

test("Settings row keys canonicalize whitespace and catch multi-line pane-only moves without flagging copy edits", () => {
  const wrapped = uiSurface.analyzeFiles([
    {
      filename: "crates/ardia-ui/src/settings/rows.rs",
      patch: [
        "@@ -900,1 +900,3 @@ pub const ROWS: &[Row] = &[",
        "-    row(\"tabs.foo\", Tabs, \"General\", \"Label\", Toggle(\"foo\"))",
        "+    row( \"tabs.foo\",",
        "+        Tabs,",
        "+        \"General\", \"Label\", Toggle(\"foo\"))",
      ].join("\n"),
    },
  ]);
  assert.equal(wrapped.state, "clean");
  assert.deepEqual([...uiSurface.settingsRowKeys("row( \"tabs.foo\", Tabs,")], ["tabs.foo:Tabs"]);

  const multilinePaneMove = uiSurface.analyzeFiles([
    {
      filename: "crates/ardia-ui/src/settings/rows.rs",
      patch: [
        "@@ -716,6 +716,6 @@ pub const ROWS: &[Row] = &[",
        "     row(",
        "         \"general.defaultBrowser\",",
        "-        General,",
        "+        Appearance,",
        "         \"Default browser\",",
        "         \"Default browser\",",
        "         Button(\"Set Ardia as Default\", Act::Command(\"settings:makeDefaultBrowser\")),",
      ].join("\n"),
    },
  ]);
  assert.equal(multilinePaneMove.state, "needs_approval");
  assert.deepEqual(multilinePaneMove.signals, ["settings_row_changed"]);
  assert.deepEqual(multilinePaneMove.files, ["crates/ardia-ui/src/settings/rows.rs"]);

  const multilineCopyEdit = uiSurface.analyzeFiles([
    {
      filename: "crates/ardia-ui/src/settings/rows.rs",
      patch: [
        "@@ -716,7 +716,7 @@ pub const ROWS: &[Row] = &[",
        "     row(",
        "         \"general.defaultBrowser\",",
        "         General,",
        "         \"Default browser\",",
        "-        \"Old description\",",
        "+        \"New description\",",
        "         Button(\"Set Ardia as Default\", Act::Command(\"settings:makeDefaultBrowser\")),",
      ].join("\n"),
    },
  ]);
  assert.equal(multilineCopyEdit.state, "clean");
});

test("inline #[cfg(test)] modules are excluded without hiding production additions in the same file", () => {
  const inlineTestPatch = [
    "@@ -78,6 +78,12 @@ fn prod() {",
    " }",
    " ",
    " #[cfg(test)]",
    " mod tests {",
    "     use super::*;",
    "+",
    "+    #[gpui::test]",
    "+    fn fixture() {",
    "+        let _ = div().rounded_full().into_any_element();",
    "+    }",
  ].join("\n");
  assert.equal(
    uiSurface.analyzeFiles([{ filename: "crates/ardia-ui/src/chrome_slot_conflicts.rs", patch: inlineTestPatch }]).state,
    "clean",
  );

  const headerTestPatch = [
    "@@ -90,4 +90,7 @@ mod tests {",
    "     fn existing() {}",
    "+    #[test]",
    "+    fn added() { let _ = div().border_1(); }",
  ].join("\n");
  assert.equal(
    uiSurface.analyzeFiles([{ filename: "crates/ardia-ui/src/chrome_slot_conflicts.rs", patch: headerTestPatch }]).state,
    "clean",
  );

  const sourceWithTopCfgTestImport = [
    "#[cfg(test)]",
    "use std::collections::HashSet;",
    "",
    "fn render() {",
    "    div().rounded_full()",
    "}",
    "",
    "#[cfg(test)]",
    "mod tests {",
    "    fn a() {}",
    "    fn b() {}",
    "    fn c() {",
    "        let _ = div().rounded_full();",
    "    }",
    "}",
  ].join("\n");

  const deepTestHunkWithContent = [
    "@@ -11,3 +11,6 @@ fn b() {}",
    "     fn b() {}",
    "+    fn c() {",
    "+        let _ = div().rounded_full();",
    "+    }",
  ].join("\n");
  assert.equal(
    uiSurface.analyzeFiles([
      { filename: "crates/ardia-ui/src/chrome_slot_conflicts.rs", patch: deepTestHunkWithContent, content: sourceWithTopCfgTestImport },
    ]).state,
    "clean",
  );

  const prodAfterTopCfgTestImport = [
    "@@ -1,6 +1,7 @@",
    " #[cfg(test)]",
    " use std::collections::HashSet;",
    " ",
    " fn render() {",
    "+    div().rounded_full()",
    " }",
  ].join("\n");
  const prodResult = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/chrome_slot_conflicts.rs", patch: prodAfterTopCfgTestImport, content: sourceWithTopCfgTestImport },
  ]);
  assert.equal(prodResult.state, "needs_approval");
  assert.deepEqual(prodResult.signals, ["new_element", "new_chrome_shape"]);

  const testDeleteCannotCancelProdAdd = [
    "@@ -4,3 +4,4 @@ fn render() {",
    "+    div()",
    " }",
    "@@ -8,5 +9,4 @@ #[cfg(test)]",
    " mod tests {",
    "-    fn old() { let _ = div(); }",
    " }",
  ].join("\n");
  const mixResult = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/chrome_slot_conflicts.rs", patch: testDeleteCannotCancelProdAdd },
  ]);
  assert.equal(mixResult.state, "needs_approval");
  assert.deepEqual(mixResult.signals, ["new_element"]);

  const beforeTestThenProd = [
    "#[cfg(test)]",
    "mod tests {",
    "    fn a() {}",
    "    fn b() {}",
    "    fn c() {}",
    "    fn d() {}",
    "}",
    "",
    "fn helper_1() {}",
    "fn helper_2() {}",
    "fn helper_3() {}",
    "",
    "fn render() {",
    "    div()",
    "}",
  ].join("\n");
  const afterTestThenProd = [
    "#[cfg(test)]",
    "mod tests {",
    "    fn a() { let _ = div(); }",
    "    fn b() {}",
    "    fn c() {}",
    "    fn d() {}",
    "}",
    "",
    "fn helper_1() {}",
    "fn helper_2() {}",
    "fn helper_3() {}",
    "",
    "fn render() {",
    "    div()",
    "        .child(div().rounded_full())",
    "}",
  ].join("\n");
  const testHunkThenProdHunk = [
    "@@ -1,4 +1,4 @@",
    " #[cfg(test)]",
    " mod tests {",
    "-    fn a() {}",
    "+    fn a() { let _ = div(); }",
    "     fn b() {}",
    "@@ -13,3 +13,4 @@ fn render() {",
    " fn render() {",
    "     div()",
    "+        .child(div().rounded_full())",
    " }",
  ].join("\n");

  const patchOnlyGap = uiSurface.analyzeFiles([
    { filename: "crates/ardia-ui/src/omnibox/view.rs", patch: testHunkThenProdHunk },
  ]);
  assert.equal(patchOnlyGap.state, "needs_approval");
  assert.deepEqual(patchOnlyGap.signals, ["new_element", "new_chrome_shape"]);

  const withFullSourceGap = uiSurface.analyzeFiles([
    {
      filename: "crates/ardia-ui/src/omnibox/view.rs",
      patch: testHunkThenProdHunk,
      beforeContent: beforeTestThenProd,
      content: afterTestThenProd,
    },
  ]);
  assert.equal(withFullSourceGap.state, "needs_approval");
  assert.deepEqual(withFullSourceGap.signals, ["new_element", "new_chrome_shape"]);

  const misleadingHeaderWithFullSource = [
    "@@ -13,3 +13,4 @@ mod tests {",
    " fn render() {",
    "     div()",
    "+        .child(div().rounded_full())",
    " }",
  ].join("\n");
  const authoritativeSource = uiSurface.analyzeFiles([
    {
      filename: "crates/ardia-ui/src/omnibox/view.rs",
      patch: misleadingHeaderWithFullSource,
      beforeContent: beforeTestThenProd,
      content: afterTestThenProd,
    },
  ]);
  assert.equal(authoritativeSource.state, "needs_approval");
  assert.deepEqual(authoritativeSource.signals, ["new_element", "new_chrome_shape"]);

  const genuineTestAdditionAfterSource = [
    "#[cfg(test)]",
    "mod tests {",
    "    fn a() { let _ = div().rounded_full(); }",
    "    fn b() {}",
    "    fn c() {}",
    "    fn d() { let _ = div().border_1(); }",
    "}",
    "",
    "fn helper_1() {}",
    "fn helper_2() {}",
    "fn helper_3() {}",
    "",
    "fn render() {",
    "    div()",
    "}",
  ].join("\n");
  const genuineTestAdditionPatch = [
    "@@ -1,4 +1,4 @@",
    " #[cfg(test)]",
    " mod tests {",
    "-    fn a() {}",
    "+    fn a() { let _ = div().rounded_full(); }",
    "     fn b() {}",
    "@@ -6,2 +6,2 @@ mod tests {",
    "-    fn d() {}",
    "+    fn d() { let _ = div().border_1(); }",
    " }",
  ].join("\n");
  assert.equal(
    uiSurface.analyzeFiles([
      { filename: "crates/ardia-ui/src/omnibox/view.rs", patch: genuineTestAdditionPatch },
    ]).state,
    "clean",
  );
  assert.equal(
    uiSurface.analyzeFiles([
      {
        filename: "crates/ardia-ui/src/omnibox/view.rs",
        patch: genuineTestAdditionPatch,
        beforeContent: beforeTestThenProd,
        content: genuineTestAdditionAfterSource,
      },
    ]).state,
    "clean",
  );
});

test("CLI checks --diff ranges cleanly in a git repository, including custom diff prefixes and out-of-context inline tests", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ui-surface-test-"));
  const git = (...args) => spawnSync("git", args, { cwd: dir, encoding: "utf8" });
  try {
    git("init", "-q", "-b", "main");
    git("config", "user.email", "test@example.com");
    git("config", "user.name", "Test");
    git("config", "diff.srcPrefix", "old/");
    git("config", "diff.dstPrefix", "new/");
    const uiFile = path.join(dir, "crates/ardia-ui/src/omnibox/view.rs");
    fs.mkdirSync(path.dirname(uiFile), { recursive: true });
    fs.writeFileSync(
      uiFile,
      [
        "fn render() { div().px(px(8.0)) }",
        "",
        "#[cfg(test)]",
        "mod tests {",
        "    fn a() {}",
        "    fn b() {}",
        "    fn c() {}",
        "    fn d() {}",
        "    fn e() {}",
        "}",
        "",
      ].join("\n"),
    );
    git("add", ".");
    git("commit", "-q", "-m", "base");

    fs.writeFileSync(
      uiFile,
      [
        "fn render() { div().px(px(10.0)) }",
        "",
        "#[cfg(test)]",
        "mod tests {",
        "    fn a() {}",
        "    fn b() {}",
        "    fn c() {}",
        "    fn d() {}",
        "    fn e() { let _ = div().rounded_full(); }",
        "}",
        "",
      ].join("\n"),
    );
    git("commit", "-q", "-am", "layout tweak and test fixture");
    const clean = spawnSync(process.execPath, [CLI, "--diff", "HEAD~1..HEAD", "--json"], { cwd: dir, encoding: "utf8" });
    assert.equal(clean.status, 0, clean.stdout + clean.stderr);
    assert.equal(JSON.parse(clean.stdout).state, "clean");

    fs.writeFileSync(uiFile, "fn render() { div().px(px(10.0)).child(div().rounded_full()) }\n");
    git("commit", "-q", "-am", "add pill");
    const flagged = spawnSync(process.execPath, [CLI, "--diff", "HEAD~1..HEAD", "--json"], { cwd: dir, encoding: "utf8" });
    assert.equal(flagged.status, 1, flagged.stdout + flagged.stderr);
    const parsed = JSON.parse(flagged.stdout);
    assert.equal(parsed.state, "needs_approval");
    assert.deepEqual(parsed.signals, ["new_element", "new_chrome_shape"]);
    assert.deepEqual(parsed.files, ["crates/ardia-ui/src/omnibox/view.rs"]);

    const message = spawnSync(process.execPath, [CLI, "--diff", "HEAD~1..HEAD"], { cwd: dir, encoding: "utf8" });
    assert.equal(message.status, 1, message.stdout + message.stderr);
    assert.match(message.stdout, /Needs human UI sign-off \(ui-approved\)/);
    assert.match(message.stdout, /explicitly ask their agent in chat to add it\. Agents must never add it on their own\./);
    assert.match(message.stdout, /Exception: a change under rule 3, 4 or 5 of The Owner's Golden Rules in AGENTS\.md needs the owner's own approval\. Another contributor's approval, or an agent reporting that the owner agreed, is not enough\./);

    const bad = spawnSync(process.execPath, [CLI, "--diff", "--output=/tmp/x"], { cwd: dir, encoding: "utf8" });
    assert.equal(bad.status, 2);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
