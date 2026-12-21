import assert from "node:assert/strict";
import { createCipheriv, createDecipheriv, createHash, createHmac, hkdfSync, randomBytes } from "node:crypto";
import test from "node:test";
import { createRelayServer } from "../src/relay.mjs";

function deriveKeys(secret, hostId, clientId, sessionId, clientNonce, hostNonce) {
  const salt = Buffer.concat([clientNonce, hostNonce]);
  const info = Buffer.from(`ardia-remote-v1|${hostId}|${clientId}|${sessionId}`, "utf8");
  const okm = Buffer.from(hkdfSync("sha256", secret, salt, info, 64));
  return { c2h: okm.subarray(0, 32), h2c: okm.subarray(32, 64) };
}

function nonceOf(dir, seq) {
  const buf = Buffer.alloc(12);
  buf[0] = dir === "c2h" ? 1 : 2;
  buf.writeBigUInt64BE(BigInt(seq), 4);
  return buf;
}

function aadOf(hostId, clientId, sessionId, dir, seq) {
  return Buffer.from(`ardia-remote-v1|${hostId}|${clientId}|${sessionId}|${dir}|${seq}`, "utf8");
}

function seal(key, hostId, clientId, sessionId, dir, seq, plaintext) {
  const cipher = createCipheriv("aes-256-gcm", key, nonceOf(dir, seq));
  cipher.setAAD(aadOf(hostId, clientId, sessionId, dir, seq));
  const enc = Buffer.concat([cipher.update(Buffer.from(plaintext, "utf8")), cipher.final()]);
  return Buffer.concat([enc, cipher.getAuthTag()]).toString("base64");
}

function open(key, hostId, clientId, sessionId, dir, seq, ctB64) {
  const buf = Buffer.from(ctB64, "base64");
  const tag = buf.subarray(buf.length - 16);
  const enc = buf.subarray(0, buf.length - 16);
  const decipher = createDecipheriv("aes-256-gcm", key, nonceOf(dir, seq));
  decipher.setAAD(aadOf(hostId, clientId, sessionId, dir, seq));
  decipher.setAuthTag(tag);
  return Buffer.concat([decipher.update(enc), decipher.final()]).toString("utf8");
}

function connectWs(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    const queue = [];
    const waiters = [];
    ws.addEventListener("message", (event) => {
      const msg = JSON.parse(String(event.data));
      if (waiters.length > 0) waiters.shift()(msg);
      else queue.push(msg);
    });
    ws.addEventListener("open", () => {
      resolve({
        ws,
        send: (obj) => ws.send(JSON.stringify(obj)),
        next: () =>
          queue.length > 0
            ? Promise.resolve(queue.shift())
            : new Promise((res, rej) => {
                const timer = setTimeout(() => rej(new Error("timed out waiting for ws message")), 3000);
                waiters.push((val) => {
                  clearTimeout(timer);
                  res(val);
                });
              }),
        close: () => ws.close(),
      });
    });
    ws.addEventListener("error", (err) => reject(err));
  });
}

