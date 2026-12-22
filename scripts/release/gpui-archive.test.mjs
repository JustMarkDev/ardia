import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, copyFileSync, chmodSync, realpathSync, rmSync, statSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const archive = join(root, "scripts/release/gpui-archive.sh");
const PLUGINS = "apps/browser/official-plugins.json";
const onMac = { skip: process.platform !== "darwin" && "gpui-archive.sh archives a macOS bundle and runs only on macOS" };

function fakePort() {
  const tree = realpathSync(mkdtempSync(join(tmpdir(), "gpui-archive-port-")));
  mkdirSync(join(tree, "crates/ardia-app/resources"), { recursive: true });
  mkdirSync(join(tree, "scripts"), { recursive: true });
  mkdirSync(dirname(join(tree, PLUGINS)), { recursive: true });
  writeFileSync(join(tree, "crates/ardia-app/Cargo.toml"), "[package]\nname = \"ardia-app\"\n");
  writeFileSync(join(tree, "crates/ardia-app/resources/Ardia.entitlements"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict/></plist>`);
  copyFileSync(join(root, PLUGINS), join(tree, PLUGINS));
  writeFileSync(join(tree, "rust-toolchain.toml"), "[toolchain]\nchannel = \"1.100.0\"\n");
  writeFileSync(join(tree, "scripts/build-gpui-macos.sh"), `#!/usr/bin/env bash\npwd -P > ${JSON.stringify(join(tree, "built-from"))}\nprintf "%s\\n" "$@" > ${JSON.stringify(join(tree, "built-with"))}\necho "error[E0658]: the reason the build failed"\nexit 1\n`);
  chmodSync(join(tree, "scripts/build-gpui-macos.sh"), 0o755);
  return tree;
}

function runTool(cmd, args, opts = {}) {
  const result = spawnSync(cmd, args, { encoding: "utf8", ...opts });
  assert.equal(result.status, 0, `${cmd} ${args.join(" ")} failed:\n${result.stderr}\n${result.stdout}`);
  return result.stdout;
}

function compileMachO(dir, name, source, extraFlags = []) {
  const src = join(dir, `${name}.c`);
  const out = join(dir, name);
  writeFileSync(src, source);
  runTool("cc", ["-g", "-O0", ...extraFlags, "-o", out, src]);
  rmSync(src, { force: true });
  return out;
}

test("the port is built from its own checkout, where rustup reads its toolchain pin, and a failure shows the compiler's error", () => {
  const tree = fakePort();
  const dist = mkdtempSync(join(tmpdir(), "gpui-archive-dist-"));
  const result = spawnSync("bash", [archive, dist, "/nonexistent/Chromium Framework.framework", join(dist, "target"), "0.2.50-nightly.1", "142", "nightly", "14.0"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, GPUI_TREE: tree },
  });
  assert.notEqual(result.status, 0);
  assert.equal(readFileSync(join(tree, "built-from"), "utf8").trim(), tree, result.stderr);
  assert.match(result.stderr, /error\[E0658\]: the reason the build failed/);
  assert.match(result.stderr, /the GPUI app didn't build/);
});

test("a failed Metal install stops the release before the port bundler runs", (t) => {
  const tree = fakePort();
  t.after(() => rmSync(tree, { recursive: true, force: true }));
  mkdirSync(join(tree, "prep"));
  writeFileSync(join(tree, "prep/metal.rc"), "1");
  const result = spawnSync("bash", [archive, tree, "/unused", join(tree, "target"), "0.2.50", "143", "stable", "14.0"], {
    cwd: root, encoding: "utf8", timeout: 5000,
    env: { ...process.env, GPUI_TREE: tree, RUNNER_TEMP: tree, ARDIA_WAIT_FOR_METAL: "1" },
  });
  assert.equal(result.status, 1);
  assert.match(result.stdout, /metal failed/);
  assert.throws(() => statSync(join(tree, "built-from")), { code: "ENOENT" });
});

test("release archives build the port with release branding, never the dev build's name and icon", () => {
  const tree = fakePort();
  const dist = mkdtempSync(join(tmpdir(), "gpui-archive-dist-"));
  spawnSync("bash", [archive, dist, "/nonexistent/Chromium Framework.framework", join(dist, "target"), "0.2.50", "143", "stable", "14.0"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, GPUI_TREE: tree },
  });
  const args = readFileSync(join(tree, "built-with"), "utf8").trim().split("\n");
  const brand = args.indexOf("--brand");
  assert.ok(brand >= 0, `the bundler ran with ${args.join(" ")}`);
  assert.equal(args[brand + 1], "release");
});

test("a release missing a downloaded resource shows why the download failed, not just that the resource is missing", () => {
  const tree = fakePort();
  const dist = mkdtempSync(join(tmpdir(), "gpui-archive-dist-"));
  writeFileSync(
    join(tree, "scripts/build-gpui-macos.sh"),
    `#!/usr/bin/env bash
out=""
while [[ $# -gt 0 ]]; do case "$1" in --out) out="$2"; shift 2 ;; *) shift ;; esac; done
app="$out/Ardia.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources/Extensions/ublock" "$app/Resources/ContentRules"
printf '#!/bin/sh\\n' > "$app/MacOS/ardia"; chmod +x "$app/MacOS/ardia"
printf '{}' > "$app/Resources/Extensions/ublock/manifest.json"
printf '{}' > "$app/Resources/ContentRules/rulesets.json"
echo "warning: \\\`gpui\\\` (lib) generated 3 warnings"
echo "curl: (56) The requested URL returned error: 503"
echo "error: no source served Chromium's HSTS preload list at 158.0.8127.36 matching its pinned SHA-256"
echo "build-gpui-macos: warning: the HSTS preload list could not be built; WebKit tabs upgrade only known hosts"
`,
  );
  const result = spawnSync("bash", [archive, dist, "/nonexistent/Chromium Framework.framework", join(dist, "target"), "0.2.52-nightly.2", "157", "nightly", "14.0"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, GPUI_TREE: tree },
  });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /curl: \(56\) The requested URL returned error: 503/);
  assert.match(result.stderr, /error: no source served Chromium's HSTS preload list/);
  assert.match(result.stderr, /build-gpui-macos: warning: the HSTS preload list could not be built/);
  assert.doesNotMatch(result.stderr, /generated 3 warnings/);
  assert.match(result.stderr, /the GPUI app has no HSTS preload list \(\S+gpui-build\.log\)/);
});

