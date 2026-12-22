import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const repo = join(dirname(fileURLToPath(import.meta.url)), "../..");
const SCRIPT = "scripts/mobile/build-android-core.sh";
const COPIED = [SCRIPT, "scripts/lib/cargo-path.sh", "scripts/ci/rustup.sh", "packages/mobile-core/android/core.properties", "packages/mobile-core/android/uniffi.toml"];
const HOST_RUST_ENV = new Set(["CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "RUSTC", "RUSTC_WRAPPER", "CARGO", "HOMEBREW_PREFIX"]);
const onUnix = { skip: process.platform === "win32" && "the lock tests spawn POSIX shell fixtures" };

const FAKE_CARGO = String.raw`#!/bin/bash
step="$1"
printf '%s %s\n' "$BUILD_LABEL" "$step" >>"$MARKERS/log"
printf '%s\n' "$$" >"$MARKERS/$BUILD_LABEL.$step.pid"
if [[ "$HOLD_AT" == "$step" ]]; then
  while [[ ! -e "$MARKERS/$BUILD_LABEL.release" ]] && (( SECONDS < 60 )); do
    sleep 0.02
  done
fi
case "$step" in
  tree) echo "ardia-mobile v0.1.0 ($PWD/crates/ardia-mobile)" ;;
  rustc)
    case "$(uname -s)" in Darwin) name=libardia_mobile.dylib ;; *) name=libardia_mobile.so ;; esac
    lib="$CARGO_TARGET_DIR/debug/$name"
    mkdir -p "$CARGO_TARGET_DIR/debug"
    echo "$BUILD_LABEL" >"$lib"
    : >"$CARGO_TARGET_DIR/debug/libardia_mobile.d"
    printf '{"reason":"compiler-artifact","target":{"name":"ardia_mobile"},"filenames":["%s"]}\n' "$lib"
    ;;
  run)
    while (($#)) && [[ "$1" != --out-dir ]]; do shift; done
    mkdir -p "$2/com/ardia/mobile"
    echo "class Core" >"$2/com/ardia/mobile/ardia_mobile.kt"
    ;;
esac
`;

function writeTool(file, body) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, body);
  chmodSync(file, 0o755);
}

async function until(what, condition, ms = 15000) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    const value = condition();
    if (value) return value;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  assert.fail(`timed out waiting for ${what}`);
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

function sandbox(t, { script } = {}) {
  const work = realpathSync(mkdtempSync(join(tmpdir(), "android-core-lock-")));
  const checkout = join(work, "checkout");
  for (const file of COPIED) {
    mkdirSync(dirname(join(checkout, file)), { recursive: true });
    copyFileSync(join(repo, file), join(checkout, file));
  }
  if (script) writeFileSync(join(checkout, SCRIPT), script);
  chmodSync(join(checkout, SCRIPT), 0o755);
  for (const file of ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates/ardia-mobile/src/lib.rs"]) {
    mkdirSync(dirname(join(checkout, file)), { recursive: true });
    writeFileSync(join(checkout, file), "");
  }
  const bin = join(work, "bin");
  writeTool(join(bin, "cargo"), FAKE_CARGO);
  writeTool(join(bin, "rustc"), '#!/bin/bash\necho "rustc 1.0.0 (fake)"\n');
  writeTool(join(bin, "rustup"), `#!/bin/bash\n[[ "$1" == which ]] && echo "${bin}/$2"\nexit 0\n`);
  const markers = join(work, "markers");
  const scratch = join(work, "tmp");
  const home = join(work, "home");
  for (const dir of [markers, scratch, home]) mkdirSync(dir, { recursive: true });
  const hostEnv = Object.fromEntries(Object.entries(process.env).filter(([name]) => !HOST_RUST_ENV.has(name)));
  const module = join(checkout, "packages/mobile-core/android");
  const builds = [];
  const box = {
    module,
    work,
    lock: join(module, ".core.lockf"),
    build(label, { holdAt = "" } = {}) {
      const child = spawn(join(checkout, SCRIPT), ["--host-only"], {
        cwd: checkout,
        stdio: ["ignore", "pipe", "pipe"],
        env: {
          ...hostEnv,
          HOME: home,
          PATH: `${bin}:${process.env.PATH}`,
          CARGO_TARGET_DIR: join(work, "target"),
          TMPDIR: scratch,
          MARKERS: markers,
          BUILD_LABEL: label,
          HOLD_AT: holdAt,
          RUST_TOOLCHAIN_RETRY_DELAYS: "",
        },
      });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (chunk) => (stdout += chunk));
      child.stderr.on("data", (chunk) => (stderr += chunk));
      const exited = new Promise((resolve) => child.on("exit", (code, signal) => resolve({ code, signal, stdout, stderr })));
      const handle = { label, child, exited, stderr: () => stderr };
      builds.push(handle);
      return handle;
    },
    release(label) {
      writeFileSync(join(markers, `${label}.release`), "");
    },
    stepPid(label, step) {
      const file = join(markers, `${label}.${step}.pid`);
      return existsSync(file) ? Number(readFileSync(file, "utf8").trim()) : 0;
    },
    labels() {
      const log = join(markers, "log");
      return existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").map((line) => line.split(" ")[0]) : [];
    },
  };
  t.after(async () => {
    for (const { label } of builds) box.release(label);
    for (const { child, exited } of builds) {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
      await exited;
    }
    for (const { label } of builds) {
      for (const step of ["tree", "rustc", "run"]) {
        const pid = box.stepPid(label, step);
        if (pid && alive(pid)) process.kill(pid, "SIGKILL");
      }
    }
    rmSync(work, { recursive: true, force: true });
  });
  return box;
}

