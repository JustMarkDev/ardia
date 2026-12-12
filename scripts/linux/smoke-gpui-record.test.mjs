import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { RECORDER_LOG, XVFB_ARGS, XVFB_SCREEN, clientEnv, finishRecording, mp4Verdict, onPath, parseArgs, recorderCommand, recordingSlot, runSmoke, startRecorder, startSway, within } from "./smoke-gpui.mjs";
import { alive, blankScreen, fakeApp, makeTempDir, paintedScreen, script, waylandApp, waylandOptions, withEnv } from "./smoke-gpui-fixtures.mjs";

function smokeApp(dir) {
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), fakeApp(), "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  return join(dir, "app");
}

function atom(type, body) {
  const header = Buffer.alloc(8);
  header.writeUInt32BE(8 + body.length, 0);
  header.write(type, 4, "latin1");
  return Buffer.concat([header, body]);
}

const reaped = (pid) => spawnSync("ps", ["-p", String(pid)]).status !== 0;

const FTYP = atom("ftyp", Buffer.from("isom\0\0\x02\0isomiso2avc1mp41", "latin1"));
const MDAT = atom("mdat", Buffer.alloc(64, 7));
const MOOV = atom("moov", atom("mvhd", Buffer.alloc(100)));

function fakeRecorder(dir, { mode = "finish", trace = join(dir, "recorder.trace"), name = "recorder" } = {}) {
  return script(join(dir, name), `import { appendFileSync, writeFileSync } from "node:fs";
const args = process.argv.slice(2);
const file = args.at(-1);
const mode = ${JSON.stringify(mode)};
const atom = (type, body) => {
  const header = Buffer.alloc(8);
  header.writeUInt32BE(8 + body.length, 0);
  header.write(type, 4, "latin1");
  return Buffer.concat([header, body]);
};
writeFileSync(${JSON.stringify(join(dir, `${name}.json`))}, JSON.stringify({ pid: process.pid, args, env: { DISPLAY: process.env.DISPLAY ?? null, XAUTHORITY: process.env.XAUTHORITY ?? null, WAYLAND_DISPLAY: process.env.WAYLAND_DISPLAY ?? null, XDG_RUNTIME_DIR: process.env.XDG_RUNTIME_DIR ?? null } }));
if (mode === "early") {
  console.error("cannot open the display");
  process.exit(1);
}
process.on("SIGINT", () => {
  appendFileSync(${JSON.stringify(trace)}, "recorder SIGINT\\n");
  if (mode === "ignore") return;
  if (mode !== "unfinished" && mode !== "silent") appendFileSync(file, atom("moov", atom("mvhd", Buffer.alloc(100))));
  console.error("Exiting normally, received signal 2.");
  process.exit(255);
});
if (mode === "dies") process.on("SIGUSR2", () => process.exit(3));
if (mode !== "silent") writeFileSync(file, Buffer.concat([atom("ftyp", Buffer.from("isom\\0\\0\\x02\\0isomiso2avc1mp41", "latin1")), atom("mdat", Buffer.alloc(64, 7))]));
appendFileSync(${JSON.stringify(trace)}, "recorder start\\n");
setInterval(() => {}, 60000);
`);
}

test("parseArgs takes --record and leaves it off by default", () => {
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out"]).record, false);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--record", "--wayland"]).record, true);
});

