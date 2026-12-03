# Agent Engine

Small Rust crates for applications that select and call local or OpenAI-compatible models, pair a phone with a host, and supervise coding-agent harnesses. The crates are independent: a consumer can use only the pieces it needs. This workspace contains plumbing, not an autonomous agent runtime.

The shared host and phone-connection boundaries are specified in [docs/host-and-link-design.md](docs/host-and-link-design.md). The link and host crates below come from the phone gateway of [Overseer](https://beelol.github.io/overseer-site/), a Mac app for running coding agents. Overseer itself uses only a few helpers from `agent-link-core` so far.

| Crate | What it provides |
| --- | --- |
| `agent-model-core` | Provider-neutral model roles, model IDs, chat requests and replies, and the loopback rules for model endpoints (`loopback`). |
| `agent-model-openai` | `/v1/models` discovery and `/v1/chat/completions` over an OpenAI-compatible endpoint. |
| `agent-model-sqlite` | SQLite persistence of the selected model ID for the conversation and research roles. |
| `agent-model-local` | Local models through Ollama on loopback: the machine's memory and disk, installed and loaded models, the catalogue, the memory budget and what fits it, a guarded load that stops when memory runs short, and registry downloads. |
| `agent-link-core` | Host and device identities, owner-confirmed pairing, identity-bound Noise framing, replay counters, revocation, method classes, local-range rules. No app protocol. |
| `agent-link-ws` | WebSocket carrier: local listener with pairing confirmation, device client, discovery records and a multicast DNS implementation. |
| `agent-host` | A paired-device gateway around an application-supplied dispatcher: method classes, exactly-once requests, host status. The model endpoint is never exposed to a device. |
| `agent-supervisor` | A per-run supervisor process (library and `agent-supervisor` binary): owns a child's pipes, records its output to append-only segment files, takes stdin and signal commands on a private control socket, and enforces a deadline, so the child survives a restart of the app that started it. Apps add their own line filters and control operations with `Hooks`. |
| `agent-harness` | What coding-agent harnesses print, read without guessing: the usage limits Codex and Claude Code report, a usage-limit turn scrubbed for a fixture, and secret redaction for stored or shown output. |
| `agent-jsonrpc` | JSON-RPC 2.0 over a line stream, as harnesses speak it on stdio (ACP, MCP's stdio transport, Codex's app server): a peer that writes requests, notifications, results and errors, message classification, and a bounded line reader. |

## Layout

Each crate is a folder under `crates/` and builds and tests alone (`cargo test -p <crate>`). Dependencies point one way:

- No dependency on another crate here: `agent-model-core`, `agent-link-core`, `agent-model-local`, `agent-jsonrpc`, `agent-harness` and `agent-supervisor`.
- Built on one of those: `agent-model-openai` and `agent-model-sqlite` on `agent-model-core`, and `agent-link-ws` on `agent-link-core`.
- Assembled from them: `agent-host`, on `agent-link-core` and `agent-link-ws`.

Inside a crate, `lib.rs` holds the crate's description, its modules and its public names. Every other file holds one type or operation and is named after it; files that share a subject are grouped in a folder, as in `agent-model-local/src/models/`. Tests are in the crate's `tests/` folder, one file per subject, and use the crate through its public API. Where `src/` has a folder, its tests are in a folder of the same name, as in `agent-model-local/tests/models/`, with one `main.rs` that lists them so they build as one test program. Setup that several test files share is in `tests/common/mod.rs`, or in `common.rs` inside such a folder. The one exception is `agent-supervisor/src/recording_tests.rs`, which tests parts of the supervisor that no caller can reach.

## Add only the crates you need

For a local checkout adjacent to your app:

```toml
[dependencies]
agent-model-core = { path = "../agent-engine/crates/agent-model-core" }
agent-model-openai = { path = "../agent-engine/crates/agent-model-openai" }
agent-model-sqlite = { path = "../agent-engine/crates/agent-model-sqlite" }
```

Use the Git repository in another project. You can omit any crate you do not need:

```toml
[dependencies]
agent-model-core = { git = "https://github.com/beelol/agent-engine", rev = "<commit>" }
agent-model-openai = { git = "https://github.com/beelol/agent-engine", rev = "<commit>" }
agent-model-sqlite = { git = "https://github.com/beelol/agent-engine", rev = "<commit>" }
```

Set `rev` to the commit you tested, for reproducible application builds. Nothing is published to crates.io yet.

## Example

```rust,no_run
use agent_model_core::{ModelId, ModelRole};
use agent_model_openai::{OpenAIClient, OpenAIConfig};
use agent_model_sqlite::ModelStore;

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let store = ModelStore::open("model-selection.db")?;
let config = OpenAIConfig::new("http://127.0.0.1:11434/v1", None)?;
let client = OpenAIClient::new(config)?;
let installed = client.models().await?;
let preferred = ModelId::new("qwen3.6:27b")?;
if installed.iter().any(|entry| entry.id == preferred) {
    store.set(ModelRole::Conversation, &preferred)?;
}
let model = store.get(ModelRole::Conversation)?.expect("select a conversation model");
let answer = client.complete(&model, "Be concise.", "Hello").await?;
println!("{}", answer.content);
# Ok(())
# }
```

Set a remote endpoint with an API key read from your application's secret configuration. The client accepts HTTP only for loopback (`localhost`, `127.0.0.1`, or `::1`). A remote endpoint must use HTTPS and have an API key. Redirects are disabled; response bodies are capped at 2 MiB. The SQLite crate stores model IDs only: no credentials, prompts or replies. The calling application is responsible for its own access control, prompt bounds, data handling, and safety policy.

The `/v1/models` endpoint is part of many OpenAI-compatible servers, including Ollama's compatibility API, but some providers may not expose a usable catalog. Applications can still select a known model ID and call `chat` or `complete`.

## Develop

```sh
cargo fmt --all --check
cargo test --workspace
cargo test -p agent-link-core --no-default-features
cargo clippy --workspace --all-targets -- -D warnings
```

The HTTP tests use a fake server bound to local loopback. They do not call a hosted model or download weights.

## Licence checks

The licence check is a shared script, [beelol/license-check](https://github.com/beelol/license-check), pinned by commit in CI's `licences` job. `scripts/release/licenses` runs that same commit locally (it fetches it once into `target/license-check/`). This repository keeps only its config (`deny.toml`, `about.toml`, `REUSE.toml`, `LICENSES/`) and what the check writes. The check needs `jq`, and `pipx` when `uv` is not installed; the last command needs [gitleaks](https://github.com/gitleaks/gitleaks).

```sh
scripts/release/licenses install    # once: cargo-deny 0.21.0 and cargo-about 0.9.3 (and uv if missing)
scripts/release/licenses check      # cargo-deny (deny.toml), the notices and coverage report are current, reuse lint
gitleaks git . --config .gitleaks.toml
```

After a dependency change, `scripts/release/licenses generate` rewrites `THIRD_PARTY_NOTICES.md` (cargo-about with `about.toml`) and the coverage report `docs/licenses/COVERAGE.md`. Each run also writes its full report, with a row for every file, to `target/licenses/COVERAGE.md`; CI puts it in the job summary. To move to a newer licence check, change the commit on the `uses: beelol/license-check@` line, run `generate`, and commit both.

## License

Except where noted (below and/or in individual files), all code in this repository is dual-licensed under either:

* MIT License ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)
* Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)

at your option.

Third-party dependencies keep their own licences; their texts are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [docs/licenses/COVERAGE.md](docs/licenses/COVERAGE.md) shows that every package the crates are built from is covered.

### Your contributions

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions. Each commit carries a DCO `Signed-off-by:` line; see [CONTRIBUTING.md](CONTRIBUTING.md).
