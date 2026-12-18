import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync, chmodSync, mkdirSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const lib = join(dirname(fileURLToPath(import.meta.url)), "keychains.sh");

function fakeSecurity(state) {
  const bin = join(state, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "security"), `#!/usr/bin/env python3
import json, sys
path = ${JSON.stringify(join(state, "state.json"))}
s = json.load(open(path))
args = sys.argv[1:]
if args[:2] == ["list-keychains", "-d"]:
    if "-s" in args:
        s["list"] = args[args.index("-s") + 1:]
        json.dump(s, open(path, "w"))
    else:
        for k in s["list"]:
            print(f'    "{k}"')
elif args[:2] == ["default-keychain", "-d"]:
    if "-s" in args:
        s["default"] = args[args.index("-s") + 1]
        json.dump(s, open(path, "w"))
    else:
        print(f'    "{s["default"]}"')
else:
    sys.exit(2)
`);
  chmodSync(join(bin, "security"), 0o755);
  return bin;
}

const run = (state, bin, body) =>
  spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(lib)}; ${body}`], {
    encoding: "utf8",
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}` },
  });

test("the search list is saved with spaces intact, narrowed to the test keychain, then restored exactly", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  const original = { default: "/Users/r/Library/Keychains/login.keychain-db", list: ["/Users/r/Library/Keychains/login.keychain-db", "/tmp/release signing/release.keychain-db"] };
  writeFileSync(join(state, "state.json"), JSON.stringify(original));
  const bin = fakeSecurity(state);
  const saved = join(state, "saved");
  let result = run(state, bin, `save_keychains ${JSON.stringify(saved)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(readFileSync(saved, "utf8").trimEnd().split("\n"), [original.default, ...original.list]);
  result = run(state, bin, `isolate_keychain "/tmp/carry dir/carry.keychain-db"`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")), { default: "/tmp/carry dir/carry.keychain-db", list: ["/tmp/carry dir/carry.keychain-db"] });
  result = run(state, bin, `restore_keychains ${JSON.stringify(saved)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")), original);
});

test("a restore that doesn't take is an error, not a quiet pass", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  writeFileSync(join(state, "state.json"), JSON.stringify({ default: "/a", list: ["/a"] }));
  const bin = fakeSecurity(state);
  writeFileSync(join(bin, "security-real"), "");
  const stuck = join(state, "stuck-bin");
  mkdirSync(stuck);
  writeFileSync(join(stuck, "security"), `#!/usr/bin/env bash\nif [ "$1" = list-keychains ] && [ "$3" != -s ]; then echo '    "/a"'; elif [ "$1" = default-keychain ] && [ "$3" != -s ]; then echo '    "/a"'; fi\n`);
  chmodSync(join(stuck, "security"), 0o755);
  const saved = join(state, "saved");
  writeFileSync(saved, "/b\n/b\n/c\n");
  const result = run(state, stuck, `restore_keychains ${JSON.stringify(saved)}`);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /wasn't restored/);
});

test("no saved file means nothing to restore", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  writeFileSync(join(state, "state.json"), JSON.stringify({ default: "/a", list: ["/a"] }));
  const bin = fakeSecurity(state);
  const result = run(state, bin, `restore_keychains ${JSON.stringify(join(state, "absent"))}`);
  assert.equal(result.status, 0, result.stderr);
});

