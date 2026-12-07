# DSH session-controller history patch (0.2.2-rc.5)

A version-pinned, re-appliable patch that makes a long DSH session open with a small first history
screen on a phone, and keeps each history page under a soft byte budget. The project consumes the
fixed official npm package (`@deepseek-ai/dsh@0.2.2-rc.5`), so the fix ships as this patch rather than
a source build: the partial `deepseek-harness` reference tree on this machine does not contain the
session-controller package.

## What it changes

How much history is fetched is DSH's decision; how it is compressed toward the browser is the Hub's.
This patch touches only DSH's history interface and client; the Hub keeps relaying the page unchanged.

- **First open** (`events.open`): `{ maxMessages: 8, turnWindow: { minMessages: 2, minTurns: 1 } }` —
  the most recent turn or two, not a large window.
- **Load earlier** (`events.prepend`, the user's scroll-up): `{ maxMessages: 500, turnWindow:
  { minMessages: 50, minTurns: 2 } }` with the existing cursor.
- **Server byte budget**: `paginate` takes `maxBytes = DEFAULT_MAX_PAGE_BYTES = 1024 * 1024` (1 MiB),
  measured over the serialized UTF-8 `records` JSON. A whole message group is kept together; a single
  group larger than the budget is still emitted so pagination advances (no stall, no skip, no repeat).

Six files of `@deepseek-ai/dsh-api-session-controller` are replaced (both `src/` and the compiled
`lib/` the Host actually serves): `src/history.ts`, `lib/types/history.js`, `lib/types/history.d.ts`,
`lib/index.js`, `src/client/sessions/session.ts`, `lib/client.js`.

## Apply to a clean install

```sh
npm i -g @deepseek-ai/dsh@0.2.2-rc.5
node patches/dsh-session-controller/apply.mjs            # default path, or pass the package dir
node patches/dsh-session-controller/verify.mjs           # confirm the installed artifact
# then restart the DSH host so it loads the patched lib/
```

`apply.mjs` first refuses any package other than `@deepseek-ai/dsh-api-session-controller@0.2.2-rc.5`,
then per file does a three-way sha256 check: original -> apply, already patched -> skip, anything else
-> refuse (content drift needs manual review). It syntax-checks the compiled files afterwards.

## Steps for an existing 0.2.2-rc.5 user

1. Run `node patches/dsh-session-controller/apply.mjs` (it skips files already patched).
2. Run `node patches/dsh-session-controller/verify.mjs` — every file PATCHED, every marker OK.
3. Restart the DSH host (`dsh web`); the running host keeps the old bundle in memory until restart.
4. Open a long session through the Hub on the phone: the first screen is the recent turn; scroll up
   loads earlier pages. A DSH upgrade wipes the patch — re-run `apply.mjs` against the same version.

## Limits

- Pinned to 0.2.2-rc.5; another version is refused, not guessed.
- The byte budget is soft: one oversized message group still travels whole (a page may exceed 1 MiB by
  that group). The Hub's browser-hop compression then shrinks what actually crosses the wire.