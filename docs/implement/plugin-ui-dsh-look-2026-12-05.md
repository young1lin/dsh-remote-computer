# The Remote Computer Page in DSH's Own Look (2026-12-05)

After the two fixes before deployment ([live streams](hub-stream-expiry-2026-12-05.md),
[TLS only](gate-tls-only-2026-12-05.md)), the owner asked for the page to be polished so that it
matches DSH's UI better (paraphrased in English from a conversation in Chinese). The change is in the
plugin's client only: the Host half, the routes and the status document are unchanged. Nothing was
deployed, and the owner's Hub was not touched.

## What the Page Follows

The sources are DSH 0.2.2-rc.5's web frontend as installed: its source map
(`dsh-web-frontend/dist/assets/index-Ciz7DZxv.js.map`) and its stylesheet (`index-CSAdOBx6.css`).

- **Layout.** This follows the Plugins page (`dsh-client-ui-plugin-manager`, `PluginManagerPage.module.css`):
  - a column of at most 960px, with side padding `clamp(24px, 4vw, 48px)` (20px under 768px) and a 28px
    top inset (plus `--dsh-frame-top-clearance` on macOS);
  - a 20px title over a 13px intro, with the toolbar at the end;
  - 14px section titles.
- **Settings rows.** These follow DSH's own rows (`DeveloperToolsRow.module.css`): a 14px title and a 12px
  description beside the control, separated by hairlines of `--dsw-alias-border-l2`.
- **Controls.** The page uses the shell's atoms from the module table key
  `@deepseek-ai/dsh-client-ui-primitives`: Button, Input, Switch, Tag, StateDot, Modal and Toast, plus three
  icons. Their props are declared in
  [primitives.d.ts](../../packages/dsh-plugin/src/client/primitives.d.ts) as the built `lib/index.js` defines
  them.
- **Confirmations.** These follow DSH's `RiskConfirmation`: a Modal with `tone: 'warning'`, an outline Cancel
  and a primary confirm.

## Decisions

- **Head.** The title carries a Tag that names the state. `StateView` gained `badge`, one or two words per
  state (for example *Joined*, *Waiting for the Hub*, *Bad link*). It is tested for every state in
  [state-words.test.mjs](../../packages/dsh-plugin/tests/state-words.test.mjs). **Open the Hub** opens the
  Hub's machines page in a new tab, once the address names a Hub.
- **State and facts.** The state shows as a StateDot with its plain words. Facts that used to be sentences
  are now rows of a list:
  - the Hub's machines page, as a link;
  - the tunnel this machine joined;
  - the configured address, only when it differs from the tunnel;
  - the machine ID.

  The line *Open it from your Hub: ...* is dropped, because the fact and the button already say it.
- **Join.** There is one input with a primary **Join**. The confirmation that names the Hub's origin is now
  a Modal instead of an inline card. Its text is unchanged, and so is the two-step route (409
  `confirmHub`, then the origin sent back).
- **This machine.** The name in the Hub and **Leave this Hub** are two settings rows. Leave is an outline
  button in the error color, and its confirmation is a Modal.
- **Folder picker.** A DSH Switch replaced the checkbox. When the row's setting is locked, the reason is
  the Switch's `title` and also a hint under it. The same section is the row's Configure page on the Plugins
  page.
- **Messages.** A success shows as DSH's Toast for 3 s. A failure stays on the page as a line in the error
  color with the warning icon (`Failure` in
  [row-settings-page.tsx](../../packages/dsh-plugin/src/client/row-settings-page.tsx)). Reason: a toast goes
  away, and a refusal must stay readable until the next action.
- **Styles.** [styles.ts](../../packages/dsh-plugin/src/client/styles.ts) was rewritten.
  - Every rule is scoped under `.drc-root`, or under `.drc-dialog` for the Modals that DSH portals to the
    body.
  - Colors come from the shell's theme tokens, so the page follows the light or dark theme.
  - The page's own button reset and box-sizing reset are gone: the atoms bring their own.
- **Test ids.** The page keeps its test ids, except `drc-folder-picker-switch`: DSH's Switch passes no
  `data-testid`. A script finds the control as `[data-testid=drc-folder-picker] [role=switch]` and reads
  `aria-checked`. No test or script in the repository used the old id.

## Verified

Outputs are under `.local/verify/ui-polish-2026-12-05/`.

- **`pnpm check` in `packages/dsh-plugin`** (`plugin-check-1.log`):
  - `tsc` over both configurations passed;
  - 85 of 85 tests passed;
  - the bundle was built.
- **Install.** The package was installed as `.local/dist/dsh-remote-computer-plugin-0.1.0-picker7.tgz` into
  the three test instances (studio-pc, liam-desk and office-pc), and each installed bundle matched the
  build. The instances were restarted.
- **Before and after screenshots** of liam-desk, in headless Chromium at 1440x900, light and dark
  (`look-before-*`, `look-after1-*`):
  - the Remote Computer page, the Plugins page, the plugin's detail and the row's Configure page;
  - no console error in the after set.
- **A walk on liam-desk, light and dark** (`walk-light.log`, `walk-dark.log`, `walk-*.png`):
  - **The Switch**, light only, the one setting changed on the machine. Off gives `aria-checked=false` and
    *Now: DSH's own picker...*. On again gives `aria-checked=true` and *Now: the in-page folder browser*. It
    was left on.
  - **Leave.** The dialog opened with its text and was closed by Cancel. The state stayed `joined`; Leave
    was never confirmed.
  - **Join, name and failure.** These ran on routes that the browser answered itself (Playwright
    `page.route`), so no request reached the Host:
    - a not-joined status;
    - a join answered 409 with `confirmHub` opened the Hub dialog naming `https://hub.example`;
    - confirming sent the origin back;
    - the stubbed 400 showed the failure line;
    - a name save showed the toast.
  - **Narrow window.** At 700px the sidebar folds, the inset is 20px and the rows wrap.
  - **Console errors.** There were two in each run. Both are the browser's resource log for the stubbed
    409 and 400; none came from the plugin.

## Not Verified

- **Real join, rename and Leave.** These were not run against the real Host and Hub with the new page; the
  walk stubbed those routes. The routes are unchanged and covered by `routes.test.mjs`.
- **States not seen in a browser:**
  - the matching code block (no instance was waiting for a confirmation);
  - the list of removed accesses;
  - the read-error line;
  - the `no-web-server` state;
  - a locked name or switch.
- **The page through the Hub** (`/m/<machine-id>/`) was not looked at in this round.
- **Other platforms and assistive technology:** the macOS top clearance, keyboard focus in the Modals (DSH's
  own `useModalLayer`) and a screen reader.
