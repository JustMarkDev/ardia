import test from "node:test";
import assert from "node:assert/strict";
import { startFixture } from "./fixture.mjs";

test("the deterministic feed hydrates real cards and references local mock ad and analytics scripts", async () => {
  const f = await startFixture();
  const url = f.origin + "/story/2";
  try {
    const first = await (await fetch(url)).text();
    assert.equal(first, await (await fetch(url)).text());
    assert.notEqual(first, await (await fetch(f.origin + "/story/3")).text());
    assert.equal(first.match(/<article>/g).length, 96);
    assert.match(first, /grid-template-columns/);
    assert.match(first, /<figure><svg/);
    assert.match(first, /window.feed/);
    const sources = [...first.matchAll(/async src="([^"]+)"/g)].map((m) => m[1]);
    assert.equal(sources.length, 2);
    for (const src of sources) {
      assert.equal(new URL(src).origin, f.origin);
      const res = await fetch(src);
      assert.match(res.headers.get("Content-Type"), /javascript/);
      assert.match(await res.text(), /window\.(adSlots|trackerEvents)/);
    }
    assert.equal((await fetch(f.origin + "/story/not-a-number")).status, 404);
    assert.notEqual(new URL(f.url(0)).hostname, new URL(f.url(1)).hostname);
  } finally {
    await f.close();
  }
  await assert.rejects(fetch(url), /fetch failed/);
});
