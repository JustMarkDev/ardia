import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { JSDOM } from "jsdom";

function readXml(path) {
  const xml = readFileSync(new URL(path, import.meta.url), "utf8");
  return new JSDOM(xml, { contentType: "application/xml" }).window.document;
}

const policy = readXml("../android/app/src/main/res/xml/network_security_config.xml");

function trustSources(config) {
  const anchors = config.querySelectorAll(":scope > trust-anchors > certificates");
  return Array.from(anchors, (anchor) => anchor.getAttribute("src")).sort();
}

test("Android trusts system and user CAs and preserves HTTP browsing", () => {
  const android = "http://schemas.android.com/apk/res/android";
  const manifest = readXml("../android/app/src/main/AndroidManifest.xml");
  const app = manifest.querySelector("manifest > application");
  assert.equal(app.getAttributeNS(android, "networkSecurityConfig"), "@xml/network_security_config");

  const base = policy.querySelector("network-security-config > base-config");
  assert.deepEqual(trustSources(base), ["system", "user"]);

  const native = readXml("../../../packages/phone/android/src/main/AndroidManifest.xml");
  const http = native.querySelector("manifest > application").getAttributeNS(android, "usesCleartextTraffic");
  assert.equal(http, "true");
  assert.equal(base.getAttribute("cleartextTrafficPermitted"), http);
});

test("Android requires HTTPS and system CAs for account, sync, telemetry and release domains", () => {
  const configs = policy.querySelectorAll("domain-config");
  assert.equal(configs.length, 1);
  const [services] = configs;
  assert.equal(services.parentElement, policy.documentElement);
  assert.equal(services.getAttribute("cleartextTrafficPermitted"), "false");
  assert.deepEqual(trustSources(services), ["system"]);

  const domains = services.querySelectorAll(":scope > domain");
  for (const domain of domains) assert.equal(domain.getAttribute("includeSubdomains"), "true", domain.textContent);
  assert.deepEqual(Array.from(domains, (domain) => domain.textContent.trim()).sort(), [
    "ardia.dev",
    "chatgpt.com",
    "github.com",
    "googleapis.com",
    "openai.com",
    "release-assets.githubusercontent.com",
  ]);
});
