# main on the WSL Hub, and Chinese as the web app's default language (record, 2026-12-06)

## Why

Looking at the Hub's Activity page in English, the owner asked for two things at once: the deployment of
`main`, and Chinese as the default. The first deployment (0.1.0) is written up in
[the schema record](schema-baseline-2026-12-06.md#deployed); this one follows its steps.

## Chinese by default

Commit `9f1ab47`. A browser that has not chosen a language gets Chinese, whatever language it reports;
before, the browser's own language decided. A stored choice (`drc.locale`) still wins, is kept and reaches
the Hub's other open tabs, and a cleared key is Chinese again. The theme still follows the system.

- `apps/web/src/i18n/index.ts`: `DEFAULT_LOCALE` is `zh`; `localeFor(stored)` replaces the browser-language
  detection (`detectLocale`, `isChinese`); `LOCALES` lists the primary language first, so the control on
  every panel shows Chinese on the left.
- `apps/web/README.md`, `docs/ARCHITECTURE.md` and `docs/FEATURES.md` say the new default.
- The plugin's page is not touched: it speaks the language DSH is set to, through DSH's locale service.

## What was deployed

`9f1ab47` (`v0.1.0-7-g9f1ab47`): the seven commits since 0.1.0, that is the language and theme of the web
app and the plugin page, an invitation's method, what the retired line left behind, the README in Chinese
with its English edition, dead code removed, and the default language.

## How

The steps and the scripts of the 0.1.0 deployment, copied to `.local/deploy-2026-12-06-main/`; the outputs
are there.

- `build.log`: `cargo build --release -j 4 -p dsh-remote-hub` through WSL from `9f1ab47`, 22 s, with the
  web build of verification run `20261206-155818` embedded (`index-BVEOPJLD.js`) and the rustc wrapper
  disabled as `scripts/verify-all.mjs` disables it.
- `deploy-1.log`: the service stopped; a copy of the running 0.1.0 binary and a `pg_dump -Fc` of the
  database put under the backups directory of the install, stamp `20261206-160026`.
- `deploy-3.log`: the binary swapped (SHA-256 prefix `1c123aa5a253ba7c`), the service started at
  16:00:27 +08:00. The database was kept this time; the Hub applied migration 2 at start.

## What was seen

- `migrations.log`: version 1 (`init`, 03:20:48 UTC) and version 2 (`invitation method`, 08:00:27 UTC),
  both a success. `accounts=1 allowlist=2 devices=2`, as before the swap.
- Both machines returned within a second of the start and were admitted as devices (`test1` and the one
  without a label), each with `tunnel ready`. In the journal since the start: `hello refused` 0, `tunnel
  ready` 2, `ERROR` lines 0, panics 0, restarts 0 (`postcheck.log`).
- `/healthz` 200 with PostgreSQL enabled and `auditWritesFailed` 0; `/` serves `index-BVEOPJLD.js` and
  `index-DJ-nhGhL.css`; `/api/v0/whoami` answers 401 without a session.
- The default language on the deployed Hub, in a fresh headless Chromium (`agent-browser`, a named
  session, nothing stored): `navigator.languages` is `en-US,en`, the document's `lang` is `zh-CN`, and the
  sign-in page is in Chinese, with the control reading Chinese first (`signin-default.png` under the same
  directory; local, not in the repository).

A first attempt stopped nothing: a mistyped script name made the step fail before the service was touched
(exit 127, service still active). The second attempt is the one above.

## Rollback

The 0.1.0 binary is `dsh-remote-hub-20261206-160026` and the database before migration 2 is
`db-20261206-160026.pgdump`, both under the backups directory of the install. The 0.1.0 binary refuses a
database that holds migration 2, so a rollback restores the dump into a fresh database first.

## Not verified

- Nothing was signed in on the deployed Hub after the swap: the owner's account and session were not
  touched, and opening a machine's page through the Hub was not walked again.
- The plugins on the machines were not changed. The wire is the same, which the two admitted machines
  show; the plugin-side commits of the afternoon (`02c021f`, `04565ba`) are installed nowhere until the
  plugin is packed and added to each DSH again.