test("the recorder films sway's output with wf-recorder and the Xvfb screen with ffmpeg x11grab at its full size", () => {
  assert.deepEqual(recorderCommand({ wayland: { output: "HEADLESS-1" }, file: "/o/wayland-smoke.mp4" }), { tool: "wf-recorder", args: ["-D", "-r", "30", "-x", "yuv420p", "-c", "libx264", "-p", "preset=ultrafast", "-o", "HEADLESS-1", "-f", "/o/wayland-smoke.mp4"] });
  assert.equal(XVFB_ARGS.at(-1), `-screen 0 ${XVFB_SCREEN.width}x${XVFB_SCREEN.height}x24`);
  const x11 = recorderCommand({ display: ":99", size: XVFB_SCREEN, file: "/o/x11-smoke.mp4", ffmpeg: "/usr/bin/ffmpeg" });
  assert.equal(x11.tool, "/usr/bin/ffmpeg");
  assert.deepEqual(x11.args, ["-nostdin", "-hide_banner", "-loglevel", "warning", "-y", "-f", "x11grab", "-framerate", "30", "-video_size", "1280x1024", "-i", ":99", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "/o/x11-smoke.mp4"]);
  assert.equal(recorderCommand({ display: ":0", file: "/o/x.mp4" }).args.includes("-video_size"), false);
  assert.throws(() => recorderCommand({ display: "", file: "/o/x.mp4" }), /no X display to record/);
});

test("an MP4 passes only when it starts with ftyp and holds video data and the moov atom its recorder writes on a clean stop", (t) => {
  const dir = makeTempDir(t);
  const write = (name, ...parts) => {
    writeFileSync(join(dir, name), Buffer.concat(parts));
    return join(dir, name);
  };
  const good = mp4Verdict(write("good.mp4", FTYP, MDAT, MOOV));
  assert.equal(good.ok, true, good.why);
  assert.deepEqual(good.atoms, ["ftyp", "mdat", "moov"]);
  const large = Buffer.alloc(16);
  large.writeUInt32BE(1, 0);
  large.write("mdat", 4, "latin1");
  large.writeBigUInt64BE(16n + 32n, 8);
  assert.equal(mp4Verdict(write("large.mp4", FTYP, large, Buffer.alloc(32, 1), MOOV)).ok, true);
  const open = Buffer.alloc(8);
  open.write("mdat", 4, "latin1");
  assert.match(mp4Verdict(write("open.mp4", FTYP, open, Buffer.alloc(40, 1))).why, /open\.mp4 has no moov atom, so the recorder never finalized it \(ftyp, mdat\)/);
  assert.match(mp4Verdict(write("unfinished.mp4", FTYP, MDAT)).why, /no moov atom/);
  assert.match(mp4Verdict(write("empty.mp4")).why, /empty\.mp4 is empty/);
  assert.match(mp4Verdict(join(dir, "missing.mp4")).why, /missing\.mp4 was never written/);
  assert.match(mp4Verdict(write("cut.mp4", FTYP, MDAT, MOOV.subarray(0, 20))).why, /cut\.mp4 is cut short: the moov atom at byte \d+ claims 116 bytes/);
  assert.match(mp4Verdict(write("bare.mp4", FTYP, atom("mdat", Buffer.alloc(0)), MOOV)).why, /holds no video data/);
  assert.match(mp4Verdict(write("noftyp.mp4", MDAT, MOOV)).why, /does not start with an ftyp atom \(mdat, moov\)/);
});

test("a recorder is found on PATH or by its path, and only when it can run", (t) => {
  const dir = makeTempDir(t);
  const tool = fakeRecorder(dir, { name: "wf-recorder" });
  writeFileSync(join(dir, "ffmpeg"), "not executable");
  assert.equal(onPath("wf-recorder", `/nonexistent:${dir}`), tool);
  assert.equal(onPath(tool, ""), tool);
  assert.equal(onPath("ffmpeg", dir), null);
  assert.equal(onPath(join(dir, "missing"), dir), null);
});

function recordedX11Options(dir, out, ffmpeg) {
  return { app: smokeApp(dir), pkg: null, out, expectedVersion: null, timeoutSeconds: 15, requireUbo: false, layoutOnly: false, xvfb: false, noSandbox: false, debugger: join(dir, "no-gdb"), sampleScreen: paintedScreen, record: true, ffmpeg };
}

