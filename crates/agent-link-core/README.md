# agent-link-core

Owner-confirmed device pairing, authenticated encrypted framing, replay protection and
revocation for a phone link. It carries no application protocol: the app supplies its frame
types (through `FrameBinding`), its method table, its dispatcher and its data directory.

## Provenance

The Overseer fixture in `tests/vectors/overseer-noise.json` keeps its source's keys, payloads,
handshake messages, hashes and frames byte for byte; only its `spec` label is described in place
(`Overseer gateway protocol 1`) instead of naming a document outside this repository. The other
fixtures in `tests/vectors/` are regenerated from it with
`cargo run -p agent-link-core --example vectors -- <prologue> "<spec name>"`. Fixture private
keys are deterministic test material only.

## Security boundary

`LinkConfig::new(data_dir, prologue, prefix, protocol_major)` names the application's security
domain. Each application picks its own prologue and prefix. A code from
one domain never pairs a host in another, and the Noise transcripts differ. The bind address
must stay on local IPv4 interfaces.

`HostIdentity::load_or_create` creates a 0700 directory and a 0600 host key through an atomic
hard link and refuses symlinks, wrong ownership, unsafe modes and malformed lengths. The full
SHA-256 digest of the public key is the stable `HostId`.

`PairingOffer::open` must be called by the local owner surface. The offer is memory-only and
closes at expiry, after five failed attempts or after one valid use. `PendingHandshake::pairing`
authenticates message 1 before consuming the offer; `confirm` requires the owner's affirmative
decision and expires on its own after 60 seconds.

`ClientCredential` never serializes; its private-key accessor is for the device's secure store
only. `restore` pins the same host key. The device persists and advances its counter before every
session attempt; `DeviceStore` accepts only a counter above the last one, atomically. A revoked
identity cannot reconnect or re-pair.

`NoiseSession` permits application frames only after the completed handshake. Every frame is
bound to the host id, client id and protocol major; chunks are ordered and bounded. Tampering,
replay, reordering, wrong role, identity change, malformed JSON and size breaches poison the
session for good. `DeviceStore::claim` and `finish_request` give the host exactly-once execution
per device and request id across host runs.

## Tests

`cargo test -p agent-link-core`: config, base32, host id, local ranges, method classes, pairing
(pinning, owner confirmation, expiry, failure budget, foreign codes), vectors for two prologues
(Overseer's and a generic application's) with production handshakes, and the ported security
suite (identity file safety, replay and revocation across store restarts, wrong host or key,
frame ordering and poisoning, credential exclusion from every envelope, concurrent key creation,
size limits, ledger).
