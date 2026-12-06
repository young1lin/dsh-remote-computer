---
name: drc-verify
description: Select and run verification proportionate to the change for DSH Remote Computer, checking skill resources, the wire contract and its vectors, admission, access and tickets, the tunnel and the relay, the plugin's lifecycle, dependencies, and resource cost. Use before giving a pass conclusion; pure documentation and skill checks must not pass themselves off as product tests.
---

# Select checks that can prove the conclusion

Look at the actual changes and the manifests first, then choose commands. The root [AGENTS.md](../../../AGENTS.md) is the source of invariants and names each rule with what enforces it; read the [specialized checks](references/checks.md) only when the corresponding area is involved.

## Checks that can run now

Run from the repository root:

```bash
python .agents/skills/drc-verify/scripts/check_skills.py
python -m unittest discover -s .agents/skills/drc-verify/scripts -p test_check_skills.py
```

These two check skill entry points, relative resources, and local Markdown heading anchors; they do not build the product, do not prove that the model will choose skills correctly, and do not execute the scripts inside the skills being checked. A documentation change also runs `node scripts/check-doc-links.mjs` and `node scripts/check-english.mjs`, or the `docs` gate of verify-all (`node scripts/verify-all.mjs --only docs`), which runs them together with the skill check. Only when the documentation builder, its templates, or the imported version change is it necessary to run the bundled tests and to recompile the templates' examples, as the drc-document README lists:

```bash
python -m unittest discover -s .agents/skills/drc-document/scripts -p 'test_*.py'
```

## The checks of the gateway line

The code exists: the Rust workspace at the root (`dsh-remote-hub`, `dsh-gate`, `page-tunnel`, `drc-protocol`, `drc-client-core`) and four TypeScript packages (`packages/drc-client-ts`, `packages/drc-gate`, `packages/dsh-plugin`, `apps/web`). Read package names and scripts from the real manifests, and choose the smallest check that would fail on an error in this behavior.

| Area | Check |
| --- | --- |
| Rust, one crate | `cargo test -p <crate> -j 4`; the whole workspace is `cargo test --workspace -j 4`. The Hub's tests under `crates/hub/tests/` need PostgreSQL: set `DRC_PG_URL` to a scratch database, because a Hub applies its migrations to the database it is given. Without it they print `skipped`, and that is not a pass of persistence |
| The wire contract | `cargo test -p page-tunnel -j 4` and `cargo test -p drc-protocol -j 4` run the codecs against their vectors (`crates/page-tunnel/vectors/v0.json`, `crates/drc-protocol/tests/vectors/`); a changed frame changes its vectors with it |
| TypeScript | `pnpm typecheck` in each package touched; `pnpm test` in `packages/drc-gate`, `packages/dsh-plugin` and `apps/web`; `pnpm check` in `packages/dsh-plugin` before a plugin round, because it adds the bundle |
| The whole repository | `node scripts/verify-all.mjs` runs the `docs`, `rust`, `client-ts`, `gate`, `plugin` and `web` gates serially, with no retry; `--only <gate>` selects one and `--list` shows them. Each gate's output goes under `.local/verify/<timestamp>/` |

One heavy job at a time: cargo with `-j 4`, no `node --test` or vitest beside it. A failed suite is read from its captured output and rerun at most once, on an idle machine, never looped; a failure at exactly its own deadline while other heavy work ran is read as load.

Do not borrow DSH/swiss script names. When an asset is generated (`crates/hub/build.rs` embeds `apps/web` into the Hub binary at compile time), check that source and output are in sync: build the app before the Hub. Mark an end without a manifest, or a check without the environment it needs, as "not run" -- never output a fake pass result.

Classify failures as product defects, pre-existing issues, missing dependencies, or environment faults; you must not loosen assertions to get the task done or turn a failing test into a silent skip. Each piece of evidence records the working directory, current version/uncommitted state, command, exit code, result, and uncovered items.

## Verification exit

Return passed, failed, or blocked, with the commands, exit codes, and evidence covering the current files. Only when all necessary checks pass may review begin; write the reason for inapplicable items, and a necessary check that was not run cannot be treated as passed. On failure return to implementation and re-verify the affected items after the fix. Choose live verification by actual risk; development tools and pure documentation do not mechanically start a Hub or a DSH.

## Delivery conclusion

State first what was actually proven this time. Conclusions that need a running Hub, a gate, a browser, a restart or a dropped tunnel are run per the [live verification reference](references/live-verification.md). List unknown results and unrun checks explicitly; do not write a valid skill structure as "the pipeline has verified all functionality".
