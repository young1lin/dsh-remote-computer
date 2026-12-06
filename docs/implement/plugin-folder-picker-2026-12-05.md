# The Workspace Folder Picker the Plugin Replaces (2026-12-05)

Opened through the Hub, DSH's *Add workspace* opened the Windows folder dialog on the machine's
own screen, so nobody at the remote browser could see it. The owner decided that the plugin
replaces that picker, behind a setting each person who installs the plugin can turn off on the
plugin's settings page. The setting is on by default.

## Cause

DSH's web composition mounts `@deepseek-ai/dsh-host-directory-picker-auto` (row
`directory-picker` of `dsh-web-app/cordis.patch.yml`). That entry chooses once at boot
(`src/resolve.ts:55-61` of the installed 0.2.2-rc.5). With a loopback bind, no trusted remote
authority and no SSH launch, it mounts the native picker on Windows and macOS. The pair it mounts
is a Host backend and its browser surface, created in the Loader's in-memory root tree
(`src/index.ts:69-110`). The gate reaches DSH on loopback as the owner, so every one of those facts
still holds when the browser is on another device: the native picker serves and opens its system
dialog where the DSH Host runs. DSH's other pair, `-browse`, lists the machine's folders in the
page, but DSH mounts it only when the facts are ambiguous or remote.

## Decision

- While the plugin row's `browseDirectoryPicker` is on (the default), the plugin removes the
  native pair from the root tree and mounts the browse pair there (`host/folder-picker.ts`).
  The root tree's commits are no-ops, so the profile's `cordis.patch.yml` is never written. A DSH
  started without the plugin has its own picker again. Turning the switch off removes the browse
  pair and restarts the auto entry's fiber, which mounts what it resolves.
- This reaches into DSH's Loader, which is no published extension point. AGENTS.md records it as
  the owner's exception, with its reason, benefit and cost. When the auto entry or the native
  pair is not found (another composition or DSH version), the plugin changes nothing and reports
  `not-found`.
- The field is volatile (schemastery `.volatile()`). DSH's settings expose and write a plugin's
  volatile fields only (`dsh-settings src/index.ts:302-309, 383-390`). The Loader commits a
  volatile-only change into the running plugin's reference without a restart
  (`cordis-plugin-loader src/config/entry.ts:144-199`), so the gate's tunnel stays up while the
  switch changes.
- DSH 0.2.2-rc.5 draws no form for a third-party plugin row. A row gets a configure control
  only when an entry is registered under `plugins.row.config` with the key
  `<package name>#<row id>` (`dsh-client-ui-plugin-manager src/client/PluginManagerPage.tsx:1641-1644`,
  `slot-contract.ts:160-167`). The page then hands that entry a form over the row's volatile
  fields (`PluginManagerPage.tsx:1565-1569`). The plugin registers its own page under
  `@dsh-remote-computer/plugin#dsh-remote-computer` (`client/row-settings.ts`,
  `row-settings-page.tsx`). The page holds the switch, writes it through the form's `mutate`, and
  shows the status document's `folderPicker`.
- That control is hard to find: it is the row's name under *Components*, at the foot of the
  plugin's detail page, below its README. The owner looked for the switch on the Remote
  Computer page first. So the same card also sits on that page, as *Workspace folders*
  (`gate-page.tsx`, `PanelFolderPicker` in `row-settings-page.tsx`). It reads the row's form from
  DSH's `configForms` service, `get('dsh-remote-computer')`, the cached form the Plugins page
  builds its row pages from (`dsh-client-ui-settings src/client/config-form.ts:284-293`,
  `dsh-client-ui-plugin-manager src/client/manager-store.ts:763`, `PluginManagerPage.tsx:1801`). The
  panel looks the service up with `ctx.get('configForms', true)` instead of injecting it, so a
  composition without it still shows the panel, and the card then says the switch cannot be
  changed there. A change made on either page shows on the other, because both follow the same
  form.
- The plugin's older hints sent people to "Plugins -> DSH Remote Computer -> Configure" for the
  Hub address and the machine name. No such form ever existed on 0.2.2-rc.5, and now the
  Configure page holds only the switch. The hints now name the profile's `cordis.patch.yml` or the
  page's own join form (`client/state-words.ts`, `gate-page.tsx`, `host/gate-service.ts`,
  `routes.ts`).

## The rejected settings write, and the fix

The first build followed the switch on the Loader's `loader/volatile-update`. Turning it off
through DSH's own `settings/mutate` was refused:

```
settings/rejected: dsh: warning: 1 entry did not activate
<id> (@deepseek-ai/dsh-host-directory-picker-browse): failed to import
```

