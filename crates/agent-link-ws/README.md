# agent-link-ws

The WebSocket carrier for `agent-link-core`: a listener on a local interface, pairing with the
owner's confirmation, authenticated reconnects, a revocation check on every received frame, a
device-side client, and local discovery records with a multicast DNS (`mdns-sd`) implementation.

`LinkServer::bind_loopback` / `bind_local` take the application's `SessionHandler`, which is
called once per authenticated session with a `Peer` and a `Link` that reads and writes the
app's own frame types. `/pair` carries pairing message 1 and `/session` a reconnect; any other
path is refused at the HTTP upgrade. Peers outside loopback, private and link-local ranges are
dropped before the handshake (plus any CIDR the owner adds). At most `MAX_PENDING_HANDSHAKES`
(16) connections, direct and relayed together, may be in their handshake at once; the listener
closes any connection past that.

`LinkClient::pair` and `connect` are the device side; `pair_via` and `connect_via` reach a host
through a relay. A host that calls `LinkServer::attach_relay` keeps an outbound control connection
to the relay (`HOST <host id>\n`), answers each `OPEN <token>\n` with a data connection
(`DATA <token>\n`), and serves the device's `/via/<host id>/pair|session` upgrade on it with the
same pairing and Noise handshake, so a relay forwards encrypted bytes only. No relay ships here.

`discovery::DiscoveryRecord` carries only the protocol major and the host's key fingerprint and never authenticates an endpoint;
`EndpointCandidate::connect` updates the saved address only after the pinned-key handshake.
The mDNS advertiser and browser take the application's service type (for example
`_app._tcp`) and register on the local interface only.

Tests (`cargo test -p agent-link-ws`): pairing, echo, counter replay refusal, reconnect,
revocation of a live session, denied pairing, closed offers, foreign-domain codes, unknown
paths, the cap on connections still in their handshake, discovery record and zone parsing.

