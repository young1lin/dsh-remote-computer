# Prove real behavior with an isolated Hub and gate

Read [AGENTS.md](../../../../AGENTS.md) and the acceptance conditions of the task first, then [the local simulation record](../../../../docs/implement/gateway-local-sim-2026-12-03.md): it is the precedent for a run on this machine, with its rig, its deviations from production and what it did not run.

## Set up test accounts and instances

Confirm the actual binaries and their build (`cargo build -p dsh-remote-hub -p dsh-gate -j 4`; the web app is built first, because the Hub embeds it at compile time), the listen address, and the temporary directories. Use a Hub started by this task on its own port, with a scratch database in `DRC_PG_URL` and its own `--public-origin`; test accounts made with the Hub's `account` commands; a device key directory that belongs to the test; and a DSH that belongs to the task (a real one in an isolated profile, or a stand-in that answers like the official page, as the simulation's fake DSH did). Do not use the owner's Hub (port 50590 and the `drc` database), keys, or real sessions as convenient fixtures: a Hub, and the Hub's tests, apply the migrations to the database they are given.

Record the PIDs, ports, data directories, and versions started by this task, and clean up only the processes and directories this task owns. Windows background processes hide their windows; you must not kill every Hub, gate or DSH by process name.

## Choose the paths related to the change

- Check that the response comes from this build, not from a service on an old port.
- Sign in with a test account, turn on the second factor, prove it, open a machine through `GET /api/v0/machines/<id>/enter` and follow the ticket to `/m/<id>/`; compare the page the browser shows with the page DSH serves on its own loopback listener.
- Join a machine with a one-time link and confirm the matching code; reject one, leave one, revoke an access from each side, and let an access expire; check that each refusal carries its code and that a request already on its way answers the same code.
- Drop the tunnel, stop the gate, restart the Hub, reload the plugin: streams die with the tunnel, the gate reconnects with backoff, a Hub restart ends every machine cookie, and the plugin releases its provider, its routes and its socket.
- For a web app or plugin page change, walk the flow in a real browser at a wide and a narrow width; also check the refusal states (`second_factor_required`, `proof_required`, `access_revoked`, `unauthenticated`) and that an error is visible and says what to do next.

Verify only the paths related to this change; do not mechanically run every fault injection because of one page change. A change to admission, tickets, the relay or the tunnel cannot be proven by page screenshots alone: read the status and error codes and the Hub's log lines.

## Wrap-up and evidence

Record the build, the preconditions, the operations, the observable results, the output files under `.local/`, and the uncovered paths; keep only redacted evidence. Restore the temporary settings this task changed and release the resources it owns. A passing live verification does not mean it has been deployed; production release still follows the user's authorization.
