import assert from "node:assert/strict";
import { test } from "node:test";
import { VOICES } from "./voices.ts";

test("X testimonials link directly to a unique source post by the displayed author", () => {
  const posts = new Set<string>();
  for (const voice of VOICES.filter(v => v.source === "x")) {
    const url = new URL(voice.href);
    assert.equal(url.origin, "https://x.com");
    assert.equal(url.search, "");
    assert.equal(url.hash, "");
    const [, author, kind, id] = url.pathname.split("/");
    assert.equal(voice.handle, `@${author}`);
    assert.equal(kind, "status");
    assert.match(id, /^\d+$/);
    assert.ok(!posts.has(id));
    posts.add(id);
  }
});