test("relay forwards E2E-encrypted frames without ever seeing plaintext", async () => {
  const seenFrames = [];
  const relay = createRelayServer({ onFrame: (frame) => seenFrames.push(frame) });
  await new Promise((resolve) => relay.server.listen(0, "127.0.0.1", resolve));
  const { port } = relay.server.address();
  try {
    const health = await fetch(`http://127.0.0.1:${port}/healthz`).then((r) => r.json());
    assert.equal(health.ok, true);

    const hostId = "host-test01";
    const clientId = "cli-laptop1";
    const sessionId = "ses-0001";
    const secret = randomBytes(32);
    const hostToken = createHmac("sha256", secret).update(`ardia-remote-v1|host-auth|${hostId}`).digest("base64url");
    const clientAuthToken = createHmac("sha256", secret).update(`ardia-remote-v1|client-auth|${hostId}`).digest("base64url");
    const clientAuthHash = createHash("sha256").update(clientAuthToken, "utf8").digest("hex");

    const host = await connectWs(`ws://127.0.0.1:${port}/v1/host/${hostId}`);
    host.send({ type: "register", hostId, hostToken, clientAuthHash });
    assert.deepEqual(await host.next(), { type: "registered", hostId });

    const badClient = await connectWs(`ws://127.0.0.1:${port}/v1/client/${hostId}`);
    badClient.send({
      type: "join",
      hostId,
      clientId,
      sessionId: "ses-bad1",
      clientAuthToken: "wrong-token-value",
      clientNonce: randomBytes(16).toString("base64url"),
    });
    const badReply = await badClient.next();
    assert.equal(badReply.type, "error");
    assert.equal(badReply.code, "unauthorized");
    badClient.close();

    const client = await connectWs(`ws://127.0.0.1:${port}/v1/client/${hostId}`);
    const clientNonce = randomBytes(16);
    client.send({
      type: "join",
      hostId,
      clientId,
      sessionId,
      clientAuthToken,
      clientNonce: clientNonce.toString("base64url"),
    });
    const joinAtHost = await host.next();
    assert.equal(joinAtHost.type, "join");
    assert.equal(joinAtHost.sessionId, sessionId);

    const hostNonce = randomBytes(16);
    host.send({ type: "ready", sessionId, hostNonce: hostNonce.toString("base64url") });
    const readyAtClient = await client.next();
    assert.equal(readyAtClient.type, "ready");

    const keys = deriveKeys(secret, hostId, clientId, sessionId, clientNonce, hostNonce);
    const secretPlaintext = JSON.stringify({ id: 1, method: "tabs.list", params: { marker: "SUPER_SECRET_COOKIE_FREE" } });
    client.send({
      type: "frame",
      sessionId,
      dir: "c2h",
      seq: 1,
      ct: seal(keys.c2h, hostId, clientId, sessionId, "c2h", 1, secretPlaintext),
    });

    const frameAtHost = await host.next();
    assert.equal(frameAtHost.type, "frame");
    assert.equal(open(keys.c2h, hostId, clientId, sessionId, "c2h", 1, frameAtHost.ct), secretPlaintext);

    const replyPlaintext = JSON.stringify({ id: 1, result: [{ id: "tab-42", title: "Private Dashboard" }] });
    host.send({
      type: "frame",
      sessionId,
      dir: "h2c",
      seq: 1,
      ct: seal(keys.h2c, hostId, clientId, sessionId, "h2c", 1, replyPlaintext),
    });
    const frameAtClient = await client.next();
    assert.equal(open(keys.h2c, hostId, clientId, sessionId, "h2c", 1, frameAtClient.ct), replyPlaintext);

    assert.equal(seenFrames.length, 2);
    const wireDump = JSON.stringify(seenFrames);
    assert.equal(wireDump.includes("SUPER_SECRET_COOKIE_FREE"), false);
    assert.equal(wireDump.includes("Private Dashboard"), false);

    client.close();
    host.close();
  } finally {
    relay.closeAll();
    relay.server.close();
  }
});

test("relay rejects offline host connections", async () => {
  const relay = createRelayServer();
  await new Promise((resolve) => relay.server.listen(0, "127.0.0.1", resolve));
  const { port } = relay.server.address();
  try {
    const client = await connectWs(`ws://127.0.0.1:${port}/v1/client/host-missing`);
    client.send({
      type: "join",
      hostId: "host-missing",
      clientId: "cli-1234",
      sessionId: "ses-1234",
      clientAuthToken: "anything-12345678",
      clientNonce: randomBytes(16).toString("base64url"),
    });
    const reply = await client.next();
    assert.equal(reply.type, "error");
    assert.equal(reply.code, "host_offline");
    client.close();
  } finally {
    relay.closeAll();
    relay.server.close();
  }
});

