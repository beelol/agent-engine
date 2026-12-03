# Reusable model host and phone link

This is the design the crates were built from. [Built so far](#built-so-far) says what exists today; the `agent-hostd` program does not exist yet.

## Goal

One Rust host can run on a Mac or a cloud machine, talk to an OpenAI-compatible model endpoint, and let a paired phone reach an application's daemon. Each application selects only the crates it needs. Its data, commands, and safety rules remain in its own repository.

The first deployment is a Mac with Ollama's local `/v1` API. The phone connects to the Rust host, never directly to Ollama. A later relay can carry the same encrypted phone session when the Mac and phone are on different networks. Running the host in a cloud machine uses the same provider and application interfaces.

The deployable unit is `agent-hostd` plus a configured inference server. On a Mac, Ollama remains the inference process and `agent-hostd` checks its health, lists installed models, warms the selected model, and serves the app's API and phone gateway. An installer can register both services with the OS, so each application does not write its own process supervisor. The host never downloads weights silently. In a cloud deployment the same host can point to a local inference server or a remote HTTPS OpenAI-compatible endpoint.

## Crate boundaries

| Crate | Responsibility | Depends on |
| --- | --- | --- |
| `agent-model-core` | Model IDs, roles, chat types | No runtime |
| `agent-model-openai` | `/v1/models` and chat calls; loopback HTTP or remote HTTPS with a key | Core, HTTP |
| `agent-model-sqlite` | Save selected model IDs only | Core, SQLite |
| `agent-model-local` | Ollama discovery, warm/load checks, and memory gate; never silently download a model | Core, local Ollama API |
| `agent-link-core` | Host/device identities, owner-confirmed pairing, encrypted framing, replay protection, revocation, and limits | Crypto and storage, no app protocol |
| `agent-link-ws` | WebSocket carrier, local discovery, reconnect address selection | Link core, network |
| `agent-host` | Assemble selected model provider, paired-device gateway, health/status, and an application-supplied dispatcher | Model and link crates |

The top-level `agent-host` crate is optional. Apps that already own a daemon can use only `agent-model-openai` or `agent-link-core`. A small `agent-hostd` binary can run the assembled host for apps that need an out-of-the-box Mac or cloud process. It reads endpoint and bind configuration from the environment, but secrets come from the host's secret store or protected environment; the phone pairing key is not an OpenAI API key.

## Boundaries that must remain application-owned

- The host accepts a dispatcher implemented by the application. It does not contain an application's domain rules, memory policy, or agent-control permissions.
- The phone calls the dispatcher through an authenticated encrypted session. The host does not publish the model's raw `/v1` endpoint to the LAN or relay.
- Each app supplies its method classes and device scopes. An unknown method fails closed; a read-only phone cannot execute a control method.
- Events can carry an application cursor and request ID so a reconnect resumes without repeating an action. Each app owns event retention, redaction, and what can be replayed.
- The relay handles encrypted bytes and routing metadata only. Moving a daemon to the cloud is a separate deployment choice, not a requirement for using the relay.

## Phone connection

Reuse the owner-confirmed Noise pairing and session design of the Overseer phone gateway, from which parts of these crates are derived. Preserve its test vectors. Extract the identity, pairing, framing, replay, and revocation code into `agent-link-core`; keep each app's prologue, prefix, protocol version, dispatcher, and data directory configurable. Do not introduce a second incompatible pairing format.

For a physical phone on the same network, the Mac advertises a fingerprint over Bonjour and accepts only local/private addresses. Pairing starts on the Mac, lasts briefly, and requires owner confirmation. The phone stores its private key in the system keystore and pins the host key. A reconnect authenticates the paired keys even if the Mac's IP changes. The simulator can use loopback. Both Mac and model server must be awake and running for live responses. A later relay transports the existing encrypted session without receiving its plaintext.

## Adoption order

1. Extract the generic security and carrier boundary into `agent-link-core` and `agent-link-ws`. Run the pairing, security, reconnect, and fixture tests against the extracted code.
2. Add an application dispatcher to `agent-host`. Pair a native phone app to the Mac and replace any simulator-only loopback address. Keep each application's data inside that application.
3. Move Overseer's gateway onto the shared link core. Keep its request classes, approval flow, event journal, and UI in Overseer. Add a relay only after the direct local connection passes end-to-end tests.

## Verification gates

- Shared crates pass unit, protocol-vector, malformed-frame, replay, revocation, and reconnect tests. Existing vectors remain byte-compatible where a protocol requires it.
- A real paired phone reaches a Mac daemon over a local network; an unpaired phone cannot. The raw Ollama port stays loopback-only.
- A model call and a phone command work through each application, with its own policy and logs intact. Offline, sleep, model-unavailable, and revoked-device states are visible to the phone.
- Cloud placement or relay does not change app commands, pairing identity, or model-client APIs. No real user data is used before a separate security review.

## Built so far

`agent-link-core`, `agent-link-ws` and `agent-host` exist, build alone, and pass their tests (`cargo test --workspace`). They preserve the Overseer gateway's pairing code format, Noise patterns, chunking, envelope, counter and revocation rules; the Overseer fixture keeps every key, message, hash and frame byte for byte, and other applications' fixtures regenerate byte-identically from the shared generator. `agent-host` adds the generic call protocol, method classes, exactly-once requests and a `status` method; the model endpoint is never reachable from a device.

A native phone app has paired over the link in the simulator, on loopback and over the LAN address with Bonjour. `agent-link-ws` can reach a host through a relay: the host keeps an outbound control connection, and devices use `/via/<host id>/pair|session`. Relayed sessions run the same pairing and Noise handshake, so a relay forwards ciphertext only. No relay is part of this workspace.

Overseer's gateway imports the byte-identical helpers (base32 encode, local-range rules and address list, Noise hex, psk_from_secret and seal) from `agent-link-core` with its default features off. Overseer keeps its own base32 decode, host name, unhex, Opener, prologues and frame versions because they behave differently.

Not done: Overseer still has its own pairing and device store. `agent-host` does not assemble a model provider yet, so it depends on the link crates only; an application's dispatcher calls the model crates itself. `agent-hostd` does not exist. Pairing from a physical iPhone has not been run.
