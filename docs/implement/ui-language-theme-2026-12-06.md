# The Language and Theme of the Web App and the Plugin Page (2026-12-06)

The owner asked, the day the 0.1.0 deployment was recorded, for the Hub's management pages and the
plugin's page to get a switchable language (i18n) and a light and a dark theme (paraphrased in
English from a conversation in Chinese). Three parts changed: the Hub's web app, one serving rule
of the Hub, and the plugin's page. The Hub's accounts, access, tickets and relay are untouched, and
so is the plugin's Host half. Nothing was deployed: the owner's Hub still serves 0.1.0.

## What Was Built

- **Web app** (`apps/web`): English and Simplified Chinese from dictionaries (`src/locales/{en,zh}`,
  one file per area; the English keys are the type `MessageKey`), read through a small store
  (`src/i18n`), and a theme store (`src/theme.ts`) over DSH's token set. The control
  (`src/Preferences.tsx`) stands on the sign-in and registration panels and in the sidebar's foot.
  Every page, the shell, the Hub's error codes (`src/api-message.ts`), the tunnel refusals
  (`src/refusal.ts`) and the audit trail's sentences and dates (`src/activity.ts`) go through it.
- **Hub** (`crates/hub/src/web.rs`): the web app now ships a file that keeps its name,
  `assets/theme-init.js`, so the cache rule was narrowed to what is true: a hashed asset name (Vite's
  `index-<hash>.js`) is a year `immutable`; everything else, that script and the index, is `no-cache`.
  Before, every file under `assets/` was immutable, which would have frozen the script.
- **Plugin page** (`packages/dsh-plugin/src/client`): the English and Chinese tables
  (`locales/{en,zh}.ts`) are registered with DSH's own `locale` service in the namespace
  `dsh-remote-computer` (`locale.ts`); the page, its two dialogs and the row's Configure page read them
  through `useWords`. The page has no control of its own.
- **Rule**: `scripts/check-english.mjs` exempts the Chinese dictionary files by path
  (`apps/web/src/locales/zh/*`, `packages/dsh-plugin/src/client/locales/zh.ts`, `locale/zh.json`);
  Chinese may appear nowhere else, tests included. The rule row of AGENTS.md and the design skill's
  constraint table say so.

## Decisions

These are technical defaults the lead chose; the owner may veto any of them.

- **Two languages, English and Simplified Chinese.** The owner writes Chinese and the repository is
  English; a third language is one dictionary pair, checked for key and placeholder parity by the
  tests of both packages. No localization framework: the web app's store is some 150 lines and the
  plugin uses what DSH already ships.
- **The web app chooses for itself; the plugin page follows DSH.** The web app is used before there
  is a DSH page, so it needs its own control, reachable before signing in. The plugin's page is one
  page among DSH's own, so it takes DSH's Language and Appearance settings: Chinese when DSH is set
  to Chinese, English for every other language (DSH's service chain falls back to the registered
  English), and whatever theme DSH's shell applies. The sidebar row keeps its name *Remote Computer*.
- **Defaults and storage of the web app.** A new browser gets its own language and the system theme;
  a choice is kept in `localStorage` (`drc.locale`, `drc.theme`), sets `html lang`, and reaches the
  Hub's other open tabs through the `storage` event.
- **No flash.** The Hub's CSP admits no inline script, so a classic script,
  `apps/web/public/assets/theme-init.js`, loaded first in `<body>`, applies the stored theme before
  the first paint. A module script would run after it.
- **The plugin reads the locale service lazily**, when its page first asks for a text. See the first
  finding below.
- **Chinese dictionary style.** Natural, concise UI Chinese; full-width punctuation in sentences and
  half-width digits; a space between Chinese and Latin words or numbers; no trailing period on
  labels and buttons; curly quotes; the same `{placeholders}` as the English. Vocabulary: machine,
  passkey, second factor, two-step sign-in, authenticator app, join link, access and session each
  have one Chinese word, and *Hub* stays *Hub*.
- **Texts already on screen keep their language** until the page draws them again (a notice, an
  error). A refusal or a state is re-read on the next action or poll. Making every stored sentence
  a key and parameters was judged not worth the churn.

## Findings Along the Way

- **The locale service is not readable when the plugin's client starts.** The first build read
  `ctx.get('locale', true)` at once. On the installed DSH 0.2.2-rc.5 the shell turned Chinese
  (`html lang="zh-CN"`, the sidebar in Chinese) while the plugin's page stayed English, with no
  error. Cordis, as the installed `cordis/lib/index.js` says: `ctx.get(name, strict)` returns only
  a service whose provider is active, and `ctx.inject(deps, callback)` starts the callback once the
  listed services are available, with no optional form. The plugin already read `configForms` lazily
  through a getter for the same reason. So `installWords` attaches on the first `t`, `language` or
  `subscribe`: binds the namespace, registers the tables once (probing a known key), subscribes to
  the service, and notifies the listeners already mounted. The second build (`lang2`) showed the page
  in Chinese on the same instance. A test covers a service that appears after the page is mounted.