test("--record films the X11 smoke with ffmpeg on Ardia's display and finalizes the MP4 before quit", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  withEnv(t, { DISPLAY: ":42", XAUTHORITY: join(dir, "xauth") });
  const trace = join(dir, "app/lib/ardia/chrome.trace");
  mkdirSync(join(dir, "app/lib/ardia"), { recursive: true });
  const ffmpeg = fakeRecorder(dir, { name: "ffmpeg", trace });
  const res = await runSmoke(recordedX11Options(dir, out, ffmpeg));
  assert.equal(res.ok, true, res.results.join("\n"));
  const seen = JSON.parse(readFileSync(join(dir, "ffmpeg.json"), "utf8"));
  assert.deepEqual(seen.args.slice(seen.args.indexOf("-i"), seen.args.indexOf("-i") + 2), ["-i", ":42"]);
  assert.equal(seen.args.includes("-video_size"), false);
  assert.equal(seen.args.at(-1), join(out, "x11-smoke.mp4"));
  assert.deepEqual([seen.env.DISPLAY, seen.env.XAUTHORITY], [":42", join(dir, "xauth")]);
  const steps = readFileSync(trace, "utf8").trim().split("\n");
  assert.ok(steps.indexOf("recorder SIGINT") >= 0 && steps.indexOf("recorder SIGINT") < steps.indexOf("quit"), steps.join(", "));
  assert.equal(mp4Verdict(join(out, "x11-smoke.mp4")).ok, true);
  assert.equal(alive(seen.pid), false);
  assert.match(readFileSync(join(out, RECORDER_LOG), "utf8"), /Exiting normally, received signal 2/);
  const summary = readFileSync(join(out, "smoke-gpui.md"), "utf8");
  assert.match(summary, /PASS  recording: ffmpeg saved x11-smoke\.mp4 \(1 KB: ftyp, mdat, moov\)\nPASS  quit -> exited cleanly with code 0/);
});

test("without --record no recorder runs and no MP4 is written", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const ffmpeg = fakeRecorder(dir, { name: "ffmpeg" });
  const res = await runSmoke({ ...recordedX11Options(dir, out, ffmpeg), record: false });
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.equal(existsSync(join(dir, "ffmpeg.json")), false);
  assert.equal(existsSync(join(out, "x11-smoke.mp4")), false);
  assert.equal(existsSync(join(out, RECORDER_LOG)), false);
  assert.equal(res.results.some((line) => line.includes("recording")), false);
});

test("--record on Wayland films sway's output with wf-recorder over sway's own display", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  const runtime = waylandApp(dir, procRoot);
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  const wfRecorder = fakeRecorder(dir, { name: "wf-recorder", trace: join(runtime, "chrome.trace") });
  const res = await runSmoke({ ...waylandOptions(dir, out, procRoot), record: true, wfRecorder });
  assert.equal(res.ok, true, res.results.join("\n"));
  const seen = JSON.parse(readFileSync(join(dir, "wf-recorder.json"), "utf8"));
  assert.deepEqual(seen.args.slice(-4), ["-o", "HEADLESS-1", "-f", join(out, "wayland-smoke.mp4")]);
  assert.ok(seen.args.includes("-D"), seen.args.join(" "));
  assert.equal(seen.env.WAYLAND_DISPLAY, "wayland-1");
  assert.equal(seen.env.DISPLAY, null);
  const sway = JSON.parse(readFileSync(join(dir, "sway.json"), "utf8"));
  assert.equal(seen.env.XDG_RUNTIME_DIR, sway.env.XDG_RUNTIME_DIR);
  const steps = readFileSync(join(runtime, "chrome.trace"), "utf8").trim().split("\n");
  assert.ok(steps.indexOf("recorder SIGINT") >= 0 && steps.indexOf("recorder SIGINT") < steps.indexOf("quit"), steps.join(", "));
  assert.equal(alive(seen.pid), false);
  assert.ok(res.results.includes("PASS  recording: wf-recorder saved wayland-smoke.mp4 (1 KB: ftyp, mdat, moov)"), res.results.join("\n"));
});

