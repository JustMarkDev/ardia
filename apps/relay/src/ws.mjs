import { createHash } from "node:crypto";
import { EventEmitter } from "node:events";

const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
export const MAX_WS_PAYLOAD_BYTES = 1_500_000;
export const MAX_WS_FRAGMENTS = 1024;
export const MAX_WRITE_QUEUE_BYTES = 4 * 1024 * 1024;

export function acceptKey(clientKey) {
  return createHash("sha1").update(clientKey + WS_GUID).digest("base64");
}

function encodeFrame(opcode, payload) {
  const len = payload.length;
  let header;
  if (len < 126) {
    header = Buffer.alloc(2);
    header[0] = 0x80 | opcode;
    header[1] = len;
  } else if (len < 65536) {
    header = Buffer.alloc(4);
    header[0] = 0x80 | opcode;
    header[1] = 126;
    header.writeUInt16BE(len, 2);
  } else {
    header = Buffer.alloc(10);
    header[0] = 0x80 | opcode;
    header[1] = 127;
    header.writeBigUInt64BE(BigInt(len), 2);
  }
  return Buffer.concat([header, payload]);
}

export class ServerWebSocket extends EventEmitter {
  constructor(socket, maxPayloadBytes = MAX_WS_PAYLOAD_BYTES, maxWriteQueueBytes = MAX_WRITE_QUEUE_BYTES) {
    super();
    this.socket = socket;
    this.maxPayloadBytes = maxPayloadBytes;
    this.maxWriteQueueBytes = maxWriteQueueBytes;
    this.buffer = Buffer.alloc(0);
    this.closed = false;
    this.fragments = [];
    this.fragmentBytes = 0;
    this.fragmentOpcode = 0;

    socket.on("data", (chunk) => this.onData(chunk));
    socket.on("end", () => {
      this.finish(1006, "");
      try {
        if (!this.socket.destroyed) this.socket.end();
      } catch {}
    });
    socket.on("close", () => this.finish(1006, ""));
    socket.on("error", (err) => this.emit("error", err));
  }

  sendText(text) {
    if (this.closed || this.socket.destroyed) return false;
    const payload = Buffer.from(text, "utf8");
    if (payload.length > this.maxPayloadBytes) return false;
    const frame = encodeFrame(0x1, payload);
    if ((this.socket.writableLength ?? 0) + frame.length > this.maxWriteQueueBytes) {
      this.close(1008, "backpressure");
      return false;
    }
    this.socket.write(frame);
    return true;
  }

  close(code = 1000, reason = "") {
    if (this.closed) return;
    this.closed = true;
    const reasonBuf = Buffer.from(reason, "utf8").subarray(0, 120);
    const payload = Buffer.alloc(2 + reasonBuf.length);
    payload.writeUInt16BE(code, 0);
    reasonBuf.copy(payload, 2);
    try {
      if (!this.socket.destroyed) {
        this.socket.write(encodeFrame(0x8, payload));
        this.socket.end();
      }
    } catch {}
    this.emit("close", code, reason);
  }

  finish(code, reason) {
    if (this.closed) return;
    this.closed = true;
    this.emit("close", code, reason);
  }

  onData(chunk) {
    if (this.closed) return;
    this.buffer = Buffer.concat([this.buffer, chunk]);
    while (this.buffer.length >= 2) {
      const first = this.buffer[0];
      const second = this.buffer[1];
      const fin = (first & 0x80) !== 0;
      const opcode = first & 0x0f;
      const masked = (second & 0x80) !== 0;
      let length = second & 0x7f;
      let offset = 2;

      if (!masked) {
        this.close(1002, "client frames must be masked");
        return;
      }

      if (length === 126) {
        if (this.buffer.length < 4) return;
        length = this.buffer.readUInt16BE(2);
        offset = 4;
      } else if (length === 127) {
        if (this.buffer.length < 10) return;
        const big = this.buffer.readBigUInt64BE(2);
        if (big > BigInt(this.maxPayloadBytes)) {
          this.close(1009, "message too large");
          return;
        }
        length = Number(big);
        offset = 10;
      }

      if (length > this.maxPayloadBytes) {
        this.close(1009, "message too large");
        return;
      }

      const needed = offset + 4 + length;
      if (this.buffer.length < needed) return;

      const mask = this.buffer.subarray(offset, offset + 4);
      const raw = this.buffer.subarray(offset + 4, needed);
      this.buffer = this.buffer.subarray(needed);

      const unmasked = Buffer.alloc(length);
      for (let i = 0; i < length; i += 1) {
        unmasked[i] = raw[i] ^ mask[i & 3];
      }

      if (opcode === 0x8) {
        const code = unmasked.length >= 2 ? unmasked.readUInt16BE(0) : 1000;
        const reason = unmasked.length > 2 ? unmasked.subarray(2).toString("utf8") : "";
        this.close(code, reason);
        return;
      }
      if (opcode === 0x9) {
        if (!this.socket.destroyed) this.socket.write(encodeFrame(0xa, unmasked));
        continue;
      }
      if (opcode === 0xa) continue;

      if (opcode === 0x0) {
        if (this.fragmentOpcode === 0) {
          this.close(1002, "unexpected continuation frame");
          return;
        }
        if (this.fragments.length >= MAX_WS_FRAGMENTS) {
          this.close(1009, "too many fragments");
          return;
        }
        this.fragments.push(unmasked);
        this.fragmentBytes += unmasked.length;
      } else if (opcode === 0x1 || opcode === 0x2) {
        if (this.fragmentOpcode !== 0) {
          this.close(1002, "interleaved fragmented frame");
          return;
        }
        this.fragmentOpcode = opcode;
        this.fragments = [unmasked];
        this.fragmentBytes = unmasked.length;
      } else {
        this.close(1002, "unsupported opcode");
        return;
      }

      if (this.fragmentBytes > this.maxPayloadBytes) {
        this.close(1009, "message too large");
        return;
      }

      if (fin) {
        const full = Buffer.concat(this.fragments, this.fragmentBytes);
        const kind = this.fragmentOpcode;
        this.fragments = [];
        this.fragmentBytes = 0;
        this.fragmentOpcode = 0;
        if (kind === 0x1) this.emit("message", full.toString("utf8"));
      }
    }
  }
}

export function upgradeToWebSocket(req, socket, head, maxPayloadBytes = MAX_WS_PAYLOAD_BYTES) {
  const key = req.headers["sec-websocket-key"];
  const upgrade = String(req.headers["upgrade"] ?? "").toLowerCase();
  if (upgrade !== "websocket" || typeof key !== "string" || key.trim() === "") {
    socket.write("HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
    socket.destroy();
    return null;
  }
  const accept = acceptKey(key.trim());
  socket.write(
    "HTTP/1.1 101 Switching Protocols\r\n" +
      "Upgrade: websocket\r\n" +
      "Connection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
  );
  const ws = new ServerWebSocket(socket, maxPayloadBytes);
  if (head && head.length > 0) ws.onData(head);
  return ws;
}
