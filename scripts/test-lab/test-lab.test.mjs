import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { prepareApp } from "../lib/app-copy.mjs";
import { launch } from "../lib/instance.mjs";
import { CLAIM_FILE, checkAppPath, checkDataDir, claimScratch, frontPid, MAX_DATA_DIR_BYTES, P_TRANSLATED, parseArgs, processArch, sliceArchs } from "./macos-check.mjs";

process.env.ARDIA_LSREGISTER = "/nonexistent/ardia-test-lsregister";

const here = dirname(fileURLToPath(import.meta.url));
const scratch = mkdtempSync(join(tmpdir(), "test-lab-test-"));
test.after(() => rmSync(scratch, { recursive: true, force: true }));

const run = (script, args, env = {}, input = undefined) =>
  spawnSync(join(here, script), args, { encoding: "utf8", input, env: { ...process.env, ARDIA_LAB_HOST: "", ...env } });

function stubSsh() {
  const bin = join(scratch, `bin-${Math.random().toString(36).slice(2)}`);
  const home = join(bin, "home");
  mkdirSync(home, { recursive: true });
  const log = join(bin, "calls.log");
  const forwarded = join(bin, "forwarded.txt");
  writeFileSync(
    join(bin, "ssh"),
    `#!/bin/bash
command="\${@: -1}"
printf '%s\\n' "$command" >>"${log}"
eval "set -- $command"
case "$3" in
  *run-linux.sh* | *run-macos.sh*) shift 5; printf '%s\\n' "$@" >"${forwarded}"; exit 0 ;;
esac
cd "${home}" && HOME="${home}" exec "$@"
`,
  );
  chmodSync(join(bin, "ssh"), 0o755);
  return {
    bin,
    home,
    calls: () => readFileSync(log, "utf8").trim().split("\n"),
    forwarded: () => readFileSync(forwarded, "utf8").trim().split("\n"),
  };
}

test("macos-check refuses installed apps, long or shared data dirs, and bad architectures", () => {
  assert.throws(() => checkAppPath("/Applications/Ardia.app"), /never an installed app/);
  assert.throws(() => checkAppPath("/Users/someone/Ardia.app", () => "/Applications/Ardia.app"), /resolves to \/Applications\/Ardia\.app/);
  assert.throws(() => checkAppPath("/Users/someone/Ardia.app", () => "/System/Volumes/Data/Applications/Ardia.app"), /never an installed app/);
  assert.throws(() => checkAppPath("/applications/Ardia.app"), /never an installed app/);
  assert.throws(() => checkAppPath("/Users/someone/Ardia.app", () => "/APPLICATIONS/Ardia.app"), /never an installed app/);
  assert.throws(() => checkAppPath("/Applications/Ardia.app/Contents/MacOS/Ardia"), /never an installed app/);
  assert.throws(() => checkAppPath("/tmp/Ardia"), /\.app bundle/);
  assert.doesNotThrow(() => checkAppPath("/Users/someone/test-lab/runs/x/Ardia.app"));
  assert.throws(() => checkDataDir("/tmp/ardia-data", "/Users/someone"), /must sit under/);
  assert.throws(() => checkDataDir(`/Users/someone/${"d".repeat(MAX_DATA_DIR_BYTES)}`, "/Users/someone"), /needs it under/);
  assert.doesNotThrow(() => checkDataDir("/Users/someone/.ardia-lab/abc", "/Users/someone"));
  const data = join(homedir(), ".ardia-lab", "t");
  assert.throws(() => parseArgs(["--app", "/tmp/A.app", "--data", data]), /required/);
  assert.throws(() => parseArgs(["--app", "/tmp/A.app", "--data", data, "--out", "/tmp/o", "--arch", "ppc"]), /arm64 or x86_64/);
  assert.throws(() => parseArgs(["--app", "/Applications/Ardia.app", "--data", data, "--out", "/tmp/o"]), /never an installed app/);
  assert.equal(parseArgs(["--app", "/tmp/A.app", "--data", data, "--out", "/tmp/o", "--arch", "x86_64", "--as-signed"]).asSigned, true);
});

