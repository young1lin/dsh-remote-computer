-- DSH Remote Computer Hub, version 0.1.0: the whole schema in one migration.
--
-- PostgreSQL persistence, enabled by DRC_PG_URL (src/store.rs). Every row the Hub writes is
-- metadata it already holds in memory, and nothing a browser or a gate could present is stored:
-- a password is an Argon2id string, a cookie value or a ticket is its SHA-256, and a second
-- factor's secret is kept only for the Hub to verify a code against. From this version on a
-- change to the schema is a new migration and no applied file is edited: a live database holds
-- the checksum of every migration it applied (`_sqlx_migrations`, sqlx).

-- Hub accounts (src/accounts.rs): the sign-in identity. password_hash is an Argon2id PHC
-- string ($argon2id$v=19$m=65536,t=3,p=1$), never the password, and NULL until the command
-- line's `account password` or the web's own-password route sets one. The lockout is three
-- columns so it survives a restart: five failures (failed_logins) lock the account, lock_level
-- picks the duration (15 minutes, 1 hour, then 1 day) and locked_until its end; a successful
-- sign-in resets all three. disabled_at: an administrator closed the account. is_admin: the
-- account manages accounts, never what an account may do on a machine. webauthn_user_id is the
-- WebAuthn user handle. totp_*: the authenticator app as a second factor (RFC 6238); a secret
-- with totp_enabled = false is pending until the first code verifies, and totp_last_step is the
-- last step the Hub accepted, so a replayed code is refused. credential_epoch moves with every
-- change of the account's credentials in the transaction that ends its sessions: a sign-in
-- mints its session only while the epoch still reads what it read before the password check.
CREATE TABLE accounts (
    id                 BIGSERIAL PRIMARY KEY,
    name               TEXT NOT NULL UNIQUE,
    password_hash      TEXT,
    failed_logins      SMALLINT NOT NULL DEFAULT 0,
    lock_level         SMALLINT NOT NULL DEFAULT 0,
    locked_until       TIMESTAMPTZ,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    disabled_at        TIMESTAMPTZ,
    webauthn_user_id   UUID NOT NULL DEFAULT gen_random_uuid(),
    totp_secret        TEXT,
    totp_enabled       BOOLEAN NOT NULL DEFAULT FALSE,
    totp_last_step     BIGINT,
    is_admin           BOOLEAN NOT NULL DEFAULT false,
    credential_epoch   BIGINT NOT NULL DEFAULT 0,
    CONSTRAINT accounts_name_shape CHECK (name ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$'),
    CONSTRAINT accounts_failed_logins_range CHECK (failed_logins BETWEEN 0 AND 4)
);

-- Cookie sessions (src/sessions.rs), one row per cookie: the web client's session and nothing
-- else. token_hash is the SHA-256 of the 256-bit cookie value; the value itself is never
-- stored, so a database dump holds nothing a browser can present. revoked_at is set by logout
-- or by `dsh-remote-hub account revoke-session`; expires_at is the Hub's own timestamp (12
-- hours, or 30 days with "Keep me signed in"); client is a truncated User-Agent so the rows
-- can be told apart when listing them.
CREATE TABLE account_sessions (
    token_hash   BYTEA PRIMARY KEY,
    account_id   BIGINT NOT NULL REFERENCES accounts(id),
    client       TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at   TIMESTAMPTZ NOT NULL,
    revoked_at   TIMESTAMPTZ,
    CONSTRAINT account_sessions_token_len CHECK (octet_length(token_hash) = 32)
);
CREATE INDEX account_sessions_live ON account_sessions (account_id) WHERE revoked_at IS NULL;
-- The retention sweep deletes rows dead (expired or revoked) since a time; LEAST ignores NULL.
CREATE INDEX account_sessions_expired ON account_sessions (LEAST(expires_at, revoked_at));

