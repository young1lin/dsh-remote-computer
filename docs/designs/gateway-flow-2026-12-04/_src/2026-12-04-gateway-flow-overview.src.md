---
title: The gateway line end to end - sign in with TOTP, join with a link, open with a proof, every request re-checked
lead: The whole flow of main at 4730da9 - who does what at each stage, which credential lives how long, where the flow degrades - and the review findings that wait for the owner. Read from the tree on 2026-12-04; nothing was run for this document.
eyebrow: DRC GATEWAY · Overview
docset: overview
phase: Implemented · simulated locally with the Rust gate · real DSH, plugin over TLS and public address not run
chips: 2026-12-04, Hub, plugin, gate, web, bad:R1 R2 block deployment, warn:R4 R5 block the plugin release, ok:25 simulation checks
updated: 2026-12-04
docs:
  - overview: [2026-12-04-gateway-flow-overview.html, Overview]
  - sequence: [2026-12-04-gateway-flow-sequence.html, Sequence]
  - findings: [2026-12-04-gateway-flow-findings.md, Findings]
---

Document set: [Sequence](2026-12-04-gateway-flow-sequence.html#legend) · [Findings R1-R12](2026-12-04-gateway-flow-findings.md) · the owner's decisions in the final plan (`docs/designs/gateway-final-2026-12-03.md`) · the wire rules in `protocol/page-tunnel-v0.md`. Facts were read from `main` at `4730da9` on 2026-12-04. The simulation numbers are those of the simulation record (`docs/implement/gateway-local-sim-2026-12-03.md`), passed historically and not rerun for this document.

> [!NOTE] Update of 2026-12-04, after the review
> The owner decided Q1-Q8 on 2026-12-04, each with option (a), and the decisions are implemented on the working tree, together with R5, R8, R11 and R12; each task, its tests and what was not run are in the hardening record (`docs/implement/gateway-hardening-2026-12-04.md`). The flow, the lifetimes and the scenarios below still describe `4730da9` as it was reviewed; section 04 and section 07 carry the decisions and the new status.

## 01 One-Page Conclusion {#summary}

<!-- kpi -->
| Value | Description |
| --- | --- |
| 7 | Stages from an account to the end of an access: account, sign-in, join, confirm, open, use, end |
| 10 | Credentials, each with its own lifetime and binding (section 03) |
| 25 | Checks passed by the local simulation: Rust gate, fake DSH, nginx with TLS |
| 0 | Runs against the real DSH, of the plugin over TLS, or on a public address |
| 12 | Review findings: R1 and R2 block a public deployment, R4 and R5 block the plugin's release |

<!-- cols: 3 -->
#### What the flow does well
- The machine only dials out: no open port, no daemon, no command line for the user; its lifecycle is the DSH Host's.
- Every relayed request is checked again: machine cookie, second factor, the newest access row, address, machine online.
- Every ticket is one-time, hashed at rest and bound to what the next step needs; every refusal keeps its code.
- The official page passes unchanged; DSH's own rules decide what it may do.

#### Where it breaks
- R1: a Hub session alone turns TOTP off and enrolls a new secret, so a stolen cookie is the whole account.
- R2: the Hub and every machine page share one origin, so a script in one machine page reaches the Hub API and every other opened machine.
- R4: a transient database error during a reconnect stops the plugin's gate until DSH restarts on that machine.
- R5: the plugin does not handle revocation yet; a revoked machine just looks offline.

#### Why the shape is still right
- An outbound tunnel plus Hub-owned accounts is the right split for "no port, no command line, the official page".
- R1 is one route, R4 one close code, R5 already settled as required before release.
- R2 is the price of the IP-only decision; it has three exits, and the owner picks one in Q2.

<!-- /cols -->

## 02 Requirements and Gaps {#gaps}

| Owner requirement | Current state | Conclusion | Notes |
| --- | --- | --- | --- |
| The official page, unchanged | Prefix stripped, DSH's `set-cookie` dropped, a `/` `Location` prefixed, body untouched (`crates/hub/src/tunnel/relay.rs:617`) | Holds against the fake DSH | The real client's relative URLs come from reading its sources; S8 runs it |
| No open port, no separate daemon | One outbound WSS per machine; the gate runs inside the DSH Host | Holds | |
| Access per account and machine, no levels | One access row, read on every relayed request | Holds | Access means owner power on the machine (R8) |
| A second factor before anything else | The lock holds every route but the TOTP ones | Breaks: R1 | A session can remove the factor it is locked behind |
| A fresh proof before an open or a revoke | Proof at `enter`, renew and revoke | Partly: R2, R3 | The machine cookie outlives the proof by up to 30 days and is reachable from other machine pages |
| A virus must not join a machine silently | One-time link, confirmation on the Hub | Partly: R6, R7 | The code is the ticket's, and the first join trusts the link's Hub |
| Pin the Hub | Pinned by tunnel URL (trust on first use) | Partly: R7, R11 | A signed welcome is designed, not built |
| Mutual revocation | Hub routes and the Rust gate | Partly: R5 | The plugin lacks the frames |
| No silent downgrade of a security check | Refusals carry their codes | Partly: R4 | The opposite failure: a transient error becomes a permanent refusal |

## 03 Main Flow {#flow}

### The whole flow {#flowchart}

Three lanes (who acts) by seven stages (when). Red markers name the [findings](2026-12-04-gateway-flow-findings.md); the sequence figure for each stage is linked in the steps below.

```svg caption="Figure 1 · The whole flow: browser, Hub and machine across seven stages"
<svg viewBox="0 0 980 950" xmlns="http://www.w3.org/2000/svg" role="img" aria-label="Swimlane flowchart. Lanes: browser, Hub, machine. Stage 1 account: the operator runs account add on the Hub host. Stage 2 sign in: password gives a session cookie; without a factor it is locked until the first login enrolls TOTP; finding R1 on the session. Stage 3 join: the browser gets a one-time link with a code, the user carries it to the plugin page, the gate dials the tunnel with a signed hello and the ticket, the Hub takes the ticket and allowlists the key with no access; findings R6 and R7. Stage 4 confirm: the Hub shows the pending code, the browser compares it and picks a lifetime, the Hub creates the access and tells the plugin. Stage 5 open: the browser proves with a TOTP code, enter checks session, factor, proof, access and online and answers an enter ticket, the browser redeems it for a machine cookie; finding R3. Stage 6 use: the official DSH page under the machine path, every request re-checked by the Hub, the gate replays it on loopback with the owner header; findings R2, R8, R9. Stage 7 end: access expires, access revoked, machine revoked or left, Hub restarts, tunnel drops; findings R4, R5, R10.">
<defs>
<marker id="a" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10 z" fill="#1a1f3d"/></marker>
</defs>
<rect x="0" y="0" width="100" height="900" fill="#f6f6f2"/>
<rect x="108" y="0" width="280" height="900" fill="#f0e9fb"/>
<rect x="396" y="0" width="280" height="900" fill="#e9effc"/>
<rect x="684" y="0" width="288" height="900" fill="#fcf0dc"/>
<text x="50" y="23" text-anchor="middle" font-size="12" font-weight="700" fill="#545a78">Stage</text>
<rect x="108" y="0" width="280" height="36" fill="#7646c8"/>
<text x="248" y="23" text-anchor="middle" font-size="13" font-weight="700" fill="#ffffff">Browser (any device)</text>
<rect x="396" y="0" width="280" height="36" fill="#2f5fd0"/>
<text x="536" y="23" text-anchor="middle" font-size="13" font-weight="700" fill="#ffffff">Hub (owner's server, IP:443)</text>
<rect x="684" y="0" width="288" height="36" fill="#a86400"/>
<text x="828" y="23" text-anchor="middle" font-size="13" font-weight="700" fill="#ffffff">Machine (DSH Host + plugin)</text>
<g stroke="#d5d8e6" stroke-width="1">
<line x1="0" y1="124" x2="972" y2="124"/>
<line x1="0" y1="264" x2="972" y2="264"/>
<line x1="0" y1="424" x2="972" y2="424"/>
<line x1="0" y1="554" x2="972" y2="554"/>
<line x1="0" y1="684" x2="972" y2="684"/>
<line x1="0" y1="804" x2="972" y2="804"/>
<line x1="0" y1="900" x2="972" y2="900"/>
</g>
<g text-anchor="middle" fill="#1a1f3d">
<text x="50" y="82" font-size="20" font-weight="700" fill="#c01030">1</text><text x="50" y="100" font-size="12">Account</text>
<text x="50" y="192" font-size="20" font-weight="700" fill="#c01030">2</text><text x="50" y="210" font-size="12">Sign in</text>
<text x="50" y="342" font-size="20" font-weight="700" fill="#c01030">3</text><text x="50" y="360" font-size="12">Join</text>
<text x="50" y="487" font-size="20" font-weight="700" fill="#c01030">4</text><text x="50" y="505" font-size="12">Confirm</text>
<text x="50" y="617" font-size="20" font-weight="700" fill="#c01030">5</text><text x="50" y="635" font-size="12">Open</text>
<text x="50" y="742" font-size="20" font-weight="700" fill="#c01030">6</text><text x="50" y="760" font-size="12">Use</text>
<text x="50" y="850" font-size="20" font-weight="700" fill="#c01030">7</text><text x="50" y="868" font-size="12">End</text>
</g>
<g fill="#ffffff" stroke="#9aa0bb" stroke-width="1">
<rect x="416" y="60" width="240" height="46" rx="8"/>
<rect x="128" y="138" width="240" height="46" rx="8"/>
<rect x="416" y="138" width="240" height="46" rx="8"/>
<rect x="416" y="204" width="240" height="46" rx="8"/>
<rect x="128" y="204" width="240" height="46" rx="8"/>
<rect x="128" y="280" width="240" height="46" rx="8"/>
<rect x="708" y="280" width="240" height="46" rx="8"/>
<rect x="708" y="358" width="240" height="46" rx="8"/>
<rect x="416" y="358" width="240" height="46" rx="8"/>
<rect x="416" y="438" width="240" height="40" rx="8"/>
<rect x="128" y="438" width="240" height="40" rx="8"/>
<rect x="416" y="498" width="240" height="40" rx="8"/>
<rect x="708" y="498" width="240" height="40" rx="8"/>
<rect x="128" y="568" width="240" height="46" rx="8"/>
<rect x="416" y="568" width="240" height="46" rx="8"/>
<rect x="416" y="630" width="240" height="40" rx="8"/>
<rect x="128" y="630" width="240" height="40" rx="8"/>
<rect x="128" y="698" width="240" height="50" rx="8"/>
<rect x="416" y="698" width="240" height="50" rx="8"/>
<rect x="708" y="698" width="240" height="50" rx="8"/>
<rect x="108" y="818" width="165" height="66" rx="8"/>
<rect x="281" y="818" width="165" height="66" rx="8"/>
<rect x="454" y="818" width="165" height="66" rx="8"/>
<rect x="627" y="818" width="165" height="66" rx="8"/>
<rect x="800" y="818" width="165" height="66" rx="8"/>
</g>
<g text-anchor="middle" font-size="12.5" fill="#1a1f3d">
<text x="536" y="79">Operator, on the Hub host</text>
<text x="248" y="157">Sign in: account + password</text>
<text x="536" y="157">Session cookie</text>
<text x="536" y="223">No factor yet: session locked</text>
<text x="248" y="223">First login enrolls TOTP</text>
<text x="248" y="299">Add machine: one-time link</text>
<text x="828" y="299">Plugin page: paste the link</text>
<text x="828" y="377">Gate dials /tunnel</text>
<text x="536" y="377">Take ticket once, allowlist key</text>
<text x="536" y="463">Pending machine shows the code</text>
<text x="248" y="463">Compare the code, pick a lifetime</text>
<text x="536" y="523">Access created: 7-365 d or never</text>
<text x="828" y="523">Plugin: Paired as &lt;name&gt;</text>
<text x="248" y="587">Open: prove with a TOTP code</text>
<text x="536" y="587">enter: session, factor, proof,</text>
<text x="536" y="655">303 + enter ticket (60 s, once)</text>
<text x="248" y="655">Redeem: machine cookie /m/&lt;id&gt;/</text>
<text x="248" y="719">Official DSH page at /m/&lt;id&gt;/</text>
<text x="536" y="719">Every request re-checked</text>
<text x="828" y="719">Gate: DSH on loopback</text>
</g>
<g text-anchor="middle" font-size="11.5" fill="#545a78">
<text x="536" y="96">account add &lt;name&gt; + password</text>
<text x="248" y="174">+ TOTP code once enrolled</text>
<text x="536" y="174">12 h, or 30 d kept; any address</text>
<text x="536" y="240">only whoami, logout, TOTP routes</text>
<text x="248" y="240">scan the secret, send one code</text>
<text x="248" y="316">15 min, with a 6-digit code</text>
<text x="828" y="316">at the machine itself</text>
<text x="828" y="394">signed hello + join ticket</text>
<text x="536" y="394">no access yet; plugin pins Hub</text>
<text x="248" y="604">once within 60 s, or for 10 min</text>
<text x="536" y="604">access and expiry, machine online</text>
<text x="248" y="737">same origin as the Hub app</text>
<text x="536" y="737">prefix stripped, set-cookie dropped</text>
<text x="828" y="737">private header = owner Peer</text>
</g>
<g text-anchor="middle" fill="#1a1f3d">
<text x="190" y="839" font-size="12" font-weight="700">Access expires</text>
<text x="190" y="857" font-size="11">403 grant_expired</text>
<text x="190" y="874" font-size="11">renew with a proof</text>
<text x="363" y="839" font-size="12" font-weight="700">Access revoked</text>
<text x="363" y="857" font-size="11">Hub side or machine side</text>
<text x="363" y="874" font-size="11">403 access_revoked</text>
<text x="536" y="839" font-size="12" font-weight="700">Machine removed</text>
<text x="536" y="857" font-size="11">revoked or left: 1008</text>
<text x="536" y="874" font-size="11">join again with a new link</text>
<text x="709" y="839" font-size="12" font-weight="700">Hub restarts</text>
<text x="709" y="857" font-size="11">proofs and cookies lost</text>
<text x="709" y="874" font-size="11">prove and enter again</text>
<text x="882" y="839" font-size="12" font-weight="700">Tunnel drops</text>
<text x="882" y="857" font-size="11">reconnect 1 s to 30 s</text>
<text x="882" y="874" font-size="11">its streams die with it</text>
</g>
<g stroke="#1a1f3d" stroke-width="1.4" fill="none">
<line x1="368" y1="161" x2="414" y2="161" marker-end="url(#a)"/>
<line x1="536" y1="184" x2="536" y2="202" marker-end="url(#a)"/>
<line x1="368" y1="227" x2="414" y2="227" marker-end="url(#a)"/>
<line x1="368" y1="303" x2="706" y2="303" stroke-dasharray="6 4" marker-end="url(#a)"/>
<line x1="828" y1="326" x2="828" y2="356" marker-end="url(#a)"/>
<line x1="708" y1="381" x2="658" y2="381" marker-end="url(#a)"/>
<line x1="536" y1="404" x2="536" y2="436" marker-end="url(#a)"/>
<line x1="416" y1="458" x2="370" y2="458" marker-end="url(#a)"/>
<path d="M248,478 L248,518 L414,518" marker-end="url(#a)"/>
<line x1="656" y1="518" x2="706" y2="518" marker-end="url(#a)"/>
<line x1="368" y1="591" x2="414" y2="591" marker-end="url(#a)"/>
<line x1="536" y1="614" x2="536" y2="628" marker-end="url(#a)"/>
<line x1="416" y1="650" x2="370" y2="650" marker-end="url(#a)"/>
<line x1="248" y1="670" x2="248" y2="696" marker-end="url(#a)"/>
<line x1="368" y1="714" x2="414" y2="714" marker-end="url(#a)"/>
<line x1="656" y1="714" x2="706" y2="714" marker-end="url(#a)"/>
<line x1="708" y1="734" x2="658" y2="734" stroke-dasharray="6 4" marker-end="url(#a)"/>
<line x1="416" y1="734" x2="370" y2="734" stroke-dasharray="6 4" marker-end="url(#a)"/>
<line x1="536" y1="748" x2="536" y2="816" stroke-dasharray="6 4" marker-end="url(#a)"/>
</g>
<g font-size="10.5" fill="#545a78">
<text x="544" y="197">first login</text>
<text x="536" y="296" text-anchor="middle">the user carries the link to the machine</text>
<text x="682" y="492" text-anchor="middle">machine-confirmed</text>
<text x="828" y="772" text-anchor="middle">one outbound WSS per machine</text>
<text x="544" y="790">at any time</text>
</g>
<g font-size="10" font-weight="700" text-anchor="middle">
<circle cx="652" cy="140" r="11" fill="#c03a3a"/><text x="652" y="144" fill="#ffffff">R1</text>
<circle cx="364" cy="282" r="11" fill="#c03a3a"/><text x="364" y="286" fill="#ffffff">R6</text>
<circle cx="944" cy="282" r="11" fill="#c03a3a"/><text x="944" y="286" fill="#ffffff">R7</text>
<circle cx="364" cy="632" r="11" fill="#c03a3a"/><text x="364" y="636" fill="#ffffff">R3</text>
<circle cx="364" cy="700" r="11" fill="#c03a3a"/><text x="364" y="704" fill="#ffffff">R2</text>
<circle cx="652" cy="700" r="11" fill="#c03a3a"/><text x="652" y="704" fill="#ffffff">R9</text>
<circle cx="944" cy="700" r="11" fill="#c03a3a"/><text x="944" y="704" fill="#ffffff">R8</text>
<circle cx="613" cy="820" r="11" fill="#c03a3a"/><text x="613" y="824" fill="#ffffff">R5</text>
<circle cx="786" cy="820" r="11" fill="#c03a3a"/><text x="786" y="824" fill="#ffffff">R10</text>
<circle cx="959" cy="820" r="11" fill="#c03a3a"/><text x="959" y="824" fill="#ffffff">R4</text>
</g>
<circle cx="120" cy="925" r="9" fill="#c03a3a"/>
<text x="120" y="929" text-anchor="middle" font-size="9" font-weight="700" fill="#ffffff">R</text>
<text x="136" y="929" font-size="11.5" fill="#545a78">A finding in the findings document (R1-R12)</text>
<line x1="430" y1="925" x2="478" y2="925" stroke="#1a1f3d" stroke-width="1.4" stroke-dasharray="6 4" marker-end="url(#a)"/>
<text x="488" y="929" font-size="11.5" fill="#545a78">carried by hand, or an answer</text>
<line x1="700" y1="925" x2="748" y2="925" stroke="#1a1f3d" stroke-width="1.4" marker-end="url(#a)"/>
<text x="758" y="929" font-size="11.5" fill="#545a78">a request or the next step</text>
</svg>
```

### Trust boundaries and the one origin {#boundaries}

```svg caption="Figure 2 · Who trusts whom: one browser origin for the Hub and every machine, and a Hub that commands every machine"
<svg viewBox="0 0 980 480" xmlns="http://www.w3.org/2000/svg" role="img" aria-label="Trust boundaries. Left, the browser holds one origin for the Hub web app at the root and for the pages of machine A and machine B under their paths; red arrows show that a script in machine A's page reaches the Hub API and sends machine B's cookie, and that storage is shared; finding R2. Middle, nginx terminates TLS and passes the client address to the Hub, which holds accounts, the allowlist and access rows in PostgreSQL and proofs, enter tickets and machine cookies in memory, and relays each request as an open frame; finding R8: it can send any open frame. Right, machines A and B each run the plugin and the gate library inside the DSH Host and dial the Hub; the gate replays requests on the loopback DSH web server, whose provider maps the private header to the owner Peer.">
<defs>
<marker id="a" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10 z" fill="#1a1f3d"/></marker>
<marker id="r" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10 z" fill="#c03a3a"/></marker>
</defs>
<rect x="10" y="10" width="330" height="430" rx="12" fill="#f0e9fb" stroke="#7646c8"/>
<text x="25" y="36" font-size="13" font-weight="700" fill="#7646c8">Browser: one origin https://&lt;IP&gt;</text>
<g fill="#ffffff" stroke="#9aa0bb">
<rect x="30" y="56" width="290" height="64" rx="8"/>
<rect x="30" y="176" width="290" height="64" rx="8"/>
<rect x="30" y="296" width="290" height="64" rx="8"/>
<rect x="372" y="190" width="110" height="56" rx="8"/>
</g>
<g fill="#1a1f3d" font-size="12.5" font-weight="700">
<text x="44" y="80">Hub web app at /</text>
<text x="44" y="200">Machine A page at /m/A/</text>
<text x="44" y="320">Machine B page at /m/B/</text>
<text x="427" y="213" text-anchor="middle">nginx :443</text>
</g>
<g fill="#545a78" font-size="11">
<text x="44" y="100">drc_session: Path=/, Strict, HttpOnly</text>
<text x="44" y="220">machine cookie: Path=/m/A/, Lax</text>
<text x="44" y="340">machine cookie: Path=/m/B/, Lax</text>
<text x="427" y="231" text-anchor="middle">TLS, X-Real-IP</text>
</g>
<g stroke="#c03a3a" stroke-width="1.6" stroke-dasharray="6 4" fill="none">
<line x1="120" y1="176" x2="120" y2="124" marker-end="url(#r)"/>
<line x1="120" y1="240" x2="120" y2="292" marker-end="url(#r)"/>
</g>
<g fill="#c03a3a" font-size="11">
<text x="130" y="154">its script: the Hub API answers</text>
<text x="130" y="272">fetch('/m/B/...') sends B's cookie</text>
<text x="30" y="392">One localStorage, IndexedDB and cache</text>
<text x="30" y="410">for the Hub and every machine (to verify)</text>
</g>
<circle cx="318" cy="31" r="11" fill="#c03a3a"/>
<text x="318" y="35" text-anchor="middle" font-size="10" font-weight="700" fill="#ffffff">R2</text>
<rect x="522" y="40" width="200" height="380" rx="12" fill="#e9effc" stroke="#2f5fd0"/>
<rect x="542" y="330" width="160" height="56" rx="8" fill="#ffffff" stroke="#9aa0bb"/>
<text x="622" y="354" text-anchor="middle" font-size="12.5" font-weight="700" fill="#1a1f3d">PostgreSQL</text>
<text x="622" y="372" text-anchor="middle" font-size="11" fill="#545a78">accounts, access rows</text>
<text x="538" y="64" font-size="13" font-weight="700" fill="#2f5fd0">Hub</text>
<g fill="#1a1f3d" font-size="11.5">
<text x="538" y="92">Accounts, TOTP, sessions</text>
<text x="538" y="110">Allowlist, access rows</text>
<text x="538" y="140" font-weight="700">In memory:</text>
<text x="538" y="158">proofs, enter tickets,</text>
<text x="538" y="176">machine cookies</text>
<text x="538" y="206">Relays /m/&lt;id&gt;/ as streams,</text>
<text x="538" y="224">re-checking every request</text>
</g>
<g fill="#c03a3a" font-size="11.5">
<text x="538" y="262">Can send any open frame:</text>
<text x="538" y="280">owner on every machine</text>
</g>
<circle cx="708" cy="52" r="11" fill="#c03a3a"/>
<text x="708" y="56" text-anchor="middle" font-size="10" font-weight="700" fill="#ffffff">R8</text>
<rect x="760" y="30" width="210" height="200" rx="12" fill="#fcf0dc" stroke="#a86400"/>
<text x="775" y="54" font-size="13" font-weight="700" fill="#a86400">Machine A: DSH Host</text>
<rect x="760" y="260" width="210" height="160" rx="12" fill="#fcf0dc" stroke="#a86400"/>
<text x="775" y="284" font-size="13" font-weight="700" fill="#a86400">Machine B: DSH Host</text>
<g fill="#ffffff" stroke="#9aa0bb">
<rect x="775" y="70" width="180" height="56" rx="8"/>
<rect x="775" y="154" width="180" height="56" rx="8"/>
<rect x="775" y="298" width="180" height="44" rx="8"/>
<rect x="775" y="362" width="180" height="44" rx="8"/>
</g>
<g fill="#1a1f3d" font-size="12" font-weight="700" text-anchor="middle">
<text x="865" y="93">Plugin + gate library</text>
<text x="865" y="177">DSH web server</text>
<text x="865" y="325">Plugin + gate library</text>
<text x="865" y="389">DSH web server</text>
</g>
<g fill="#545a78" font-size="11" text-anchor="middle">
<text x="865" y="111">device key, pin, header</text>
<text x="865" y="195">127.0.0.1; header = owner</text>
</g>
<g stroke="#1a1f3d" stroke-width="1.4" fill="none">
<line x1="340" y1="218" x2="370" y2="218" marker-end="url(#a)"/>
<line x1="482" y1="218" x2="520" y2="218" marker-end="url(#a)"/>
<line x1="775" y1="98" x2="724" y2="98" marker-end="url(#a)"/>
<line x1="775" y1="320" x2="724" y2="320" marker-end="url(#a)"/>
<line x1="865" y1="126" x2="865" y2="152" marker-end="url(#a)"/>
<line x1="865" y1="342" x2="865" y2="360" marker-end="url(#a)"/>
<line x1="622" y1="300" x2="622" y2="328" marker-end="url(#a)"/>
</g>
<text x="10" y="466" font-size="11.5" fill="#545a78">Machines dial the Hub (one outbound WSS on /tunnel each); the Hub sends open frames back over it. Red: what the one origin allows.</text>
</svg>
```

### The plugin's gate states {#gate-states}

```svg caption="Figure 3 · States of the plugin's gate (packages/drc-gate/src/gate.ts): which ones retry and which ones end it"
<svg viewBox="0 0 980 300" xmlns="http://www.w3.org/2000/svg" role="img" aria-label="Gate states. idle goes to connecting when a link is pasted or the Host starts; connecting goes to joined on tunnel-ready; joined goes to offline when the tunnel ends; offline goes back to connecting with backoff from 1 to 30 seconds. From connecting, a 1008 bad_join_ticket ends in bad-ticket, a different pin ends in hub-changed, and any other 1008 during the handshake ends in offline with the gate stopped, findings R4 and R5. Unloading the plugin stops the gate from any state.">
<defs>
<marker id="a" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto"><path d="M0,0 L10,5 L0,10 z" fill="#1a1f3d"/></marker>
</defs>
<g fill="#ffffff" stroke="#4a5568" stroke-width="1.2">
<rect x="20" y="70" width="130" height="44" rx="22"/>
<rect x="230" y="70" width="130" height="44" rx="22"/>
<rect x="470" y="70" width="130" height="44" rx="22"/>
<rect x="710" y="70" width="150" height="44" rx="22"/>
<rect x="800" y="210" width="160" height="44" rx="22"/>
</g>
<g fill="#fbe7e7" stroke="#c03a3a" stroke-width="1.6">
<rect x="70" y="210" width="150" height="44" rx="22"/>
<rect x="260" y="210" width="150" height="44" rx="22"/>
<rect x="520" y="210" width="220" height="44" rx="22"/>
</g>
<g text-anchor="middle" font-size="12.5" font-weight="700" fill="#1a1f3d">
<text x="85" y="97">idle</text>
<text x="295" y="97">connecting</text>
<text x="535" y="97">joined</text>
<text x="785" y="97">offline (retrying)</text>
<text x="880" y="237">stopped</text>
</g>
<g text-anchor="middle" font-size="12.5" font-weight="700" fill="#c03a3a">
<text x="145" y="237">bad-ticket</text>
<text x="335" y="237">hub-changed</text>
<text x="630" y="237">offline, gate stopped</text>
</g>
<g stroke="#1a1f3d" stroke-width="1.4" fill="none">
<line x1="150" y1="92" x2="228" y2="92" marker-end="url(#a)"/>
<line x1="360" y1="92" x2="468" y2="92" marker-end="url(#a)"/>
<line x1="600" y1="92" x2="708" y2="92" marker-end="url(#a)"/>
<path d="M785,70 C785,22 295,22 295,68" marker-end="url(#a)"/>
<line x1="260" y1="114" x2="168" y2="208" marker-end="url(#a)"/>
<line x1="312" y1="114" x2="330" y2="208" marker-end="url(#a)"/>
<path d="M350,114 L350,140 L630,140 L630,208" marker-end="url(#a)"/>
<line x1="840" y1="114" x2="872" y2="208" stroke-dasharray="6 4" marker-end="url(#a)"/>
</g>
<g font-size="10.5" fill="#545a78">
<text x="189" y="62" text-anchor="middle">link pasted, Host start</text>
<text x="414" y="84" text-anchor="middle">tunnel-ready</text>
<text x="654" y="84" text-anchor="middle">tunnel ended</text>
<text x="540" y="50" text-anchor="middle">backoff 1 s to 30 s (also while the Hub is unreachable)</text>
<text x="200" y="166" text-anchor="end">1008 bad_join_ticket</text>
<text x="330" y="176">pin differs</text>
<text x="490" y="133" text-anchor="middle">any other 1008 during the handshake</text>
<text x="864" y="166">on unload</text>
</g>
<g font-size="10" font-weight="700" text-anchor="middle">
<circle cx="700" cy="210" r="11" fill="#c03a3a"/><text x="700" y="214" fill="#ffffff">R4</text>
<circle cx="726" cy="210" r="11" fill="#c03a3a"/><text x="726" y="214" fill="#ffffff">R5</text>
</g>
<text x="20" y="288" font-size="11.5" fill="#545a78">Red: the gate ends. bad-ticket wants a new link; hub-changed wants Leave and a new link; offline with the gate stopped waits for a DSH restart.</text>
</svg>
```

### Stage by stage {#stages}

<!-- steps -->
1. **Account**: the operator runs `dsh-remote-hub account add <name>` on the Hub host and gives the password there; the passkey invitation it prints is dead on the IP origin (R12). [Sequence fig. 2](2026-12-04-gateway-flow-sequence.html#signin) `crates/hub/src/main.rs:678` [Implemented]
2. **Sign in**: a password login gives a session locked to the TOTP routes; the first login enrolls TOTP (setup, then one code); every later login needs a code. [Sequence fig. 2](2026-12-04-gateway-flow-sequence.html#signin) `crates/hub/src/router.rs:1185` [Implemented]
3. **Join**: the account asks for a one-time link (15 minutes); the user pastes it on the plugin page at the machine; the gate dials `/tunnel` with a signed hello that carries the ticket; the Hub takes the ticket once and allowlists the device key, with no access yet; the plugin pins the Hub. [Sequence fig. 3](2026-12-04-gateway-flow-sequence.html#join) `crates/hub/src/machine_join.rs:185` [Implemented]
4. **Confirm**: both pages show the matching code; the account confirms and picks the lifetime (7, 30, 90, 365 days or never); the Hub creates the access and sends `machine-confirmed`. [Sequence fig. 3](2026-12-04-gateway-flow-sequence.html#join) `crates/hub/src/router.rs:664` [Implemented]
5. **Open**: a fresh proof (single use within 60 s, or remembered for 10 minutes); `enter` checks the session, the factor, the proof, the access and the machine and answers 303 with an enter ticket (60 s, once, session and address); the Hub redeems it and sets the machine cookie on `/m/<id>/`. [Sequence fig. 4](2026-12-04-gateway-flow-sequence.html#open) `crates/hub/src/tunnel/enter.rs:71` [Implemented]
6. **Use**: every request under `/m/<id>/` is checked again, relayed as an `open` frame, and replayed by the gate on DSH's loopback listener with the private header that the plugin's provider turns into the owner Peer; answers return without `set-cookie`. [Sequence fig. 5](2026-12-04-gateway-flow-sequence.html#relay) `crates/hub/src/tunnel/relay.rs:98` [Implemented]
7. **End and recover**: expiry, revocation from either side, leave, a Hub restart (memory state lost: enter again) and a tunnel drop (reconnect with backoff); the plugin lacks the revocation frames (R5). [Sequence figs. 7-9](2026-12-04-gateway-flow-sequence.html#revocation) `crates/hub/src/tunnel/registry.rs:38` [Blocked]

The main chain across all seven stages is [Sequence fig. 1](2026-12-04-gateway-flow-sequence.html#flow); the refusals a relayed request can meet are [Sequence fig. 6](2026-12-04-gateway-flow-sequence.html#refusals).

### Credentials and lifetimes {#lifetimes}

| Credential | Made at | Lives | Bound to | Kept in |
| --- | --- | --- | --- | --- |
| Hub session cookie (`__Host-drc_session`) | Login | 12 h, or 30 d with "Keep me signed in"; no idle timeout | The account; **not** the address | SHA-256 in `account_sessions` |
| TOTP secret | `totp/setup`, on at `totp/verify` | Until turned off (R1) | The account | `accounts` |
| Proof | `POST /api/v0/prove` with a code | Single use within 60 s, or 10 min remembered | Session and address | Hub memory |
| Join ticket | `POST /api/v0/machines/join` | 15 min, one use | Account and Room | Hash in `machine_join_tickets` |
| Matching code | Derived from the ticket | Confirm within 15 min of the take | The ticket only (R6) | Not stored |
| Device key | The plugin, at the first join | Until a revoke or a leave | The device id `dsh-<12 hex>` | `identity.json` on the machine; public key in `device_allowlist` |
| Hub pin | The plugin, after the welcome | Until a leave or a revoke | The tunnel URL (R7, R11) | `hub-pin.json` |
| Access | Confirmation | 7, 30, 90, 365 days or never | Account and machine | `machine_grants`, newest row read per request |
| Enter ticket | `GET /api/v0/machines/<id>/enter` | 60 s, one use | Machine, session and address | Hub memory |
| Machine cookie (`drc_machine_session`) | Ticket redeem | As long as the session (R3); ends at a Hub restart | Session and address; `Path=/m/<id>/` | Hub memory |
| Private header | The plugin, per Host process | The process | Its exact value | Plugin memory |

## 04 For You to Decide {#decisions}

Each question comes from a finding; the full reasoning, locations and costs are in [the findings](2026-12-04-gateway-flow-findings.md).

<!-- decisions -->
| Q | Question | Rationale | Options | Recommended | Status |
| --- | --- | --- | --- | --- | --- |
| Q1 | How may a session turn TOTP off (R1)? | Today a session alone can, then enroll a new secret: a stolen cookie is the whole account | (a) totp/disable and invitations need a fresh single-use proof;(b) Remove totp/disable from the web, reset on the Hub host only;(c) Keep as is | a | Decided a |
| Q2 | What to do about one origin for the Hub and every machine (R2)? | A script in any machine page reaches the Hub API and every opened machine | (a) Keep one origin for the first release, state the trust domain, harden with Q1, Q3, Q7;(b) One port per machine;(c) One subdomain per machine once a domain exists | a | Decided a |
| Q3 | How long may a machine cookie live (R3)? | It follows the session, up to 30 days, after one proof | (a) Cap at 12 hours, then enter again with a proof;(b) Keep: it follows the session | a | Decided a |
| Q4 | How does a gate tell a refusal from "try later" (R4)? | A database error at hello ends the plugin's gate until DSH restarts | (a) The Hub closes with 1013 store_unavailable and the gate ends only on definitive reasons;(b) The gate retries every refusal with a long backoff;(c) Keep | a | Decided a |
| Q5 | What should the matching code identify (R6)? | It is the ticket's and rides in the link, so it cannot tell which device joined | (a) Derive it from the ticket and the device key, drop it from the link;(b) Keep it, only drop it from the link;(c) Keep | a | Decided a |
| Q6 | How does a machine consent to a Hub at the first join (R7)? | Pasting a link gives that Hub owner control without saying so | (a) The plugin shows the Hub origin and asks first; a configured hubUrl must match;(b) Only the hubUrl match;(c) Keep | a | Decided a |
| Q7 | Should the relay check the Origin (R9)? | The gate rewrites Origin, so DSH's own fence always passes | (a) Refuse a non-GET or an upgrade with a foreign Origin;(b) Keep relying on SameSite=Lax | a | Decided a |
| Q8 | What does an open page see when the Hub refuses it (R10)? | DSH's page does not know the Hub's JSON 401 and 403 | (a) For an HTML navigation the Hub answers its own page or a redirect to /machines;(b) Keep JSON everywhere | a | Decided a |
## 05 Degradation and Boundaries {#scenarios}

Acceptance entry points for the findings, written for a run on the rig of the simulation record (`docs/implement/gateway-local-sim-2026-12-03.md`). None was executed; "today" is read from the code.

<!-- scenarios -->
| Scenario | Preconditions | Steps | Expected checks | Status |
| --- | --- | --- | --- | --- |
| S1 A stolen session and the TOTP {#scn-s1} | An account with TOTP on; its session cookie copied to a second device | From the second device: totp/disable, totp/setup, totp/verify, prove, enter | After Q1: disable answers 403 `proof_required` and nothing changes. Today the chain succeeds. [Sequence fig. 11](2026-12-04-gateway-flow-sequence.html#stolen) | Not executed |
| S2 One machine page reaches another {#scn-s2} | Machines A and B opened once in the same browser | In A's page console: `fetch('/m/B/...')`, then `POST /api/v0/totp/disable` with `x-drc: 1` | After Q2: as decided. Today both succeed. [Sequence fig. 10](2026-12-04-gateway-flow-sequence.html#one-origin) | Not executed |
| S3 Database gone during a reconnect {#scn-s3} | A joined plugin machine; Hub up | Stop PostgreSQL, drop the tunnel (restart nginx), start PostgreSQL after 60 s | After Q4: the plugin reconnects on its own. Today: `offline` until DSH restarts. [Sequence fig. 9](2026-12-04-gateway-flow-sequence.html#stuck) | Not executed |
| S4 Revoke a plugin machine {#scn-s4} | A joined plugin machine | Revoke it on the Hub with a proof | The page says revoked; key and pin deleted; no reconnect. Today: `offline`, key and pin kept. [Sequence fig. 7](2026-12-04-gateway-flow-sequence.html#revocation) | Not executed |
| S5 Hub restart under an open page {#scn-s5} | A machine page open, its event stream live | Restart the Hub | The stream ends; a page navigation leads back to the Hub (Q8); a new proof and enter restore the page. [Sequence fig. 8](2026-12-04-gateway-flow-sequence.html#recovery) | Not executed |
| S6 A network change under an open page {#scn-s6} | A phone with an open machine page | Move from Wi-Fi to mobile data | The next request answers 403 `ip_changed`; a proof from the new address and enter restore it. [Sequence fig. 6](2026-12-04-gateway-flow-sequence.html#refusals) | Not executed |
| S7 A stranger takes the ticket first {#scn-s7} | A leaked link | Another device key joins with it before the owner pastes | The owner's plugin shows `bad-ticket`; after Q5 the Hub's code differs from anything the plugin shows; reject removes the rows. [Sequence fig. 3](2026-12-04-gateway-flow-sequence.html#join) | Not executed |
| S8 The real DSH through the Hub {#scn-s8} | DSH on Windows with the plugin; the Hub behind nginx with TLS | Join over `wss://`, open, chat, upload a file, leave the event stream idle 3 min | The page works unchanged; no request leaves `/m/<id>/`; storage of two machines does not mix. [Sequence fig. 5](2026-12-04-gateway-flow-sequence.html#relay) | Not executed |

## 06 Interface Summary {#code-examples}

| Stage | Route | Guard |
| --- | --- | --- |
| Sign in | `POST /api/v0/login` | Body 4 KiB, 10 attempts a minute per address, lockout after 5 failures |
| Sign in | `POST /api/v0/totp/setup`, `/verify`, `/disable` | Session, `x-drc: 1`, Origin; no proof (R1) |
| Proof | `GET /api/v0/prove/options`, `POST /api/v0/prove` | Session with a factor |
| Join | `POST /api/v0/machines/join`, `/join/confirm`, `/join/reject` | Session with a factor, `x-drc: 1`, Origin |
| Open | `GET /api/v0/machines/<id>/enter` | Session, factor, proof, access, expiry, online |
| Use | `/m/<id>/...` | Machine cookie, factor, access, address, online |
| Revoke | `POST /api/v0/machines/<id>/grant/revoke`, `/revoke`, `/renew` | Proof |
| Tunnel | `GET /tunnel` (WebSocket) | Signed hello, admission, pin, replay cache |
| Plugin | `/api/dsh-remote-computer/status`, `/join`, `/name`, `/leave` | Marker header `x-dsh-remote-computer: 1` and the server's own Origin |

The join link, the one URL that carries a ticket:

```text
https://<public IP>/add#ticket=<one-time ticket>&room=<Room>&code=<6 digits>
```

The hello a gate sends at the first join (`crates/drc-protocol`; the `auth` members are signed with the device key):

```json
{
  "t": "hello",
  "role": "host",
  "deviceId": "dsh-<12 hex>",
  "name": "<machine name>",
  "room": "Home",
  "auth": { "kid": "<key id>", "pub": "<Ed25519 public key>", "nonce": "<32 bytes>", "ts": 0, "sig": "<signature>" },
  "caps": ["drc.pagetunnel.v0"],
  "join": { "ticket": "<one-time ticket>" }
}
```

## 07 Status and To-Dos {#status}

<!-- track -->
| ID | Stage | Status | Progress |
| --- | --- | --- | --- |
| 1 | Hub, web app, Rust gate, plugin on main | Implemented | 100% |
| 2 | Local simulation with the Rust gate and a fake DSH | Done 2026-12-04 | 25 / 25 |
| 3 | Owner decisions Q1-Q8 | Decided 2026-12-04 | 8 / 8 |
| 4 | Fixes for R1, R4, R5 and Q1-Q8; documents for Q2, R8, R11, R12 | Done 2026-12-04, local tests only | 100% |
| 5 | The plugin over TLS against the real DSH (S8) | Not started | 0% |
| 6 | Public deployment | Not started | 0% |

| Item | Status | Basis or next step |
| --- | --- | --- |
| The DSH client asks for relative URLs only | To verify | Read from DSH's sources in the final plan (`docs/designs/gateway-final-2026-12-03.md`) section 2; S8 runs it |
| DSH's browser storage with two machines on one origin | To verify | R2, item 3; S8 |
| Let's Encrypt's IP certificate profile and its renewal | To verify | R11, against the owner's running setup |
| The 25 simulation checks | Passed historically, not rerun | The simulation record (`docs/implement/gateway-local-sim-2026-12-03.md`) |
| The plugin's revocation frames | Settled as required before release | The final plan (`docs/designs/gateway-final-2026-12-03.md`) section 8 |
