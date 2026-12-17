import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { join } from "node:path";
import { GpuiControl, gpuiSeedSession, writeGpuiAccess } from "./benchmarks/desktop/gpui-driver.mjs";
import { launch, sleep } from "./lib/instance.mjs";

const app = process.argv[2];
assert(app, "node scripts/password-save-check.mjs <Ardia.app>");
const server = createServer((req, res) => {
  if (req.method === "POST" && req.url === "/login") {
    req.resume();
    return res.writeHead(303, { location: "/done" }).end();
  }
  res.setHeader("Content-Type", "text/html");
  if (req.url === "/done") return res.end("<title>Signed in</title><h1>Signed in</h1>");
  if (req.url !== "/form") return res.writeHead(404).end();
  res.end(`<!doctype html><title>Sign in</title><form action="/login" method="post">
    <input name="username" autocomplete="username" required>
    <input name="password" type="password" autocomplete="current-password" required>
    <button>Sign in</button></form>`);
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const data = mkdtempSync(join(homedir(), ".pw-"));
let instance, control, page;
try {
  writeGpuiAccess(data);
  const session = gpuiSeedSession(`${origin}/form`, { appearance: "light", warnBeforeQuitting: false });
  session.profiles.default.passwordManager = "ardia";
  instance = await launch(app, { data, js: "none", ready: false, onboarded: true, session });
  control = await GpuiControl.open(data);
  page = await instance.page(t => t.url === `${origin}/form` && t.title === "Sign in");
  await page.eval('document.readyState === "complete" || new Promise(resolve => addEventListener("load", () => resolve(true)))');
  const click = async selector => {
    const point = await page.eval(`(() => {
      const box = document.querySelector("${selector}").getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    })()`);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await page.send("Input.dispatchMouseEvent", { type, ...point, button: "left", clickCount: 1 });
    }
  };
  for (const [name, text] of [["username", "tester"], ["password", "sample-pass"]]) {
    await click(`[name=${name}]`);
    await page.send("Input.insertText", { text });
  }
  assert.deepEqual(await control.must("passwords.prompts"), []);
  await click("button");
  const deadline = Date.now() + 10000;
  while (!(await instance.pageTarget(t => t.url === `${origin}/done` && t.title === "Signed in"))) {
    assert(Date.now() < deadline, "The login did not reach the success page");
    await sleep(100);
  }
  for (;;) {
    const result = await control.must("passwords.prompts");
    if (result.length) {
      assert.deepEqual(result.map(({ state, origin, username }) => [state, origin, username]), [["save", origin, "tester"]]);
      break;
    }
    assert(Date.now() < deadline, "No password save offer after successful sign-in");
    await sleep(100);
  }
} finally {
  page?.close();
  control?.close();
  if (instance) await instance.quit().catch(() => instance.kill());
  server.close();
  rmSync(data, { recursive: true, force: true });
}