async function finishes(handle, ms = 15000) {
  let timer;
  const result = await Promise.race([
    handle.exited,
    new Promise((resolve) => (timer = setTimeout(() => resolve(null), ms))),
  ]);
  clearTimeout(timer);
  if (!result) {
    handle.child.kill("SIGKILL");
    assert.fail(`build ${handle.label} still ran after ${ms} ms: ${handle.stderr()}`);
  }
  assert.equal(result.code, 0, `build ${handle.label} failed: ${result.stderr}`);
  return result;
}

function contiguous(labels) {
  const seen = [];
  for (const label of labels) {
    if (seen.at(-1) === label) continue;
    assert.ok(!seen.includes(label), `build ${label} ran again after another build started: ${labels.join(" ")}`);
    seen.push(label);
  }
  return seen;
}

for (const holdAt of ["tree", "rustc", "run"]) {
  test(`a SIGKILLed build frees the lock at once, even while its cargo ${holdAt} outlives it (#12208)`, onUnix, async (t) => {
    const box = sandbox(t);
    const first = box.build("a", { holdAt });
    const orphan = await until(`build a to reach cargo ${holdAt}`, () => box.stepPid("a", holdAt));
    first.child.kill("SIGKILL");
    await first.exited;
    assert.ok(alive(orphan), `build a's cargo ${holdAt} should still be running`);

    const nextBuild = box.build("b");
    const next = await finishes(nextBuild);
    assert.doesNotMatch(next.stderr, /waiting for another Android core build/);
    assert.match(next.stdout, /^built /m);
    assert.ok(existsSync(box.lock), "the lock file stays in the checkout so a waiter never locks a fresh inode");
    assert.equal(readFileSync(box.lock, "utf8").trim(), String(nextBuild.child.pid));
  });
}

test("a .core.lock folder an older build left behind is ignored, even naming a live pid (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  mkdirSync(join(box.module, ".core.lock"));
  writeFileSync(join(box.module, ".core.lock/pid"), `${process.pid}\n`);
  writeFileSync(join(box.module, ".core.lock.break"), "");
  const result = await finishes(box.build("a"), 8000);
  assert.doesNotMatch(result.stderr, /waiting for another Android core build/);
  assert.match(result.stdout, /^built /m);
});

test("a pidless .core.lock folder fresh from a killed build is ignored without a grace wait (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  mkdirSync(join(box.module, ".core.lock"));
  const started = Date.now();
  const result = await finishes(box.build("a"), 8000);
  assert.doesNotMatch(result.stderr, /waiting for another Android core build/);
  assert.ok(Date.now() - started < 8000);
});

