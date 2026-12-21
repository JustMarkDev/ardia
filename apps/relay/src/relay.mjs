import { createHash, timingSafeEqual } from "node:crypto";
import { createServer } from "node:http";
import { upgradeToWebSocket } from "./ws.mjs";

export const MAX_FRAME_BYTES = 1_048_576;
export const MAX_CIPHERTEXT_B64_CHARS = Math.ceil((MAX_FRAME_BYTES + 64) / 3) * 4 + 8;
const SAFE_ID = /^[A-Za-z0-9._-]{4,64}$/u;
const SHA256_HEX = /^[0-9a-f]{64}$/u;
const SAFE_B64 = /^[A-Za-z0-9+/=_-]{8,}$/u;
const MAX_CLIENT_HASHES = 64;

function parseClientAuthHashes(msg) {
  if (Array.isArray(msg.clientAuthHashes)) {
    if (msg.clientAuthHashes.length > MAX_CLIENT_HASHES) return null;
    const hashes = [];
    for (const item of msg.clientAuthHashes) {
      if (typeof item !== "string" || !SHA256_HEX.test(item)) return null;
      hashes.push(item);
    }
    return hashes;
  }
  if (typeof msg.clientAuthHash === "string" && SHA256_HEX.test(msg.clientAuthHash)) {
    return [msg.clientAuthHash];
  }
  return null;
}