DSH's config editor writes the file, then reconciles the profile (`dsh-config-editor
src/index.ts:141-148`). The reconciliation updates the entries, waits for the Loader to settle,
then judges every entry (`dsh-app-boot src/index.ts:410-426`). Any new inactive entry rejects
the write and the file is restored. The Loader emits `loader/volatile-update` synchronously during
the entry update (`entry.ts:194`) and does not wait for the listener. So the plugin's swap ran
while DSH was judging, and the judgment found an entry the swap had just created, still
importing.

Then the editor wrote the old file back and reconciled again, which turned the switch back on.
The plugin swapped once more, so the rejection that reached the caller names the browse backend.
Seen with `pluginInventory/list` before and after the write, the browse pair stayed active and
the status stayed `in-page`.

The fix (`index.ts`): the plugin follows `app-boot/config-reload`, which DSH emits only after a
reconciliation settled and its activation check passed (`dsh-app-boot src/index.ts:416-427`; the
API catalog describes it as "listeners re-read Loader entries"). Applying the switch there is
idempotent, and a write DSH rejects for another reason leaves the old value in place. A browse
entry whose fiber settles without running now counts as a failed swap and is undone
(`folder-picker.ts`).

## Enabling the plugin in a running DSH, and the fix

The same check runs when the plugin itself starts in a running DSH. That happens when its row is
enabled on the Plugins page, when the plugin is added, and when a non-volatile field of its row
changes. The build `picker3` began its first swap in the background, so `apply` returned before
the swap was done. DSH's `pluginManager/setPluginEnabled`, the call the row's switch on the
Plugins page sends, then answered `application: "failed"` with
`<id> (@deepseek-ai/dsh-host-directory-picker-browse): failed to import`
(`picker-enable-picker3.log`). The pair was in place a moment later, but the Plugins page reports
the failure. Disabling worked: the plugin's disposer, which puts DSH's picker back, is awaited
before the check.

The fix (`index.ts`, `folder-picker.ts`): `apply` is async. When DSH's auto picker already runs,
`apply` awaits the first swap (`FolderPickerSwitch.settled()`), so the swap is part of the plugin's
activation and DSH's check finds both browse entries active. At boot the auto picker is still
loading, and `apply` does not wait: the swap polls in the background as before. DSH's boot audit
only warns about an optional entry (`dsh-app-boot src/index.ts:1178-1186`), and no such warning
appeared in the instances' logs. Since a running auto entry has mounted its pair, finding neither
pair in the root tree now ends the search at once (`not-found`) instead of polling on, so the
awaited activation does not wait for a picker that will never appear.

## The panel's opening, and the fix

After `picker5`, the owner found the first opening of the Remote Computer page a little jerky.
Headless Chromium opened studio-pc (30101) and liam-desk (30102) directly and recorded every
animation frame after a click on the sidebar row (`frames-base-*.log`):

- Each opening painted two frames of the wrong page before the right one. The page had no status
  yet, so it showed the loading card *and the join form*, because the form's condition read "not
  joined". The joined page with the *Workspace folders* card followed 16 to 34 ms later, and its
  height went from 561 to 599 px, with one layout shift. The second opening did the same.
- Each opening read the status twice. The poll effect depended on `joined`, and the first answer
  flipped it, so the effect ran again at once.
- On studio-pc, the first opening took two main-thread tasks of 44 and 26 ms
  (`profile-base-studio-pc.log`).

The following were not the cause:

- DSH's settings mirror, which the switch waits on. DSH loads it when its page boots
  (`dsh-client-ui-settings src/client/index.ts:50`), so the switch was enabled in the same frame as
  the card.
- Fonts: nothing was fetched but the status.
- The plugin's browser bundle: 40 KB of the 1708 KiB that studio-pc's DSH serves as one combined
  plugin script.

The fix (`client/status-cache.ts`, `gate-page.tsx`, `main.tsx`):

- The browser half reads the status once when DSH's page loads. The panel keeps the last status
  it showed, and an opening paints that status in its first frame. The opening still reads the
  Host at once, as the poll always did. A failed read at load leaves nothing, and the page then
  reports the error itself.
- The cards that depend on the state (the join form, the name card) wait for a status.
- The poll no longer restarts when the state changes; the next delay follows the status just
  read.
- The stylesheet is added when the browser half loads and removed when it unloads, instead of on
  every opening and closing.

## Verified

All on 2026-12-05. Outputs are under `.local/verify/rooms-2026-12-05/`.

- `pnpm check` in `packages/dsh-plugin`, alone on the machine: typecheck, 79/79 tests, bundle
  (`picker-check-6.log`). New cases cover:
  - the swap and its undo against a double of DSH's Loader, with the order of the entries;
  - a picker mounted late, DSH having chosen browse itself, and no auto entry;
  - a running auto entry with neither pair, left alone at once without polling;
  - `settled()` resolving only once the browse pair is active;
  - a failed create and a browse entry that settles without running, both rolled back;
  - the switch on, off, on and disposed, and quick changes applied in order;
  - the volatile field and the live reference the Host parsed (`config.test.mjs`);
  - the Configure page's key, form reading, write and words, and the panel's form from the
    `configForms` service and why a switch is locked (`row-settings.test.mjs`).
- The tarball `dsh-remote-computer-plugin-0.1.0-picker4.tgz` was installed into the three test
  homes on ports 30101-30103 with DSH's own `plugin add`. Each installed bundle matches the
  tarball's SHA-256. The global DSH on 3080 was not touched.
- After a restart, all three report `folderPicker: in-page`, and DSH's own
  `directoryPicker/list` answers a listing (`picker-live-6.log`). Without the plugin's swap,
  DSH's auto entry on this Windows machine mounts the native pair, which refuses `list` with
  `the composed picker serves "native"`. The instances' logs hold no activation warning.
- On office-pc (30103), the plugin row was disabled and enabled again through
  `pluginManager/setPluginEnabled` (entry id `include:dsh-remote-computer`). Both answered
  `application: "applied"`. Disabled, the native pair serves and `list` is refused as `native`.
  Enabled again, the browse pair is active, the status says `in-page` and `list` answers
  (`picker-enable-picker4.log`). The same steps on `picker3` failed as described above.
- On liam-desk (30102), the switch was changed through DSH's `settings/mutate`, the call the
  Plugins page's form makes:
  - Off: `ok`. `pluginInventory/list` shows the auto entry and the native pair active, and the
    status says `dsh` (`picker-trace-off-6.log`; with `picker3`, `list` was also refused as
    `native`: `picker-toggle-off-5.log`).
  - On: `ok`. The browse pair is active and the status says `in-page` (`picker-trace-on-6.log`,
    `picker-toggle-on-5.log`).
  - The profile's `cordis.patch.yml` holds `browseDirectoryPicker: true` and no
    `directory-picker` row.
- The Hub kept the machine's tunnel through both changes. Its journal for liam-desk's machine
  since the restart shows one `tunnel ready` and no close.
- The installed `client.cjs` of each home registers `plugins.row.config` under
  `@dsh-remote-computer/plugin#dsh-remote-computer`.
