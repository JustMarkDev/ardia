import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { test } from "node:test";
import { openFilesOfTree } from "./open-files.mjs";

const listing = (...pids) => pids.flatMap((pid) => [`p${pid}`, "fcwd", `n/files/${pid}`, "n->0x1"]).join("\n");
const machine = ({ children = { 10: [11, 12] }, lsof }) => {
  const calls = [];
  return {
    calls,
    exec: (command, args) => {
      if (command === "pgrep") {
        const found = children[args[1]] || [];
        return { status: found.length ? 0 : 1, stdout: found.join("\n"), stderr: "" };
      }
      calls.push(args[1]);
      return { stderr: "", ...lsof(calls.length) };
    },
  };
};

test("a helper that exits while files are listed is left out, and the rest still count", async () => {
  const { calls, exec } = machine({ lsof: () => ({ status: 1, stdout: listing(10, 11) }) });
  const seen = await openFilesOfTree(10, { exec, running: (pid) => pid !== 12, pause: 0 });
  assert.deepEqual(seen, { files: ["/files/10", "/files/11"], processes: 2 });
  assert.deepEqual(calls, ["10,11,12"]);
});

test("a running process lsof skipped is asked about again, a bounded number of times", async () => {
  const recovers = machine({ lsof: (call) => (call < 3 ? { status: 1, stdout: listing(10, 11) } : { status: 0, stdout: listing(10, 11, 12) }) });
  assert.equal((await openFilesOfTree(10, { exec: recovers.exec, running: () => true, pause: 0 })).processes, 3);
  assert.equal(recovers.calls.length, 3);
  const never = machine({ lsof: () => ({ status: 1, stdout: "", stderr: "lsof: denied" }) });
  await assert.rejects(openFilesOfTree(10, { exec: never.exec, running: () => true, pause: 0, attempts: 4 }), /running processes 10, 11, 12: lsof: denied/);
  assert.equal(never.calls.length, 4);
});

test("an app that has quit fails instead of reading as no open files", async () => {
  const { exec } = machine({ lsof: () => ({ status: 1, stdout: listing(11) }) });
  await assert.rejects(openFilesOfTree(10, { exec, running: (pid) => pid !== 10, pause: 0 }), /process 10 is gone/);
});

test("real lsof lists a live process beside one that has exited", { skip: Boolean(spawnSync("lsof", ["-v"]).error) }, async (t) => {
  const gone = spawn(process.execPath, ["-e", ""]);
  await once(gone, "exit");
  const child = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000); console.log('up')"], { stdio: ["ignore", "pipe", "ignore"] });
  t.after(() => child.kill("SIGKILL"));
  await once(child.stdout, "data");
  const exec = (command, args) => (command === "pgrep" ? { status: args[1] === String(child.pid) ? 0 : 1, stdout: args[1] === String(child.pid) ? String(gone.pid) : "", stderr: "" } : spawnSync(command, args, { encoding: "utf8" }));
  assert.equal(exec("lsof", ["-p", `${child.pid},${gone.pid}`, "-Fn"]).status, 1);
  const seen = await openFilesOfTree(child.pid, { exec });
  assert.equal(seen.processes, 1);
  assert.ok(seen.files.length > 0);
});
