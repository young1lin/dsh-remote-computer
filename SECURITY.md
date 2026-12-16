# Security policy

## Supported version

The Hub 0.1.10 and the plugin 0.1.4 (npm), the `main` branch. There is no production deployment; a test
deployment runs on the owner's own server, and this repository names no address. A Hub is run by its operator.

## Report a vulnerability

Report it privately with GitHub's **Report a vulnerability** button on this repository's Security tab. Please
do not open a public issue for a security problem.

## Scope

In scope: the Hub (`crates/hub`), the page-tunnel codec and the gates (`crates/page-tunnel`, `crates/gate`,
`packages/drc-gate`), the plugin (`packages/dsh-plugin`) and the Hub's web app (`apps/web`). For example:

- a bypass of the sign-in, a second factor or a fresh proof;
- a path, header or Origin trick that reaches the Hub's own routes or another machine through the relay;
- a ticket, session cookie, launch token, private header or key that reaches a log, an answer or an error;
- a Hub or a gate that crashes on remote input;
- a secret committed to the repository.

Documented limitations are not defects: the Hub reads the relayed page traffic in clear, one origin is one
trust domain, and the Hub holds owner control of every joined machine ([the architecture](docs/ARCHITECTURE.md)).
DSH itself and the machine's operating system are outside this repository.

## What to include

The version or commit, the part, the steps or a proof of concept, the impact you see and what you observed.
Never include a live ticket, session cookie, launch token, password or second-factor code.