test("a symlink at the lock path is refused and its target is never created or truncated (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  const precious = join(box.work, "precious.txt");
  writeFileSync(precious, "keep me\n");
  symlinkSync(precious, box.lock);
  const refused = await box.build("a").exited;
  assert.equal(refused.code, 1, refused.stderr);
  assert.match(refused.stderr, /refusing the Android core build lock .*\.core\.lockf: it isn't a regular file/);
  assert.equal(readFileSync(precious, "utf8"), "keep me\n");
  assert.deepEqual(box.labels(), [], "nothing builds without the lock");

  rmSync(box.lock);
  const missing = join(box.work, "planted.txt");
  symlinkSync(missing, box.lock);
  const dangling = await box.build("b").exited;
  assert.equal(dangling.code, 1, dangling.stderr);
  assert.ok(!existsSync(missing), "a dangling symlink's target is never created");
  assert.ok(lstatSync(box.lock).isSymbolicLink());

  rmSync(box.lock);
  mkdirSync(box.lock);
  const folder = await box.build("c").exited;
  assert.equal(folder.code, 1, folder.stderr);
  assert.match(folder.stderr, /it isn't a regular file/);
});

test("a second build waits for a live one and runs only after it finishes (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  const first = box.build("a", { holdAt: "tree" });
  await until("build a to take the lock", () => box.stepPid("a", "tree"));
  const second = box.build("b");
  await until("build b to wait on the lock", () => /waiting for another Android core build \(pid (\d+)\)/.exec(second.stderr()));
  assert.match(second.stderr(), new RegExp(`waiting for another Android core build \\(pid ${first.child.pid}\\) under ${box.lock.replace(/[.]/g, "\\.")}`));
  assert.equal(box.stepPid("b", "tree"), 0, "build b must not start while build a holds the lock");
  box.release("a");
  await finishes(first);
  await finishes(second);
  assert.deepEqual(contiguous(box.labels()), ["a", "b"]);
});

test("parallel builds of one checkout never overlap (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  const labels = ["a", "b", "c", "d", "e", "f"];
  const builds = labels.map((label) => box.build(label));
  for (const handle of builds) await finishes(handle, 30000);
  assert.deepEqual(contiguous(box.labels()).sort(), labels);
});

test("the Windows branch keeps Git Bash path mapping, NDK wrappers, dep-info parsing and host artifact naming", () => {
  const script = readFileSync(join(repo, SCRIPT), "utf8");
  assert.match(script, /MINGW\*\|MSYS\*\|CYGWIN\*\) host_tag=windows-x86_64; windows=1/);
  assert.match(script, /cygpath -m "\$1"/);
  assert.match(script, /linker="\$toolchain\/bin\/\$\(clang_for "\$triple"\)\.cmd"/);
  assert.match(script, /cc="\$toolchain\/bin\/clang\$exe"/);
  assert.match(script, /cxx="\$toolchain\/bin\/clang\+\+\$exe"/);
  assert.match(script, /ar="\$toolchain\/bin\/llvm-ar\$exe"/);
  assert.match(script, /ranlib="\$toolchain\/bin\/llvm-ranlib\$exe"/);
  assert.match(script, /cflags="--target=\$\{triple\}\$\{min_sdk\}/);
  assert.match(script, /host_lib=ardia_mobile\.dll/);
  assert.match(script, /tr '\\\\' '\/' \| sed -n "s\|\.\*\(/);
  assert.match(script, /sed -E 's\|\^\(\[A-Za-z\]:\/\)\?\[\^:\]\*: \*\|\|'/);
  const strip = script.indexOf('host_artifact="${host_artifact%$\'\\r\'}"');
  const convert = script.indexOf('host_artifact="$(native_path "$host_artifact")"');
  assert.ok(strip > 0, "the host artifact strips a trailing CR from python3 on Windows");
  assert.ok(convert > strip, "the host artifact is stripped before native_path conversion");
  assert.match(script, /bindgen_config="\$\(native_path "\$module\/uniffi\.toml"\)"/);
  assert.match(script, /bindgen_lib="\$\(native_path "\$source_lib"\)"/);
});

test("the Windows Android build inputs check out with LF line endings", () => {
  const files = [
    "apps/android/gradlew",
    "packages/mobile-core/android/core.properties",
    "packages/mobile-core/android/uniffi.toml",
    "scripts/ci/rustup.sh",
    "scripts/lib/cargo-path.sh",
    "scripts/mobile/build-android-core.sh",
  ];
  for (const file of files) {
    const result = spawnSync("git", ["check-attr", "eol", "--", file], { cwd: repo, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), `${file}: eol: lf`);
  }
});

test("every long cargo or rustup step closes the lock fd so an orphan never holds the lock", () => {
  const script = readFileSync(join(repo, SCRIPT), "utf8");
  assert.doesNotMatch(script, /\$\(source_hash\)/);
  assert.match(script, /host_artifact="\$\(exec 9<&-; cargo rustc/);
  for (const line of script.split("\n").filter((text) => /scripts\/ci\/rustup\.sh target add|-Wl,-soname,libardia_mobile\.so|--out-dir "\$work\/kotlin"/.test(text))) {
    assert.match(line, /9<&-$/, line);
  }
  assert.doesNotMatch(script, /\.core\.lock(?!f)|\/tmp\/ardia-android-core/);
  assert.doesNotMatch(script, /(?<![<\d])>{1,2}\s*"\$lock"/, "the pid goes through the locked fd, never a reopened path");
});
