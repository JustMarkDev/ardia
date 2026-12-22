import { spawnSync } from "node:child_process";
import { setTimeout as delay } from "node:timers/promises";

const run = (command, args) => spawnSync(command, args, { encoding: "utf8", timeout: 20_000, maxBuffer: 64 * 1024 * 1024 });

function isRunning(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
}

function processTree(root, exec) {
  const tree = [root];
  for (let i = 0; i < tree.length; i += 1) {
    const children = exec("pgrep", ["-P", String(tree[i])]);
    if (children.error || children.status > 1) throw new Error(`pgrep failed for process ${tree[i]}: ${children.error?.message ?? children.stderr.trim()}`);
    tree.push(...children.stdout.trim().split("\n").filter(Boolean).map(Number));
  }
  return tree;
}

export async function openFilesOfTree(root, { attempts = 5, pause = 200, exec = run, running = isRunning } = {}) {
  let problem = "";
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    if (attempt) await delay(pause);
    if (!running(root)) throw new Error(`process ${root} is gone, so its open files can't be listed`);
    const tree = processTree(root, exec);
    const listed = exec("lsof", ["-p", tree.join(","), "-Fn"]);
    if (listed.error) throw new Error(`lsof failed: ${listed.error.message}`);
    const lines = listed.stdout.split("\n");
    const answered = new Set(lines.filter((line) => /^p\d+$/.test(line)).map((line) => Number(line.slice(1))));
    const unread = tree.filter((pid) => !answered.has(pid) && (pid === root || running(pid)));
    if (!unread.length) return { files: lines.filter((line) => line.startsWith("n/")).map((line) => line.slice(1)), processes: answered.size };
    problem = `lsof exited ${listed.status} without listing running processes ${unread.join(", ")}: ${listed.stderr.trim().slice(0, 300)}`;
  }
  throw new Error(problem);
}
