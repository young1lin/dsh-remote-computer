# Trust This Device for Seven Days, and the Account's Own Sessions (2026-12-16)

The owner's requests of 2026-12-16 and what they changed in the Hub and its web app. The owner's words are
paraphrased in English; the original conversation is in Chinese.

## What happened

Opening a machine asked for an authenticator code every time. The proof dialog had a box that remembered the
proof for ten minutes, unchecked by default, and ten minutes later the dialog was back. And the account had no
page to see its other sign-ins or to end one: a cookie left in another browser lived until its twelve hours
were over.

## Why neither existed

- Both existed on the first line and went on 2026-12-05 at the owner's request
  ([the record](hub-admin-2026-12-05.md)): a Devices page listed the browsers an account had signed in from,
  named by a browser fingerprint (`@fingerprintjs/fingerprintjs`, `fingerprint.ts`), with a revoke. On this Hub
  "device" also means a machine's key; the two meanings confused the owner, and the account devices went as a
  leftover. The cost was written down then: the Hub no longer lists sessions by browser. The command line's
  `account sessions` and `account revoke-session` stayed.
- The first answer of 2026-12-16 (to "is there no better way than signing in and proving again and again")
  proposed an access token with a refresh token and named no control over the sessions. That was the wrong
  order: a token does not stop the asking (a gated action would still need the second factor), and the missing
  piece was a long trust that the account can see and end.
- A browser fingerprint is a label, not a credential. FingerprintJS says so in its own README (Limitations:
  its identifiers are less accurate than a UUID, not unique, changed by a browser update, and can be spoofed or
  reverse-engineered: <https://github.com/fingerprintjs/fingerprintjs>). The Hub does not read a fingerprint
  again: the sessions are told apart by what a request already carries, the browser's User-Agent excerpt, the
  address of the sign-in, the latest address and the times. The credential stays the session cookie, which no
  page can read; ending a session is the Hub refusing that cookie from then on, which is what a revoke of a
  cookie is.

## Owner decisions of 2026-12-16

1. **Trust this device for seven days.** The owner's words: "Q1, trusting this device for seven days, is that
   not possible? Give a checkbox; today there is not even a checkbox."
   - Reason: opening a machine is the work of every day; a code each time was a cost, not a protection.
   - Benefit: one proof a week per browser. Every Open, renewal and revoke in between asks for nothing.
   - Cost: for seven days something acting as that session from that address (a script in a machine's page,
     which shares the Hub's origin; section 2 of [the architecture](../ARCHITECTURE.md)) opens the account's
     other machines without a proof, as it could within the ten minutes before. It still cannot change a
     factor, invite, change the password or act as an administrator: those take a single-use proof.
2. **The account sees its sessions and ends the others.** The owner's words: "why not make a page where I
   can revoke the sessions of my account on other devices? Every sign-in records the IP and the device
   information."
   - Reason: a trust that can be seen and ended is a setting; one that cannot is a risk.
   - Benefit: a browser the account does not know is signed out with one click, from any device the account is
     signed in on.
   - Cost: none beyond the list. The addresses are labels (a proxy hides one, a mobile network changes one),
     and the end of a session takes no proof: it hands out nothing. A thief holding one cookie could end the
     account's other sessions, which locks out nobody who can sign in again.

3. **The machine cookie of a trusted device follows the trust.** The delivery of the first two asked it as Q1:
   the cookie of a machine's page, capped at 12 hours since 2026-12-04 (Q3 of the flow review), on a device that
   is trusted for seven days. The owner's answer: the recommendation, to follow the trust.
   - Reason: the person is asked for no proof until the trust ends, so the cap guards nothing the trust does not
     already hold. Without it every page broke at its thirteenth hour and was reopened, proofless, for the rest
     of the week.
   - Benefit: a page opened on a trusted device stays usable for the week, to the trust's end. A Hub restart, a
     network change or the end of the access still ends it.
   - Cost: a stolen machine cookie of such a page works for up to seven days, from the address that entered
     only, as the Hub cookie of that device already does; and the bound of section 2 on a same-origin script
     (what a machine cookie lives) is seven days on a trusted device, not twelve hours.

Technical defaults, each one the owner may turn over:

- The box is checked by default. Under the rule of 2026-12-03 20:45 it was opt-in, and the owner's complaint
  was the asking.
- A session whose device is trusted lives until the trust's end and twelve hours more, unless it already ends
  later ("Keep me signed in" gives thirty days). This touches the standing constraint that the "Keep me signed
  in" checkbox sets the Hub session. Reason: a twelve-hour session would have ended the trust after half a
  day, and seven days would not mean seven days. Benefit: the promise holds without that box. Cost: a session
  lives up to 7 days 12 hours with "Keep me signed in" unticked, and ends early only by signing out or on the
  Sessions card. The alternative not taken: cut the trust at the session's end, which brings the asking back
  after twelve hours.
- The trust is kept in PostgreSQL with the session's row (`trusted_until`, `trusted_ip`, migration `0006`), so
  a Hub restart does not ask again; it ends with the row (a logout, an expiry, a password change, a disabled
  account, the account ending the session).
- The trust is bound to the address that proved, as every proof is: a phone that changes networks asks.
- The card is named for sessions, and its badge for the current one, not for devices: on this Hub the word is a
  machine's key (the owner's decision of 2026-12-05). The box keeps the owner's own words, "trust this device".
- The end of a session takes no proof. No fingerprint library: the User-Agent excerpt labels a row.

## The change

- `crates/hub/migrations/0006_session_trust.sql`: `account_sessions` gains `sign_in_ip`, `last_ip`,
  `trusted_until` and `trusted_ip`.
- `crates/hub/src/proofs.rs`: the remembered proof of ten minutes is gone. What remains in memory is the
  single-use proof (sixty seconds) and the sign-in's (2026-12-15). `Trust { ip, until_ms }`, with `covers`, is
  the value a live session carries.
- `crates/hub/src/sessions.rs`: `SessionRow` carries `signInIp`, `lastIp` and `trustedUntilMs`; `insert` keeps
  the sign-in's address as both addresses; `lookup` reads the trust and moves the latest address (with the
  touch of `last_seen_at`, at most once a minute, when the caller passes an address); `list` (live rows or
  all), `trust` (sets the trust and carries `expires_at` on to `trusted_until` plus twelve hours unless the
  session ends later), `revoke_of` (a live row only: one that ran out answers 404), `carried_until`,
  `set_cookie_until`.
