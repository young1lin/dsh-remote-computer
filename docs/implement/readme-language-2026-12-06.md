# The README in Chinese, With Its English Edition Beside It (2026-12-06)

The owner's instruction, paraphrased from a conversation in Chinese: the README must state plainly that this reads DSH's token from memory for the remote connection; Chinese is the primary language and English the secondary one, so `README.md` is the Chinese README and `README_en-US.md` is the edition linked from it.

## What Changed

- `README.md` is the Chinese edition: the same sections, the same code blocks byte for byte and the same links as the English README, plus the link to that edition. Its second line says which edition wins where the two differ: this one. What a reader sees on screen keeps the words of the Chinese dictionaries of the web app and the plugin (the add-machine page, the code to compare, the passkey, the Remote Computer page).
- `README_en-US.md` is the English README as it was, with a language line under the title that links back, and the new section.
- Both carry a new section on how the plugin reaches DSH on its machine. Its first line is the statement the owner asked for: the plugin reads DSH's launch token from the memory of the DSH process it runs in, and uses it on that machine to authenticate the requests the remote connection relays. The section then says:
  - where the token comes from: in process, from DSH's own connection service (`connection.authenticatedUrl()`), on the installed DSH 0.2.2-rc.5. The gate mints DSH's official cookie from it, so a request the Hub relays is admitted as an owner's loopback request;
  - where it does not go, in the plugin's hands: it is read again on every mint, and its one use is the loopback request that mints the cookie. It is never read from a file, an argument or an environment variable, it reaches no log, error message, command line or answer, it never leaves the machine, and neither it nor the official cookie is given to the remote browser. DSH itself prints the token in its launch line at start-up and hands that URL to the default browser (`dsh-web-app` 0.2.2-rc.5: `printUrl` and `openBrowser` are on by default). The README says so, so that nobody who sees that line takes it for a leak by the plugin;
  - the other path, taken when the connection service has an authentication registry (DSH 0.2.3-alpha and later): no token is read. The plugin registers an authentication provider, and the gate sends a private header minted per process;
  - the consequence for trust, which is the first point of the security model: every relayed request is admitted as the owner, so a compromised Hub is owner access to every joined machine;
  - the Rust gate, a separate process, takes the token from the launch line DSH prints, or, attached to a running DSH with `--upstream`, from the token file `--token-file` names; the token reaches no output there either.

  Each sentence is the code of `packages/dsh-plugin/src/host/launch-token.ts`,
  `packages/dsh-plugin/src/host/loopback-admission.ts` and `crates/gate/src/main.rs`.
- The rule follows the decision: AGENTS.md, CONTRIBUTING.md and the design skill's constraints name the root `README.md` as the one document besides the UI dictionaries that may hold Chinese. `scripts/check-english.mjs` exempts it by exact name (`README.md`, case included); `README_en-US.md`, every nested README and every other file are scanned as before. The checker's self-test covers the README rule, and the `docs` gate runs that self-test. Code blocks and code comments stay English in both editions.

## Review

An independent fact-checker read both editions against the plugin, the gate library, the Rust gate and the
installed runtime (read-only, no test run): 11 findings, none a blocker. Each was checked against the
sources before it was adopted.

| # | Finding | Disposition |
| --- | --- | --- |
| 1 | "The token lives in memory only" had no subject, and DSH itself prints the token in its launch line and hands that URL to the default browser (`dsh-web-app` 0.2.2-rc.5, lines 156-165) | Adopted: the claim is scoped to the plugin, its one use is named (the mint on loopback), and DSH's own launch line is stated as DSH's behaviour |
| 2 | The first line could be read as scraping another process's memory, or as the token travelling to the Hub | Adopted: the memory of the DSH process the plugin runs in, and a use on that machine to authenticate the relayed requests |
| 3 | The English edition's language line held two currency signs where backticks were meant (the checker does not flag them) | Adopted: fixed; a search finds no such placeholder left in the repository |
| 4 | `--token-file` was named without `--upstream`, which it requires | Adopted, both editions |
| 5 | The Chinese edition named the allowlist differently from the web app's dictionary | Adopted: the dictionary's word |
| 6 | "test harness" had two Chinese renderings in one section | Adopted: one |
| 7 | A path placeholder inside inline code was translated | Adopted: `<timestamp>` |
| 8 | AGENTS.md listed three comma-separated items after "Two exceptions" | Adopted: "UI text, i.e. the Chinese dictionaries" |
| 9 | The checker matched the README's name case-insensitively while the rule said "exact name" | Adopted: the exact name; a lower-case twin is among the self-test's samples that must not pass |
| 10 | A comment in the web app's Chinese dictionary still called that directory the only place holding Chinese | Adopted |
| 11 | "0.2.3-alpha and later reads no token" was a version forecast; the code decides by a capability | Adopted: the parenthetical names the capability |

Seen by the reviewer and left as they are: the line marker `cjk-ok` is an exception AGENTS.md does not
mention, and `crates/gate/src/cookie.rs` derives `Debug` on a type that holds the token (nothing formats
it today). Both predate this delivery.

The reviewer also confirmed, with file and line: the token is the launch token (`authenticatedUrl`
carries it); it is read on every mint and nowhere else; it and the cookie are registered with the
redactor; the official cookie is set only on the loopback request to DSH, and `set-cookie` is stripped
on the way back; a cookie-authenticated request is the owner Peer at DSH; the header path builds no
token source; the five code blocks of the two editions are the same; and every version, number, command
and link matches between the editions.

## Verified

- `node scripts/check-english.mjs --self-test`: the dictionary rule and the README rule hold on their samples. The `docs` gate
  runs it too.
- `node scripts/check-english.mjs`: 315 files scanned, 0 lines with CJK text. The root `README.md` is exempt; `README_en-US.md`
  and the nested READMEs are among the files scanned.
- `node scripts/verify-all.mjs --only docs`, run `20261206-150213` (output under `.local/verify/20261206-150213/`): PASS, the
  local links, the English-only rule and the skills.
- A script over the two editions: their five code blocks are the same byte for byte, and their link sets differ only by
  the link each carries to the other.
- After the fact-check's fixes, the whole entry, run `20261206-151419` (output under `.local/verify/20261206-151419/`):
  6 of 6 gates PASS, `docs` with the checker's self-test.

## Not Verified

- The translation had one reader, its author. The owner's reading is the review.
- The README is rendered by the repository host only after a push. Nothing was pushed.
- The token section describes code that this delivery did not change; no plugin was run for it.
