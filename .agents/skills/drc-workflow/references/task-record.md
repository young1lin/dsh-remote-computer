# Task status and continuation record

For complex or cross-stage tasks, kept in `docs/implement/<topic>.md`. Keep drc-design's Goal, Architecture, Global Constraints, File Structure, and the Task N / Files / Interfaces / checkbox format; add the fields below as needed, and do not copy the product specification.

## Minimum record for each Task

```text
## Task N: one acceptance-testable behavior
**Status**: pending
**Depends on**: none or the Task number
**Files**
Actual modification locations or explicitly planned new locations
**Interfaces**
This task's inputs/outputs, compatibility and permission constraints; a tool may cite its own command-line contract
**Acceptance**
- [ ] Observable pass condition
**Evidence**
Working directory, current files/commits, commands, exit codes, results, and coverage boundary
**Review**
not_run / self / independent; blockers, suggestions, and the reasons for their disposition
**Next Action**
The specific action that can be executed next; when blocked, write the missing condition and the stage to resume
```

Status uses pending, implementing, verifying, reviewing, done, blocked; the transitions and exit conditions are owned by the [orchestrator](../SKILL.md). When a task is small, note it briefly; do not invent interfaces, tests, or code line numbers to satisfy the format.

## Evidence and recovery

Update the record at every stage boundary. Evidence distinguishes historical failures, superseded results, and current passes; when Git exists, record the related commits and uncommitted state, and when there is no Git, record the file snapshot or key file digests. After source files change, decide which evidence is invalidated -- do not re-run the whole suite, and do not carry over the old green light either.

Review marks clearly whether it is a self-review or an independent review; an author's self-review must not be written up as an independent check. When a necessary experiment has not been done, keep the item unresolved; development-tool tasks do not require unrelated product runtime verification.

To continue a task, read the record and the actual files first, then pick the next ready item. When the evidence for a done item is invalidated, reopen the corresponding stage; once a blocked condition is lifted, return to the unfinished stage recorded. Deliver a completion conclusion only when every task in the current scope is complete; do not stop on your own just because the next task needs new context.