- **The control sat flush with the panel's corner.** `Preferences` is the first child of the
  sign-in panel, which has no top padding. Two rules in `styles.css` give the row the panel's
  padding and reduce the title's top inset under it.
- **The stub of a walk must speak the Host's shape.** The Hub confirmation dialog is opened by a 409
  whose body is `{ message, confirmHub: <origin> }` (`CONFIRM_HUB_FIELD`); a stub with another field
  name shows the message as a notice instead, which is what the page should do.
- **A test's closure needed `&'static str`**: `Asset.path` is `'static`, so the helper of the cache
  test takes that lifetime.
- **The page must not hold a translator the service no longer gives** (the review's second finding).
  The first version attached once and kept what it had. If DSH replaces the plugin that provides the
  locale service, the tables go with the old one and DSH's translator answers a key with the key
  itself: the page would have shown raw keys. Now every text asks the current service for its
  translator of the namespace and keeps the one in hand only if it is that translator and it still
  knows the page's words; otherwise the page forgets it, registers again on the service there is, or
  speaks English when there is none. This rests on what the installed packages do:
  `dsh-client-locale`'s `bind(ns)` keeps one translator per namespace for the life of the service, and
  cordis 4.1.0's `ctx.get` returns the value the providing plugin set (`getTraceable` wraps only
  services that carry a tracker, which are cordis's own). The identity of what `ctx.get` returns was
  not used on purpose: a wrapper may be new on every call. A plugin that is going away gets
  `INACTIVE_EFFECT` from `ctx.effect`; that is expected and is not logged (the first version logged
  it as an error). Two tests cover a replaced service and a lost table.

## Verified

All on 2026-12-06, on the working tree before the commit. Screenshots and logs are under
`.local/verify/ui-language-2026-12-06` (local, not committed).

| Check | Result |
| --- | --- |
| Web app: `pnpm typecheck`, `pnpm test`, `npx vite build` | 0 errors; 25 of 25 (dictionary parity, no Chinese in the English files, locale detection, `format`, `translate`, the theme store, the pre-paint script against the store); built |
| Hub: `cargo test -p dsh-remote-hub --lib -j 4 web::` (WSL, no database needed) | 8 passed, 0 failed: `only_a_hashed_name_is_cached_as_immutable`, `the_pre_paint_theme_script_is_served_to_be_revalidated`, and the six existing ones (`hub-web-tests.log`) |
| Plugin: `pnpm typecheck`, `pnpm test` | 0 errors; 94 of 94, the nine of `tests/locale.test.mjs` among them |
| `node scripts/check-english.mjs` | the scan after the change: no Chinese outside the dictionaries |
| `node scripts/verify-all.mjs` | on the final tree (run 20261206-132341): `docs`, `client-ts`, `gate`, `web`, `plugin` and `rust` all PASS; 23 Rust suites, 271 tests, 0 failed, 0 skipped, the Hub's database-backed suites among them. A first run (20261206-124414) failed the `docs` gate on one link this record's entry in the design skill's constraint table had with one `..` too few; it was fixed, the gate passed alone, and the full run followed |

**The plugin page on the installed DSH 0.2.2-rc.5** (a test instance with its own home, port 30102;
the built `client.cjs` and the installed one had the same SHA-256; headless Chromium 158 at 1440 x 900):

- The Remote Computer page in English and light (`plugin-en-1-panel.png`), Chinese and light
  (`plugin-zh-light-1-panel.png`), Chinese and dark (`plugin-zh-dark-1-panel.png`), and English and dark
  after the language was changed in DSH's Settings while the page was open, with no reload
  (`plugin-en-dark-1-panel.png`): title tag, state, intro, the three sections, the join field and its
  button, the name row, the picker switch and its sentences, the `html lang`.
- The row's Configure page from DSH's Plugins page, English and dark (`plugin-en-dark-2-row-configure.png`)
  and Chinese and dark after a live change (`plugin-zh-dark-2-row-configure.png`).
- The Hub confirmation dialog in Chinese and dark (`plugin-zh-dark-3-hub-dialog.png`): the title, the
  origin between its two texts, the three buttons; Cancel closes it. The join route was answered by a
  temporary replacement of `window.fetch` in the test page with the Host's 409 shape, restored after
  the check; nothing in the product was changed for it.
- No console message on a fresh load with the page in Chinese, dark; the status poll unchanged (two
  requests in six seconds while not joined).
- Once more with the build after the review (`lang3`; the built and the installed `client.cjs` had the
  same SHA-256): the page in Chinese and dark after a reload and after three more status polls; DSH's
  language switched to English and back with the page open and no reload; under Japanese
  (`html lang="ja"`) the page is in English; no console message (`plugin-zh-dark-1-panel-lang3.png`).

**The web app on a temporary Hub**: a debug binary built from the tree, the scratch database of the
2026-12-03 simulation (recreated), `--bind 127.0.0.1:50591 --public-origin http://127.0.0.1:50591`, one
account created with the Hub's command line (password from stdin) and an authenticator turned on
with a code computed from the shown secret. The served assets were the built ones.

- The Hub's headers: `assets/theme-init.js` `no-cache`, `text/javascript`; the hashed app script
  `public, max-age=31536000, immutable`.
- The sign-in page with empty storage: English, light (`web-en-light-1-signin.png`). One click on the
  language: Chinese at once, `html lang="zh-CN"`, `drc.locale` set (`web-zh-light-1-signin.png`); one
  click on the theme: dark, `body[data-ds-dark-theme]`, `drc.theme` set (`web-zh-dark-1-signin.png`);
  a reload keeps both.
- Before the first paint: on two dark reloads `theme-init.js` had finished at 10 ms and 9 ms, the
  first paint came at 28 ms and 44 ms, and the attribute was set.
- Between tabs: a language switch in a second tab reached the first without a click there; a theme
  switch likewise.
- Signed in, Chinese and dark: the locked page (`web-zh-dark-2-locked.png`), Sign-in security before
  and after the authenticator was turned on (`web-zh-dark-3-security.png`, `web-zh-dark-4-totp-on.png`,
  with the account's recent activity and its dates), Machines (`web-zh-dark-5-machines.png`), Add a
  machine with a link and its matching code (`web-zh-dark-6-add.png`), Users (`web-zh-dark-7-users.png`),
  Activity (`web-zh-dark-8-activity.png`). A switch from the sidebar's foot while Activity was open
  gave English and light with English dates (`web-en-light-8-activity.png`).
- A refused sign-in shows its code's text, in Chinese (`web-zh-dark-9-signin-refused.png`); the
  registration page in Chinese; no horizontal overflow at 375 px (`web-zh-dark-10-signin-narrow.png`).
- No console message over a reload, a refused sign-in and the registration page.
- Once more with the Hub rebuilt after the review (the same scratch database, a second account): the
  security page's passkey hint in its corrected wording, the authenticator turned on with a code
  computed from the shown secret, and the Add a machine page's lifetime selector with its five choices
  (7, 30, 90 (chosen), 365 days and never; `web-zh-dark-6-add-2.png`); no console message.

## Not Verified

- Chromium only (headless 158): not Firefox, Safari or a phone.
- The plugin page under DSH's other five languages (Spanish, French, German, Russian, Portuguese): they
  share the service's chain with Japanese, where English was observed; each was not.
- The Hub of the walk was on an IP origin, where passkeys are off: the registration of a passkey, the
  passkey sign-in and the security page with passkeys on were seen only in their off state. Their
  Chinese is covered by the tests and the scan for leftover English, not by a browser.
- Pages that need a machine: the machine cards and their states, the prove dialog, the tunnel's
  refusals. The plugin's Leave dialog and its revoked-access list. Their texts are covered by tests.
- No load or performance measure was taken; the walk says nothing about cost.

## Review

An independent reviewer read the diff read-only after the walks and ran no build or test; it found
no defect. The lead checked each finding against the code and the installed packages.

| Finding | Outcome |
| --- | --- |
| The proof dialog showed the Hub's English message for codes that have a text (`locked` after wrong codes, `rate_limited`, `busy`, `second_factor_required`, `accounts_unavailable`) | Adopted: the dialog's default branch goes through `messageOf`, like every other refusal (`ProveDialog.tsx`) |
| The plugin attached to the locale service once and never recovered from a replaced service | Adopted: see the last finding above; two tests added (`tests/locale.test.mjs`) |
| Notices and errors are translated once and stay in the old language after a switch | Rejected as a change: a recorded decision (`Texts already on screen keep their language`). The page around them is drawn again, and the next action or poll rewrites them; a sign-out error under the language control is the one visible case |
| `attach()` runs in render when the service is already active | Rejected: on the installed DSH the service is not active when the plugin's client starts (the first finding of this record), so an attempt in `apply()` would change nothing there; the walk shows no console message |
| `ctx.effect`'s `INACTIVE_EFFECT` logged as an error during unload | Adopted: expected and not logged |
| Orphan doc comments in `theme.ts` and `row-settings.ts` | Adopted |
| The locale store ignored a cleared storage key while the theme store followed it | Adopted: a cleared key is the browser's language again |
| `LIFETIMES[].label` was English data used only as React keys | Adopted: the list holds the values; an option is keyed by its value |
| An assertion's text in `web.rs` was cut off | Adopted |
| Chinese wording: the security hint rendered *public origin* with the word for a source | Adopted: the hint names the Hub's public address; the sign-in page already used that word for another Hub's address |

The reviewer also checked, by script, that every `t()` call passes the placeholders its text names
(292 in the web app, 47 in the plugin), that no effect or memo depends on `t` or `locale`, that the
English fallback never yields a raw key, and that every English sentence of the parent commit survives
verbatim in the English tables; the lead did not re-run those scripts but read the same code.
