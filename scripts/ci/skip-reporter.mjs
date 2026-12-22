export default async function* skips(events) {
  for await (const { type, data } of events) {
    if (type === "test:pass" && data.skip !== undefined) yield `${JSON.stringify({ name: data.name, reason: data.skip === true ? "" : String(data.skip) })}\n`;
  }
}
