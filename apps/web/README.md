# DSH Remote Computer web client

The browser client the Rust Hub serves from its own origin: the sign-in and registration pages,
the machines and the add-a-machine page, Sign-in security (`/security`: the authenticator app,
the passkeys, each removable by the account after a proof, the account's own password, its signed-in
sessions (each with its browser and addresses; another one is ended here, 2026-12-16) and its recent activity) and, for an administrator, Users
(`/users`: create an account with its invitation link, delete, overwrite a password, reset a second
factor, issue a link of either kind, make administrator)
and Activity (`/activity`: the Hub's whole audit trail, by group, account or machine). Usage
(`/usage`) shows the account's live rate over the Hub event bus and its daily and monthly totals.
Administrators can switch to All accounts (`/usage?scope=all`), which uses the cross-account REST
endpoint. The legacy `/traffic` URL opens that scope for administrators.
Vite + React +
TypeScript; a small History API router, no state library, and no runtime dependency beyond React and the QR code
of the authenticator setup (`qrcode`).

Desktop navigation can collapse to an icon rail or be resized by dragging its divider. On a narrow
screen a top bar opens the navigation drawer. Hub links support browser back and forward without
reloading the document. Add a machine is available in the Machines page header. A machine link
opens the Hub's machine-entry URL.

Passkeys need the Hub on a domain name: on an IP origin `whoami.passkeysAvailable` is false, and
the pages offer the authenticator app alone and say that a domain name turns passkeys on.

An invitation link does what its issuer chose (`/register` asks the Hub with `POST /api/v0/invitation`;
the fragment's token never leaves the browser): it registers a passkey, or the person sets the
account's password there. Without passkeys the Users page offers password links only and its
create form asks for no password: the person sets it at the link (`src/register-link.ts` reads a link).

- `pnpm install` once, then `pnpm build`: typecheck, then `dist/` (git-ignored).
- `crates/hub/build.rs` embeds `dist/` into the Hub binary at compile time; build the app before
  the Hub. Without `dist/` the Hub embeds a placeholder page.
- `pnpm dev`: Vite's dev server with `/api` relayed to the Hub on `http://127.0.0.1:50590`; the
  event bus (`/api/v0/bus`) is a WebSocket and its proxy entry carries `ws: true`. The Hub's origin
  check refuses the Vite origin unless the Hub runs with `--public-origin` matching it (e.g.
  `http://localhost:5173`); served from the Hub's own origin, no flag is needed.
- `pnpm test`: the pure helpers (`src/*.test.ts`) under `node --test`: the dictionaries' key and
  placeholder parity, the locale store, the theme store, the pre-paint script and the requests `api` makes
  (`api.test.ts`: the removal of a passkey by its id, the header of every mutating request) among them.
- `pnpm typecheck`: `tsc` over the sources.

## Language and theme

The app speaks Simplified Chinese and English. Settings are available from the account control in
navigation and from the language button before sign-in. Appearance offers Light, Dark and Follow system.
A new browser gets Chinese (the default: Chinese is the project's primary language, the owner's decision
of 2026-12-06) and the system theme; a choice is kept
in `localStorage` (`drc.locale`, `drc.theme`) and reaches the Hub's other open tabs at once through
the `storage` event.

- Texts live in `src/locales/en` (one file per area, flattened into `en` by `src/locales/en/index.ts`;
  its keys are the type `MessageKey`) and `src/locales/zh` (every English key, the same `{placeholders}`).
  A page reads them through `useT()` from `src/i18n`; a helper that runs outside React takes the store's
  `translate(locale, key, params)`. A missing Chinese text falls back to English, a missing key is shown
  as the key. Dates and times go through `Intl` with the locale's tag (`intlTag`); the Hub's own English
  error message is shown for a code without a text (`src/api-message.ts`).
- The theme is DSH's token set (`src/dsh-tokens.css`: light on `body`, dark under
  `body[data-ds-dark-theme]`); `src/theme.ts` is the store. Because the Hub's CSP admits no inline
  script, `public/assets/theme-init.js`, a classic script loaded first in `<body>`, applies the stored
  theme before the first paint; keep its storage key and attribute the same as the store's
  (`src/theme.test.ts` reads them there). The Hub serves it `no-cache`, so a changed script is
  revalidated; only a hashed asset name is cached as immutable.

To add a language: copy the `en` folder, translate, add the locale to `LOCALES` in `src/i18n/index.ts`,
and extend the parity test; nothing else changes.

## Traffic

The period cards select the browser and tunnel breakdown. Today opens 24 hourly buckets, while
This month and All time show the available 30 daily buckets. The administrator tables show lifetime
rollups. Hover or tap a plot, or focus it and use the arrow keys, to inspect its samples or buckets.

The Hub sends a CSP of `'self'` only: `index.html` and the pages carry no inline script and no
inline style attribute (set styles through `styles.css`; SVG drawing attributes are fine). The login page refuses to run over
plain http from a non-local address and labels the plain loopback as unencrypted.

The favicon is `public/favicon.svg` (a monitor with a bezel whose screen shows an orca with the white
belly, eye patch and raised tail of DSH's whale, on a 32-unit grid, its two colors exchanged under a
dark browser theme) and `public/favicon.ico`, the same drawing rasterized at 16 to 256 px for the
browsers and tools that read no SVG icon; `index.html` names both, and the Hub serves them at the root
of the built app ([the record](../../docs/implement/web-favicon-2026-12-08.md)).

The shell's wordmark is that drawing, inline (`src/Brandmark.tsx`: the SVG file's own paths, kept equal
to it by `src/brandmark.test.ts`), 24 px, colored by the app's theme through `styles.css` rather than by
the browser's color scheme, so it follows the appearance setting as an `<img>` of the SVG could not. The
sidebar folds and unfolds with Ctrl+Alt+B (Cmd+Alt+B on macOS): the chord DSH binds its own sidebar to on
the web, read from `dsh-client-ui-layout`, with the focus in a text field too and passing while another
modal is open (`src/shortcut.ts`;
[the record](../../docs/implement/web-shell-chord-mark-2026-12-08.md)).
