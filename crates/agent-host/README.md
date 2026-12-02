# agent-host

Assembles a paired-device gateway for one application: the JSON call protocol over
`agent-link-ws`, the app's `MethodTable` and `Dispatcher`, exactly-once request execution
through the device ledger, and a `status` method every host answers.

The application implements `Dispatcher`: `methods()` classifies each method as `Read`,
`Control` or `LocalOnly`; `scope_of()` decides whether a device is `Full` or `Watch`;
`call()` runs a method; `status()` adds app fields (for example whether a local model is reachable).
The host refuses unknown and local-only methods and control methods from watch devices before
`call` runs, records every outcome against the request id so a reconnect that retries the same
request gets the recorded outcome without running it again, and refuses a result that does not
fit the link limit. The model endpoint is never exposed: a device reaches only the dispatcher.

`Host::bind_loopback` serves the simulator; `bind_local` a phone on the same network. The owner
controls are `open_pairing`, `pending_devices`, `confirm_pairing`, `devices` and `revoke`.
`HostClient` is the device-side helper (`call`, `call_with_id`).

Tests (`cargo test -p agent-host`): status and classification, watch scope, oversized results,
exactly-once across reconnects, revocation, unpaired devices.

Not built yet: the `agent-hostd` binary. Each application supplies its own dispatcher.