- `crates/hub/src/accounts.rs`: every sign-in passes its address; `whoami_from` and `whoami_hash_from` keep
  the latest address; `own_sessions`, `trust_device`, `revoke_own_session` (which ends that session's streams
  and machine cookies, as a logout does).
- `crates/hub/src/router.rs`: `GET /api/v0/account/sessions` and `DELETE /api/v0/account/sessions/{id}`
  (204; 404 `not_found` for any other id; 409 `current_session` for the asking one; 400 `invalid_request` for
  an id that is not 64 hex characters), audited as `session.revoked` with the first eight hex characters of
  the session's hash; `fresh_proof` passes on a trust or spends a single-use proof; `single_use_proof` is
  unchanged, a trust does not cover it; `whoami.rememberedProofUntil` reports the trust while it covers the
  request's address; `POST /api/v0/prove { remember: true }` sets the trust and sends the session cookie
  again with the longer life.
- `crates/hub/src/tunnel/relay.rs` and `tunnel/enter.rs`: the admission of an enter navigation passes on a
  trust; the relay's `admit` and the enter's redeem keep the latest address; the machine cookie a redemption
  sets ends at the trust's end, in place of `machine_cookie_ttl`, when the trust covers the address that
  entered (Q1), and never past the Hub session.
- Web app: `apps/web/src/pages/ProveDialog.tsx` (the box, checked; absent on the single-use dialogs); the
  Sessions card of `apps/web/src/pages/Security.tsx`, with `apps/web/src/ua.ts` turning a User-Agent into
  "Firefox 133 · Windows"; `api.sessions()` and `api.sessionEnd(id)`; the texts of both languages;
  `session.revoked` in the activity list; the notice of a closed machine page (`locales/*/refusal.ts`) names
  the device's trust instead of twelve hours.
- Documents: [the architecture](../ARCHITECTURE.md) (sections 2, 3 and 7), [the feature list](../FEATURES.md),
  [the contract](../../protocol/page-tunnel-v0.md) (the proof paragraph), both READMEs, the web app's README,
  and `AGENTS.md` (the reading order and the lifetime constraint). The final plan of 2026-12-03 keeps its
  ten-minute row as the decision of its day.

