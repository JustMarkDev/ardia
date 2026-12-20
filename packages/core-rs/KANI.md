# Bounded verification of crypto, bookmark imports and sync

Run from `packages/core-rs` with Kani 0.68.0. Keep the target directory private to the run. Two parallel jobs limit peak solver memory.

```sh
export CARGO_TARGET_DIR=target/kani-core-rs
RUSTC_WRAPPER='' cargo kani -p ardia-crypto -p ardia-import-core --features ed25519 -Z stubbing --target-dir "$CARGO_TARGET_DIR" --output-format terse -j 2
RUSTC_WRAPPER='' cargo kani -p ardia-sync-core -Z stubbing --target-dir "$CARGO_TARGET_DIR" --output-format terse -j 2
```

The commands run seven crypto harnesses, one import harness and 32 sync harnesses. Append `--harness <name>` to select a proof. Keep unwinding assertions enabled. The `tag_length` and `password_text` proofs unroll nested standard library loops and can take longer than the rest.

## Scope

- The tag split proof checks the returned body and tag bytes for buffers up to 20 bytes and rejects shorter inputs than the tag. The JSON depth proof checks that increasing the limit never rejects a previously accepted eight-byte input.

- The crypto backend model preserves the prefix and body, appends a fixed tag, and can return deterministic randomness and AEAD errors. The short-tag proof uses RustCrypto directly. The Ed25519 proofs exercise the small-order screen. The proofs exclude cryptographic rounds, full signature verification, randomness quality and erasure guarantees. The zeroize assembly barrier is stubbed where needed, and the Apple wipe call is modeled with a zero fill. Some harnesses omit cleanup after checking their results.
- The in-place seal proof checks the default implementation and RustCrypto directly. For arbitrary buffers of zero through sixteen bytes and every `usize` offset beyond the end, both must return `CryptoError::Length` and preserve every byte and the length.
- The sync length proof covers every native `usize` on a 64-bit target. It checks the production prefix conversion and models padding arithmetic for both block sizes without allocating multi-gigabyte buffers. Actual slice and envelope proofs use the sizes in each harness. Password opening starts from modeled decoded bytes.
- Base32 has no production decoder. The proofs independently recover each bit, including zero padding, for arbitrary inputs of zero through five bytes. The ASCII append model checks capacity and character width. Vault classification uses a predicate for the fixture ID, checked separately by the tag proof.
- Foundation Base64 proofs use the standard encoder for zero through three bytes. The alphabet and one-quad shortcuts have separate equivalence checks. The decoder intentionally accepts forms such as `====` and `AA=B=`. Arbitrary UTF-8 inputs through four bytes are checked for safe decoding, without requiring canonical re-encoding.
- Phrase proofs cover word bit positions, sorted lowercase ranges, ASCII normalization, lookup boundaries and unique English prefixes. Full entropy generation, checksum hashing and end-to-end phrase recovery remain covered by ordinary tests.
