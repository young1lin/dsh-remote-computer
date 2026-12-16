-- The trusted device of a session and the addresses a session is used from (2026-12-16,
-- src/sessions.rs, docs/implement/hub-trusted-device-2026-12-16.md). A proof the account asked
-- to remember sets trusted_until and trusted_ip on its session row: an Open, a revoke and a
-- renewal from that address are then not asked for a fresh proof until then. It lives with the
-- row and not in the Hub's memory, so a Hub restart does not ask again, and it ends with the
-- row: logout, an expiry, a password change, a disabled account and the account ending the
-- session itself. sign_in_ip is the address of the sign-in and last_ip the latest address a
-- request of the session came from, for the account to tell its sessions apart (the cookie
-- value itself is never stored). Additive (the schema rule): nullable, and NULL for every row
-- that exists before this migration.

ALTER TABLE account_sessions
    ADD COLUMN sign_in_ip    TEXT,
    ADD COLUMN last_ip       TEXT,
    ADD COLUMN trusted_until TIMESTAMPTZ,
    ADD COLUMN trusted_ip    TEXT;
