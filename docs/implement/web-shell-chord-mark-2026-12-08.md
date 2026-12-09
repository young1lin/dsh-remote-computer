# The shell's chord and its wordmark: Ctrl+Alt+B and the favicon's drawing (2026-12-08)

Two small changes to the Hub's web app, asked for by the owner on seeing the new favicon on the test
server: the sidebar had no keyboard shortcut ("it should be like DSH: Ctrl+Alt+B toggles it"), and the top
left still spelled `DSH` in a tile instead of showing the new icon.

## What changed

- `apps/web/src/shortcut.ts` (new): `isSidebarShortcut(event, platform)`, `shortcutKeys(platform)` for the
  toggle's `aria-keyshortcuts` and `shortcutHint(platform)` for its title.
- `apps/web/src/Shell.tsx`: a `keydown` listener on the document calls the sidebar's toggle when the chord
  is pressed; the toggle button names the chord; `setSidebarCollapsed` is the one place the state and its
  storage entry are written.
- `apps/web/src/Brandmark.tsx` (new): the favicon's drawing as an inline SVG, 24 px on its 32-unit grid.
  `Brand()` draws it in place of the `DSH` tile; `styles.css` colors it (`.brandmark` holds the ink color and
  `--mark-paper`; `.ink` is `currentColor`, `.paper` the variable; `body[data-ds-dark-theme]` exchanges the
  two). The sign-in and registration panels draw the same `Brand()`.
- Tests: `src/shortcut.test.ts` (the chord on each platform, the modifiers that are not it, DSH's guards,
  the attribute and the hint) and `src/brandmark.test.ts` (every path and rectangle of `Brandmark.tsx` is
  the SVG file's; the wordmark draws the mark, spells no `DSH`, sits on no tile, and the dark rule is bound
  to the theme attribute).
- `docs/FEATURES.md` gains a row; `apps/web/README.md` names the chord and the wordmark.

## The chord, as DSH binds it

Read from the installed DSH (`@deepseek-ai/dsh-client-ui-layout`, `lib/client.js`, the registration
`sidebar.left.toggle`): `KeyB` with `primary` on the desktop runtimes, with `primary` and `alt` on the web
(macOS and Windows), active in the regions `page` and `editable`, in the modal `sidebar`, and resolving to a
pass while another modal is open. `primary` is Ctrl on Windows and Linux and Cmd on macOS. Its shortcuts
runtime guards a keydown that somebody already handled (`defaultPrevented`), AltGr
(`getModifierState('AltGraph')`, which reports Ctrl and Alt together), a dead key and a composition.

So the Hub's shell: Ctrl+Alt+B on Windows and Linux, Cmd+Alt+B on macOS; it works with the focus in a text
field; while another modal is open it does nothing; the drawer of a narrow window is this sidebar's own
modal, so there the chord opens and closes the drawer. A held key repeating does not flicker the sidebar,
an unfinished composition is left alone, and Shift or the other platform's primary modifier makes it no
chord. The choice is the one the toggle button makes (`drc.sidebar`), so it survives a reload.

Differences from DSH, stated: DSH's listener runs in the capture phase with its own guard set; this one is a
bubbling listener on `document`, so a focused element that stopped the propagation of `keydown` would hide
the chord, which no page of this app does (the proof dialog handles Escape only). DSH's defaults table names
no web Linux; Linux is bound like Windows here. DSH's command palette can rebind the chord; the Hub has no
shortcut settings and the chord is fixed.

## The wordmark

Before: a 24 px tile in the button-primary fill spelling `DSH` in the brand font, DSH's own logo row. Now:
the favicon's drawing at 24 px, its frame, stand and whale in `currentColor` and its screen and white
patches in `--mark-paper`, both from DSH's static tokens (`--dsw-static-neutral-bluish-1000` and `-00`),
exchanged under the dark theme attribute.

- Inline, not `<img src="/favicon.svg">`: the SVG file follows the browser's color scheme through a media
  query, while the app has its own appearance setting (Light, Dark, Follow system, `src/theme.ts`); inline
  with classes, the mark follows that setting. It also costs no request and stays sharp at 125 and 150 %.
  The Hub's CSP (`style-src 'self'`) admits it: presentation attributes and classes, no inline style.
- Not the icon inside the old tile: the drawing is a monitor with a frame of its own; a tile around it
  would double the frame. The box is the tile's (24 px), and the head row's height (60 px) is unchanged.
- Its paths are the SVG file's, byte for byte: a local script wrote the component from the file, and
  `brandmark.test.ts` fails when the two drift apart.
- A collapsed sidebar still hides the whole wordmark, as before this change (the collapsed column shows
  the toggle button only). Not asked for; left as it is.

## Verification

Working directory at the repository root, on top of `15dc3e0` with these files uncommitted.

- `node scripts/verify-all.mjs --only web`: the first run (`.local/verify/20261208-133841/`) failed on a
  syntax error in the new `brandmark.test.ts` itself (a regular expression written to the file without
  the backslash of its `/`); the app's code was not at fault. The second run, PASS
  (`.local/verify/20261208-133859/01-web.log`): 82 tests, `tsc`, `vite build`.
