import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const SESSION = fileURLToPath(new URL("./keyring-session", import.meta.url));
const ROOT = fileURLToPath(new URL("../..", import.meta.url));

function fakeTools(t) {
  const dir = mkdtempSync(join(tmpdir(), "keyring-session-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const tool = (name, body) => {
    writeFileSync(join(dir, name), `#!/bin/sh\n${body}\n`);
    chmodSync(join(dir, name), 0o755);
  };
  tool("dbus-run-session", '[ "$1" = -- ] || exit 90\nshift\nDBUS_SESSION_BUS_ADDRESS="unix:path=$FAKE_DIR/bus" exec "$@"');
  tool("gnome-keyring-daemon", 'printf %s "$*" >"$FAKE_DIR/daemon-args"\nprintf %s "$DBUS_SESSION_BUS_ADDRESS" >"$FAKE_DIR/daemon-bus"\ncat >"$FAKE_DIR/daemon-password"\nexit "${FAKE_KEYRING_STATUS:-0}"');
  const run = (args, extra = {}) => spawnSync(SESSION, args, { encoding: "utf8", env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, FAKE_DIR: dir, DBUS_SESSION_BUS_ADDRESS: "unix:path=/run/user/1/bus", ...extra } });
  const read = (name) => readFileSync(join(dir, name), "utf8");
  return { dir, run, read };
}

test("keyring-session unlocks a fresh login keyring in a new D-Bus session before it runs the command", (t) => {
  const { dir, run, read } = fakeTools(t);
  const probe = 'printf "%s|%s|%s\\n" "$DBUS_SESSION_BUS_ADDRESS" "${password-unset}" "$(cat "$FAKE_DIR/daemon-args")"; printf "<%s>" "$@"; exit 7';
  const first = run(["sh", "-c", probe, "sh", "a b", "c"]);
  assert.equal(first.status, 7, first.stderr);
  assert.equal(first.stdout, `unix:path=${dir}/bus|unset|--unlock --components=secrets\n<a b><c>`);
  assert.equal(read("daemon-bus"), `unix:path=${dir}/bus`);
  const password = read("daemon-password");
  assert.match(password, /^[0-9a-f]{32}$/);
  assert.equal(run(["true"]).status, 0);
  assert.notEqual(read("daemon-password"), password);
});

test("keyring-session exits 70 without running the command when the keyring won't unlock", (t) => {
  const { dir, run } = fakeTools(t);
  const result = run(["touch", join(dir, "ran")], { FAKE_KEYRING_STATUS: "1" });
  assert.equal(result.status, 70);
  assert.equal(readdirSync(dir).includes("ran"), false);
});

test("keyring-session prints its usage for --help and refuses to run nothing", (t) => {
  const { run } = fakeTools(t);
  const help = run(["--help"]);
  assert.equal(help.status, 0);
  assert.match(help.stdout, /^usage: scripts\/linux\/keyring-session <command>/);
  const none = run([]);
  assert.equal(none.status, 64);
  assert.match(none.stderr, /^usage:/);
});

test("every workflow D-Bus session that runs Ardia unlocks a keyring first, so Secret Service lookups never wait on a prompt with no display (#12876)", () => {
  const workflows = join(ROOT, ".github/workflows");
  const bare = [];
  for (const name of readdirSync(workflows).filter((file) => /\.ya?ml$/.test(file))) {
    const lines = readFileSync(join(workflows, name), "utf8").split("\n");
    lines.forEach((line, index) => {
      if (line.includes("dbus-run-session") && !`${line}\n${lines[index + 1] ?? ""}`.includes("gnome-keyring-daemon --unlock")) bare.push(`${name}:${index + 1}: ${line.trim()}`);
    });
  }
  assert.deepEqual(bare, []);
  assert.match(readFileSync(join(workflows, "linux.yml"), "utf8"), /timeout -k 30s 10m scripts\/linux\/keyring-session node scripts\/linux\/smoke-gpui\.mjs "\$\{smoke_args\[@\]\}"/);
});
