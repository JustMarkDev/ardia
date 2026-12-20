import { constants } from "node:os";
import { isAlive } from "../../lib/pid.mjs";

export function stopApps(apps, { termMs = 15_000, killMs = 5_000, pollMs = 200 } = {}) {
  const known = new Map();
  const pids = () => [...apps].flatMap((app) => {
    let fresh = [];
    try {
      fresh = app.ownPids().map((p) => p.pid);
    } catch {}
    known.set(app, [...new Set([...fresh, ...(known.get(app) ?? [app.pid])])].filter(isAlive));
    return known.get(app);
  });
  const sleeper = new Int32Array(new SharedArrayBuffer(4));
  let remaining = pids();
  for (const [signal, ms] of [["SIGTERM", termMs], ["SIGKILL", killMs]]) {
    const signalled = new Set();
    const deadline = performance.now() + ms;
    for (;;) {
      for (const pid of remaining) if (!signalled.has(pid)) {
        signalled.add(pid);
        try {
          process.kill(pid, signal);
        } catch {}
      }
      if (!remaining.length || performance.now() >= deadline) break;
      Atomics.wait(sleeper, 0, 0, Math.min(pollMs, deadline - performance.now()));
      remaining = pids();
    }
  }
  return remaining;
}

export function onCancel(stop) {
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"])
    process.on(signal, () => {
      try {
        stop(signal);
      } finally {
        process.exit(128 + constants.signals[signal]);
      }
    });
}