test("release archives strip Ardia after capturing dSYM and preserve UUID and codesign", onMac, (t) => {
  const work = realpathSync(mkdtempSync(join(tmpdir(), "gpui-archive-strip-")));
  t.after(() => rmSync(work, { recursive: true, force: true }));

  const tree = fakePort();
  t.after(() => rmSync(tree, { recursive: true, force: true }));

  const dist = join(work, "dist");
  const target = join(work, "target");
  const releaseDir = join(target, "release");
  const fakeBin = join(work, "bin");
  mkdirSync(dist, { recursive: true });
  mkdirSync(releaseDir, { recursive: true });
  mkdirSync(fakeBin, { recursive: true });

  const ardiaBin = compileMachO(
    releaseDir,
    "ardia",
    `static int helper_symbol_for_strip_test(int x) { return x * 3 + 7; }\nint main(void) { return helper_symbol_for_strip_test(0) - 7; }\n`,
    ["-arch", "arm64"],
  );
  compileMachO(releaseDir, "engine-stub", "int main(void) { return 0; }\n", ["-arch", "arm64"]);
  mkdirSync(join(releaseDir, "deps"), { recursive: true });
  runTool("dsymutil", [ardiaBin, "-o", join(releaseDir, "deps/ardia-0123456789abcdef.dSYM")]);
  rmSync(join(releaseDir, "ardia.dSYM"), { recursive: true, force: true });
  symlinkSync("deps/ardia-0123456789abcdef.dSYM", join(releaseDir, "ardia.dSYM"));
  const unstrippedArdiaSize = statSync(ardiaBin).size;
  assert.match(runTool("nm", ["-a", ardiaBin]), /helper_symbol_for_strip_test/);

  const sparkleRoot = join(work, "sparkle-src");
  const sparkleVer = join(sparkleRoot, "Sparkle.framework/Versions/B");
  mkdirSync(join(sparkleVer, "Resources"), { recursive: true });
  const sparkleMachO = compileMachO(sparkleVer, "Sparkle", `int sparkle_stub(void) { return 0; }\n`, ["-dynamiclib"]);
  writeFileSync(
    join(sparkleVer, "Resources/Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.sparkle-project.Sparkle</string><key>CFBundleExecutable</key><string>Sparkle</string><key>CFBundlePackageType</key><string>FMWK</string><key>CFBundleVersion</key><string>2061</string></dict></plist>`,
  );
  runTool("ln", ["-s", "B", join(sparkleRoot, "Sparkle.framework/Versions/Current")]);
  runTool("ln", ["-s", "Versions/Current/Sparkle", join(sparkleRoot, "Sparkle.framework/Sparkle")]);
  runTool("ln", ["-s", "Versions/Current/Resources", join(sparkleRoot, "Sparkle.framework/Resources")]);
  runTool("codesign", ["--force", "--sign", "-", sparkleMachO]);
  runTool("codesign", ["--force", "--sign", "-", join(sparkleRoot, "Sparkle.framework")]);
  const sparkleTar = join(work, "Sparkle-stub.tar.xz");
  runTool("tar", ["-cJf", sparkleTar, "-C", sparkleRoot, "Sparkle.framework"]);

  const archiveSrc = readFileSync(archive, "utf8");
  const shaMatch = archiveSrc.match(/^sparkle_sha=([0-9a-f]{64})$/m);
  assert.ok(shaMatch, "gpui-archive.sh pins sparkle_sha");
  const fakeShasum = join(fakeBin, "shasum");
  writeFileSync(fakeShasum, `#!/usr/bin/env bash\necho "${shaMatch[1]}  $3"\n`);
  chmodSync(fakeShasum, 0o755);

  writeFileSync(
    join(tree, "scripts/build-gpui-macos.sh"),
    `#!/usr/bin/env bash
set -euo pipefail
out=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    *) shift ;;
  esac
done
app="$out/Ardia.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources/Extensions/ublock" "$app/Resources/ContentRules" "$app/Resources/HSTS" "$app/Frameworks/Chromium Framework.framework/Versions/A/Resources"
cp "$CARGO_TARGET_DIR/release/ardia" "$app/MacOS/ardia"
printf '{}' > "$app/Resources/Extensions/ublock/manifest.json"
printf '{}' > "$app/Resources/ContentRules/rulesets.json"
cp "$CARGO_TARGET_DIR/release/engine-stub" "$app/Frameworks/Chromium Framework.framework/Versions/A/Chromium Framework"
cat > "$app/Frameworks/Chromium Framework.framework/Versions/A/Resources/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.chromium.Chromium.framework</string>
<key>CFBundleExecutable</key><string>Chromium Framework</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleVersion</key><string>1.0</string>
</dict></plist>
PLIST
ln -s A "$app/Frameworks/Chromium Framework.framework/Versions/Current"
ln -s "Versions/Current/Chromium Framework" "$app/Frameworks/Chromium Framework.framework/Chromium Framework"
ln -s Versions/Current/Resources "$app/Frameworks/Chromium Framework.framework/Resources"
cat > "$app/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.ardia.browser</string>
<key>CFBundleExecutable</key><string>ardia</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
codesign --force --sign - "$app/Frameworks/Chromium Framework.framework"
codesign --force --sign - "$app/MacOS/ardia"
`,
  );
  chmodSync(join(tree, "scripts/build-gpui-macos.sh"), 0o755);

  const archiveWith = (path) =>
    spawnSync(
      "bash",
      [archive, dist, "/nonexistent/Chromium Framework.framework", target, "0.2.50-nightly.5", "146", "nightly", "14.0"],
      {
        cwd: root,
        encoding: "utf8",
        env: {
          ...process.env,
          GPUI_TREE: tree,
          SPARKLE_TARBALL: sparkleTar,
          PATH: `${path}:${process.env.PATH}`,
          ARDIA_ARCH: "arm64",
          ARDIA_HOST_ARCH: "arm64",
        },
      },
    );
  const bloatedBin = join(work, "bloated-bin");
  mkdirSync(bloatedBin, { recursive: true });
  writeFileSync(join(bloatedBin, "size"), `#!/usr/bin/env bash\nprintf 'Segment __TEXT: 76398592\\n\\tSection __eh_frame: 8817908\\n'\n`);
  chmodSync(join(bloatedBin, "size"), 0o755);
  const bloated = archiveWith(`${bloatedBin}:${fakeBin}`);
  assert.notEqual(bloated.status, 0, "an arm64 archive whose executable kept DWARF __eh_frame per function is refused (#8235)");
  assert.match(bloated.stderr, /carries 8817908 bytes of DWARF __eh_frame/);

  const result = archiveWith(fakeBin);
  assert.equal(result.status, 0, `${result.stderr}\n${result.stdout}`);

  const archivedApp = join(dist, "Ardia.xcarchive/Products/Applications/Ardia.app");
  const archivedArdia = join(archivedApp, "Contents/MacOS/Ardia");
  const archivedDsym = join(dist, "Ardia.xcarchive/dSYMs/Ardia.app.dSYM/Contents/Resources/DWARF/Ardia");

  runTool("codesign", ["--verify", "--strict", archivedApp]);
  const unsignedSize = (binary) => {
    const copy = join(work, "unsigned");
    copyFileSync(binary, copy);
    runTool("codesign", ["--remove-signature", copy]);
    return statSync(copy).size;
  };
  assert.ok(unsignedSize(archivedArdia) < unsignedSize(ardiaBin), "archived Ardia should be smaller after stripping");

  const nmArdia = runTool("nm", ["-a", archivedArdia]);
  assert.doesNotMatch(nmArdia, /helper_symbol_for_strip_test/);

  const binaryUuid = runTool("dwarfdump", ["--uuid", archivedArdia]).match(/UUID:\s+([0-9A-F-]+)/)?.[1];
  const dsymUuid = runTool("dwarfdump", ["--uuid", archivedDsym]).match(/UUID:\s+([0-9A-F-]+)/)?.[1];
  assert.ok(binaryUuid, "stripped Ardia keeps its Mach-O UUID");
  assert.equal(binaryUuid, dsymUuid, "stripped Ardia UUID still matches Ardia.app.dSYM");

  const packSymbols = join(root, "scripts/lib/pack-symbols.sh");
  const packedArchive = join(work, "Ardia-symbols.tar.xz");
  const packedUuids = join(work, "Ardia-uuids.txt");
  runTool("bash", [packSymbols, "--app", archivedApp, join(dist, "Ardia.xcarchive/dSYMs"), packedArchive, packedUuids]);
  const uuidRows = readFileSync(packedUuids, "utf8");
  assert.match(uuidRows, new RegExp(`^${binaryUuid.toLowerCase()}\\t\\S+\\tArdia\\.app\\.dSYM/Contents/Resources/DWARF/Ardia$`, "m"));
  const tarMembers = runTool("tar", ["-tJf", packedArchive]);
  assert.match(tarMembers, /Ardia\.app\.dSYM\/Contents\/Resources\/DWARF\/Ardia/);

  assert.equal(statSync(ardiaBin).size, unstrippedArdiaSize, "target/release/ardia remains unstripped for GPUI_SKIP_BUILD re-runs");
});

function sparkleStub(work) {
  const sparkleRoot = join(work, "sparkle-src");
  const sparkleVer = join(sparkleRoot, "Sparkle.framework/Versions/B");
  mkdirSync(join(sparkleVer, "Resources"), { recursive: true });
  const machO = compileMachO(sparkleVer, "Sparkle", `int sparkle_stub(void) { return 0; }\n`, ["-dynamiclib", "-arch", "arm64", "-arch", "x86_64"]);
  writeFileSync(
    join(sparkleVer, "Resources/Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.sparkle-project.Sparkle</string><key>CFBundleExecutable</key><string>Sparkle</string><key>CFBundlePackageType</key><string>FMWK</string><key>CFBundleVersion</key><string>2061</string></dict></plist>`,
  );
  runTool("ln", ["-s", "B", join(sparkleRoot, "Sparkle.framework/Versions/Current")]);
  runTool("ln", ["-s", "Versions/Current/Sparkle", join(sparkleRoot, "Sparkle.framework/Sparkle")]);
  runTool("ln", ["-s", "Versions/Current/Resources", join(sparkleRoot, "Sparkle.framework/Resources")]);
  mkdirSync(join(sparkleVer, "Modules"));
  runTool("ln", ["-s", "Versions/Current/Modules", join(sparkleRoot, "Sparkle.framework/Modules")]);
  runTool("codesign", ["--force", "--sign", "-", machO]);
  runTool("codesign", ["--force", "--sign", "-", join(sparkleRoot, "Sparkle.framework")]);
  const tarball = join(work, "Sparkle-stub.tar.xz");
  runTool("tar", ["-cJf", tarball, "-C", sparkleRoot, "Sparkle.framework"]);
  const fakeBin = join(work, "bin");
  mkdirSync(fakeBin, { recursive: true });
  const sha = readFileSync(archive, "utf8").match(/^sparkle_sha=([0-9a-f]{64})$/m)[1];
  writeFileSync(join(fakeBin, "shasum"), `#!/usr/bin/env bash\necho "${sha}  $3"\n`);
  chmodSync(join(fakeBin, "shasum"), 0o755);
  return { tarball, fakeBin };
}

const archBundler = `#!/usr/bin/env bash
set -euo pipefail
out="" triple=""
printf "%s\\n" "$@" > "$(dirname "$0")/../built-with"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    --arch) [ "$2" = x86_64 ] && triple=x86_64-apple-darwin/; shift 2 ;;
    *) shift ;;
  esac
done
built="$CARGO_TARGET_DIR/\${triple}release"
app="$out/Ardia.app/Contents"
fw="$app/Frameworks/Chromium Framework.framework"
mkdir -p "$app/MacOS" "$app/Resources/Extensions/ublock" "$app/Resources/ContentRules" "$app/Resources/HSTS" "$fw/Versions/A/Resources"
cp "$built/ardia" "$app/MacOS/ardia"
cp "$built/engine-stub" "$fw/Versions/A/Chromium Framework"
printf '{}' > "$app/Resources/Extensions/ublock/manifest.json"
printf '{}' > "$app/Resources/ContentRules/rulesets.json"
printf '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.chromium.Chromium.framework</string><key>CFBundleExecutable</key><string>Chromium Framework</string><key>CFBundlePackageType</key><string>FMWK</string></dict></plist>' > "$fw/Versions/A/Resources/Info.plist"
ln -s A "$fw/Versions/Current"
ln -s "Versions/Current/Chromium Framework" "$fw/Chromium Framework"
ln -s Versions/Current/Resources "$fw/Resources"
printf '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.ardia.browser</string><key>CFBundleExecutable</key><string>ardia</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>' > "$app/Info.plist"
if [ "\${ARDIA_DEFER_SIGNING:-0}" != 1 ]; then codesign --force --sign - "$fw" "$app/MacOS/ardia"; fi
`;

function archiveFor(t, { arch, binaryArch, defer = "0" }) {
  const work = realpathSync(mkdtempSync(join(tmpdir(), "gpui-archive-arch-")));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const tree = fakePort();
  t.after(() => rmSync(tree, { recursive: true, force: true }));
  writeFileSync(join(tree, "scripts/build-gpui-macos.sh"), archBundler);
  chmodSync(join(tree, "scripts/build-gpui-macos.sh"), 0o755);
  const target = join(work, "target");
  const built = join(target, arch === "x86_64" ? "x86_64-apple-darwin/release" : "release");
  mkdirSync(built, { recursive: true });
  compileMachO(built, "ardia", "int main(void) { return 0; }\n", ["-arch", binaryArch]);
  compileMachO(built, "engine-stub", "int main(void) { return 0; }\n", ["-arch", binaryArch]);
  const { tarball, fakeBin } = sparkleStub(work);
  const dist = join(work, "dist");
  mkdirSync(dist);
  const result = spawnSync("bash", [archive, dist, "/nonexistent/Chromium Framework.framework", target, "0.2.52-nightly.1", "150", "nightly", "14.0"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, GPUI_TREE: tree, ARDIA_DEFER_SIGNING: defer, SPARKLE_TARBALL: tarball, PATH: `${fakeBin}:${process.env.PATH}`, ARDIA_ARCH: arch, ARDIA_HOST_ARCH: "arm64" },
  });
  return { result, dist, work, args: readFileSync(join(tree, "built-with"), "utf8").trim().split("\n") };
}

const canBuildIntel = () => spawnSync("bash", ["-c", "printf 'int main(void){return 0;}' | cc -arch x86_64 -x c -o /dev/null -"]).status === 0;

test("an Intel archive builds with --arch x86_64, reads appcast-x86_64.xml and has x86_64 binaries", onMac, (t) => {
  if (!canBuildIntel()) return t.skip("this Mac's compiler can't build x86_64");
  const { result, dist, args } = archiveFor(t, { arch: "x86_64", binaryArch: "x86_64" });
  assert.equal(result.status, 0, `${result.stderr}\n${result.stdout}`);
  assert.equal(args[args.indexOf("--arch") + 1], "x86_64");
  const app = join(dist, "Ardia.xcarchive/Products/Applications/Ardia.app");
  const feed = runTool("plutil", ["-extract", "SUFeedURL", "raw", join(app, "Contents/Info.plist")]).trim();
  assert.equal(feed, "https://ardia.dev/appcast-x86_64.xml");
  assert.equal(runTool("lipo", ["-archs", join(app, "Contents/MacOS/Ardia")]).trim(), "x86_64");
  assert.match(readFileSync(join(dist, "provenance.txt"), "utf8"), /^arch x86_64$/m);
  assert.match(result.stdout, /archived .* nightly, x86_64\)/);
});

