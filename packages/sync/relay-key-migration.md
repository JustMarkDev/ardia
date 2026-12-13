# Moving Ardia Sync to separate recovery and data keys

This applies to relay chains created by the pairing preview. Folder sync keeps its existing key format.

## Rollout requirements

Rollout requires a fresh relay with its own empty database and object storage. Keep it isolated from every preview deployment. Never restore preview backups into the new relay or import old device registrations. Each migrating user must create a new chain with a new Recovery Kit and approve each trusted device again.

Before switching traffic, identify any preview deployments and backups. Preserve preview data separately so trusted users can retrieve it before retirement. If a device is missing or untrusted, block access to the affected preview service immediately and arrange retrieval from a protected copy.

A preview device may already have a copy of the old recovery secret. Treat that phrase and every CDK1 record as compromised for future enrollment. Changing the record prefix or deriving a new key from the old phrase would give every previous device the new key.

## Migration steps

1. Check each profile for tabs, history, bookmarks and passwords that exist only on another device. Save anything needed locally on a trusted computer. Keep a protected backup until verification is complete.
2. Stop sync on the old devices. Retire the preview service only after trusted users have finished retrieving their data. Deleting preview data requires separate permission after backup verification.
3. Update every device. On the trusted computer create a **new** Ardia Sync chain and save its new Recovery Kit privately. Do not enter the previous phrase or copy old relay records. The new chain has a different identifier. Existing encrypted files cannot simply be copied into it.
4. Let the computer upload its local data. Connect each trusted device with a fresh pairing code and approve it on the computer. Leave missing or untrusted devices disconnected. Mobile sync stays off until the user connects.
5. Check the device list and synced data on a second device. Verify a new change in each direction. Keep the previous backup until all required data is accounted for.

## Key format

The desktop that holds the Recovery Kit stores RCV2 followed by the 32 bytes of phrase entropy. HKDF-SHA256 uses salt `netnyahoo-sync/v1` and separate info strings to derive two 32-byte values from that entropy.

| Info | Purpose |
| --- | --- |
| `relay-recovery-ed25519` | Ed25519 signing seed for explicit recovery |
| `relay-sync-root/v2` | Input to the existing data, password, name and chain identifier derivations |

Code pairing transfers only the sync root and assigned device identifier inside the encrypted bundle. The pairing HKDF uses `ardia-sync-pair-cdk/v2` to prevent mixing old and new bundles. A paired device stores CDK2 followed by the root and keeps its own signing seed separately. Phones also use this format after explicit phrase recovery. Reconnecting after revocation requires a new approval or the Recovery Kit.

Revocation blocks future authenticated relay access. It cannot erase plaintext, keys, or encrypted data already copied to a device. If those copies are a concern, migrate to a fresh chain and rotate any exposed credentials.