function sha256Hex(text) {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function equalHex(a, b) {
  if (typeof a !== "string" || typeof b !== "string" || a.length !== b.length) return false;
  return timingSafeEqual(Buffer.from(a, "utf8"), Buffer.from(b, "utf8"));
}

function parseJson(raw) {
  try {
    const parsed = JSON.parse(raw);
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function parseUrl(raw) {
  try {
    return new URL(raw || "/", "http://localhost");
  } catch {
    return null;
  }
}

export function createRelayServer(options = {}) {
  const hosts = new Map();
  const allSockets = new Set();
  const maxSessionsPerHost = options.maxSessionsPerHost ?? 32;
  const onFrame = typeof options.onFrame === "function" ? options.onFrame : null;

  const trackSocket = (ws) => {
    allSockets.add(ws);
    ws.on("close", () => allSockets.delete(ws));
    ws.on("error", () => allSockets.delete(ws));
  };

  const sendJson = (ws, obj) => ws.sendText(JSON.stringify(obj));

  const cleanupHost = (hostId, ws) => {
    const entry = hosts.get(hostId);
    if (!entry || entry.ws !== ws) return;
    hosts.delete(hostId);
    for (const [sessionId, client] of entry.sessions) {
      sendJson(client.ws, { type: "close", sessionId, reason: "host_disconnected" });
      client.ws.close(1001, "host_disconnected");
    }
    entry.sessions.clear();
  };

  const handleHostSocket = (hostId, ws) => {
    trackSocket(ws);
    let registered = false;
    ws.on("message", (raw) => {
      try {
        if (Buffer.byteLength(raw, "utf8") > MAX_CIPHERTEXT_B64_CHARS + 512) {
          sendJson(ws, { type: "error", code: "frame_too_large", message: "frame exceeds 1 MiB limit" });
          ws.close(1009, "frame_too_large");
          return;
        }
        const msg = parseJson(raw);
        if (!msg || typeof msg.type !== "string") {
          sendJson(ws, { type: "error", code: "bad_request", message: "invalid JSON object" });
          return;
        }
        if (!registered) {
          const clientAuthHashes = parseClientAuthHashes(msg);
          if (
            msg.type !== "register" ||
            msg.hostId !== hostId ||
            typeof msg.hostToken !== "string" ||
            msg.hostToken.length < 16 ||
            clientAuthHashes === null
          ) {
            sendJson(ws, { type: "error", code: "bad_request", message: "invalid register message" });
            ws.close(1008, "invalid_register");
            return;
          }
          const existing = hosts.get(hostId);
          if (existing) {
            if (!equalHex(sha256Hex(msg.hostToken), existing.hostTokenHash)) {
              sendJson(ws, { type: "error", code: "unauthorized", message: "host token mismatch" });
              ws.close(1008, "unauthorized");
              return;
            }
            cleanupHost(hostId, existing.ws);
            existing.ws.close(1000, "replaced");
          }
          registered = true;
          hosts.set(hostId, {
            hostId,
            hostTokenHash: sha256Hex(msg.hostToken),
            clientAuthHashes,
            ws,
            sessions: new Map(),
          });
          sendJson(ws, { type: "registered", hostId });
          return;
        }

        const entry = hosts.get(hostId);
        if (!entry || entry.ws !== ws) return;
        if (msg.type === "sync_clients") {
          const nextHashes = parseClientAuthHashes(msg);
          if (nextHashes === null) {
            sendJson(ws, { type: "error", code: "bad_request", message: "invalid client auth hashes" });
            return;
          }
          entry.clientAuthHashes = nextHashes;
          return;
        }
        const sessionId = msg.sessionId;
        if (typeof sessionId !== "string" || !SAFE_ID.test(sessionId)) return;
        const client = entry.sessions.get(sessionId);
        if (!client) return;

        if (msg.type === "ready") {
          if (typeof msg.hostNonce !== "string" || !SAFE_B64.test(msg.hostNonce)) return;
          sendJson(client.ws, { type: "ready", sessionId, hostNonce: msg.hostNonce });
          return;
        }
        if (msg.type === "frame") {
          if (
            msg.dir !== "h2c" ||
            !Number.isSafeInteger(msg.seq) ||
            msg.seq < 1 ||
            typeof msg.ct !== "string" ||
            msg.ct.length > MAX_CIPHERTEXT_B64_CHARS ||
            !SAFE_B64.test(msg.ct)
          ) {
            sendJson(ws, { type: "error", sessionId, code: "bad_frame", message: "invalid host frame" });
            return;
          }
          if (onFrame) onFrame({ hostId, sessionId, dir: "h2c", seq: msg.seq, ct: msg.ct });
          sendJson(client.ws, { type: "frame", sessionId, dir: "h2c", seq: msg.seq, ct: msg.ct });
          return;
        }
        if (msg.type === "close" || msg.type === "refused") {
          entry.sessions.delete(sessionId);
          sendJson(client.ws, {
            type: msg.type,
            sessionId,
            code: typeof msg.code === "string" ? msg.code : "closed",
            reason: typeof msg.reason === "string" ? msg.reason.slice(0, 200) : "closed",
          });
          client.ws.close(1000, "closed");
        }
      } catch {
        ws.close(1011, "handler_error");
      }
    });

    ws.on("close", () => cleanupHost(hostId, ws));
    ws.on("error", () => cleanupHost(hostId, ws));
  };

  const handleClientSocket = (hostId, ws) => {
    trackSocket(ws);
    let boundSession = null;
    const detach = (reason) => {
      if (!boundSession) return;
      const sessionId = boundSession;
      boundSession = null;
      const entry = hosts.get(hostId);
      if (entry && entry.sessions.get(sessionId)?.ws === ws) {
        entry.sessions.delete(sessionId);
        sendJson(entry.ws, { type: "close", sessionId, reason });
      }
    };

    ws.on("message", (raw) => {
      try {
        if (Buffer.byteLength(raw, "utf8") > MAX_CIPHERTEXT_B64_CHARS + 512) {
          sendJson(ws, { type: "error", code: "frame_too_large", message: "frame exceeds 1 MiB limit" });
          ws.close(1009, "frame_too_large");
          return;
        }
        const msg = parseJson(raw);
        if (!msg || typeof msg.type !== "string") {
          sendJson(ws, { type: "error", code: "bad_request", message: "invalid JSON object" });
          return;
        }
        const entry = hosts.get(hostId);
        if (!entry) {
          sendJson(ws, { type: "error", code: "host_offline", message: `Host ${hostId} is not connected.` });
          ws.close(1008, "host_offline");
          return;
        }

        if (!boundSession) {
          if (
            msg.type !== "join" ||
            msg.hostId !== hostId ||
            typeof msg.clientId !== "string" ||
            !SAFE_ID.test(msg.clientId) ||
            typeof msg.sessionId !== "string" ||
            !SAFE_ID.test(msg.sessionId) ||
            typeof msg.clientAuthToken !== "string" ||
            typeof msg.clientNonce !== "string" ||
            !SAFE_B64.test(msg.clientNonce)
          ) {
            sendJson(ws, { type: "error", code: "bad_request", message: "invalid join message" });
            ws.close(1008, "invalid_join");
            return;
          }
          const digest = sha256Hex(msg.clientAuthToken);
          let authorized = false;
          for (const hash of entry.clientAuthHashes) {
            if (equalHex(digest, hash)) authorized = true;
          }
          if (!authorized) {
            sendJson(ws, { type: "error", code: "unauthorized", message: "invalid client auth token" });
            ws.close(1008, "unauthorized");
            return;
          }
          if (entry.sessions.has(msg.sessionId) || entry.sessions.size >= maxSessionsPerHost) {
            sendJson(ws, { type: "error", code: "busy", message: "session unavailable or host at capacity" });
            ws.close(1013, "busy");
            return;
          }
          boundSession = msg.sessionId;
          entry.sessions.set(msg.sessionId, { ws, clientId: msg.clientId });
          sendJson(entry.ws, {
            type: "join",
            sessionId: msg.sessionId,
            clientId: msg.clientId,
            clientNonce: msg.clientNonce,
          });
          return;
        }

        if (msg.type === "frame") {
          if (
            msg.sessionId !== boundSession ||
            msg.dir !== "c2h" ||
            !Number.isSafeInteger(msg.seq) ||
            msg.seq < 1 ||
            typeof msg.ct !== "string" ||
            msg.ct.length > MAX_CIPHERTEXT_B64_CHARS ||
            !SAFE_B64.test(msg.ct)
          ) {
            sendJson(ws, { type: "error", sessionId: boundSession, code: "bad_frame", message: "invalid client frame" });
            return;
          }
          if (onFrame) onFrame({ hostId, sessionId: boundSession, dir: "c2h", seq: msg.seq, ct: msg.ct });
          sendJson(entry.ws, { type: "frame", sessionId: boundSession, dir: "c2h", seq: msg.seq, ct: msg.ct });
          return;
        }
        if (msg.type === "close") {
          detach("client_closed");
          ws.close(1000, "closed");
        }
      } catch {
        ws.close(1011, "handler_error");
      }
    });

    ws.on("close", () => detach("client_disconnected"));
    ws.on("error", () => detach("client_error"));
  };

  const server = createServer((req, res) => {
    const url = parseUrl(req.url);
    if (!url) {
      res.writeHead(400, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: "bad_request" }));
      return;
    }
    if (req.method === "GET" && url.pathname === "/healthz") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ ok: true, hosts: hosts.size }));
      return;
    }
    res.writeHead(404, { "content-type": "application/json" });
    res.end(JSON.stringify({ error: "not_found" }));
  });

  server.on("upgrade", (req, socket, head) => {
    const url = parseUrl(req.url);
    if (!url) {
      socket.write("HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
      socket.destroy();
      return;
    }
    const hostMatch = /^\/v1\/host\/([A-Za-z0-9._-]{4,64})$/u.exec(url.pathname);
    if (hostMatch) {
      const ws = upgradeToWebSocket(req, socket, head);
      if (ws) handleHostSocket(hostMatch[1], ws);
      return;
    }
    const clientMatch = /^\/v1\/client\/([A-Za-z0-9._-]{4,64})$/u.exec(url.pathname);
    if (clientMatch) {
      const ws = upgradeToWebSocket(req, socket, head);
      if (ws) handleClientSocket(clientMatch[1], ws);
      return;
    }
    socket.write("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
    socket.destroy();
  });

  return {
    server,
    hosts,
    closeAll() {
      for (const [hostId, entry] of [...hosts]) {
        cleanupHost(hostId, entry.ws);
        entry.ws.close(1001, "server_shutdown");
      }
      for (const ws of [...allSockets]) {
        ws.close(1001, "server_shutdown");
        try {
          ws.socket.destroy();
        } catch {}
      }
      allSockets.clear();
    },
  };
}
