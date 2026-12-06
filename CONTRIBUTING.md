# Contributing

Read [AGENTS.md](AGENTS.md) first: it holds the reading order, the working rules and the product constraints
of this repository, and [docs/SKILLS.md](docs/SKILLS.md) lists the project skills.

## Before you open a change

- Say what problem or goal the change serves and what you ran. A change to the wire contract updates
  [protocol/page-tunnel-v0.md](protocol/page-tunnel-v0.md) and its implementation record together.
- Repository files are English only, code comments included. The one document in Chinese is the root `README.md`, the primary
  edition of the README; `README_en-US.md` is its English edition. Every other README and document is English.
- A local link in Markdown must resolve, and the project skills must stay well formed; the docs gate checks
  both.

## Verify, proportionate to the change

```sh
node scripts/verify-all.mjs --only docs   # a documentation change
node scripts/verify-all.mjs               # code: every gate, one after another
```

The Hub's PostgreSQL-backed tests need `DRC_PG_URL`; a `skipped` is not a pass. Run one heavy job at a
time (cargo with `-j 4`). The script never retries: read a failure from its captured output under
`.local/verify/` instead of running the suite in a loop.

## Commit messages

Say what changed, why it is designed that way, what was verified and what was not. The author is git's
`user.name` and `user.email`; a commit carries no co-author or tool attribution trailer.

## Issues and pull requests

An issue names the version, the part (Hub, gate, plugin, web app), what you did and what you saw, with no
secret in it: no ticket, token, cookie, password or second-factor code. A security problem goes the way
[SECURITY.md](SECURITY.md) describes, not into a public issue.
