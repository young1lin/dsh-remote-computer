---
title: Hub admission - passkeys for people, signed short-lived device certificates, and a network lock for new devices
lead: Answers three questions. What will be built so that only the owner's people and devices can connect to the Hub; why that is more reasonable than passwords plus a server-side allowlist; and which decisions are still the owner's. This is a design waiting for approval - only the floor is in progress.
eyebrow: DRC DESIGN · Overview
docset: overview
phase: Decided by the owner 2026-12-02 10:41 · staged implementation, the floor in progress
chips: 2026-12-02, Hub, plugin, web, ok:Q1-Q7 decided, bad:not implemented
updated: 2026-12-02 10:40
docs:
  - overview: [2026-12-02-hub-admission-overview.html, Overview]
  - sequence: [2026-12-02-hub-admission-sequence.html, Sequence]
---

Document set: [Sequence](2026-12-02-hub-admission-sequence.html#legend) · Decision record [hub-admission-2026-12-02.md](../hub-admission-2026-12-02.md) · Implementation record [hub-admission-2026-12-02.md](../../implement/hub-admission-2026-12-02.md). Facts in this set were read from the tree on 2026-12-02 (conn.rs on_hello, 0003_device_keys.sql); everything marked planned is not implemented and not tested.

## 01 One-page conclusion {#summary}

<!-- kpi -->
| Value | Description |
| --- | --- |
| 4 | Trust layers, one question each: who (passkey), which device (signed certificate), which new device (network lock) |
| 0 | Passwords stored or typed on the web |
| 24 h | Device certificate lifetime, renewed while signed in; revocation is immediate through the Hub's refuse list |
| 2 | Rust libraries to add: a WebAuthn crate (passkeys); versions and fitness to verify in a spike |
| 7 | Decisions taken by the owner, all as recommended: Q1-Q7 in section 05 |

<!-- cols: 3 -->
#### What will be done
- Floor (in progress): a hello must prove an account session or an allowlisted device key; a stranger is refused and nothing is pinned.
- People sign in with a passkey (fingerprint, face or a security key). The Hub stores public keys only. Accounts are created by the Hub command or invited by a signed-in device; there is no public registration.
- Every device keeps its Ed25519 key. After sign-in the Hub signs a short-lived device certificate (account, device, Room, scopes, not after 24 h) that every later hello shows and every Host can verify offline.
- A new device joins only when a device that already holds a certificate signs its key (network lock), so a compromised Hub cannot add devices on its own.
- Admission never authorizes: a controller operates a Host only through the grant the Host confirms.

#### What will not be done
- No password on the web. The password login stays only as a Hub-command fallback if Q3 says so.
- No public self-registration.
- No device flow in this stage: it comes after the web.
- No change to what a Host executes: the Host still re-verifies grants, scopes and signatures. Admission is the door, not the authorization.

#### Why this trade-off
- The owner's problem is "anyone who knows the Hub URL can connect". Passwords plus an allowlist close that door and keep two weaknesses: a password can be phished or leaked, and the server can add devices by itself. Each layer removes one weakness with a standard, reviewed mechanism.
- Cost: about two more stages (passkeys and certificates, then the network lock and the device flow), the Rust libraries to add, and an "approve this device" screen on the web and the plugin. The floor is not wasted: the session token becomes the first certificate issuance, and the allowlist becomes the list of trusted signing devices.

<!-- /cols -->

## 02 The options compared {#options}

| Criterion | Password + server allowlist (the floor) | Scheme X (four layers) |
| --- | --- | --- |
| Who can connect | Anyone with an account password or a listed device key | Passkey holders and the devices they sign |
| Phishing or leak | A password can be stolen; a length rule and lockout limit the damage | Nothing to type; the private key never leaves the authenticator |
| A compromised Hub adds a device | Yes: it writes the allowlist itself | No: a trusted device must sign the key |
| Revoking a device | Delete the row; issued tokens live until they expire | Refuse list checked on every hello; certificates end within 24 h |
| Web experience | Type a password, risk a lockout | One touch; a device list with Revoke |
| Effort | In progress | About two more stages, the libraries and the spike named above |

## 03 The four layers {#layers}

| Layer | Mechanism | Removes | Replaces from the floor | Lives in (planned) |
| --- | --- | --- | --- | --- |
| 1 Who | WebAuthn passkey: register and login challenges through the Hub; account bootstrapping by the Hub command or an invitation from a signed-in device | Passwords, lockout, password policy | The password login (kept as a fallback only if Q3 says so) | crates/hub/src/accounts.rs, apps/web |
| 2 Which device | The Hub signs the device key claim: an Ed25519 certificate of account, deviceId, Room, scopes and not-after 24 h; hello.auth shows it; renewal while the session is live | Long-lived tokens in the plugin config; a database lookup per frame to know the session is still valid | hello.auth.session of the floor | crates/hub/src/certs.rs, drc-protocol, hello-auth.ts |
| 3 Which new device | Network lock: a new device's key must be signed by a device that holds a certificate of the same account; the signed key is presented at the hello; the signer set is listed and revocable | Trust in the Hub alone | device_allowlist of the floor becomes the signer set | crates/hub/src/allowlist.rs, the web Devices page, the plugin Home card |

## 04 Main flow {#flow}

<!-- steps -->
1. **Floor**: every hello proves an account session or an allowlisted key; strangers are refused and nothing is pinned. [Admission at the hello](2026-12-02-hub-admission-sequence.html#admission) `crates/hub/src/conn.rs:245` [In progress]
2. **Passkeys**: the web signs in with a passkey; the Hub issues the session cookie. [Web sign-in](2026-12-02-hub-admission-sequence.html#passkey) `crates/hub/src/accounts.rs` [Planned]
3. **Device certificates**: the first sign-in issues a certificate; every hello shows it; renewal while signed in; the refuse list ends it. [Plugin sign-in](2026-12-02-hub-admission-sequence.html#device-flow) `crates/hub/src/certs.rs` [Planned]
4. **Network lock**: a new device waits until a trusted device signs its key; the Hub never adds a device by itself. [New device](2026-12-02-hub-admission-sequence.html#lock) `crates/hub/src/allowlist.rs` [Planned]
6. **Revocation**: the device list of the account; revoke ends sessions and certificates at once. [Revocation](2026-12-02-hub-admission-sequence.html#revoke) `apps/web` [Planned]

## 05 Your decisions {#decisions}

<!-- decisions -->
| Q | Question | Subject | Options | Recommended | Status |
| --- | --- | --- | --- | --- | --- |
| Q1 | Scope of this design | Take the four layers as the target, or only the floor | (a) all four layers, staged: floor, passkeys and certificates, then the network lock; (b) the floor plus passkeys and certificates only; (c) the floor only | a | Decided a (owner, 2026-12-02 10:41) |
| Q3 | Password fallback | Keep the password login as a Hub-command fallback or remove it | (a) keep it for the Hub command line only; (b) remove it, passkeys only; (c) keep it on the web too | a | Decided a (owner, 2026-12-02 10:41) |
| Q4 | Who may sign a new device | The network lock's signers | (a) any device that holds a certificate of the account (the owner confirms the fingerprint); (b) one designated signer device chosen by the Hub command; (c) only the Hub command (no lock) | a | Decided a (owner, 2026-12-02 10:41) |
| Q6 | Clients without a browser | How the plugin signs in | (a) device flow: a code shown by the client, confirmed in the signed-in browser; (b) a device key added by the Hub command only | a | Decided a (owner, 2026-12-02 10:41) |
| Q7 | Same person, same computer, several clients | A passkey proves the person, never the device: the web in a browser profile, the plugin of a DSH home each hold their own device key, so grants never meet the passkey. The question is who may admit a new device key of the same person when the browser's storage was cleared or a second client is installed | (a) by role: a controller-only web session needs the passkey alone; the network lock applies to devices that publish a computer; a passkey-signed-in web session counts as a trusted signer, so approving a new device is one authenticator touch; (b) strict: every new device key needs a trusted device's signature, recovery through the Hub command | a | Decided a (owner, 2026-12-02 10:41) |

## 06 Stages {#stages}

<!-- track -->
| ID | Stage | Status | Progress |
| --- | --- | --- | --- |
| Floor | Floor: session or allowlisted key at the hello; closed mode | In progress | 0 / 1 |
| Passkeys | Passkeys on the web; account bootstrapping | Not started | 0% |
| Certificates | Device certificates: issuance in hello, renewal, refuse list | Not started | 0% |
| Network lock | Network lock: pending devices, signing, signer set | Not started | 0% |
| Device flow | Device flow for the plugin | Not started | 0% |
