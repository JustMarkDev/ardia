# Remote Control (`ardia-remote-v1`)

Opt-in end-to-end encrypted relay protocol that lets a remote `ardia` CLI or MCP process drive a local desktop Ardia instance without copying cookies, profiles, or credentials off the host machine.

## Threat Model

- The relay server is untrusted for confidentiality and integrity of browser data: it forwards only opaque ciphertext frames and session routing metadata (`hostId`, `clientId`, `sessionId`), and stores nothing on disk.
- Remote Control is **off by default** (`cliRemoteControl: false`) and cannot be enabled through `settings.set` or `config.json`.
- Both `cliControl` and `cliRemoteControl` must be enabled on the host; turning either off or revoking a paired device drops active remote sessions immediately.

## Pairing URI

```text
ardia-remote://v1?relay=<url>&host=<hostId>&name=<deviceName>&key=<base64url-32B>
```

- `relay`: `wss://` URL (or `ws://127.0.0.1` / `ws://localhost` for local testing).
- `host`: opaque device identifier (`[A-Za-z0-9._-]{4,64}`).
- `name`: human-readable device name shown by `ardia host list`.
- `key`: 32 random bytes (`pairingSecret`), base64url without padding. Never sent to the relay.

## Relay Authentication Tokens

Derived from `pairingSecret` using HMAC-SHA256:

- `hostToken = base64url(HMAC-SHA256(pairingSecret, "ardia-remote-v1|host-auth|" + hostId))`
- `clientAuthToken = base64url(HMAC-SHA256(pairingSecret, "ardia-remote-v1|client-auth|" + hostId))`
- `clientAuthHash = hex(SHA-256(UTF8(clientAuthToken)))`

The host registers with `{ type: "register", hostId, hostToken, clientAuthHash }`.
A client joins with `{ type: "join", hostId, clientId, sessionId, clientAuthToken, clientNonce }`.
The relay verifies `SHA-256(clientAuthToken) == clientAuthHash` in constant time before forwarding `join` to the host.

## Session Key Derivation and Framing

1. Client sends 16 random bytes as `clientNonce` (base64url); host replies `{ type: "ready", sessionId, hostNonce }` with 16 random bytes.
2. Both sides derive 64 bytes of key material via HKDF-SHA256:
   - `ikm = pairingSecret` (32 bytes)
   - `salt = clientNonce || hostNonce` (32 bytes)
   - `info = UTF8("ardia-remote-v1|" + hostId + "|" + clientId + "|" + sessionId)`
   - `c2hKey = okm[0..32]`, `h2cKey = okm[32..64]`
3. Every encrypted frame is JSON over WebSocket:
   ```json
   { "type": "frame", "sessionId": "...", "dir": "c2h", "seq": 1, "ct": "<base64>" }
   ```
   - Cipher: AES-256-GCM (16-byte tag appended to ciphertext).
   - 12-byte nonce: `[dirByte, 0, 0, 0, bigEndianU64(seq)]`, where `dirByte = 1` for `"c2h"` and `2` for `"h2c"`.
   - AAD: `UTF8("ardia-remote-v1|" + hostId + "|" + clientId + "|" + sessionId + "|" + dir + "|" + seq)`.
   - Sequence numbers start at `1` and must strictly increase per direction; replay, reorder, wrong direction, or authentication failure drops the session.
   - Maximum frame payload is 1 MiB (`1,048,576` bytes), matching `spec/control-socket.md`.

## Control Socket Methods

| Method | Mutates | Summary |
| --- | --- | --- |
| `remote.status` | no | Returns `{ enabled, cliControl, hostId, activeSessions, pairedDevices }` |
| `remote.devices` | no | Lists paired remote client IDs and metadata (never secrets) |
| `remote.revoke` | yes | Revokes a paired client ID and closes its active sessions |
