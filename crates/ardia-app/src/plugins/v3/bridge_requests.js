const pending = new Map();
let nextId = 1;
const finish = (id, ok, value) => {
  const waiting = pending.get(id);
  if (!waiting) return;
  pending.delete(id);
  if (ok) waiting.resolve(value);
  else waiting.reject(new Error(value || "the plugin refused the request"));
};
const disconnect = (owner) => {
  for (const [id, waiting] of pending) {
    if (!owner || waiting.owner === owner) finish(id, false, "the plugin bridge disconnected");
  }
};
const request = (topic, payload, source, send, owner) => new Promise((resolve, reject) => {
  if (pending.size >= MAX_PENDING) throw new Error("the plugin bridge queue is full");
  const id = nextId++;
  pending.set(id, { resolve, reject, owner });
  try {
    const frame = { type: "request", id, topic: String(topic), payload: payload === undefined ? null : payload, source };
    if (send(frame) === false) finish(id, false, "the plugin bridge queue is full");
  } catch (error) {
    pending.delete(id);
    reject(error);
  }
});
