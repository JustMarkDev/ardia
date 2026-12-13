import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier.startsWith(".") && !/\.\w+$/.test(specifier)) return nextResolve(`${specifier}.ts`, context);
    return nextResolve(specifier, context);
  },
});

const { SECRETS, SERVICES } = await import("../../shared.ts");
const { SYNC_RELAY_URL, deploy } = await import("../hexclave.deploy.ts");

test("sync relay Hexclave config uses persistent server instances with Postgres and SeaweedFS", () => {
  const config = deploy({
    secret: (name) => `secret:${name}`,
    service: (name) => ({ hostname: () => `${name}.internal` }),
  });
  const relay = config.services[SERVICES.syncRelay];
  assert.equal(relay.type, "server");
  assert.equal(relay.minInstances, 2);
  assert.equal(relay.env.RELAY_PUBLIC_URL, SYNC_RELAY_URL);
  assert.equal(relay.env.PGHOST, `${SERVICES.syncRelayDb}.internal`);
  assert.equal(relay.env.OBJECTS_HOST, `${SERVICES.syncRelayObjects}.internal`);
  assert.equal(relay.env.PGPASSWORD, `secret:${SECRETS.syncRelayPostgresPassword}`);
  assert.equal(relay.env.RELAY_QUOTA_BYTES, String(50 * 1024 * 1024));
  assert.equal(relay.env.RELAY_RETENTION_DAYS, "365");
  assert.equal(relay.env.RELAY_CLIENT_IP_HEADER, "fly-client-ip");
  assert.ok(config.services[SERVICES.syncRelayDb]);
  assert.ok(config.services[SERVICES.syncRelayObjects]);
});