test("a keychain is put first in a search list whose paths hold spaces, each path kept whole", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  const list = ["/Users/r/Library/Keychains/login.keychain-db", "/Users/r/Library/Keychains/Team Builds.keychain-db"];
  writeFileSync(join(state, "state.json"), JSON.stringify({ default: list[0], list }));
  const bin = fakeSecurity(state);
  const added = "/tmp/release signing/release.keychain-db";
  let result = run(state, bin, `prepend_keychain ${JSON.stringify(added)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")).list, [added, ...list]);
  result = run(state, bin, `prepend_keychain ${JSON.stringify(added)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")).list, [added, ...list]);
});

test("a search list that can't be read stops the change before anything is set", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  const bin = join(state, "bin");
  mkdirSync(bin);
  const writes = join(state, "writes");
  writeFileSync(join(bin, "security"), `#!/usr/bin/env bash\nif [ "$3" = -s ]; then echo "$@" >> ${JSON.stringify(writes)}; exit 0; fi\necho "security: SecKeychainCopySearchList: failed" >&2\nexit 1\n`);
  chmodSync(join(bin, "security"), 0o755);
  for (const body of [`prepend_keychain "/tmp/x.keychain-db"`, `save_keychains ${JSON.stringify(join(state, "saved"))}`]) {
    const result = run(state, bin, body);
    assert.notEqual(result.status, 0, `${body}: ${result.stdout}`);
    assert.match(result.stderr, /couldn't read the (default keychain|keychain search list)/);
  }
  assert.ok(!existsSync(writes), "the search list was set from a list that couldn't be read");
  assert.ok(!existsSync(join(state, "saved")) || readFileSync(join(state, "saved"), "utf8") === "", "a snapshot was saved from a failed read");
});

function certificate(state, name, subject) {
  const key = join(state, `${name}.key`);
  const pem = join(state, `${name}.pem`);
  const made = spawnSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", key, "-out", pem, "-days", "1", "-subj", subject], { encoding: "utf8" });
  assert.equal(made.status, 0, made.stderr);
  const hash = spawnSync("openssl", ["x509", "-in", pem, "-noout", "-fingerprint", "-sha1"], { encoding: "utf8" }).stdout.trim().split("=")[1].replaceAll(":", "");
  return { hash, pem: readFileSync(pem, "utf8"), subject };
}

function identityKeychain(state, identities) {
  const bin = join(state, "bin");
  mkdirSync(bin, { recursive: true });
  const listed = identities.map((c, n) => `  ${n + 1}) ${c.hash} "${c.subject.match(/CN=([^/]+)/)[1]}"`).join("\n");
  const certs = identities.map((c) => `SHA-256 hash: ${"0".repeat(64)}\nSHA-1 hash: ${c.hash}\n${c.pem}`).join("");
  writeFileSync(join(state, "identities.txt"), `${listed}\n     ${identities.length} valid identities found\n`);
  writeFileSync(join(state, "certificates.txt"), certs);
  writeFileSync(join(bin, "security"), `#!/bin/sh
case "$1" in
  find-identity) cat ${JSON.stringify(join(state, "identities.txt"))} ;;
  find-certificate) cat ${JSON.stringify(join(state, "certificates.txt"))} ;;
  *) exit 2 ;;
esac
`);
  chmodSync(join(bin, "security"), 0o755);
  return bin;
}

test("an identity is the team's by its certificate's OU, not the name in its parentheses", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-team-"));
  const development = certificate(state, "dev", "/UID=ABCDE12345/CN=Apple Development: Created via API (ABCDE12345)/OU=U5L5T3NGVV/O=Mantra Patel/C=US");
  const elsewhere = certificate(state, "other", "/UID=U5L5T3NGVV/CN=Apple Development: Someone (U5L5T3NGVV)/OU=ZZZZZ99999/O=Someone/C=US");
  const developerId = certificate(state, "devid", "/UID=U5L5T3NGVV/CN=Developer ID Application: mantra patel (U5L5T3NGVV)/OU=U5L5T3NGVV/O=mantra patel/C=US");
  const pick = (identities, kind) => {
    const bin = identityKeychain(state, identities);
    return spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(lib)}; team_identity /tmp/test.keychain-db ${JSON.stringify(kind)} U5L5T3NGVV`], {
      encoding: "utf8",
      env: { ...process.env, PATH: `${bin}:${process.env.PATH}` },
    });
  };
  const found = pick([elsewhere, development], "Apple Development");
  assert.equal(found.status, 0, found.stderr);
  assert.equal(found.stdout.trim(), development.hash);
  const notOurs = pick([elsewhere], "Apple Development");
  assert.notEqual(notOurs.status, 0, "a certificate whose parentheses name the team but whose OU is another team's");
  assert.equal(notOurs.stdout, "");
  const releaseOne = pick([developerId, development], "Developer ID Application");
  assert.equal(releaseOne.stdout.trim(), developerId.hash);
  assert.notEqual(pick([developerId], "Apple Development").status, 0, "a Developer ID identity is never taken for an Apple Development one");
});

test("signing cleanup deletes the temporary keychain, key files and exported paths", (t) => {
  const state = mkdtempSync(join(tmpdir(), "signing-cleanup-"));
  t.after(() => rmSync(state, { recursive: true, force: true }));
  const secrets = join(state, "release-signing");
  mkdirSync(secrets);
  const keychain = join(secrets, "release.keychain-db");
  writeFileSync(keychain, "");
  writeFileSync(join(secrets, "sparkle-key"), "");
  writeFileSync(join(state, "security"), `#!/bin/sh
echo "$@" >> "$RUNNER_TEMP/calls"
`, { mode: 0o755 });
  const env = { ...process.env, RUNNER_TEMP: state, GITHUB_ENV: join(state, "env"), PATH: `${state}:${process.env.PATH}` };
  const result = spawnSync("bash", [join(dirname(lib), "../../.github/release/signing.sh"), "cleanup"], { env, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(existsSync(secrets), false);
  assert.equal(readFileSync(join(state, "calls"), "utf8"), `delete-keychain ${keychain}\nfind-identity -v -p codesigning\n`);
  assert.equal(readFileSync(env.GITHUB_ENV, "utf8"), "RELEASE_PROVISIONING_PROFILE=\nSPARKLE_KEY_FILE=\nNOTARY_KEY=\nSMOKE_SIGNING_IDENTITY=\n");
});
