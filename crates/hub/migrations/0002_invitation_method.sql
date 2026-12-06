-- An invitation's method (src/passkeys.rs, docs/implement/invitation-method-2026-12-06.md).
--
-- A passkey invitation registers a passkey in the browser, as every invitation did before. A
-- password invitation lets the person set the account's password at the link, for a Hub that is
-- reached at an IP address, where browsers create no passkey. The issuer chooses per invitation
-- (the Users page, `account add <name> password`); the rows that exist stay passkey invitations.

ALTER TABLE account_invitations ADD COLUMN method TEXT NOT NULL DEFAULT 'passkey';
ALTER TABLE account_invitations ADD CONSTRAINT account_invitations_method CHECK (method IN ('passkey', 'password'));
