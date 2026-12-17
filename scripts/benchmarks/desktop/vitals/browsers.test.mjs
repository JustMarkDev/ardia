import test from "node:test";
import assert from "node:assert/strict";
import { adapters, detect, launchOptions, selectBrowsers } from "./browsers.mjs";

test("adapter discovery only offers installed builds and honors tagged overrides", () => {
  assert.equal(Object.keys(adapters).length, 6);
  assert.equal(detect("chrome", "darwin", () => true), "/Applications/Google Chrome.app");
  assert.equal(detect("brave", "linux", (s) => s === "/opt/bin/brave", "/bin:/opt/bin"), "/opt/bin/brave");
  assert.equal(detect("dia", "linux", () => true), undefined);
  const find = (name) => ({ ardia: "/a", helium: "/h" })[name];
  assert.deepEqual(selectBrowsers([], "dev", find), { ardia: "/a" });
  assert.deepEqual(selectBrowsers(["ardia-current=/b"], "release", find), { "ardia-current": "/b", helium: "/h" });
  assert.throws(() => selectBrowsers(["../bad=/app"], "dev"));
  assert.throws(() => selectBrowsers(["chrome=/a", "chrome=/b"], "dev"), /duplicate/);
});

test("all browsers use isolated profiles and leave extensions enabled", () => {
  for (const name of Object.keys(adapters)) {
    const { args, env } = launchOptions(name, "/work", 9393, { platform: "linux" });
    assert.equal(env.HOME, "/work");
    assert.equal(env.XDG_CONFIG_HOME, "/work/.config");
    assert.ok(args.includes("--remote-debugging-port=9393"));
    assert.ok(args.some((arg) => arg.startsWith("--user-data-dir=/work/")));
    assert.ok(!args.includes("--disable-extensions"));
    if (name === "ardia") {
      assert.equal(env.ARDIA_DATA_DIR, "/work/data");
      assert.equal(env.ARDIA_BACKGROUND, "1");
    }
  }
  const link = "http://page21.localhost:123/story/21";
  assert.ok(launchOptions("chrome", "/work", 9393, { platform: "darwin" }).args.includes("--restore-last-session"));
  assert.ok(launchOptions("chrome", "/work", 9393, { platform: "linux", link }).args.includes(link));
});