No identifier of the tunnel's wire changes; the plugin and the two gates are untouched.

## Verification

Run on 2026-12-16 on the owner's development machine, on the tree of `3bea32a` (the trusted device and the
sessions), `bce1568` (Q1) and `97cde8d` (the release):

- The Hub crate, `cargo test -p dsh-remote-hub -j 4` through WSL against a disposable database on the
  scratch PostgreSQL container (the scripts and logs under `.local/verify/trusted-device/`, owner-local):
  257 passed, 0 failed, 1 ignored (the unit tests and the `accounts`, `admin`, `admission`, `passkeys`,
  `traffic_buckets` and `tunnel` suites). The suite ran after each change; the last two runs are this result.
  The PostgreSQL-backed tests ran, they were not skipped. No compiler warning comes from a file this change
  touched (the six in the log are older ones, in files it did not).
  - `proofs::tests` (rewritten): a single-use proof lives sixty seconds, is spent once and by one action;
    the sign-in's proof opens one machine; nothing is remembered in memory any more.
  - `sessions::tests::a_trust_carries_the_cookie_on_and_reads_back_only_whole`: the carried end, the cookie
    header, and the columns read back.
  - `an_account_lists_its_sessions_and_ends_another_of_them` (accounts): the list's shape and addresses, the
    move of the latest address, the trust on a row, the CSRF header, 400, 409, 404 for a session of another
    account, 204 and the ended cookie refused, 404 again, 404 for a session whose twelve hours ran out, and the
    audit record.
  - `a_trusted_device_opens_for_seven_days_and_its_session_outlives_the_trust` (tunnel): six days later an
    enter is handed over with no proof; at seven days whoami reports nothing and the enter is refused
    `proof_required`; the session ends at the trust's end and twelve hours. The machine cookie set on the
    first day is for seven days (Q1), still passes the relay and the gate on day six, and is refused by the
    Hub itself, 401 `unauthenticated`, with the trust's end.
  - The proof test and the refused-navigation test follow the seven days; the cookie-cap test keeps its 12
    hours for a session that is not trusted, under 30 days as under 12, and gets seven days on a trusted one
    (Q1); the factor changes, the invitation, the password and the administrator changes still need a
    single-use proof (the admin and passkey suites).
- `node scripts/verify-all.mjs --only docs,rust,web`, the last run on the final tree: PASS for the three gates
  (docs: the links, the English check, the skills, no private data; web: typecheck, `node --test` with the new
  `ua` and `api` tests, the Vite build; rust: `cargo test --workspace -j 4` through WSL, 370 passed, 0 failed,
  1 ignored over the workspace, doc-tests included, the Hub's PostgreSQL-backed suites against the scratch container through a
  git-ignored `.env`, none skipped). The run folders are under `.local/verify/`, owner-local.
- Q1, after it (the same day): the tunnel suite again with the two changed tests, 67 passed
  (`trust-10.log`), and `node scripts/verify-all.mjs --only docs,rust,web` once more: PASS (rust 370
  passed, 0 failed, 1 ignored, none skipped). One earlier run of the suite failed on the cookie-cap test,
  whose first half entered through the rig's trusted helper and so got the seven days where it expected the
  cap: the helper, not the Hub. That half now enters with the sign-in's own proof and with a single-use one.
- A live check on the Hub binary built from this tree (a debug build with the built `dist/`), started
  against a disposable database and a disposable account (`.local/verify/trusted-device/live.cjs` and
  `live-second.cjs`, the logs beside them). The binary applied migration `0006` at its start. 26 checks
  passed: the cookie of a sign-in lasts 12 hours; `prove` with `remember` answers `remember: true`,
  `validForMs` 604 800 000 and the cookie again with `Max-Age` 648 000, and the same code again is refused;
  whoami reports the trust for seven days and the session for 7 days 12 hours; the list names the browser,
  both addresses and the trust; a second sign-in appears with its own browser; ending it on itself is 409,
  a malformed id 400, from the first session 204, its cookie then 401 and a second end 404; the audit trail
  holds `session.revoked`; after a Hub restart the session and its trust are the same; a logout ends it.