test("relay rejects malformed URLs, non-string clientAuthHash, TCP EOF, excessive fragments, and closes unregistered peers", async () => {
  const { createConnection } = await import("node:net");
  const { ServerWebSocket } = await import("../src/ws.mjs");
  const relay = createRelayServer();
  await new Promise((resolve) => relay.server.listen(0, "127.0.0.1", resolve));
  const { port } = relay.server.address();
  try {
    const rawResp = await new Promise((resolve, reject) => {
      const sock = createConnection({ host: "127.0.0.1", port }, () => {
        sock.write("GET //[ HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
      });
      let out = "";
      sock.on("data", (d) => {
        out += d.toString("utf8");
      });
      sock.on("end", () => resolve(out));
      sock.on("error", reject);
    });
    assert.match(rawResp, /^HTTP\/1\.1 400 Bad Request/u);

    const badHost = await connectWs(`ws://127.0.0.1:${port}/v1/host/host-badhash`);
    badHost.send({ type: "register", hostId: "host-badhash", hostToken: "0123456789abcdef", clientAuthHash: { toString: "x", valueOf: "y" } });
    const badReply = await badHost.next();
    assert.equal(badReply.type, "error");
    assert.equal(badReply.code, "bad_request");

    const hostId = "host-eof01";
    const secret = randomBytes(32);
    const hostToken = createHmac("sha256", secret).update(`ardia-remote-v1|host-auth|${hostId}`).digest("base64url");
    const clientAuthHash = createHash("sha256").update("token-eof", "utf8").digest("hex");
    const rawHost = await new Promise((resolve, reject) => {
      const key = randomBytes(16).toString("base64");
      const sock = createConnection({ host: "127.0.0.1", port }, () => {
        sock.write(
          `GET /v1/host/${hostId} HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`,
        );
      });
      let upgraded = false;
      sock.on("data", (d) => {
        if (!upgraded && d.toString("utf8").includes("101 Switching Protocols")) {
          upgraded = true;
          resolve(sock);
        }
      });
      sock.on("error", reject);
    });
    const sendMasked = (sock, opcode, fin, payload) => {
      const mask = randomBytes(4);
      const len = payload.length;
      const head = len < 126 ? Buffer.from([(fin ? 0x80 : 0) | opcode, 0x80 | len]) : Buffer.from([(fin ? 0x80 : 0) | opcode, 0x80 | 126, len >> 8, len & 0xff]);
      const masked = Buffer.alloc(len);
      for (let i = 0; i < len; i += 1) masked[i] = payload[i] ^ mask[i & 3];
      sock.write(Buffer.concat([head, mask, masked]));
    };
    const registeredPromise = new Promise((resolve) => {
      rawHost.once("data", () => resolve());
    });
    sendMasked(rawHost, 0x1, true, Buffer.from(JSON.stringify({ type: "register", hostId, hostToken, clientAuthHash })));
    await registeredPromise;
    assert.equal(relay.hosts.has(hostId), true);
    const closedPromise = new Promise((resolve) => {
      rawHost.once("close", () => resolve());
    });
    rawHost.end();
    await closedPromise;
    const deadline = Date.now() + 2000;
    while (relay.hosts.has(hostId) && Date.now() < deadline) {
      await new Promise((r) => setImmediate(r));
    }
    assert.equal(relay.hosts.has(hostId), false);

    const idlePeer = await connectWs(`ws://127.0.0.1:${port}/v1/client/host-idle`);
    let closeCode = null;
    const fakeSock = {
      destroyed: false,
      writableLength: 0,
      on() {},
      write() {},
      end() {},
      destroy() {},
    };
    const fragWs = new ServerWebSocket(fakeSock, 1024, 128);
    fragWs.on("close", (code) => {
      closeCode = code;
    });
    const makeFrame = (opcode, fin, body) => {
      const mask = Buffer.from([1, 2, 3, 4]);
      const head = Buffer.from([(fin ? 0x80 : 0) | opcode, 0x80 | body.length]);
      const masked = Buffer.alloc(body.length);
      for (let i = 0; i < body.length; i += 1) masked[i] = body[i] ^ mask[i & 3];
      return Buffer.concat([head, mask, masked]);
    };
    fragWs.onData(makeFrame(0x1, false, Buffer.alloc(0)));
    for (let i = 0; i < 1030 && closeCode === null; i += 1) {
      fragWs.onData(makeFrame(0x0, false, Buffer.alloc(0)));
    }
    assert.equal(closeCode, 1009);

    const slowSock = { destroyed: false, writableLength: 200, on() {}, write() {}, end() {}, destroy() {} };
    const slowWs = new ServerWebSocket(slowSock, 1024, 128);
    assert.equal(slowWs.sendText("hello"), false);

    const multiHost = await connectWs(`ws://127.0.0.1:${port}/v1/host/host-multi`);
    const tokenA = "client-token-aaaa-1234";
    const tokenB = "client-token-bbbb-5678";
    const hashA = createHash("sha256").update(tokenA, "utf8").digest("hex");
    const hashB = createHash("sha256").update(tokenB, "utf8").digest("hex");
    multiHost.send({ type: "register", hostId: "host-multi", hostToken: "0123456789abcdef", clientAuthHashes: [hashA, hashB] });
    assert.equal((await multiHost.next()).type, "registered");
    multiHost.send({ type: "sync_clients", clientAuthHashes: [hashB] });

    const revokedClient = await connectWs(`ws://127.0.0.1:${port}/v1/client/host-multi`);
    revokedClient.send({
      type: "join",
      hostId: "host-multi",
      clientId: "cli-aaaa",
      sessionId: "ses-revoked",
      clientAuthToken: tokenA,
      clientNonce: randomBytes(16).toString("base64url"),
    });
    const revReply = await revokedClient.next();
    assert.equal(revReply.type, "error");
    assert.equal(revReply.code, "unauthorized");
    revokedClient.close();

    const keptClient = await connectWs(`ws://127.0.0.1:${port}/v1/client/host-multi`);
    keptClient.send({
      type: "join",
      hostId: "host-multi",
      clientId: "cli-bbbb",
      sessionId: "ses-kept",
      clientAuthToken: tokenB,
      clientNonce: randomBytes(16).toString("base64url"),
    });
    const joinSeen = await multiHost.next();
    assert.equal(joinSeen.type, "join");
    assert.equal(joinSeen.clientId, "cli-bbbb");
    keptClient.close();
    multiHost.close();

    relay.closeAll();
    await new Promise((resolve) => relay.server.close(resolve));
    idlePeer.close();
  } finally {
    relay.closeAll();
    try {
      relay.server.close();
    } catch {}
  }
});
