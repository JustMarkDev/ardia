import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { requirePackage } from "./lib/packages.cjs";

const YAML = requirePackage("yaml");

test("the logs pipeline batches once in the ClickHouse sending queue", () => {
  const config = YAML.parse(readFileSync(new URL("../infra/telemetry/collector/config.yaml", import.meta.url), "utf8"));
  const { processors, exporters } = config.service.pipelines.logs;
  assert.ok(exporters.includes("clickhouse"));
  assert.ok(!processors.some((id) => /^(batch|queue_batch)(\/|$)/.test(id)));
  const queue = config.exporters.clickhouse.sending_queue;
  assert.equal(queue.enabled, true);
  assert.equal(queue.sizer, "items");
  assert.equal(queue.batch.min_size, 2000);
  assert.equal(queue.batch.flush_timeout, "2s");
  assert.ok(queue.queue_size >= queue.batch.min_size);
});