test("an Apple Silicon archive keeps appcast.xml and the bundler's arguments", onMac, (t) => {
  const { result, dist, args } = archiveFor(t, { arch: "arm64", binaryArch: "arm64" });
  assert.equal(result.status, 0, `${result.stderr}\n${result.stdout}`);
  assert.equal(args.includes("--arch"), false, args.join(" "));
  const app = join(dist, "Ardia.xcarchive/Products/Applications/Ardia.app");
  assert.equal(runTool("plutil", ["-extract", "SUFeedURL", "raw", join(app, "Contents/Info.plist")]).trim(), "https://ardia.dev/appcast.xml");
  assert.doesNotMatch(readFileSync(join(dist, "provenance.txt"), "utf8"), /^arch /m);
});

test("an Intel archive refuses binaries without an x86_64 slice", onMac, (t) => {
  const { result } = archiveFor(t, { arch: "x86_64", binaryArch: "arm64" });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Contents\/MacOS\/ardia is arm64, with no x86_64 slice for the x86_64 app/);
});

test("both signing jobs restore the target bundle for Developer ID and keep its dSYM on an arm64 host", onMac, (t) => {
  if (!canBuildIntel()) return t.skip("this Mac's compiler can't build x86_64");
  const { jobs } = YAML.parse(readFileSync(join(root, ".github/workflows/release.yml"), "utf8"));
  const sha = runTool("git", ["rev-parse", "HEAD"], { cwd: root }).trim();
  const key = runTool(join(root, "engine/engine-key.sh"), ["--platform", "macos", sha]).trim();
  for (const prefix of ["", "intel-"]) {
    const build = jobs[prefix + "build"];
    const sign = jobs[prefix + "sign-package"];
    const arch = build.env.ARDIA_ARCH;
    const { result, dist, work } = archiveFor(t, { arch, binaryArch: arch, defer: build.env.ARDIA_DEFER_SIGNING });
    assert.equal(result.status, 0, result.stderr);
    const bundle = "Ardia.xcarchive/Products/Applications/Ardia.app";
    runTool("plutil", ["-replace", "ArdiaGpuiCommit", "-string", sha, join(dist, bundle, "Contents/Info.plist")]);
    writeFileSync(join(dist, "provenance.txt"), `gpui port ${sha}\nengine key ${key}\n`);
    const sdk = join(work, "sparkle-src");
    mkdirSync(join(sdk, "bin"));
    writeFileSync(join(sdk, ".complete"), "");
    const restored = join(work, "restored");
    const env = { ...process.env, ARDIA_HOST_ARCH: "arm64", RUNNER_TEMP: work, GITHUB_WORKSPACE: root, GITHUB_ENV: join(work, "env"), PORT_SHA: sha, VERSION: "0.2.52-nightly.1", SPARKLE_HOME: sdk };
    const pack = build.steps.find((s) => s.name === "Pack unsigned archive");
    runTool("bash", ["-ec", pack.run], { cwd: root, env: { ...env, DIST: dist } });
    const wait = build.steps.find((s) => s.name === "Finish packing unsigned archive");
    runTool("bash", ["-ec", wait.run], { cwd: root, env });
    mkdirSync(join(work, "unsigned"));
    copyFileSync(join(work, "build.tar.zst"), join(work, "unsigned/build.tar.zst"));
    const restore = sign.steps.find((s) => s.run?.includes("unpack-build.py"));
    runTool("bash", ["-ec", restore.run], { cwd: root, env: { ...env, DIST: restored, ARDIA_ARCH: sign.env.ARDIA_ARCH } });
    assert.equal(readFileSync(env.GITHUB_ENV, "utf8"), `ARDIACORE_FRAMEWORK_ENGINE=${key}\n`);
    const app = join(restored, bundle);
    assert.notEqual(spawnSync("codesign", ["--verify", "--deep", "--strict", app]).status, 0);
    runTool("codesign", ["--verify", "--deep", "--strict", join(app, "Contents/Frameworks/Sparkle.framework")]);
    assert.equal(runTool("lipo", ["-archs", join(app, "Contents/MacOS/Ardia")]).trim(), arch);
    runTool(join(root, "scripts/lib/pack-symbols.sh"), ["--app", app, join(restored, "Ardia.xcarchive/dSYMs"), join(work, "symbols.tar.xz"), join(work, "uuids")]);
    assert.ok(readFileSync(join(work, "uuids"), "utf8").includes(`\t${arch}\t`));
  }
});

test("the signing runner enforces the same archive checks on plain tar and zstd", () => {
  runTool("python3", ["-I", join(root, ".github/release/unpack-build.test.py")]);
});
