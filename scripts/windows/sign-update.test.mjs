import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash, createPublicKey, generateKeyPairSync, verify } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { DEFAULT_PUBLIC_KEY, openWindowsEnvelope, parseArguments, rawPublicKey, windowsEnvelope, windowsInstallerName, writeWindowsManifest, writeWindowsSignature } from "./sign-update.mjs";

const SCRIPT = fileURLToPath(new URL("./sign-update.mjs", import.meta.url));
const RELEASE_WORKFLOW = fileURLToPath(new URL("../../.github/workflows/release.yml", import.meta.url));
const LINUX_KEY = fileURLToPath(new URL("../linux/linux-update.pem", import.meta.url));
const PUBLISHED = "https://github.com/ardia-browser/ardia/releases/download/";

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), "win-sign-update-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function keyPair(dir, name = "key") {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const privatePath = join(dir, `${name}.pem`);
  const publicPath = join(dir, `${name}.pub.pem`);
  writeFileSync(privatePath, privateKey.export({ type: "pkcs8", format: "pem" }));
  writeFileSync(publicPath, publicKey.export({ type: "spki", format: "pem" }));
  return { privatePath, publicPath };
}

function writeFeed(dir, build = 60) {
  const feed = { version: "0.2.48-nightly.1", build };
  for (const cpu of ["x64", "arm64"]) {
    const bytes = Buffer.from(`installer-${cpu}-${build}-${"a".repeat(64)}`);
    writeFileSync(join(dir, `Ardia-Setup-${cpu}.exe`), bytes);
    feed[cpu] = {
      url: `${PUBLISHED}windows-alpha/Ardia-Setup-${cpu}-${build}.exe`,
      sha256: createHash("sha256").update(bytes).digest("hex"),
      bytes: bytes.length,
    };
  }
  const manifestPath = join(dir, "windows-update.json");
  writeFileSync(manifestPath, `${JSON.stringify(feed, null, 2)}\n`);
  return manifestPath;
}

function verifies(publicPath, manifestPath, signaturePath) {
  const key = createPublicKey(readFileSync(publicPath));
  return verify(null, readFileSync(manifestPath), key, readFileSync(signaturePath));
}

test("the shipped Windows public key is an Ed25519 SPKI PEM matching the release key", () => {
  const pem = readFileSync(DEFAULT_PUBLIC_KEY, "utf8");
  const linuxPem = readFileSync(LINUX_KEY, "utf8");
  assert.equal(pem, linuxPem);
  assert.equal(rawPublicKey(pem).length, 32);
});

test("signing writes a 64-byte raw Ed25519 signature verified by Ed25519", (t) => {
  const dir = scratch(t);
  const keys = keyPair(dir);
  const manifestPath = writeFeed(dir);
  const output = execFileSync("node", [SCRIPT, "--manifest", manifestPath, "--key", keys.privatePath, "--public-key", keys.publicPath], { encoding: "utf8" });
  const signaturePath = `${manifestPath}.sig`;
  assert.equal(output.trim(), signaturePath);
  assert.equal(readFileSync(signaturePath).length, 64);
  assert.equal(verifies(keys.publicPath, manifestPath, signaturePath), true);

  const other = keyPair(dir, "other");
  assert.equal(verifies(other.publicPath, manifestPath, signaturePath), false);
  const tampered = join(dir, "tampered.json");
  writeFileSync(tampered, readFileSync(manifestPath, "utf8").replace("60", "61"));
  assert.equal(verifies(keys.publicPath, tampered, signaturePath), false);
});