- The built app in headless Edge (puppeteer-core, Skia): `dist/` served by a static server that sends the
  Hub's CSP and answers `GET /api/v0/whoami` for a signed-in administrator (a mock: without PostgreSQL the
  Hub answers 503 at login, so no local Hub could sign in). 22 checks, all passing
  (`.local/verify/favicon/shell-check.mjs`, not committed): the mark has the drawing's 4 paths and 2
  rectangles at 24 x 24 and no `DSH`; light theme `rgb(15, 17, 21)` and `rgb(255, 255, 255)`, dark theme
  exchanged; the toggle's `aria-keyshortcuts` is `Control+Alt+B` and its title ends in `(Ctrl+Alt+B)`;
  Ctrl+Alt+B collapses, writes `drc.sidebar`, expands; with the focus in a text field it still works and
  leaves no letter; Alt+B, Ctrl+Alt+C, Ctrl+Alt+Shift+B and Ctrl+B do nothing; a repeating key, an
  unfinished composition and an already handled keydown do nothing; with another `<dialog>` open the chord
  passes, closed it toggles again; a collapsed sidebar is still collapsed after a reload; in a 390 px
  window the chord opens the drawer and closes it; the sign-in page of an anonymous visitor shows the
  mark at 24 x 24; no CSP violation was reported. Two corrections were made to the check script's own
  assertions on the way (a muddled sequence of expected states, and the anonymous context's default light
  theme taken for dark); the app was not at fault either time.
- Screenshots (not committed): `.local/verify/favicon/shell-dark.png`, `shell-light.png`,
  `shell-head-dark.png`, `shell-head-light.png` (2x), `shell-collapsed-light.png`, `login-dark.png`.
- `node scripts/verify-all.mjs --only docs`: PASS on this record (`.local/verify/20261208-134207/`, after
  the record was written).
- Committed as `225863b` with the favicon change (`feat(web): the favicon, the sidebar chord and the
  wordmark of the Hub web app`; `check-no-private` clean over 424 tracked files before the commit).
- Deployment, on the owner's word ("commit first, then deploy to the test server"): with the `dist/` the
  `web` gate had built, the Hub was built in WSL (`cargo build --locked --release -p dsh-remote-hub -j 4`
  on `225863b`; sha256 `e4d83498...2378`, 14,567,616 bytes) and checked to embed `index.html`,
  `favicon.svg`, `favicon.ico` and this build's script and stylesheet byte for byte, the chord's strings
  included, and not the previous script. The install script on the server checked the hashes of the
  incoming and of the running binary (the favicon build of the same day), kept it as the rollback
  (`/usr/local/bin/dsh-remote-hub.pre-shell-20261208T054721Z`), swapped it in under a restore trap,
  restarted the service, and compared the served script, stylesheet and favicons with the built files.
  After it: the service active, `/healthz` 200 (version 0.1.8, PostgreSQL enabled), both host peers back;
  on the public TLS origin `/login` names this build's script and its sha256 equals the build's; headless
  Edge on that public sign-in page, in the light and the dark theme, draws the wordmark at 24 x 24 with
  the drawing's four paths and the theme's colors. The signed-in shell and the chord were not driven on
  the deployed Hub: that needs an account, and the owner checks it there.

## Review

Self-review; no independent review was run.

- Blockers: none. One listener on `document` and four CSS rules; no route, check, header or secret of the
  Hub changes. The listener is removed when the shell unmounts and re-registered when the sidebar's state
  or the window's width class changes, never doubled.
- `navigator.platform` is deprecated in the standard and present in every engine; `navigator.userAgent` is
  the fallback. iPadOS reports `MacIntel`, so an iPad with a keyboard gets Cmd+Alt+B, as DSH's own
  platform detection reads it too.
- The hint in the title (`Ctrl+Alt+B`) is not translated: a key cap is the same in every language, and it
  stays out of the dictionaries.
- Not verified: a real Hub with a real session (the mock's machine list answered 404, which the page
  shows as its error; not part of this change), macOS and a real AltGr key (both by the unit test through
  the platform string and `getModifierState`), Firefox and Safari. The deployment is the owner's test
  server only: nothing was pushed to a git remote, released or published.

## Fix: a modal nested in the drawer (2026-12-09)

An independent review of `d58983d..58fff81` found one reproducible defect in the chord above: on a narrow
window, with the drawer open and the settings dialog open inside it, Ctrl+Alt+B closed the drawer but left
the settings dialog `open`. The closed drawer is `display:none`, so the nested dialog was no longer painted,
yet as an open modal dialog it kept the whole document inert: the top-bar menu button and the chord both
stopped responding and the invisible settings dialog could not be reached. Escape closed it and recovered;
a touch-only narrow window has no Escape and stayed locked until a reload.

Cause: the handler took the first `dialog[open]` in document order, which is the drawer itself, so the
"another modal is open" pass never saw the settings dialog nested inside it.

- `apps/web/src/shortcut.ts`: `chordAction({mobile, collapsed, drawerOpen, otherModalOpen})` returns
  `pass | collapse | expand | open-drawer | close-drawer`; any open modal besides the drawer passes.
- `apps/web/src/Shell.tsx`: the handler computes `otherModalOpen` over all open modals excluding the drawer
  and dispatches on `chordAction`, so with the settings dialog open in the drawer the chord passes (as it
  already did on the desktop) instead of closing the drawer around it. Closing the drawer therefore can no
  longer orphan a nested modal.
- `apps/web/src/shortcut.test.ts`: the nested-modal pass (the regression) and the desktop/drawer toggles.

Verification: `node scripts/verify-all.mjs --only docs,web` PASS (web gate now 88 tests); the built app in
headless Edge against a stub API at 390 px: drawer + settings open, the chord passes and both stay open;
Escape closes the settings, the chord then closes the drawer, and the menu button opens it again (no inert
lock). Desktop pass-with-settings and the drawer-only toggle re-checked. Not deployed; the owner deploys.
