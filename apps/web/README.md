# DSH Remote Computer web client

The browser client the Rust Hub serves from its own origin: the sign-in and registration pages,
the machines and the add-a-machine page, Sign-in security (`/security`: the authenticator app,
the passkeys, the account's own password and its recent activity) and, for an administrator, Users
(`/users`: create, delete, overwrite a password, reset a second factor, invite, make administrator)
and Activity (`/activity`: the Hub's whole audit trail, by group, account or machine). Vite + React +
TypeScript; no router, no state library, and no runtime dependency beyond React and the QR code
of the authenticator setup (`qrcode`).

Passkeys need the Hub on a domain name: on an IP origin `whoami.passkeysAvailable` is false, and
the pages offer the authenticator app alone and say that a domain name turns passkeys on.

- `pnpm install` once, then `pnpm build`: typecheck, then `dist/` (git-ignored).
- `crates/hub/build.rs` embeds `dist/` into the Hub binary at compile time; build the app before
  the Hub. Without `dist/` the Hub embeds a placeholder page.
- `pnpm dev`: Vite's dev server with `/api` relayed to the Hub on `http://127.0.0.1:50590`.
- `pnpm test`: the pure helpers (`src/*.test.ts`) under `node --test`.

The Hub sends a CSP of `'self'` only: `index.html` and the pages carry no inline script and no
inline style attribute (set styles through `styles.css`). The login page refuses to run over
plain http from a non-local address and labels the plain loopback as unencrypted.