- A real browser (headless Chromium through agent-browser) on that Hub, the Chinese texts: the card lists
  both sessions, "Firefox 133 · Windows" with the trust's end and the end button, and the asking one badged
  as the current session with no button. The button ended the other one (the notice, the row gone, its cookie
  refused, the row in the activity list below). A screenshot is among the owner-local outputs
  (`security-card-zh.png`). The automation browser's own row first read "Safari 537": `HeadlessChrome` names
  no `Chrome` token, and the Safari token of a Chromium string is a build number, not a version. `ua.ts`
  learned the former and takes the name alone for the latter.
- On the release commit `97cde8d`: `node scripts/verify-all.mjs --only docs,rust,web` once more, PASS (rust
  370 passed, 0 failed, 1 ignored, none skipped). The release binary (`cargo build --locked --release -p
  dsh-remote-hub -j 4` in WSL) was checked before it went anywhere: the built `dist/` is in it byte for byte
  (`index.html`, both favicons, this build's script and stylesheet), the scripts of the two previous builds
  are gone, and the trust is in the script and in the Hub's own strings
  (`.local/verify/trusted-device-deploy/check-binary.cjs`, owner-local). The same live check as above ran
  against that release binary on a fresh database: 26 of 26 passed, migration `0006` applied by it
  (`live-check.log` beside the check).

Not run: a machine page opened through a running Hub and gate by a trusted device (the gate needs a DSH to
serve; the tunnel suite covers the admission with its own gate); the proof dialog in a browser (it appears
before the Open of a machine; its change is the box's default and its text, covered by the typecheck, the
tests and the build); the `client-ts`, `gate` and `plugin` gates (nothing of theirs changed). `cargo fmt`: the WSL toolchain has no rustfmt and the Windows one disagrees with the crate, as
on 2026-12-15.

One note on the environment: the cargo target directory is shared with a worktree that was removed earlier,
and its cached `page-tunnel` library and `drc-protocol` test binary carried paths baked from
`CARGO_MANIFEST_DIR`, so a contract-vector test failed on a missing file in two runs. A touched source of
each crate rebuilt it from this checkout; the gates then passed. Nothing in the tree changed for it.

## Limitations

- One origin is one trust domain (section 2, unchanged): within the trust a script in a machine's page can
  open the account's other machines, and with Q1 such a page lives as long as the trust. A domain name per
  machine would bound it.
- The trust follows the address: a phone that changes networks asks again, with the box checked again.
- The browser label is what the browser says of itself; two browsers of one version look alike, and the
  times and the end button are what tell them apart.
- On the test server nothing was driven in a browser: a sign-in, the checked box, the Sessions card and a machine
  page opened from a trusted device need an account there, and the owner checks them (as on 2026-12-15).

## Release and deployment

- Released as Hub 0.1.10 on the owner's answer of 2026-12-16 that the release and the deployment to the test
  server were needed (Q2). `97cde8d` bumps `crates/hub/Cargo.toml`, `Cargo.lock` and the statements of the
  current line (AGENTS.md, both READMEs, SECURITY.md, the architecture, the feature list); the annotated tag
  `v0.1.10` is on it, and `main` and the tag were pushed together (`3bea32a`, `bce1568`, `97cde8d`). A plain
  `v*` tag is a Hub release and publishes nothing to npm; the plugin stays 0.1.4.
- Built in WSL from `97cde8d` (`cargo build --locked --release -p dsh-remote-hub -j 4`): the binary's sha256
  begins `664e05596b3cea0e`, 14,655,976 bytes, and it reports version 0.1.10.
- Installed on the owner's test server on 2026-12-16 (16:58 CST), the procedure of 2026-12-15 again: pushed
  through the owner's deployment path, the hash verified there, 0.1.9 kept beside the installed binary as the
  rollback file, swapped under the deploy lock, the service restarted. After it: healthz reports version 0.1.10
  with PostgreSQL enabled; migrations 1 to 6 are recorded, `0006` by this start, with the four columns on
  `account_sessions`; the served script, stylesheet and both favicons equal the built files; both host peers
  reconnected within a second; the public TLS origin's sign-in page names this build's script. The script
  is `/assets/index-8OJInXTQ.js`, the stylesheet of 0.1.9 unchanged.
- What the restart did: the Hub's in-memory machine cookies were dropped, as on every restart, so a machine
  page that was open asks to be opened again, with no proof on a trusted device; the sessions in PostgreSQL
  stayed as they were, without a trust until their next proof with the box checked.
- Rollback: install the kept 0.1.9 binary back over the installed one and restart the service. It ignores
  the four columns `0006` added, which are nullable.
- Not exercised there: a sign-in, the checked box and the first Open that follows on that server; the owner
  checks them.

## Later the same day: the card made visible

The owner, signed in on the test server with the one session of that browser, wrote that there was no page,
no button, nothing to see. The access log of that evening showed the list asked for and answered on the
Sign-in security page: the card was there, at the bottom of the last page of the navigation, in the state of a
single session. In that state it had no action: the only row carried the badge "this session", its button was
withheld by design (signing out is its way out), and nothing said whether another session existed. The
explanatory text was in both dictionaries and rendered by nothing. A card whose only visible part is a badge
reads as no card.

The change:

- Every row acts. Another session's row ends it (`End session`; it was called "Sign out", the sidebar's word
  for leaving this browser); the current row signs out, as the sidebar does.