test("macos-check claims only a fresh private scratch dir, never an existing profile or a symlink", (t) => {
  const home = realpathSync(mkdtempSync("/tmp/tlh-"));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const profile = join(home, "profile");
  mkdirSync(profile);
  writeFileSync(join(profile, "session.json"), "live");
  assert.throws(() => claimScratch(profile, home), /already exists/);
  symlinkSync(profile, join(home, "link"));
  assert.throws(() => claimScratch(join(home, "link"), home), /already exists/);
  mkdirSync(join(home, "lab"));
  symlinkSync(join(home, "lab"), join(home, "lablink"));
  const claimed = claimScratch(join(home, "lablink", "run1"), home);
  assert.equal(claimed, join(home, "lab", "run1"));
  assert.equal(statSync(claimed).mode & 0o777, 0o700);
  mkdirSync(join(home, "lab", "run2-app"));
  assert.equal(claimScratch(join(home, "lab", "run2"), home), join(home, "lab", "run2"));
  const outside = realpathSync(mkdtempSync(join(scratch, "outside-")));
  symlinkSync(outside, join(home, "escape"));
  assert.throws(() => claimScratch(join(home, "escape", "run"), home), /must resolve under/);
  assert.equal(readFileSync(join(profile, "session.json"), "utf8"), "live");
  const tokened = claimScratch(join(home, "lab", "run3"), home, "tok-123");
  assert.equal(readFileSync(join(tokened, CLAIM_FILE), "utf8"), "tok-123");
  assert.equal(statSync(join(tokened, CLAIM_FILE)).mode & 0o777, 0o600);
});

test("every launcher refuses an installed app whatever case its path is spelled in", async () => {
  const installed = (path) => spawnSync("bash", ["-c", `. "${join(here, "lib.sh")}"; installed_app "$1"`, "_", path]).status === 0;
  assert.ok(installed("/applications/Ardia.app"));
  assert.ok(installed("/Applications/Ardia.app"));
  assert.ok(installed("/SYSTEM/Applications/Safari.app"));
  assert.ok(!installed(join(scratch, "Ardia.app")));
  await assert.rejects(launch("/applications/Ardia.app"), /never an installed app/);
  assert.throws(() => prepareApp("/applications/Ardia.app", join(scratch, "copy")), /installed in \/Applications/);
});

const onMac = { skip: process.platform !== "darwin" && "run-macos.sh's local mode drives plutil, lipo and codesign" };

test("a refused run-macos.sh run never deletes directories it didn't create", onMac, (t) => {
  const home = realpathSync(mkdtempSync("/tmp/tlm-"));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const data = join(home, ".ardia-lab", "existing");
  mkdirSync(data, { recursive: true });
  writeFileSync(join(data, "session.json"), "keep me");
  mkdirSync(join(home, ".ardia-lab", "example-app"));
  writeFileSync(join(home, ".ardia-lab", "example-app", "marker"), "keep me too");
  const app = join(home, "Fake.app");
  mkdirSync(join(app, "Contents/MacOS"), { recursive: true });
  symlinkSync(realpathSync(process.execPath), join(app, "Contents/MacOS/fake"));
  writeFileSync(join(app, "Contents/Info.plist"), '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>fake</string><key>CFBundleShortVersionString</key><string>0.0.1</string></dict></plist>');
  const arch = spawnSync("lipo", ["-archs", process.execPath], { encoding: "utf8" }).stdout.trim().split(/\s+/)[0];
  const res = run("run-macos.sh", ["--app", app, "--arch", arch, "--no-launch-check", "--out", join(home, "out")], { HOME: home, ARDIA_LAB_ROOT: join(home, "lab"), ARDIA_LAB_DATA_NAME: "existing" });
  assert.notEqual(res.status, 0);
  assert.match(readFileSync(join(home, "out/macos-check/results.json"), "utf8"), /already exists/);
  assert.equal(readFileSync(join(data, "session.json"), "utf8"), "keep me");
  const runs = readdirSync(join(home, "lab/runs"));
  assert.deepEqual(readdirSync(join(home, "lab/runs", runs[0])), [], "the run's own mktemp work dir is gone");
  const claimed = run("run-macos.sh", ["--app", app, "--arch", arch, "--no-launch-check", "--out", join(home, "out2")], { HOME: home, ARDIA_LAB_ROOT: join(home, "lab"), ARDIA_LAB_DATA_NAME: "example" });
  assert.notEqual(claimed.status, 0);
  assert.match(readFileSync(join(home, "out2/macos-check/results.json"), "utf8"), /claimed a fresh private scratch data dir/);
  assert.ok(!existsSync(join(home, ".ardia-lab", "example")), "the run removed the dir it claimed");
  assert.equal(readFileSync(join(home, ".ardia-lab", "example-app", "marker"), "utf8"), "keep me too");
});

