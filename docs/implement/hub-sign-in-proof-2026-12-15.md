# The sign-in is the proof of its first Open (2026-12-15)

## What happened

An account with an authenticator app signed in with its code and then, to open its own machine, was asked for a
code again ("Confirm it is you"). The code it had just typed was refused as a replay, so the person waited for
the authenticator's next code, up to thirty seconds, before the first Open of every sign-in.

## Cause

Both checks are right on their own, and together they cost a wait:

- The sign-in accepts a code only for a time step later than the last accepted one, and stores that step
  (`totp_last_step`, `crates/hub/src/accounts.rs`, the floor of `totp::verify`): a code is single-use by RFC 6238
  practice.
- `POST /api/v0/prove` checks the code against the same floor, so the sign-in's code, still on the screen, is a
  replay.
- Opening a machine needed a fresh proof (the owner rule of 2026-12-03 20:05, refined at 20:45: single-use for
  sixty seconds, or opt-in remembered for ten minutes), and the page showed the dialog unless a remembered proof
  was live. A sign-in recorded no proof.

## Owner decision of 2026-12-15

Of the options put to the owner (A: the sign-in counts as the proof of the first Open; B: a "don't ask again for
ten minutes" box at the sign-in; C: accept the sign-in's code once more), the owner chose A ("this is a user
experience problem; A is fine"). B and C were not taken. This changes the rule of 2026-12-03 20:05 for the first
Open after a sign-in only.

- Reason: the second code proved nothing the sign-in had not proved seconds before, on the same device and
  address; the wait was the cost of two checks meeting, not of a threat.
- Benefit: the first Open after a sign-in follows at once, with no second code and no wait.
- Cost: for sixty seconds after a sign-in with a second factor, the session holds a proof it did not ask for, and
  something acting as that session from that address (a script in a machine's page, which shares the Hub's
  origin; section 2 of [the architecture](../ARCHITECTURE.md)) can spend it on one Open, as it could a single-use
  proof the person gave. The person's own Open then asks for a code. Nothing else is covered.

## The change

- `crates/hub/src/proofs.rs`: a third kind of proof beside the remembered and the single-use one, the sign-in's:
  - recorded by `Proofs::record_sign_in` for the new session and the sign-in's IP, lasting `SIGN_IN_WINDOW_MS`
    (sixty seconds, the single-use window);
  - taken only by `Proofs::accepts_opening` (the enter navigation): a remembered proof answers first and is not
    spent; otherwise a single-use proof is spent, and only without one the sign-in's. With both live, the proof
    the person gave for this Open goes, and what is left opens one machine at most; the other order would have
    left a single-use proof that covers a factor change or an invitation;
  - seen by `Proofs::live_for_opening` (the web client's ask, which takes nothing; the old `Proofs::live`);
  - ignored by `Proofs::accepts` (revoke, renew) and `Proofs::spend_single_use` (the factor changes, the
    invitation, the password, every administrator action), which keep asking.
- `crates/hub/src/accounts.rs`: `Login` carries the factor the sign-in verified: `"totp"` for a password sign-in
  that passed its code, `"passkey"` for a passkey sign-in (user verification is required), `None` for a password
  alone (an account whose factor is a passkey, or that has none). A password alone records no proof.
- `crates/hub/src/router.rs`: `login` and `webauthn_verify` record the proof when the factor is set (the log line
  `proof recorded account_id=<id> factor=<totp|passkey> sign_in=true`, no secret in it); `whoami` reports
  `signInProofUntil` while the proof is live, unspent and asked from the sign-in's address, else null.
- `crates/hub/src/tunnel/relay.rs`: `admit_session` uses `accepts_opening` for the navigation and
  `live_for_opening` for the ask.
- Web app: `Whoami.signInProofUntil` (`apps/web/src/api.ts`), `signInProofLive` (`apps/web/src/session.ts`), and
  `apps/web/src/pages/Machines.tsx` skips the dialog for an Open while it is live. The page remembers that it
  handed an Open over (whoami, read before, still reports the proof), so a second Open asks. A refused ask
  (`proof_required`) now also carries the chosen tab mode into the dialog, as `proceed` did.
- The contract ([page-tunnel-v0](../../protocol/page-tunnel-v0.md)), [the architecture](../ARCHITECTURE.md)
  (sections 2, 3 and 7), [the feature list](../FEATURES.md) and both READMEs state the rule.

No wire identifier, migration or gate changes; the plugin is untouched.

## Verification

Run on 2026-12-15 on the owner's development machine, uncommitted on top of `67bd962`:

- The Hub crate, `cargo test -p dsh-remote-hub -j 4` through WSL (`Ubuntu-26.04`), against a disposable
  PostgreSQL cluster on a Unix socket in a temporary directory, removed on exit (the script and its output under
  `.local/verify/20261215-sign-in-proof/`, owner-local): 255 passed, 0 failed, 1 ignored (the unit tests and the
  `accounts`, `admin`, `admission`, `passkeys`, `traffic_buckets` and `tunnel` suites), no compiler warning; run
  again after the spending order above was reversed, with the same result. The PostgreSQL-backed tests ran, they
  were not skipped: the log holds their sign-ins.
  - `proofs::tests::the_sign_in_s_proof_opens_one_machine_and_covers_nothing_else`: the record and its end; no
    revoke, renewal or factor change covered; another IP refused; the ask takes nothing; the Open spends it once;
    live to the last millisecond and lapsed at sixty seconds; a single-use proof is spent before it; a remembered
    proof answers first and spends nothing.
  - `a_sign_in_with_a_code_opens_one_machine_without_a_second_code` (tunnel, PostgreSQL): after a sign-in with a
    code, `whoami.signInProofUntil` is the sign-in's time plus sixty seconds and `rememberedProofUntil` is null; a
    revoke and turning two-step sign-in off answer 403 `proof_required`; another address is refused and sees null;
    two asks answer 204 and take nothing; the navigation is handed over and the page loads; then whoami is null,
    the next ask is 403 and the next navigation lands on the list with `reason=proof_required`; a new sign-in opens
    at 59 999 ms and not at 60 000 ms; a password-only sign-in of an account whose factor is a passkey reports
    null and is refused.
  - `a_passkey_proves_the_signed_in_session_once_per_challenge` (passkeys, PostgreSQL): a passkey sign-in reports
    `signInProofUntil`; a password-only sign-in reports null.
  - Two tunnel tests that expect `proof_required` right after a sign-in now let the sign-in's proof lapse first;
    the whoami of `accounts.rs` lists the new field.
- `cargo fmt -p dsh-remote-hub --check`: clean.
- `node scripts/verify-all.mjs --only web` (typecheck, `node --test`, the Vite build): PASS.
- `node scripts/verify-all.mjs --only docs` (the links, the English check, the skills, no private data): PASS.

Not run: a browser through a running Hub and gate (the page's skip of the dialog is covered by the typecheck and
the build only), the other Rust crates (unchanged, and none depends on the Hub), the TypeScript gate and plugin
gates (unchanged), and any deployment. The test server still runs the build before this change.

## Release and deployment (2026-12-15, after the merge)

- Merged into `main` as `f8e2103` (a fast-forward of the owner's bundle) and released as Hub 0.1.9: `ca27cb9`
  (`feat(hub): release the sign-in proof as 0.1.9`: `crates/hub/Cargo.toml`, `Cargo.lock` and the statements of the
  current line), tagged `v0.1.9` (annotated, on `ca27cb9`) and pushed with `main`, atomically. The plugin is
  unchanged at 0.1.4; a plain `v*` tag is a Hub release and publishes nothing to npm.
- Re-verified on the machine that merged it, on `f8e2103` and again on `ca27cb9`: `node scripts/verify-all.mjs`
  with the `docs`, `web` and `rust` gates (the last through WSL against a disposable PostgreSQL; no suite skipped;
  the Hub 255 passed, 1 ignored), the two new tests included. `cargo fmt --check` did not reproduce there: that
  WSL toolchain has no rustfmt, and the Windows rustfmt 1.11.0 disagrees with the whole crate (import ordering, in
  files this change never touched), a toolchain difference and not this change.
- Deployment, on the owner's word ("push, publish the new Hub tag, then deploy to the test server"): the Hub built
  in WSL (`cargo build --locked --release -p dsh-remote-hub -j 4` on `ca27cb9`; sha256 `9ed3659b...77f0`,
  14,568,240 bytes) with the `dist/` the `web` gate had built, and checked to embed `index.html`, `favicon.svg`,
  `favicon.ico` and this build's script and stylesheet byte for byte, `signInProofUntil` in the script and in the
  binary (the `whoami` key and the log line of the recorded proof), and not the previous script. The install script
  on the server checked the hashes of the incoming and of the running binary (the chord-fix build of 2026-12-09),
  kept it as the rollback (`/usr/local/bin/dsh-remote-hub.pre-signinproof-20261215T034136Z`), swapped it in
  under a restore trap, restarted the service, and compared the served script, stylesheet and favicons with the
  built files. After it: the service active, `/healthz` 200 (version 0.1.9, PostgreSQL enabled), both host peers
  back; on the public TLS origin `/login` names this build's script and `/healthz` reports 0.1.9. The scripts and
  outputs are owner-local, not in the repository.
- Not exercised on the deployed Hub: a sign-in with a code and the Open that follows (that needs an account, and
  the owner checks it there).

## Limitations

- The machine row's "Ready" / "Needs a code" badge still follows the remembered proof only, so within the sixty
  seconds after a sign-in it says "Needs a code" although the Open will not ask.
- The proofs live in memory, as before: a Hub restart within the sixty seconds drops the sign-in's proof and the
  Open asks.
- A sign-in from one address and an Open from another (a phone changing networks, say) asks, as the other proofs
  do.