-- One row per passkey an account registered on the web (src/passkeys.rs). credential_id is
-- the authenticator's credential id (unique across accounts: one passkey belongs to one
-- account); credential is the credential as webauthn-rs parsed it (the COSE key, the counter,
-- the flags, the transports), the form the Hub verifies an assertion against; the other
-- columns are its readable parts. sign_count must grow at every assertion: a replayed
-- assertion shows the same or a smaller counter and is refused. The challenge states are never
-- stored: they live in memory for the minutes of one registration or sign-in.
CREATE TABLE passkeys (
    id              BIGSERIAL PRIMARY KEY,
    account_id      BIGINT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    credential_id   BYTEA NOT NULL UNIQUE,
    credential      JSONB NOT NULL,
    public_key      JSONB NOT NULL,
    sign_count      BIGINT NOT NULL DEFAULT 0,
    algorithm       TEXT NOT NULL,
    transports      JSONB NOT NULL DEFAULT '[]'::jsonb,
    user_verified   BOOLEAN NOT NULL DEFAULT false,
    backup_eligible BOOLEAN NOT NULL DEFAULT false,
    backup_state    BOOLEAN NOT NULL DEFAULT false,
    name            TEXT NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT passkeys_credential_id_len CHECK (octet_length(credential_id) BETWEEN 16 AND 1023),
    CONSTRAINT passkeys_sign_count_nonneg CHECK (sign_count >= 0)
);
CREATE INDEX passkeys_of_account ON passkeys (account_id);
-- A passkey name tells the rows of one account apart, so it is unique per account (case-blind).
CREATE UNIQUE INDEX passkeys_name_of_account ON passkeys (account_id, lower(name));

-- One-time invitations to register a passkey (src/passkeys.rs): `dsh-remote-hub account
-- add|invite` and a signed-in account issue them; the URL carries the token, the table only
-- its SHA-256. Used once (used_at) within 15 minutes (expires_at); the retention sweep drops
-- the dead rows. created_by names the issuer: a Hub command or the account that was signed in.
CREATE TABLE account_invitations (
    id          BIGSERIAL PRIMARY KEY,
    account_id  BIGINT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    token_hash  BYTEA NOT NULL UNIQUE,
    created_by  TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at  TIMESTAMPTZ NOT NULL,
    used_at     TIMESTAMPTZ,
    CONSTRAINT account_invitations_token_len CHECK (octet_length(token_hash) = 32)
);
CREATE INDEX account_invitations_live ON account_invitations (account_id) WHERE used_at IS NULL;
CREATE INDEX account_invitations_dead ON account_invitations (LEAST(expires_at, used_at));

-- The device allowlist (src/allowlist.rs): the SSH-like list of the device keys that may join
-- the Hub without an account. The Hub alone writes it: a machine's join adds its row, and so
-- does the command line (`device allow|revoke`). One live row per device id; `device allow`
-- for a known id revokes the live row and adds a new one, so the history keeps every key the
-- operator trusted. A hello is admitted as a device only when its credential verified under
-- exactly the live row's key; a different key under an allowlisted id is a changed key.
CREATE TABLE device_allowlist (
    id          BIGSERIAL PRIMARY KEY,
    device_id   TEXT NOT NULL,
    public_key  BYTEA NOT NULL,
    label       TEXT NOT NULL DEFAULT '',
    added_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    added_by    TEXT,
    revoked_at  TIMESTAMPTZ,
    CONSTRAINT device_allowlist_key_len CHECK (octet_length(public_key) = 32)
);
CREATE UNIQUE INDEX device_allowlist_live ON device_allowlist (device_id) WHERE revoked_at IS NULL;

-- An access of an account to a machine (src/machine_grants.rs). Written by a join's
-- confirmation and by the command line (`machine grant|revoke`), in its own process against
-- this database; the running Hub reads the newest row of a (machine, account) pair on every
-- relayed request, so a change holds from the next request without a restart, and each change
-- NOTIFYs the channel `machine_grants` so the Hub ends the live streams of a revoked pair at
-- once. No row means no access. A revoked row stays as history: the newest row of a pair
-- decides, granted while its revoked_at is NULL and until expires_at_ms (NULL for never).
-- There are no permission levels: a row is an access or it is not.
CREATE TABLE machine_grants (
    id            BIGSERIAL PRIMARY KEY,
    account_id    BIGINT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    machine_id    TEXT NOT NULL,
    granted_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    granted_by    TEXT,
    revoked_at    TIMESTAMPTZ,
    revoked_by    TEXT,
    expires_at_ms BIGINT,
    CONSTRAINT machine_grants_machine_id CHECK (machine_id ~ '^[[:print:]]+$' AND octet_length(machine_id) <= 256)
);
CREATE UNIQUE INDEX machine_grants_live ON machine_grants (machine_id, account_id) WHERE revoked_at IS NULL;
CREATE INDEX machine_grants_of_account ON machine_grants (account_id);
CREATE INDEX machine_grants_of_machine ON machine_grants (machine_id);