test("--record without the recorder installed fails before Ardia starts", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  await assert.rejects(runSmoke(recordedX11Options(dir, out, join(dir, "no-ffmpeg"))), /--record needs .*no-ffmpeg, which is not on PATH \(install the no-ffmpeg package\)/);
  assert.equal(existsSync(join(dir, "app/lib/ardia/chrome.trace")), false);
  const res = await runSmoke({ ...recordedX11Options(dir, out, join(dir, "no-ffmpeg")), layoutOnly: true });
  assert.ok(res.results.includes("SKIP  recording -> --layout-only launches nothing to film"), res.results.join("\n"));
});

test("a recorder that won't stop on SIGINT is killed and fails the smoke, and one that never finalizes fails it too", async (t) => {
  for (const [mode, pattern] of [
    ["ignore", /recording: ffmpeg did not finish x11-smoke\.mp4 within 0\.3 s of SIGINT and was killed/],
    ["unfinished", /recording: x11-smoke\.mp4 has no moov atom, so the recorder never finalized it \(ftyp, mdat\) \(recorder\.log: Exiting normally, received signal 2\.\)/],
    ["dies", /recording: ffmpeg stopped on its own before the smoke finished \(code=3, signal=null\)/],
  ]) {
    const dir = makeTempDir(t);
    const out = join(dir, "out");
    withEnv(t, { DISPLAY: ":42" });
    const ffmpeg = fakeRecorder(dir, { name: "ffmpeg", mode });
    const options = { ...recordedX11Options(dir, out, ffmpeg), recorderStopMs: 300 };
    if (mode === "dies") options.sampleScreen = async () => {
      const { pid } = JSON.parse(readFileSync(join(dir, "ffmpeg.json"), "utf8"));
      process.kill(pid, "SIGUSR2");
      const until = Date.now() + 10_000;
      while (!reaped(pid) && Date.now() < until) await new Promise((settle) => setTimeout(settle, 20));
      return paintedScreen();
    };
    await assert.rejects(runSmoke(options), pattern);
    const seen = JSON.parse(readFileSync(join(dir, "ffmpeg.json"), "utf8"));
    assert.equal(alive(seen.pid), false, mode);
    const report = JSON.parse(readFileSync(join(out, "results.json"), "utf8"));
    assert.equal(report.ok, false);
    assert.ok(report.results.some((line) => line.startsWith("FAIL  ") && pattern.test(line)), report.results.join("\n"));
  }
});

test("a recorder that can't start fails the smoke with what it said", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  withEnv(t, { DISPLAY: ":42" });
  const ffmpeg = fakeRecorder(dir, { name: "ffmpeg", mode: "early" });
  await assert.rejects(runSmoke(recordedX11Options(dir, out, ffmpeg)), /recording: ffmpeg stopped before it started recording \(code=1, signal=null\): cannot open the display/);
});

test("a recorder that never opens its MP4 is stopped and fails the smoke before Ardia is driven", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  withEnv(t, { DISPLAY: ":42" });
  const ffmpeg = fakeRecorder(dir, { name: "ffmpeg", mode: "silent" });
  await assert.rejects(runSmoke({ ...recordedX11Options(dir, out, ffmpeg), recorderStartMs: 300 }), /recording: ffmpeg did not open x11-smoke\.mp4 within 0\.3 s of starting \(recorder\.log[^)]*\)$/);
  assert.equal(spawnSync("pgrep", ["-f", ffmpeg]).status, 1, `${ffmpeg} outlived the failed start`);
  assert.equal(existsSync(join(out, "x11-smoke.mp4")), false);
});

