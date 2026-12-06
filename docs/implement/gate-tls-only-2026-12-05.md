# A Hub on Another Machine Over TLS Only (2026-12-05)

The second item the owner agreed to fix before any deployment (see
[the stream expiry record](hub-stream-expiry-2026-12-05.md) for the conversation). Nothing was deployed for this
change.

## The Gap

The plugin accepted `ws://` and `http://` Hub addresses for any host (`parseHub` in
`packages/dsh-plugin/src/shared/status.ts`), and so did the gate library's join link and tunnel url
(`packages/drc-gate/src/join.ts`) and the Rust gate (`crates/gate/src/tunnel.rs`, `main.rs`). A link from a Hub
served over plain http on a public address would have dialled it in clear. That tunnel gives the Hub control of
the machine's DSH, and the relayed pages carry the browser's traffic and DSH's answers.

## Decision

- **Rule.** A Hub whose host is not this machine is reached over TLS only: `https://` or `wss://`. This machine
  is `localhost`, an address of 127.0.0.0/8, or `::1` (`isLoopbackHost` in the gate library and the plugin,
  `is_loopback_authority` in the Rust gate). The refusal names the host and the scheme, never the link: a join
  link carries its ticket.
- **Where it is enforced.**
  - The gate library refuses an `http://` or `ws://` join link (`parseJoinLink`, so `parseJoin` throws a
    `TypeError`) and a plain-text tunnel url (`tunnelUrl`, so `startGate` throws). The upstream check of
    `loopbackOf` now uses the same `isLoopbackHost`.
  - The plugin refuses such a `hubUrl` setting when the configuration is read (`resolveConfig`). Its join route
    answers 400 with the library's reason before anything is saved. Its gate service stays `idle` with the
    reason before any dial, also for a link saved or a Hub pinned before this change (`plainTextHub`).
  - The Rust gate refuses such a `--hub` (`TunnelConfig::tunnel_url`) and such a join link (`parse_join_link`).
- **Reason.** No part of the line should send the owner's control of a DSH, or a person's pages, in clear
  between machines.
- **Benefit.** A mistyped or downgraded link cannot make a machine dial a public Hub without TLS.
- **Cost.**
  - A Hub on the local network served over plain http (for example `http://192.168.1.20:50590`) is refused; it
    needs TLS. A self-signed certificate then needs to be trusted by the DSH Host's Node (for example through
    `NODE_EXTRA_CA_CERTS`); that path was not tried.
  - Only the literal names count: a host name that resolves to a loopback address, such as an entry in the hosts
    file, is not this machine to the rule.
  - A machine pinned to a remote `ws://` Hub stays `idle` with the reason until it leaves and joins again with
    an `https://` link.
  - `ws://` stays for a Hub on this machine: local work, the owner's Hub at `http://localhost:50590` that the
    three test instances use, and the simulations, whose gates dialled `ws://` on loopback behind a TLS proxy.

## Verified

Outputs are under `.local/verify/expiry-2026-12-05/` and `.local/verify/20261205-204200/`.

- `node scripts/verify-all.mjs --only gate,plugin` (`ts-1.log`): both passed. The gate library ran 63 tests,
  the plugin 85, each package's `tsc` passed, and the plugin bundle was built. The new tests:
  - `a Hub on another machine is reached over TLS only` (`packages/drc-gate/test/join.test.ts`): three plain-text
    links of other hosts are refused without the ticket in the message; loopback links keep `ws://`; an https
    link of a LAN address gives `wss://`.
  - `startGate` with `ws://hub.example/tunnel`, or a ticket with `hubWs: 'ws://10.0.0.5:50590'`, throws
    (`gate.test.ts`).
  - The plugin's setting (`config.test.mjs`), its join route (`routes.test.mjs`: 400, nothing saved, no ticket
    in the answer) and its gate service (`gate-service.test.mjs`: idle with the reason and no start, also for a
    saved link, then a loopback Hub starts).
- `cargo test --workspace -j 4` in WSL (`rust-test-1.log`): the Rust gate's
  `a_hub_on_another_machine_is_dialled_over_tls_only` and
  `an_http_join_link_of_a_hub_on_another_machine_is_refused_without_the_ticket` passed with the rest.

## Not Verified

- No gate has dialled a Hub over TLS yet: the TypeScript gate's `wss://` through Node's global WebSocket, and
  the trust of a certificate, are untested.
- The plugin with this change was not installed into the test instances; they use the loopback Hub, which the
  rule leaves as it is.