-- Join tickets (src/machine_join.rs): a signed-in account issues one on the Hub's Add page; a
-- gate's hello that carries it registers the machine and its allowlist row and grants nothing
-- yet. The table keeps the SHA-256 of the 32-byte ticket only, so a ticket survives a Hub
-- restart within its 15 minutes (expires_at_ms); used_at_ms marks the one use, by the machine
-- that took it (machine_id), and confirmed_at_ms the account's confirmation, which writes the
-- grant. The matching code is derived from the ticket hash, so no column holds it.
CREATE TABLE machine_join_tickets (
    ticket_hash     BYTEA PRIMARY KEY,
    account_id      BIGINT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name_hint       TEXT,
    issued_at_ms    BIGINT NOT NULL,
    expires_at_ms   BIGINT NOT NULL,
    used_at_ms      BIGINT,
    machine_id      TEXT,
    confirmed_at_ms BIGINT,
    CONSTRAINT machine_join_tickets_hash_len CHECK (octet_length(ticket_hash) = 32)
);
CREATE INDEX machine_join_tickets_account ON machine_join_tickets (account_id);

-- Devices as announced at hello, and the key pinned for each (src/store.rs; both are written
-- through one bounded queue and read by nothing but start-up). device_keys is the
-- trust-on-first-use pin: the first authenticated hello of a device id pins its Ed25519
-- verifying key, a later hello under another key is refused, and a row is never updated
-- (ON CONFLICT DO NOTHING keeps the first pin across Hub instances). No foreign key between
-- them: a device row is upserted per hello, a pin must outlive it.
CREATE TABLE devices (
    device_id     TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    role          TEXT NOT NULL CHECK (role IN ('host', 'ctrl', 'both')),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE device_keys (
    device_id   TEXT        PRIMARY KEY,
    public_key  BYTEA       NOT NULL,
    key_id      TEXT        NOT NULL,
    pinned_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT device_keys_public_key_len CHECK (octet_length(public_key) = 32)
);

-- The Hub's audit trail (src/audit.rs, docs/implement/hub-audit-2026-12-06.md). One row per
-- event: an invitation issued or used, a change to an account, a sign-in, a machine paired,
-- renewed, revoked, expired or removed, a machine online or offline, a machine page opened.
-- The Hub only appends; the retention sweep deletes rows older than DRC_AUDIT_RETENTION_DAYS
-- (default 365, 0 keeps them). No foreign key: a record outlives the account and the machine
-- it names, so the names are kept as they were at the time of the event. No secret is ever
-- written here: no ticket, token, cookie, password, code or invitation URL.
CREATE TABLE audit_events (
    id                 BIGSERIAL PRIMARY KEY,
    at                 TIMESTAMPTZ NOT NULL,
    kind               TEXT NOT NULL,
    -- Who did it: an account, the command line on the Hub's host, a machine (its gate), the Hub
    -- itself (an expiry it noticed), or a visitor who is not signed in (a refused sign-in).
    actor_kind         TEXT NOT NULL,
    actor_account_id   BIGINT,
    actor_name         TEXT,
    -- The account the event is about.
    subject_account_id BIGINT,
    subject_name       TEXT,
    machine_id         TEXT,
    machine_label      TEXT,
    -- The address the Hub saw for the actor (the proxy's header behind the TLS proxy).
    ip                 TEXT,
    detail             JSONB NOT NULL DEFAULT '{}'::jsonb,
    -- Set only for an event the Hub derives from a table it reads again (an access that
    -- expired), so a second sweep cannot write it twice.
    dedupe_key         TEXT,
    CONSTRAINT audit_events_actor_kind CHECK (actor_kind IN ('account', 'command_line', 'machine', 'hub', 'visitor'))
);
CREATE UNIQUE INDEX audit_events_dedupe ON audit_events (dedupe_key) WHERE dedupe_key IS NOT NULL;
CREATE INDEX audit_events_at ON audit_events (at DESC, id DESC);
CREATE INDEX audit_events_actor ON audit_events (actor_account_id, at DESC) WHERE actor_account_id IS NOT NULL;
CREATE INDEX audit_events_subject ON audit_events (subject_account_id, at DESC) WHERE subject_account_id IS NOT NULL;
CREATE INDEX audit_events_machine ON audit_events (machine_id, at DESC) WHERE machine_id IS NOT NULL;