test("the recorder is ready only once it has opened its MP4, so a stop right after start always reaches its SIGINT handler", async (t) => {
  const dir = makeTempDir(t);
  const trace = join(dir, "recorder.trace");
  const tool = fakeRecorder(dir);
  const file = join(dir, "clip.mp4");
  const recording = await startRecorder({ tool, args: ["-f", file], env: process.env, file, log: join(dir, RECORDER_LOG), startMs: 60_000 });
  assert.equal(existsSync(file), true);
  assert.equal(await finishRecording(recording, { strict: true }), "PASS  recording: recorder saved clip.mp4 (1 KB: ftyp, mdat, moov)");
  assert.deepEqual(readFileSync(trace, "utf8").trim().split("\n"), ["recorder start", "recorder SIGINT"]);
});

test("a smoke that fails mid-run still stops the recorder and keeps the finalized MP4 of the failure", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  withEnv(t, { DISPLAY: ":42" });
  const ffmpeg = fakeRecorder(dir, { name: "ffmpeg" });
  await assert.rejects(runSmoke({ ...recordedX11Options(dir, out, ffmpeg), sampleScreen: blankScreen, paintSeconds: 1 }), /the loaded page never reached the screen/);
  const seen = JSON.parse(readFileSync(join(dir, "ffmpeg.json"), "utf8"));
  assert.equal(alive(seen.pid), false);
  assert.equal(mp4Verdict(join(out, "x11-smoke.mp4")).ok, true);
  const report = JSON.parse(readFileSync(join(out, "results.json"), "utf8"));
  const fail = report.results.findIndex((line) => line.startsWith("FAIL  "));
  assert.ok(fail >= 0 && report.results[fail + 1] === "INFO  recording: ffmpeg saved x11-smoke.mp4 (1 KB: ftyp, mdat, moov)", report.results.join("\n"));
});

test("stopping a recording twice sends one SIGINT and reports the same result", async (t) => {
  const dir = makeTempDir(t);
  const trace = join(dir, "recorder.trace");
  const tool = fakeRecorder(dir);
  const file = join(dir, "clip.mp4");
  const recording = await startRecorder({ tool, args: ["-f", file], env: process.env, file, log: join(dir, RECORDER_LOG) });
  const [first, second] = await Promise.all([recording.stop(), recording.stop()]);
  assert.deepEqual(first, second);
  assert.deepEqual(readFileSync(trace, "utf8").trim().split("\n"), ["recorder start", "recorder SIGINT"]);
  assert.equal(await finishRecording(recording, { strict: true }), "PASS  recording: recorder saved clip.mp4 (1 KB: ftyp, mdat, moov)");
});

test("SIGTERM to the smoke mid-run still stops the recorder with SIGINT and keeps its finalized MP4", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const tools = join(dir, "tools");
  mkdirSync(tools);
  const trace = join(dir, "recorder.trace");
  fakeRecorder(tools, { name: "ffmpeg", trace });
  const smoke = spawn(process.execPath, [new URL("./smoke-gpui.mjs", import.meta.url).pathname, "--app", smokeApp(dir), "--out", out, "--no-xvfb", "--no-features", "--record", "--timeout-seconds", "60"], {
    env: { ...process.env, PATH: `${tools}:${process.env.PATH}`, DISPLAY: ":42" },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const exited = once(smoke, "exit");
  const until = Date.now() + 20_000;
  while (!(existsSync(trace) && readFileSync(trace, "utf8").includes("recorder start")) && Date.now() < until) await new Promise((settle) => setTimeout(settle, 50));
  assert.ok(existsSync(trace), "the recorder never started");
  const { pid } = JSON.parse(readFileSync(join(tools, "ffmpeg.json"), "utf8"));
  smoke.kill("SIGTERM");
  const [code, signal] = await exited;
  assert.deepEqual([code, signal], [143, null]);
  assert.equal(alive(pid), false, `the recorder ${pid} outlived the interrupted smoke`);
  assert.deepEqual(readFileSync(trace, "utf8").trim().split("\n"), ["recorder start", "recorder SIGINT"]);
  assert.equal(mp4Verdict(join(out, "x11-smoke.mp4")).ok, true);
  const report = readFileSync(join(out, "smoke-gpui.md"), "utf8").split("\n");
  const interrupted = report.indexOf("FAIL  interrupted by SIGTERM");
  assert.ok(interrupted >= 0 && report.indexOf("INFO  recording: ffmpeg saved x11-smoke.mp4 (1 KB: ftyp, mdat, moov)", interrupted) > interrupted, report.join("\n"));
});

const installed = (...tools) => tools.every((tool) => spawnSync("sh", ["-c", `command -v ${tool}`]).status === 0);
const REAL_RECORDER = installed("xvfb-run", "ffmpeg", "ffprobe");
const REAL_WF_RECORDER = installed("sway", "swaymsg", "wf-recorder", "ffprobe");

async function film(file, ms) {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    assert.ok(existsSync(file), `the recorder never created ${file}`);
    await new Promise((settle) => setTimeout(settle, 100));
  }
}

