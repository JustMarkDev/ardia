# Local doctor snapshot

`ardia-doctor` is the Rust collection library for the separate [CLI](cli.md). It performs no discovery, uploads or file writes. A caller supplies the three typed settings, measured display and text scales, extension bridge state bytes and a transport adapter for the existing [control socket](control-socket.md). Call `Snapshot::collect` and serialize with `to_json()`. The same inputs and probe outcome produce the same compact JSON.

```json
{"schemaVersion":1,"os":"windows","arch":"x86_64","displayScale":1.5,"textScale":2.25,"config":{"cliControl":true,"cliPrivateWindows":false,"memorySaver":true},"controlSocket":"ready","extensionBridge":"ready"}
```

The adapter gets the complete newline-terminated `hello` request, a two-second total budget and a 4096-byte reply buffer. It must enforce the deadline across connection, write and read, return the byte count including the first newline, and fail on truncation. Use the CLI's existing authenticated Unix socket or Windows named pipe path. The core never asks for a DevTools endpoint. With control off it never invokes the adapter.

| Control result | Suggested action |
| --- | --- |
| `disabled` | Enable Command Line in Settings if control is wanted. |
| `notRunning` | Start Ardia and check that the CLI targets the same data directory. |
| `updateClient` or `updateApp` | Update the named side of the protocol. |
| `refused` | Check program approval in Settings. |
| `busy` or `timedOut` | Check for a pending approval or a busy instance. |
| `invalidReply` or `unavailable` | Check the local endpoint and transport. |
| `ready` | The protocol handshake succeeded. |

The bridge reports only `disabled`, `ready`, `disconnected`, `timedOut` or `unknown`. Unexpected bytes map to `unknown` as a whole. The collector drops peer messages, versions, paths and other free text before serialization. The report has no arbitrary keys, extension identifiers, hostnames or timestamps. OS and architecture come from Rust target constants. Run `cargo test -p ardia-doctor` for full reports and `cargo kani -p ardia-doctor` for the bridge allowlist over arbitrary inputs up to 64 bytes.
