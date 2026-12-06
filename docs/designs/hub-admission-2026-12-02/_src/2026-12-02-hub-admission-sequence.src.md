---
title: Hub admission - the flows from sign-in to revocation, and who checks what at each step
lead: Who proves what to whom in the four-layer design: passkey sign-in, admission at the hello, the device flow, a new device under the network lock, and revocation. Every message marked new is planned; nothing here is implemented except the floor in progress.
eyebrow: DRC DESIGN · Sequence
docset: sequence
phase: Design · not implemented
chips: 2026-12-02, Hub, plugin, web, bad:not implemented
updated: 2026-12-02 10:40
docs:
  - overview: [2026-12-02-hub-admission-overview.html, Overview]
  - sequence: [2026-12-02-hub-admission-sequence.html, Sequence]
---

[Overview](2026-12-02-hub-admission-overview.html#summary) · [Decisions Q1-Q6](2026-12-02-hub-admission-overview.html#decisions). The flows show responsibility and order; library names and message fields are proposals for the spike, not verified interfaces.

## Legend and participants {#legend}

<!-- seq-legend -->

| Participant | Responsibilities and boundaries |
| --- | --- |
| Web browser (apps/web) | Holds the session cookie; never sees a password because there is none |
| Plugin | Holds the device key and the certificate; signs every hello; shows the device-flow code when it has no certificate |
| Device to add | A new installation with its own key and no certificate |
| Rust Hub | Verifies passkeys and signatures, issues and refuses certificates; cannot add a device by itself |
| Trusted device | Any device that holds a certificate of the account; signs a new device's key after the owner confirms the fingerprint |
| Host (plugin, published) | Confirms a scope, re-verifies every grant at execution; drops grants of a revoked device |
| Authenticator | The platform authenticator or a security key; the private key never leaves it |
| PostgreSQL | Accounts and public keys, certificates and the refuse list, the signer set, pending devices |

## 01 Web sign-in with a passkey {#passkey}

Precondition: the account exists (Hub command or an invitation from a signed-in device); no public registration.

```mermaid
sequenceDiagram
%% sys: W=client, H=server, A=gateway, D=db
%% title: Web sign-in with a passkey
participant W as Web browser
participant H as Rust Hub
participant A as Authenticator
participant D as PostgreSQL
W->>H: GET /api/v0/webauthn/options
H-->>W: challenge, user handle
W->>A: navigator.credentials.get()
A->>A: User verifies (touch)
A-->>W: assertion (signed)
W->>H: POST /api/v0/webauthn/verify
H->>D: look up the public key
D-->>H: key and counter
H->>H: Verify signature, counter
H-->>W: session cookie (HttpOnly)
```

| Message | Description | Constraint or parameter |
| --- | --- | --- |
| 1 | The browser asks for a login challenge | An Origin the browser sends must be the Hub's public origin |
| 3-4 | The authenticator asks for the user's presence | The private key never leaves the authenticator |
| 6-8 | The Hub verifies the assertion against the stored public key and counter | A replayed counter is refused |
| 9 | The session cookie | HttpOnly, SameSite, 12 h (30 d with keep-me-signed-in), stored hashed (sessions.rs) |

## 02 Admission at the hello {#admission}

Every client, on every connection. The floor checks a session token or an allowlisted key; with certificates the hello shows the certificate instead.

```mermaid
sequenceDiagram
%% sys: C=client, H=server, D=db
%% title: Admission at the hello
participant C as Plugin
participant H as Rust Hub
participant D as PostgreSQL
C->>C: Load device key, cert
C->>H: hello + auth (sig, cert)
H->>H: Verify sig, time window
alt certificate present and valid
  H->>D: revoked? signer trusted?
  D-->>H: status
  alt revoked or signer removed
    H-->>C: unauthorized + close 1008
  else admitted
    H->>D: Bind device, account
    H-->>C: welcome (roster)
  end
else signer-signed key, no cert
  H-->>C: welcome, issue cert
else nothing proven
  H-->>C: unauthorized + close 1008
  Note over H,D: nothing pinned
end
```

| Message | Description | Constraint or parameter |
| --- | --- | --- |
| 2 | The hello carries the signature and, when present, the certificate | The certificate is the sixth signed member of the statement (on the floor: the session token) |
| 3 | The signature over the canonical statement and the timestamp window are checked first | (auth.rs) |
| 4-5 | The refuse list and the signer set | One lookup per connection, not per frame |
| 9 | Nothing is pinned for a stranger | Ends trust on first use; before admission the device_keys pin happened for any hello |
| 11-12 | A key signed by a trusted signer is admitted and gets a certificate | The network lock's entry point (figure 04) |

## 03 Plugin sign-in: the device flow {#device-flow}

Precondition: the plugin has a device key and no certificate; the owner is signed in on some browser.

```mermaid
sequenceDiagram
%% sys: P=client, H=server, W=client, D=db
%% title: Plugin sign-in by the device flow
participant P as Plugin
participant H as Rust Hub
participant W as Signed-in browser
participant D as PostgreSQL
P->>H: POST device-auth, key
H-->>P: device_code, user_code, url
P->>P: Show code 4821-93, url
W->>H: Sign in with passkey
H-->>W: session cookie
W->>H: POST confirm 4821-93
H->>D: Pending request by code
D-->>H: device key of P
alt confirm within 5 minutes
  H->>H: Sign certificate for P
  H-->>W: Confirmed: studio-pc
  P->>H: Poll device_code
  H-->>P: certificate (24 h)
  P->>P: Store cert, connect
else expired or denied
  P->>H: Poll device_code
  H-->>P: expired / denied
end
```

| Message | Description | Constraint or parameter |
| --- | --- | --- |
| 1-2 | The plugin posts its device key and receives a device code and a short user code | RFC 8628 shape; the user code is four digits and two digits shown with a hyphen |
| 5-7 | The owner confirms the code in the browser that is already signed in with a passkey | The confirmation binds the pending device key to the account |
| 8 | The Hub signs a certificate for the plugin | Never sends a password to the plugin; the private key stays with the plugin |
| 12 | The certificate is stored next to the device key | File mode 600, never logged; the hello of figure 02 shows it |

## 04 A new device under the network lock {#lock}

Precondition: the account has at least one trusted device (Q4 decides who may sign).

```mermaid
sequenceDiagram
%% sys: N=client, H=server, T=client, D=db
%% title: A new device joins (network lock)
participant N as Device to add
participant H as Rust Hub
participant T as Trusted device
participant D as PostgreSQL
N->>H: hello + own key (unproven)
H->>D: Record pending device
H-->>N: unauthorized: needs signer
Note over T,H: Owner sees a pending device
T->>H: list pending devices
H-->>T: new device key fingerprint
T->>T: Owner confirms fingerprint
T->>H: sign key (T's certificate)
H->>D: Store signed key
N->>H: hello + signer-signed key
H->>D: signer still trusted?
D-->>H: yes
H->>H: Issue cert to N
H-->>N: welcome
```

| Message | Description | Constraint or parameter |
| --- | --- | --- |
| 1-3 | An unproven device is recorded as pending and refused | It is not in any roster; nothing else can happen on that connection |
| 6-7 | The trusted device shows the fingerprint and the owner confirms | The confirmation is the human step that replaces the server allowlist |
| 8 | The trusted device signs the new key with its own certificate | The Hub stores the signed key; it did not decide anything |
| 10-13 | The new device presents the signed key; the signer is re-checked; a certificate is issued | A removed signer invalidates the keys it signed after its removal (recorded) |

## 06 Revoking a device {#revoke}

```mermaid
sequenceDiagram
%% sys: W=client, H=server, D=db, X=client
%% title: Revoking a device
participant W as Web browser
participant H as Rust Hub
participant D as PostgreSQL
participant X as Device to revoke
W->>H: POST devices/revoke
H->>D: revoked_at, refuse list
H-->>W: done (sessions ended)
X->>H: reconnect: hello + cert
H->>D: revoked?
D-->>H: yes
H-->>X: unauthorized: revoked
X->>X: Falls to sign-in again
Note over H,X: Hosts drop grants
```

| Message | Description | Constraint or parameter |
| --- | --- | --- |
| 1-3 | The owner revokes from the account's device list | Ends the device's sessions and certificates in one step |
| 4-7 | The revoked device is refused on its next hello | The refuse list is checked on every connection (figure 02) |
| 8 | The device may sign in again with a passkey or the device flow | That creates a new device record; the old key stays revoked |
| 9 | Hosts drop the device's grants at the next roster | Content already shown cannot be recalled (ARCHITECTURE, revocation) |
