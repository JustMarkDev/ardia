import { setTimeout as sleep } from "node:timers/promises";

export const START_LIMIT_MS = 90_000;

export const stillStarting = (error) => error?.code === "failed" && /Ardia didn't answer in time/.test(String(error.message ?? ""));

export const statusReady = (status) => Boolean(status && status.started === true && typeof status.windows === "number" && status.windows >= 1);

export async function waitForStart({ connect, request, protocol, alive = () => {}, now = Date.now, wait = sleep, everyMs = 200, limitMs = START_LIMIT_MS, deadline = now() + limitMs }) {
  let reached = "no control socket yet";
  const until = async (attempt) => {
    for (;;) {
      alive();
      const found = await attempt();
      if (found) return found;
      if (now() >= deadline) throw new Error(`Ardia didn't finish starting in time (${reached})`);
      await wait(everyMs);
    }
  };
  const ask = async (method, params) => {
    try {
      return await request(method, params);
    } catch (error) {
      if (!stillStarting(error)) throw error;
      reached = `${method} is still waiting for an answer`;
      return null;
    }
  };
  if (connect) await until(connect);
  reached = "connected, no hello yet";
  const hello = await until(() => ask("hello", { protocol }));
  if (hello.app !== "Ardia") throw new Error(`hello returned ${JSON.stringify(hello)}`);
  const status = await until(async () => {
    const seen = await ask("status", {});
    if (seen) reached = `last status: ${JSON.stringify(seen)}`;
    return statusReady(seen) ? seen : null;
  });
  return { hello, status };
}