test("mismatched keys and symlinks are refused and leave no signature behind", async (t) => {
  const dir = scratch(t);
  const keys = keyPair(dir);
  const other = keyPair(dir, "other");
  const manifestPath = writeFeed(dir);
  writeFileSync(`${manifestPath}.sig`, "stale");
  await assert.rejects(writeWindowsSignature({ manifestPath, keyPath: keys.privatePath, publicKeyPath: other.publicPath }), /doesn't match/);
  assert.equal(existsSync(`${manifestPath}.sig`), false);

  const link = join(dir, "link.json");
  symlinkSync(manifestPath, link);
  await assert.rejects(writeWindowsSignature({ manifestPath: link, keyPath: keys.privatePath, publicKeyPath: keys.publicPath }), /not a regular file/);
});

test("--ephemeral-key-out signs cleanly for dry runs", async (t) => {
  const dir = scratch(t);
  const manifestPath = writeFeed(dir);
  const pubOut = join(dir, "dry-run.pem");
  const written = await writeWindowsSignature({ manifestPath, ephemeralKeyOut: pubOut });
  assert.equal(readFileSync(written.signaturePath).length, 64);
  assert.equal(verifies(pubOut, manifestPath, written.signaturePath), true);
});

test("argument parsing enforces --manifest and exactly one of --key or --ephemeral-key-out", () => {
  assert.throws(() => parseArguments([]), /--manifest is required/);
  assert.throws(() => parseArguments(["--manifest", "x"]), /exactly one/);
  assert.throws(() => parseArguments(["--manifest", "x", "--key", "k", "--ephemeral-key-out", "p"]), /exactly one/);
  assert.equal(parseArguments(["--manifest", "x", "--key", "k"]).publishedUnder, PUBLISHED);
});

function writeRelease(dir, version = "0.2.51-nightly.4", build = 7400, cpus = ["x64", "arm64"]) {
  writeFileSync(join(dir, "Ardia.build.json"), JSON.stringify({ version, build, cpu: "x64", shell: "gpui" }));
  const installers = {};
  for (const cpu of cpus) {
    const bytes = Buffer.from(`installer-${cpu}-${version}`);
    writeFileSync(join(dir, windowsInstallerName(version, cpu)), bytes);
    installers[cpu] = bytes;
  }
  return installers;
}

test("a release folder becomes the manifest installed Windows apps read", async (t) => {
  const dir = scratch(t);
  const installers = writeRelease(dir);
  const manifestPath = await writeWindowsManifest({ releaseDir: dir, version: "0.2.51-nightly.4" });
  assert.equal(manifestPath, join(dir, "windows-update.json"));
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  assert.deepEqual(Object.keys(manifest), ["version", "build", "x64", "arm64"]);
  assert.equal(manifest.version, "0.2.51-nightly.4");
  assert.equal(manifest.build, 7400);
  for (const cpu of ["x64", "arm64"]) {
    assert.deepEqual(manifest[cpu], {
      url: `${PUBLISHED}v0.2.51-nightly.4/Ardia-0.2.51-nightly.4-windows-${cpu}-setup.exe`,
      sha256: createHash("sha256").update(installers[cpu]).digest("hex"),
      bytes: installers[cpu].length,
    });
  }
});

test("a release folder that isn't the release is refused", async (t) => {
  const dir = scratch(t);
  writeRelease(dir, "0.2.51-nightly.3");
  await assert.rejects(writeWindowsManifest({ releaseDir: dir, version: "0.2.51-nightly.4" }), /are Ardia 0.2.51-nightly.3, not 0.2.51-nightly.4/);
  await assert.rejects(writeWindowsManifest({ releaseDir: dir, version: "latest" }), /not an Ardia version/);
  const empty = scratch(t);
  writeRelease(empty, "0.2.51-nightly.4", 7400, []);
  await assert.rejects(writeWindowsManifest({ releaseDir: empty, version: "0.2.51-nightly.4" }), /has no Ardia-0.2.51-nightly.4-windows-<cpu>-setup.exe/);
  const zero = scratch(t);
  writeRelease(zero, "0.2.51-nightly.4", 0);
  await assert.rejects(writeWindowsManifest({ releaseDir: zero, version: "0.2.51-nightly.4" }), /isn't a whole number above 0/);
});

test("--release-dir writes and signs the manifest, and checks each installer with the verifier", (t) => {
  const dir = scratch(t);
  writeRelease(dir);
  const keys = keyPair(dir);
  const seen = join(dir, "seen.txt");
  const verifier = join(dir, "fake-verify.mjs");
  writeFileSync(
    verifier,
    `#!/usr/bin/env node\nimport { appendFileSync } from "node:fs";\nconst args = process.argv.slice(2);\nappendFileSync(${JSON.stringify(seen)}, args[0] + " " + args[args.indexOf("--package") + 1] + "\\n");\nconsole.log("ok verified");\n`,
    { mode: 0o755 },
  );
  const output = execFileSync("node", [SCRIPT, "--release-dir", dir, "--version", "0.2.51-nightly.4", "--key", keys.privatePath, "--public-key", keys.publicPath, "--verify-bin", verifier], { encoding: "utf8" });
  const manifestPath = join(dir, "windows-update.json");
  const envelopePath = join(dir, "windows-update.feed");
  assert.equal(output.trim(), envelopePath);
  assert.equal(verifies(keys.publicPath, manifestPath, `${manifestPath}.sig`), true);
  const opened = openWindowsEnvelope(readFileSync(envelopePath));
  assert.deepEqual(opened.manifest, readFileSync(manifestPath));
  assert.deepEqual(opened.signature, readFileSync(`${manifestPath}.sig`));
  assert.deepEqual(readFileSync(seen, "utf8").trim().split("\n"), [
    `windows-package ${join(dir, windowsInstallerName("0.2.51-nightly.4", "x64"))}`,
    `windows-package ${join(dir, windowsInstallerName("0.2.51-nightly.4", "arm64"))}`,
  ]);
  assert.throws(() => parseArguments(["--release-dir", dir, "--key", "k"]), /needs --version/);
  assert.throws(() => parseArguments(["--release-dir", dir, "--manifest", "m", "--version", "0.2.51", "--key", "k"]), /not both/);
});

test("a Windows update envelope is the magic line, the 64-byte signature and the manifest, and nothing else opens", () => {
  const manifest = Buffer.from('{"version":"0.2.51","build":7500}');
  const signature = Buffer.alloc(64, 7);
  const envelope = windowsEnvelope(manifest, signature);
  assert.equal(envelope.subarray(0, 23).toString(), "ardia-windows-update 1\n");
  assert.deepEqual(openWindowsEnvelope(envelope), { signature, manifest });
  assert.throws(() => windowsEnvelope(manifest, Buffer.alloc(63)), /64 bytes/);
  assert.throws(() => windowsEnvelope(Buffer.alloc(0), signature), /1 to 65536/);
  assert.throws(() => openWindowsEnvelope(manifest), /not a Windows update envelope/);
  assert.throws(() => openWindowsEnvelope(Buffer.concat([Buffer.from("ardia-windows-update 2\n"), signature, manifest])), /not a Windows update envelope/);
  assert.throws(() => openWindowsEnvelope(Buffer.concat([Buffer.from("ardia-windows-update 1\n"), signature])), /not a Windows update envelope/);
});

test("release.yml windows-sign verify snippet accepts dir and version when run via node stdin", (t) => {
  const workflow = readFileSync(RELEASE_WORKFLOW, "utf8");
  const match = workflow.match(/node --input-type=module - "\$windows" "\$VERSION" <<'VERIFY'\n([\s\S]*?)\n\s+VERIFY\b/);
  assert.ok(match, "expected windows-sign VERIFY heredoc in release.yml");
  const verifyScript = match[1];
  const dir = scratch(t);
  writeRelease(dir, "0.2.52-nightly.4");
  const keys = keyPair(dir);
  execFileSync("node", [SCRIPT, "--release-dir", dir, "--version", "0.2.52-nightly.4", "--key", keys.privatePath, "--public-key", keys.publicPath], { encoding: "utf8" });
  const repo = scratch(t);
  mkdirSync(join(repo, "scripts/windows"), { recursive: true });
  symlinkSync(SCRIPT, join(repo, "scripts/windows/sign-update.mjs"));
  writeFileSync(join(repo, "scripts/windows/windows-update.pem"), readFileSync(keys.publicPath));
  execFileSync("node", ["--input-type=module", "-", dir, "0.2.52-nightly.4"], {
    cwd: repo,
    input: verifyScript,
    encoding: "utf8",
  });
});
