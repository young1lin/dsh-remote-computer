# Where an Open lands: the reader's tab preference (2026-12-09)

The owner walked the day's three prototypes for the Open's round trip (a plugin-side return row, named
session windows, and an embedded per-machine-origin console; the clickable mocks live under
`.local/prototype/`, owner-local, not committed) and settled on the smallest change: keep the status
quo, and let the reader choose whether an Open continues in this tab or opens a new tab, remember the
choice, and edit it afterwards in Settings.

## What was decided

- The effective default stays this tab, the line's behavior since 2026-12-03.
- The choice is a browser-stored preference (`drc.openMode`, `same-tab` | `new-tab`), on the pattern of
  `src/theme.ts`: a storage that refuses answers null, and a choice made in another tab arrives through
  the storage event.
- While nothing is stored, the first Open asks once (`OpenModeDialog`, ProveDialog's geometry): two
  answers and a "remember my choice" box, checked by default. Remembered, the answer becomes the stored
  preference; unremembered, it serves that one open and the next Open asks again.
- Settings (the account control's dialog, beside language and appearance) shows the preference as a row
  and writes it at once; with nothing stored the row shows the effective default.
- The proof rules are unchanged: a fresh proof still precedes an Open unless a remembered one is live;
  the chosen mode waits for the proof and is carried through it.

## The new tab, safely

The tab is born inside the click's gesture as a blank page (so no popup refusal), its `opener` is
severed at once (the relayed page is untrusted content and must not navigate the console), and the ask
(204, takes nothing) then writes the enter link into it; the navigation that follows takes the proof as
before. A refused ask closes the blank tab and the refusal stays on the machines page. A browser that
refuses the tab altogether falls back to this tab, the status quo. The back-forward cache handler also
clears a half-open chooser.

## Files

- `apps/web/src/open-mode.ts` (+ `open-mode.test.ts`): the stored choice, its effective default, the
  first-choice outcome, the cross-tab follow, the React hook.
- `apps/web/src/pages/OpenModeDialog.tsx`: the first Open's chooser.
- `apps/web/src/pages/Machines.tsx`: `open` asks once without a stored choice; `proceed` carries the mode
  through the proof; `enter(machine, mode)` spawns and fills the new tab or navigates this one.
- `apps/web/src/Preferences.tsx`, `main.tsx`: the Settings row and the storage-event follow.
- `apps/web/src/locales/{en,zh}/{prefs,machines}.ts`: the new words, both languages.

## Verified

- `node scripts/verify-all.mjs --only web`: PASS (typecheck, 86 tests, build;
  `.local/verify/20261209-134236/`). The first run failed on a parenthesis typo in the new test file;
  fixed and rerun once.
- A 15-check headless Edge walk over CDP against the built app served by a stub Hub
  (`.local/verify/open-mode/stub-hub.cjs`, `drive.cjs`, trusted mouse clicks): the first Open shows the
  chooser with the box checked; a remembered new-tab choice opens a second target on the machine page
  while the console stays, persists, and skips the chooser next time; the ask (204) precedes the
  navigation; Settings shows the row and a write persists; same-tab mode navigates the console tab;
  an unremembered choice opens the new tab, persists nothing, and the next Open asks again. ALL PASS.

## Not run, not changed

- No real Hub, gate or DSH page: the walk stubs the four routes the machines page reads. The relay, the
  enter route, the proof and the ticket are untouched by this change.
- The opener severance is code-level; the walk did not assert `opener === null` in the new tab.
- Popup and focus behavior beyond headless Edge (Safari, Firefox) was not exercised; the fallback to
  this tab covers a refusal.
- The preference is per browser, like language and theme; no account-level setting was added.
- Same-origin storage sharing between machine pages is unchanged; window dedup/focus (the named-window
  prototype) was explicitly out of scope.