function probed(file) {
  const res = spawnSync("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,pix_fmt,r_frame_rate", "-of", "csv=p=0", file], { encoding: "utf8" });
  assert.equal(res.status, 0, `ffprobe could not read ${file}: ${res.stderr || res.error?.message}`);
  return res.stdout.trim();
}

test("on a real Xvfb, ffmpeg films the display and SIGINT leaves an MP4 with its moov atom", { skip: !REAL_RECORDER && "needs xvfb-run, ffmpeg and ffprobe (the Linux workflow installs them)" }, async (t) => {
  const dir = makeTempDir(t);
  const server = spawn("xvfb-run", ["-a", "-n", String(400 + (process.pid % 300)), "-s", XVFB_ARGS.at(-1), "sh", "-c", 'echo "$DISPLAY $XAUTHORITY"; exec sleep 60'], { detached: true, stdio: ["ignore", "pipe", "ignore"] });
  t.after(() => {
    try {
      process.kill(-server.pid, "SIGTERM");
    } catch {}
  });
  server.stdout.setEncoding("utf8");
  let said = "";
  server.stdout.on("data", (chunk) => {
    said += chunk;
  });
  const until = Date.now() + 20_000;
  while (!said.includes("\n") && Date.now() < until) await new Promise((settle) => setTimeout(settle, 50));
  const [display, xauthority] = said.trim().split(" ");
  assert.match(display ?? "", /^:\d+$/, `xvfb-run said '${said}'`);
  const file = join(dir, "x11-smoke.mp4");
  const { tool, args } = recorderCommand({ display, size: XVFB_SCREEN, file });
  const recording = await startRecorder({ tool, args, env: { ...process.env, DISPLAY: display, XAUTHORITY: xauthority }, file, log: join(dir, RECORDER_LOG) });
  await film(file, 1_500);
  assert.match(await finishRecording(recording, { strict: true }), /^PASS  recording: ffmpeg saved x11-smoke\.mp4 \(\d+ KB: ftyp, .*mdat.*moov/);
  assert.equal(probed(file), "1280,1024,yuv420p,30/1");
});

test("on a real headless sway, wf-recorder films the still output and stops on SIGINT, before the stop grace runs out and it is killed, with a playable MP4", { skip: !REAL_WF_RECORDER && "needs sway, swaymsg, wf-recorder and ffprobe (the Linux workflow installs them)" }, async (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "run");
  const sway = await startSway(runtime);
  t.after(async () => {
    await sway.stop();
    rmSync(runtime, { recursive: true, force: true });
  });
  const file = join(dir, "wayland-smoke.mp4");
  const { tool, args } = recorderCommand({ wayland: { output: sway.output.name }, file });
  const recording = await startRecorder({ tool, args, env: clientEnv(sway), file, log: join(dir, RECORDER_LOG) });
  spawnSync("swaymsg", ["-s", sway.ipc, "output", "*", "bg", "#ff00ff", "solid_color"], { env: clientEnv(sway) });
  await film(file, 2_000);
  assert.match(await finishRecording(recording, { strict: true }), /^PASS  recording: wf-recorder saved wayland-smoke\.mp4 \(\d+ KB: ftyp, .*mdat.*moov/);
  assert.match(probed(file), /^1280,1024,yuvj?420p,30\/1$/);
});

test("a teardown settle while the strict settle before quit is still stopping the recorder waits for that stop, which only the strict caller reports", async () => {
  const results = [];
  let release;
  let stops = 0;
  const stopped = new Promise((done) => {
    release = done;
  });
  const recording = {
    name: "ffmpeg",
    file: "/nonexistent/x11-smoke.mp4",
    log: "/nonexistent/recorder.log",
    stop: () => {
      stops += 1;
      return stopped;
    },
  };
  const slot = recordingSlot(results);
  slot.hold(recording);
  const strict = slot.settle(true);
  let teardownDone = false;
  const teardown = slot.settle(false).then(() => {
    teardownDone = true;
  });
  await new Promise((settle) => setImmediate(settle));
  assert.equal(teardownDone, false);
  release({ early: false, killed: false });
  await assert.rejects(strict, /recording: x11-smoke\.mp4 was never written/);
  await teardown;
  assert.equal(teardownDone, true);
  assert.equal(stops, 1);
  assert.deepEqual(results, []);
  await slot.settle(false);
  assert.deepEqual(results, []);
});

test("a recorder that failed to start leaves the slot empty, and one the slot no longer holds is not dropped", async () => {
  const results = [];
  const slot = recordingSlot(results);
  const first = { name: "a", file: "/nonexistent/a.mp4", log: "/nonexistent/a.log", stop: async () => ({ early: true, why: "code=1, signal=null" }) };
  const second = { ...first, name: "b" };
  slot.hold(first);
  slot.release(second);
  await slot.settle(false);
  assert.deepEqual(results, ["INFO  recording: a stopped on its own before the smoke finished (code=1, signal=null) (recorder.log)"]);
  slot.hold(second);
  slot.release(second);
  await slot.settle(false);
  assert.equal(results.length, 1);
});

test("Ardia exiting while the smoke looks for its X display to record reports the exit, not a recording fault", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  withEnv(t, { DISPLAY: "" });
  const options = recordedX11Options(dir, out, fakeRecorder(dir, { name: "ffmpeg" }));
  const runtime = join(dir, "app/lib/ardia");
  writeFileSync(join(runtime, "chrome"), `#!/usr/bin/env node
const net = require("node:net");
const path = require("node:path");
net.createServer(() => process.exit(3)).listen(path.join(process.env.ARDIA_DATA_DIR, "ArdiaControl.sock"));
`, "utf8");
  const error = await runSmoke(options).then(() => null, (failure) => failure);
  assert.match(error?.message ?? "", /^Ardia exited early \(code=3, signal=null\) while waiting for the X display Ardia runs on, to record it$/);
  assert.equal(existsSync(join(dir, "ffmpeg.json")), false);
});

test("a recorder that stops at once leaves no stop or startup timer keeping the smoke's process alive", async (t) => {
  const dir = makeTempDir(t);
  const tool = fakeRecorder(dir);
  const file = join(dir, "clip.mp4");
  const timers = () => process.getActiveResourcesInfo().filter((kind) => kind === "Timeout").length;
  const before = timers();
  const recording = await startRecorder({ tool, args: ["-f", file], env: process.env, file, log: join(dir, RECORDER_LOG), startMs: 60_000 });
  assert.equal(await finishRecording(recording, { strict: true, graceMs: 60_000 }), "PASS  recording: recorder saved clip.mp4 (1 KB: ftyp, mdat, moov)");
  assert.equal(timers(), before);
  assert.equal(await within(Promise.resolve("done"), 60_000), "done");
  assert.equal(timers(), before);
});
