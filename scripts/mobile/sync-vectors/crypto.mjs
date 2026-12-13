import { createCipheriv, createDecipheriv, createHash, createHmac, hkdfSync } from "node:crypto";
import { readFileSync } from "node:fs";

export const MAGIC = Buffer.from("NNS1");
export const SALT = Buffer.from("netnyahoo-sync/v1");
export const LOCAL = "local";
const ALPHABET = "abcdefghijklmnopqrstuvwxyz234567";

export function base32(bytes) {
  let out = "";
  let buffer = 0;
  let bits = 0;
  for (const byte of bytes) {
    buffer = (buffer << 8) | byte;
    bits += 8;
    while (bits >= 5) {
      out += ALPHABET[(buffer >> (bits - 5)) & 31];
      bits -= 5;
    }
  }
  if (bits > 0) out += ALPHABET[(buffer << (5 - bits)) & 31];
  return out;
}

const derive = (entropy, info) => Buffer.from(hkdfSync("sha256", entropy, SALT, Buffer.from(info), 32));
const hmac = (key, ...parts) => {
  const mac = createHmac("sha256", key);
  for (const part of parts) mac.update(part);
  return mac.digest();
};

export function keysOf(entropy) {
  const nameKey = derive(entropy, "name-key");
  const tag = (label) => base32(hmac(nameKey, Buffer.from(label)).subarray(0, 16));
  return {
    fileKey: derive(entropy, "file-key"),
    passwordKey: derive(entropy, "password-key"),
    passwordNonceKey: derive(entropy, "password-nonce-key"),
    chainTag: tag("chain"),
    scopeTag: (scope) => tag(`scope/${scope}`),
  };
}

const lengthPrefix = (n) => {
  const b = Buffer.alloc(4);
  b.writeUInt32BE(n);
  return b;
};

function framed(payload, block) {
  const length = 4 + payload.length;
  const padded = length + ((block - (length % block)) % block);
  const out = Buffer.alloc(padded);
  lengthPrefix(payload.length).copy(out, 0);
  payload.copy(out, 4);
  return out;
}

const aad = (keys, scopeTag, fileId) => Buffer.concat([MAGIC, Buffer.from(`${keys.chainTag}/${scopeTag}/${fileId}`)]);

export function seal(keys, payload, scopeTag, fileId, nonce) {
  const cipher = createCipheriv("aes-256-gcm", keys.fileKey, nonce);
  cipher.setAAD(aad(keys, scopeTag, fileId));
  const body = Buffer.concat([cipher.update(framed(payload, 1024)), cipher.final()]);
  return Buffer.concat([MAGIC, nonce, body, cipher.getAuthTag()]);
}

export function open(keys, file, scopeTag, fileId) {
  if (file.length < 4 + 12 + 16 + 4 || !file.subarray(0, 4).equals(MAGIC)) throw new Error("format");
  const nonce = file.subarray(4, 16);
  const tag = file.subarray(file.length - 16);
  const decipher = createDecipheriv("aes-256-gcm", keys.fileKey, nonce);
  decipher.setAAD(aad(keys, scopeTag, fileId));
  decipher.setAuthTag(tag);
  const plain = Buffer.concat([decipher.update(file.subarray(16, file.length - 16)), decipher.final()]);
  const length = plain.readUInt32BE(0);
  if (length > plain.length - 4) throw new Error("format");
  return plain.subarray(4, 4 + length);
}

export function sealPassword(keys, password, origin, username) {
  const plain = framed(Buffer.from(password), 32);
  const data = Buffer.concat([MAGIC, Buffer.from("password/"), lengthPrefix(Buffer.byteLength(origin)), Buffer.from(origin), Buffer.from(username)]);
  const nonce = hmac(keys.passwordNonceKey, lengthPrefix(data.length), data, plain).subarray(0, 12);
  const cipher = createCipheriv("aes-256-gcm", keys.passwordKey, nonce);
  cipher.setAAD(data);
  const body = Buffer.concat([cipher.update(plain), cipher.final(), cipher.getAuthTag()]);
  return Buffer.concat([Buffer.from([1]), nonce, body]).toString("base64");
}

export function wordlist(path) {
  const words = [...readFileSync(path, "utf8").matchAll(/"([a-z]+)"/g)].map((m) => m[1]);
  if (words.length !== 2048) throw new Error(`the wordlist has ${words.length} words`);
  return words;
}

export function phraseOf(words, entropy) {
  const stream = Buffer.concat([entropy, createHash("sha256").update(entropy).digest().subarray(0, 1)]);
  const bit = (at) => (stream[at >> 3] >> (7 - (at & 7))) & 1;
  return Array.from({ length: 24 }, (_, w) => {
    let index = 0;
    for (let b = 0; b < 11; b++) index = (index << 1) | bit(w * 11 + b);
    return words[index];
  }).join(" ");
}

export const nonceFor = (label) => createHash("sha256").update(label).digest().subarray(0, 12);