test("launch() refuses a symlink that resolves into /Applications before it creates anything", onMac, async (t) => {
  const dir = mkdtempSync(join(scratch, "link-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const installed = readdirSync("/Applications").find((name) => name.endsWith(".app"));
  assert.ok(installed, "this Mac has an app in /Applications");
  const link = join(dir, "Ardia.app");
  symlinkSync(join("/Applications", installed), link);
  const data = join(dir, "data");
  await assert.rejects(launch(link, { data, beforeOpen: () => { throw new Error("installed app reached beforeOpen"); } }), /never an installed app/);
  assert.ok(!existsSync(data), "no scratch state was created");
  assert.throws(() => checkAppPath(link), /never an installed app/);
});

test("the release download lock serializes runs, bounds waits, and frees itself when its holder is killed", async (t) => {
  const lock = join(scratch, "asset.lock");
  const deadline = performance.now() + 30_000;
  const runs = [];
  const locked = (command, { input = "ignore", timeout = 20 } = {}) => {
    const log = join(scratch, `lock-${runs.length}.log`);
    const fd = openSync(log, "w");
    try {
      const child = spawn("bash", ["-c", '. "$1" && with_file_lock "$2" bash -c "$3"', "_", join(here, "lib.sh"), lock, command], {
        stdio: [input, fd, fd],
        detached: true,
        env: { ...process.env, ARDIA_LAB_LOCK_TIMEOUT_SECONDS: String(timeout) },
      });
      const run = { child, log, error: null };
      child.once("error", (error) => { run.error = error; });
      runs.push(run);
      return run;
    } finally {
      closeSync(fd);
    }
  };
  const waitFor = async (run, pattern) => {
    const { child, log } = run;
    while (performance.now() < deadline) {
      if (run.error) throw run.error;
      const output = readFileSync(log, "utf8");
      if (pattern?.test(output)) return output;
      if (child.exitCode !== null || child.signalCode !== null) {
        if (pattern) assert.match(output, pattern);
        return output;
      }
      await delay(15, undefined, { signal: t.signal });
    }
    assert.fail(`timed out waiting for ${pattern ?? "lock command exit"}:\n${readFileSync(log, "utf8")}`);
  };
  const exited = async (run, code, signal = null) => {
    const output = await waitFor(run);
    assert.deepEqual([run.child.exitCode, run.child.signalCode], [code, signal], output);
    return output;
  };
  const hold = () => locked("echo held; read -r line || :", { input: "pipe" });
  try {
    const first = hold();
    await waitFor(first, /^held$/m);
    const second = locked("echo second");
    await waitFor(second, /for another run to finish/);
    assert.doesNotMatch(readFileSync(second.log, "utf8"), /^second$/m);
    first.child.stdin.destroy();
    await exited(first, 0);
    assert.match(await exited(second, 0), /^second$/m);

    const holder = hold();
    await waitFor(holder, /^held$/m);
    const expired = await exited(locked("echo unexpected", { timeout: 1 }), 1);
    assert.match(expired, /timed out after 1s waiting for asset\.lock/);
    assert.doesNotMatch(expired, /^unexpected$/m);
    for (const invalid of ["0", "1.5", "soon", "100000001"]) {
      const rejected = await exited(locked("echo unexpected", { timeout: invalid }), 1);
      assert.match(rejected, /ARDIA_LAB_LOCK_TIMEOUT_SECONDS must be whole seconds/);
      assert.doesNotMatch(rejected, /^unexpected$/m);
    }

    const waiter = locked("echo after-kill");
    await waitFor(waiter, /for another run to finish/);
    process.kill(-holder.child.pid, "SIGKILL");
    await exited(holder, null, "SIGKILL");
    assert.match(await exited(waiter, 0), /^after-kill$/m);

    assert.match(await exited(locked('yes | head -1 >/dev/null; echo "yes-status ${PIPESTATUS[0]}"'), 0), /^yes-status 141$/m);
  } finally {
    const errors = [];
    for (const { child } of runs) {
      child.stdin?.destroy();
      if (!child.pid) continue;
      try {
        process.kill(-child.pid, "SIGKILL");
      } catch (error) {
        if (error.code !== "ESRCH") errors.push(error);
      }
    }
    if (errors.length) throw new AggregateError(errors, "could not clean up lab lock process groups");
  }
});

test("macos-check reads Rosetta translation, the front pid and lipo slices", () => {
  assert.equal(processArch((P_TRANSLATED | 0x4004).toString(16), "arm64"), "x86_64");
  assert.equal(processArch("4004", "arm64"), "arm64");
  assert.equal(processArch("", "arm64"), null);
  assert.equal(frontPid('"Finder" ASN:0x0-0x1: \n    pid = 812 type="Foreground"'), 812);
  assert.equal(frontPid("[ NULL ]"), null);
  assert.deepEqual(sliceArchs("x86_64 arm64\n"), ["x86_64", "arm64"]);
});

test("run-linux.sh validates its sources, modes and release tags before touching a host", () => {
  assert.equal(run("run-linux.sh", []).status, 2);
  assert.match(run("run-linux.sh", ["--release", "v1.0.0", "--package", "/tmp/x.tar.xz"]).stderr, /one of --release and --package/);
  assert.match(run("run-linux.sh", ["--release", "v1.0.0", "--modes", "x11,mir"]).stderr, /comma list of x11 and wayland/);
  assert.match(run("run-linux.sh", ["--release", "nightly"]).stderr, /release tag looks like/);
  assert.match(run("run-linux.sh", ["--package", join(scratch, "missing.tar.xz")]).stderr, /no package/);
  writeFileSync(join(scratch, "build.zip"), "");
  assert.match(run("run-linux.sh", ["--package", join(scratch, "build.zip")]).stderr, /\.tar\.xz, \.deb, \.AppImage or \.rpm/);
});

test("run-linux.sh syncs the smoke scripts to the lab host and forwards the release run there", () => {
  const ssh = stubSsh();
  const out = join(scratch, "linux-out");
  const res = run("run-linux.sh", ["--host", "lab-mac", "--release", "v0.2.51-nightly.3", "--out", out, "--require-ubo"], { PATH: `${ssh.bin}:${process.env.PATH}` });
  assert.equal(res.status, 0, res.stderr);
  const runs = readdirSync(join(ssh.home, "test-lab/runs"));
  assert.equal(runs.length, 1);
  assert.ok(existsSync(join(ssh.home, "test-lab/runs", runs[0], "repo/scripts/linux/smoke-gpui.mjs")));
  const args = ssh.forwarded();
  assert.deepEqual(args.slice(0, 2), ["--out", `test-lab/runs/${runs[0]}/out`]);
  for (const [flag, value] of [["--release", "v0.2.51-nightly.3"], ["--expected-version", "0.2.51-nightly.3"], ["--modes", "x11,wayland"], ["--run-id", runs[0]]]) {
    assert.equal(args[args.indexOf(flag) + 1], value, flag);
  }
  assert.ok(args.includes("--require-ubo"));
  assert.ok(!args.includes("--host"));
});

test("every subset of scripts/ a lab script ships to a remote host can source test-lab/lib.sh", () => {
  const repo = join(here, "../..");
  const shipped = readdirSync(here)
    .filter((name) => name.endsWith(".sh"))
    .flatMap((name) => [...readFileSync(join(here, name), "utf8").matchAll(/tar -C "\$repo_root" -cf - ([^|]+)\|/g)].map((match) => ({ name, paths: match[1].trim().split(/\s+/) })))
    .filter(({ paths }) => paths.some((path) => path === "scripts" || path === "scripts/test-lab"));
  assert.ok(shipped.length >= 3, JSON.stringify(shipped));
  for (const { name, paths } of shipped) {
    const remote = mkdtempSync(join(scratch, "shipped-"));
    const pack = spawnSync("bash", ["-c", 'tar -C "$1" -cf - "${@:3}" | tar -C "$2" -xf -', "_", repo, remote, ...paths], { encoding: "utf8" });
    assert.equal(pack.status, 0, pack.stderr);
    const source = spawnSync("bash", ["-euc", '. "$1/scripts/test-lab/lib.sh"; echo sourced', "_", remote], { encoding: "utf8" });
    assert.equal(source.stdout.trim(), "sourced", `${name} ships ${paths.join(" ")}: ${source.stderr}`);
  }
});

test("status.sh reports a remote host from the scripts it ships there", () => {
  const bin = mkdtempSync(join(scratch, "status-ssh-"));
  writeFileSync(join(bin, "ssh"), '#!/bin/bash\ncd "$(dirname "$0")" && HOME="$PWD" exec bash -c "${@: -1}"\n');
  chmodSync(join(bin, "ssh"), 0o755);
  const res = run("status.sh", ["lab-mac"], { PATH: `${bin}:${process.env.PATH}` });
  assert.equal(res.status, 0, res.stderr);
  assert.doesNotMatch(res.stdout, /"reachable":false/);
  assert.ok(JSON.parse(res.stdout.trim().split("\n").at(-1)).host);
});

test("a hostile package name never reaches a remote shell as code", () => {
  const ssh = stubSsh();
  const dir = mkdtempSync(join(scratch, "pkg-"));
  const name = "Bob's x'$(touch PWNED)'`touch PWNED2` ; rm -rf ~.tar.xz";
  writeFileSync(join(dir, name), "package bytes");
  const res = run("run-linux.sh", ["--host", "lab-mac", "--package", join(dir, name), "--out", join(scratch, "hostile-out")], { PATH: `${ssh.bin}:${process.env.PATH}` });
  assert.equal(res.status, 0, res.stderr);
  const runs = readdirSync(join(ssh.home, "test-lab/runs"));
  const args = ssh.forwarded();
  assert.equal(args[args.indexOf("--package") + 1], `test-lab/runs/${runs[0]}/package.tar.xz`);
  assert.ok(!existsSync(join(ssh.home, "test-lab/runs", runs[0], "package.tar.xz")), "cleanup removed the staged package");
  for (const where of [ssh.home, ssh.bin, here]) assert.ok(!existsSync(join(where, "PWNED")) && !existsSync(join(where, "PWNED2")));
  assert.ok(existsSync(join(ssh.home, "test-lab/runs", runs[0], "repo")));
  assert.match(run("run-linux.sh", ["--release", "v1.0.0", "--run-id", "a;b"]).stderr, /holds only letters, digits/);
});

test("run-macos.sh takes exactly one source and a known architecture", () => {
  assert.equal(run("run-macos.sh", []).status, 2);
  assert.equal(run("run-macos.sh", ["--release", "v1.0.0", "--dmg", "/tmp/a.dmg"]).status, 2);
  assert.match(run("run-macos.sh", ["--release", "v1.0.0", "--arch", "ppc"]).stderr, /arm64 or x86_64/);
  assert.match(run("run-macos.sh", ["--app", join(scratch, "Nope.app")]).stderr, /no app bundle/);
});

test("run-macos.sh forwards an x86_64 dmg run to the lab host under a fixed remote name", () => {
  const ssh = stubSsh();
  const dir = mkdtempSync(join(scratch, "dmg-"));
  const dmg = join(dir, "it's x'$(touch PWNED)'.dmg");
  writeFileSync(dmg, "dmg bytes");
  const res = run("run-macos.sh", ["--host", "lab-mac", "--dmg", dmg, "--arch", "x86_64", "--expected-version", "0.2.51", "--out", join(scratch, "mac-out")], { PATH: `${ssh.bin}:${process.env.PATH}` });
  assert.equal(res.status, 0, res.stderr);
  const runs = readdirSync(join(ssh.home, "test-lab/runs"));
  const args = ssh.forwarded();
  assert.equal(args[args.indexOf("--arch") + 1], "x86_64");
  assert.equal(args[args.indexOf("--dmg") + 1], `test-lab/runs/${runs[0]}/input.dmg`);
  assert.equal(args[args.indexOf("--expected-version") + 1], "0.2.51");
  assert.ok(!existsSync(join(ssh.home, "test-lab/runs", runs[0], "repo")), "cleanup removed the synced scripts");
  for (const where of [ssh.home, ssh.bin, here]) assert.ok(!existsSync(join(where, "PWNED")));
});

test("win11-vm.sh status is valid JSON whatever the VM name holds", () => {
  const res = run("win11-vm.sh", ["status"], { ARDIA_LAB_WIN_VM: 'odd "name\\', ARDIA_LAB_WIN_ROOT: mkdtempSync(join(scratch, "win-")) });
  assert.equal(res.status, 0, res.stderr);
  const status = JSON.parse(res.stdout);
  assert.equal(status.vm, 'odd "name\\');
  assert.equal(status.running, false);
  assert.equal(status.vnc, false);
  assert.equal(status.windows_iso, null);
});

test("win11-vm.sh renders a complete autounattend.xml with escaped values", () => {
  const res = run("win11-vm.sh", ["render", "p&ss<word>", "1"], { ARDIA_LAB_WIN_USER: "lab" });
  assert.equal(res.status, 0, res.stderr);
  const xml = res.stdout;
  assert.doesNotMatch(xml, /@[A-Z_]+@/);
  assert.match(xml, /<Value>p&amp;ss&lt;word&gt;<\/Value>/);
  assert.match(xml, /<Name>lab<\/Name>/);
  assert.match(xml, /BypassTPMCheck \/t REG_DWORD \/d 1/);
  assert.match(xml, /<HideEULAPage>true<\/HideEULAPage>/);
  assert.equal((xml.match(/NetKVM\\w11\\ARM64/g) ?? []).length, 8);
  assert.match(xml, /lab-firstlogon\.ps1/);
  assert.equal((xml.match(/<settings /g) ?? []).length, 3);
});

test("win11-vm.sh run puts the current lab key on the unattend disc, and only when it changed", () => {
  const root = mkdtempSync(join(scratch, "win-key-"));
  const [bin, vm, key] = [join(root, "bin"), join(root, "vm"), join(root, "lab_key")];
  mkdirSync(bin);
  mkdirSync(join(vm, "unattend"), { recursive: true });
  writeFileSync(join(vm, "disk.qcow2"), "");
  writeFileSync(join(vm, "unattend/authorized_keys"), "ssh-ed25519 OLD vm-tests\n");
  writeFileSync(`${key}.pub`, "ssh-ed25519 NEW ardia-test-lab-vm\n");
  writeFileSync(join(bin, "hdiutil"), `#!/bin/sh\necho made >>"${root}/discs"\ntouch "${vm}/unattend.iso"\n`);
  chmodSync(join(bin, "hdiutil"), 0o755);
  const boot = () => run("win11-vm.sh", ["run"], { ARDIA_LAB_WIN_ROOT: root, ARDIA_LAB_WIN_DIR: vm, ARDIA_LAB_WIN_KEY: key, PATH: `${bin}:${process.env.PATH}` });
  assert.match(boot().stderr, /if ssh is refused, run lab-ssh-key\.ps1/);
  assert.equal(readFileSync(join(vm, "unattend/authorized_keys"), "utf8"), "ssh-ed25519 NEW ardia-test-lab-vm\n");
  assert.equal(readFileSync(join(vm, "unattend/lab-ssh-key.ps1"), "utf8"), readFileSync(join(here, "win11/lab-ssh-key.ps1"), "utf8"));
  assert.doesNotMatch(boot().stderr, /unattend disc now holds/);
  assert.equal(readFileSync(join(root, "discs"), "utf8"), "made\n");
  rmSync(join(vm, "unattend.iso"));
  assert.match(boot().stderr, /unattend disc now holds/);
  assert.equal(existsSync(join(vm, "unattend.iso")), true);
  assert.match(readFileSync(join(here, "win11/lab-firstlogon.ps1"), "utf8"), /lab-ssh-key\.ps1/);
});

test("win11-vm.sh create refuses a missing or non-ARM64 ISO", () => {
  assert.match(run("win11-vm.sh", ["create", join(scratch, "none.iso")]).stderr, /download Windows 11 ARM64/);
  writeFileSync(join(scratch, "Win11_x64.iso"), "");
  assert.match(run("win11-vm.sh", ["create", join(scratch, "Win11_x64.iso")]).stderr, /doesn't look like an ARM64 ISO/);
});

test("the guest smoke runner and status script print usage", () => {
  assert.equal(run("linux-guest-smoke.sh", ["--package", "/nope"]).status, 2);
  assert.match(run("status.sh", ["--help"]).stdout, /one JSON line per lab Mac/);
  assert.match(run("linux-vm.sh", ["--help"]).stdout, /ssh-config/);
  assert.match(run("linux-guest-provision.sh", ["--help"]).stdout, /Rosetta/);
});

test("lab host aliases come from the caller, never from the repo", () => {
  const pick = (value, env = {}) => spawnSync("bash", ["-c", `. "${join(here, "lib.sh")}"; lab_host "$1"`, "_", value], { encoding: "utf8", env: { ...process.env, ARDIA_LAB_HOST: "", ...env } }).stdout.trim();
  assert.equal(pick(""), "local");
  assert.equal(pick("", { ARDIA_LAB_HOST: "lab-a" }), "lab-a");
  assert.equal(pick("lab-b", { ARDIA_LAB_HOST: "lab-a" }), "lab-b");
  assert.equal(pick("localhost"), "local");
  const id = (value) => spawnSync("bash", ["-c", `. "${join(here, "lib.sh")}"; safe_id "$1" test-id`, "_", value], { encoding: "utf8" });
  assert.equal(id("linux-20261207T000000Z-1").stdout, "linux-20261207T000000Z-1\n");
  for (const bad of ["-nnnnnnnnnnnn", "-e", "..", ".hidden", "a/b", "a b", ""]) assert.notEqual(id(bad).status, 0, bad);
  const files = [...readdirSync(here).map((f) => join(here, f)), ...readdirSync(join(here, "win11")).map((f) => join(here, "win11", f)), join(here, "../../.agents/guides/test-lab.md")];
  for (const file of files) {
    if (file.endsWith(".test.mjs") || !statSync(file).isFile()) continue;
    const text = readFileSync(file, "utf8");
    assert.doesNotMatch(text, /\b100\.\d+\.\d+\.\d+\b|\b192\.168\.1\.\d+\b|\.ts\.net\b|(?<![\w-])mini2?(?![\w-])|\/Users\/(?!someone)\w+/i, `${file} names a personal host or home`);
  }
});

test("Linux VM pins regenerated clone keys, quotes spaced paths, and keeps status read-only", async () => {
  const root = mkdtempSync(join(scratch, "vm space-"));
  const bin = join(root, "bin");
  const home = join(root, "home");
  const pins = join(root, "known_hosts");
  const calls = join(root, "calls");
  mkdirSync(bin);
  mkdirSync(join(home, ".ssh"), { recursive: true });
  mkdirSync(pins);
  const vmScript = join(root, "linux-vm.sh");
  writeFileSync(vmScript, readFileSync(join(here, "linux-vm.sh"), "utf8").replace('. "$(dirname "$0")/lib.sh"', `. "${join(here, "lib.sh")}"\nexport PATH="$ARDIA_TEST_TOOL_PATH:$PATH"`));
  chmodSync(vmScript, 0o755);
  const vmRun = (args, env) => spawnSync(vmScript, args, { encoding: "utf8", env: { ...process.env, ...env } });
  const env = { HOME: home, PATH: `${bin}:${process.env.PATH}`, ARDIA_TEST_TOOL_PATH: bin, ARDIA_LAB_ROOT: root, ARDIA_LAB_VM_KEY: join(root, "key space"), ARDIA_LAB_LINUX_VM: "lab" };
  const guest = join(root, "guest");
  mkdirSync(join(guest, "etc/ssh"), { recursive: true });
  const seed = join(root, "seed");
  const generated = spawnSync("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-f", seed]);
  assert.equal(generated.status, 0, generated.stderr?.toString());
  const seedKey = readFileSync(`${seed}.pub`, "utf8").split(" ")[1];
  writeFileSync(join(bin, "tart"), `#!/usr/bin/env python3
import pathlib, shlex, subprocess, sys
args = sys.argv[1:]
guest = ${JSON.stringify(guest)}
with open(${JSON.stringify(calls)}, "a") as log:
    log.write(" ".join(args) + "\\n")
if args[0] == "list":
    print('[{"Name":"lab","State":"running"}]')
elif args[0] == "clone":
    assert pathlib.Path(${JSON.stringify(pins)} + "/lab.regenerate").exists()
    sys.exit(42)
elif args[0] == "ip":
    print("127.0.0.1")
elif args[0] == "exec":
    if args[2] == "cat":
        print(pathlib.Path(guest + "/etc/ssh/ssh_host_ed25519_key.pub").read_text())
    else:
        command = args[-1].replace("/etc/ssh/", shlex.quote(guest + "/etc/ssh") + "/")
        command = command.replace("ssh-keygen -A", "ssh-keygen -A -f " + shlex.quote(guest))
        command = command.replace("(systemctl restart ssh || systemctl restart sshd)", "true")
        sys.exit(subprocess.run(["bash", "-c", command]).returncode)
`);
  chmodSync(join(bin, "tart"), 0o755);
  writeFileSync(join(bin, "ssh"), `#!/bin/bash
printf '%s\\n' "$@" >>"${calls}"
`);
  chmodSync(join(bin, "ssh"), 0o755);
  const status = vmRun(["status"], env);
  assert.equal(status.status, 0, status.stderr);
  assert.equal(JSON.parse(status.stdout).ssh, false);
  assert.doesNotMatch(readFileSync(calls, "utf8"), /exec/);
  const interrupted = vmRun(["up"], env);
  assert.equal(interrupted.status, 42, interrupted.stderr);
  assert.ok(existsSync(join(pins, "lab.regenerate")));
  const keys = [];
  for (const vm of ["lab", "lab2"]) {
    for (const suffix of ["", ".pub"]) writeFileSync(join(guest, `etc/ssh/ssh_host_ed25519_key${suffix}`), readFileSync(`${seed}${suffix}`));
    writeFileSync(join(pins, `${vm}.regenerate`), "");
    const connect = vmRun(["ssh", "true"], { ...env, ARDIA_LAB_LINUX_VM: vm });
    assert.equal(connect.status, 0, connect.stderr);
    const pinned = readFileSync(join(pins, vm), "utf8").trim().split(" ");
    assert.deepEqual(pinned.slice(0, 2), [vm, "ssh-ed25519"]);
    assert.notEqual(pinned[2], seedKey);
    keys.push(pinned[2]);
    assert.ok(!existsSync(join(pins, `${vm}.regenerate`)));
  }
  assert.notEqual(keys[0], keys[1]);
  rmSync(join(pins, "lab"));
  writeFileSync(join(pins, "lab.regenerate"), "");
  const simultaneous = () => new Promise((resolve, reject) => {
    const child = spawn(vmScript, ["ssh", "true"], { env: { ...process.env, ...env } });
    let stderr = "";
    child.stdout.resume();
    child.stderr.on("data", (chunk) => { stderr += chunk; });
    child.on("error", reject);
    child.on("close", (code) => code === 0 ? resolve() : reject(new Error(stderr)));
  });
  await Promise.all([simultaneous(), simultaneous(), simultaneous(), simultaneous()]);
  assert.equal(readFileSync(join(pins, "lab"), "utf8").trim().split(" ")[2], readFileSync(join(guest, "etc/ssh/ssh_host_ed25519_key.pub"), "utf8").split(" ")[1]);
  const log = readFileSync(calls, "utf8");
  assert.ok(log.indexOf("ssh-keygen -A") < log.indexOf("cat /etc/ssh/ssh_host_ed25519_key.pub"));
  assert.match(log, /UserKnownHostsFile="/);
  assert.equal((log.match(/ssh-keygen -A/g) ?? []).length, 3);
  const proxyBin = join(root, "proxy-bin");
  mkdirSync(proxyBin);
  writeFileSync(join(proxyBin, "nc"), '#!/bin/sh\nprintf "%s\\n" "$*"\n');
  chmodSync(join(proxyBin, "nc"), 0o755);
  const config = join(home, ".ssh/config");
  writeFileSync(config, "ServerAliveInterval 17\nHost *\n  StrictHostKeyChecking no\n  UserKnownHostsFile /dev/null\n");
  for (let attempt = 0; attempt < 2; attempt++) {
    const result = vmRun(["ssh-config"], env);
    assert.equal(result.status, 0, result.stderr);
    const effective = spawnSync("/usr/bin/ssh", ["-G", "-F", config, "linux-vm"], { encoding: "utf8" });
    assert.equal(effective.status, 0, effective.stderr);
    assert.match(effective.stdout, /stricthostkeychecking true/);
    const proxy = effective.stdout.split("\n").find((line) => line.startsWith("proxycommand ")).slice("proxycommand ".length);
    const proxied = spawnSync("/bin/sh", ["-c", proxy], { encoding: "utf8", env: { ...process.env, PATH: `${proxyBin}:/usr/bin:/bin` } });
    assert.equal(proxied.status, 0, proxied.stderr);
    assert.equal(proxied.stderr, "");
    assert.equal(proxied.stdout.trim(), "127.0.0.1 22");
    const other = spawnSync("/usr/bin/ssh", ["-G", "-F", config, "other"], { encoding: "utf8" });
    assert.match(other.stdout, /serveraliveinterval 17/);
    assert.ok(effective.stdout.includes(`userknownhostsfile ${join(pins, "lab")}`), effective.stdout);
    assert.ok(effective.stdout.includes(`identityfile ${env.ARDIA_LAB_VM_KEY}`));
    assert.equal((readFileSync(config, "utf8").match(/Host linux-vm/g) ?? []).length, 1);
  }
  const deadline = spawnSync("python3", ["-I", "-c", `import pathlib, subprocess, tempfile, sys, time
from unittest.mock import patch
source = pathlib.Path(sys.argv[1]).read_text().split("<<'PIN'\\n", 1)[1].split('\\nPIN', 1)[0]
clock = [0]
budgets = []
def run(args, **kwargs):
    budgets.append(kwargs['timeout'])
    if len(budgets) == 1:
        clock[0] += 5
        return subprocess.CompletedProcess(args, 1, '', '')
    clock[0] += kwargs['timeout']
    raise subprocess.TimeoutExpired(args, kwargs['timeout'])
with tempfile.TemporaryDirectory() as scratch, patch.object(sys, 'argv', ['pin', 'lab', scratch + '/pin']), patch.object(time, 'monotonic', lambda: clock[0]), patch.object(time, 'sleep', lambda seconds: clock.__setitem__(0, clock[0] + seconds)), patch.object(subprocess, 'run', run):
    try:
        exec(compile(source, 'pin', 'exec'))
    except SystemExit as error:
        assert '120 s' in str(error)
assert budgets == [120, 113], budgets
assert clock[0] == 120
clock[0] = 0
def failed_regeneration(args, **kwargs):
    clock[0] += kwargs['timeout']
    raise subprocess.CalledProcessError(1, args, stderr="sudo: password required")
with tempfile.TemporaryDirectory() as scratch, patch.object(sys, 'argv', ['pin', 'lab', scratch + '/pin']), patch.object(time, 'monotonic', lambda: clock[0]), patch.object(time, 'sleep', lambda seconds: clock.__setitem__(0, clock[0] + seconds)), patch.object(subprocess, 'run', failed_regeneration):
    pathlib.Path(scratch + '/pin.regenerate').touch()
    try:
        exec(compile(source, 'pin', 'exec'))
    except SystemExit as error:
        assert 'sudo: password required' in str(error)
    else:
        raise AssertionError("regeneration unexpectedly succeeded")
print('PASS injected clock: 5s lookup + 2s sleep leaves 113s; blocked lookup expires at total 120s')
`, join(here, "linux-vm.sh")], { encoding: "utf8" });
  assert.equal(deadline.status, 0, deadline.stderr);
});
