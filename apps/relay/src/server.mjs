import { createRelayServer } from "./relay.mjs";

const port = Number(process.env.PORT || 8787);
const host = process.env.RELAY_HOST || "127.0.0.1";
const relay = createRelayServer();

relay.server.listen(port, host, () => {
  process.stdout.write(`ardia-relay listening on ${host}:${port}\n`);
});

const stop = () => {
  relay.closeAll();
  relay.server.close(() => process.exit(0));
};

process.once("SIGTERM", stop);
process.once("SIGINT", stop);