- The panel card came with `picker5`, the same Host bundle with the new browser bundle. The
  `client.cjs` installed in each home matches the build. Headless Chromium opened liam-desk
  directly (`127.0.0.1:30102`, signed in with its launch URL) and walked the page
  (`ui-panel-liam-desk-7.log`, screenshots `ui-liam-desk-*.png`):
  - The Remote Computer page shows the *Workspace folders* card, the switch on and enabled, and
    "Now: the in-page folder browser."
  - Off: the card then says DSH's own picker serves. On again: the in-page browser serves.
  - *Add workspace* in the sidebar opens DSH's *Select Workspace Directory* dialog, which lists
    the machine's folders in the page.
  - On the Plugins page, the plugin's card, then its row under *Components*, opens the same card.
  - No console error. DSH's own *Get started* sign-in prompt (no DeepSeek account in the test
    home) covered the page and was closed first.
- The opening fix came with `picker6`. `pnpm check` passed alone on the machine: typecheck,
  83/83 tests, bundle (`load-check-7.log`). The new cases cover the status read at load, the
  status the panel remembers winning over a later read at load, a failed read, unloading, and
  the poll's cadence (`status-cache.test.mjs`). The installed `index.js` and `client.cjs` of
  each test home match the tarball. Measured the same way as before (`frames-after-*.log`,
  `profile-after-studio-pc.log`, `load-after-studio-pc.log`):

  | | `picker5` | `picker6` |
  | --- | --- | --- |
  | Frames of the wrong page per opening | 2 | 0 |
  | First complete frame after the click, first opening (studio-pc / liam-desk) | 42 / 51 ms | 49 / 42 ms |
  | The same, second opening | 31 / 34 ms | the first frame |
  | Status reads per opening | 2 | 1, plus 1 when DSH's page loads |
  | Layout shifts per opening | 1 | 0 |
  | Main-thread tasks over 16 ms, first opening on studio-pc | 44 and 26 ms | 51 ms |
  | The same, second opening | 17.5 ms | none |

  Each figure comes from one run. The panel walk on liam-desk passed again:
  - the card, off, on, *Add workspace* opening the in-page dialog, and the row's Configure page;
  - no console error (`ui-panel-liam-desk-8.log`).

  The Hub shows one `tunnel ready` per machine since the restart, and no close.

## Not Verified

- The page walk through the Hub, and picking a folder to the end (*Open*): the browser opened
  the instance directly and closed the dialog.
- The opening measured through the Hub, where the status read crosses the tunnel and the
  frames of the wrong page lasted longer, and in the owner's own Chrome. The load of DSH's page
  itself is DSH's (about 4 MB on studio-pc) and was not changed.
- DSH writes no plugin log lines to the test instances' stdout or stderr, so the plugin's log
  lines were not read. The status route and DSH's own Remote calls stood in for them.
- macOS, Linux, and a DSH version other than 0.2.2-rc.5.
- A change of the row's `hubUrl` or `machineName` in a running DSH, and installing the plugin with
  `plugin add` while DSH runs. Both re-apply the plugin through the same awaited first swap as the
  enable above, but neither was run.
- A second settings write that lands while the plugin is still swapping. DSH's activation check
  could then catch a browse entry that is still importing and reject that write, and a retry
  succeeds. The swap takes a moment after each change, and the web profile composes no `hmr` lock
  that could serialize the two.