- A row under the list states the count of the other sessions and holds one button, `End all others`:
  `DELETE /api/v0/account/sessions`, 200 `{ ended }`, the asking session staying, a `session.revoked` record
  for each, no proof, the Origin and the CSRF header checked as for the end by id. With no other session the
  row says so in words and the button is disabled.
- The explanatory text is rendered under the title.

Verification (2026-12-16, 18:06, on the tree of this commit):

- The gates `docs`, `web` and `rust` of `node scripts/verify-all.mjs`: PASS (the Rust tests with PostgreSQL:
  371 passed, 0 failed, 1 ignored). The new `an_account_ends_its_other_sessions_at_once` covers the count, the
  two cookies refused at once, the asking session staying, the record for each, the CSRF rule and the zero.
- A headless browser on a local Hub built from the commit (the scripts and screenshots under
  `.local/verify/sessions-card/`, owner-local): the sign-in through the page with a code, then the card with
  one session (Chinese), with two (English, a second sign-in through the API), and after a click on
  "End all others": one row, the notice, the record in the activity list, the button disabled.
- Released and installed on the test server the next night, on the owner's word: the section below.

## Release of the card: Hub 0.1.11

- `5eb9957` bumps `crates/hub/Cargo.toml`, `Cargo.lock` and the statements of the current line, after
  `75966e6` (the card); the annotated tag `v0.1.11` is on it, and `main` and the tag were pushed together. The
  gates `docs`, `web` and `rust` passed on the release tree (371 Rust tests with PostgreSQL, 0 failed,
  1 ignored).
- Built in WSL from `5eb9957`: the binary's sha256 begins `c1dec3fdb2f86123`, 14,689,208 bytes, and it reports
  version 0.1.11. It embeds this build whole: the script `/assets/index-DnMz6Yyh.js` (sha256 begins
  `2ebc40686d1809ee`), the stylesheet of 0.1.10 unchanged, both favicons; the scripts of 0.1.9 and 0.1.10 are
  gone from it.
- The release binary ran the live check on a disposable database, 32 of 32: the 26 of 0.1.10 and, new, a third
  sign-in ended by the one button with `{ ended: 1 }`, its cookie refused at once, the asking session and its
  trust kept, `{ ended: 0 }` when nothing is left, and a second `session.revoked` record.
- Installed on the owner's test server on 2026-12-17 (01:37 CST), the procedure of the day before: the hash
  verified there, 0.1.10 kept beside the installed binary as the rollback file, swapped under the deploy lock,
  the service restarted. After it: healthz reports version 0.1.11 with PostgreSQL enabled; migrations 1 to 6
  are recorded and none is new; the served script, stylesheet and both favicons equal the built files; both host
  peers reconnected; the public TLS origin's sign-in page names this build's script. The sessions in PostgreSQL
  were kept, three live with their trusts: nobody signs in again.
- Rollback: install the kept 0.1.10 binary back over the installed one and restart the service.
- Not exercised there in a browser: the card with the owner's own sessions; the owner looks at it.

Still open, for the owner's decision: ending, at each sign-in, the same browser's older sessions from the same
address (the cost: two profiles of one browser on one network end each other's sessions).
