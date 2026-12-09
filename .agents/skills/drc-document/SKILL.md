---
name: drc-document
description: >
  Organize a requirement, its design decisions, and the facts of the current stage into a set of documents that open
  offline: a design overview HTML, a sequence diagram HTML, and a frontend integration Markdown, plus a completeness
  review HTML and an implementation record when needed. Markdown is the source of truth; the HTML is compiled by this
  skill's builder. Use when the user names drc-document, or asks for design documents, sequence diagrams, and frontend
  integration documents for a feature and to archive them. It only presents designs and facts and does not replace
  design decisions and approval (that is drc-design's job).
---

# drc-document — Requirement Document Set

## Integration Conventions in This Repository

This skill is based on the one provided by the user; this directory is the currently installed project version, and the repository ships no ZIP. Directory and internal identifiers are unified and the original invocation policy is retained; the generator is `drc-document v2`, the debug variable is `DRCDOC_DEBUG`, and the browser's decision-record key prefix is `drcdoc-decisions:`. The templates consistently use one teaching example of the gateway line, a signed Hub welcome that the wire contract names as not built; it is a sketch with no run behind it and not a decision.

- The existing `docs/ARCHITECTURE.md` and `docs/FEATURES.md` continue to own the product specification; installing the skill does not rewrite them or generate a parallel specification.
- When the user asks for an offline document set on a topic, the default location is `docs/designs/<topic>/` with sources in its `_src/`; reuse an existing topic directory and do not ask again about a path that is already known. Temporary previews go in `.local/docs/<topic>/`.
- Generated output presents only the specified scope; summary views of the existing specification link back to it, and the full text must not be copied so that two copies are maintained separately.
- The repository holds the gateway line: the Hub, the Rust gate, the gate library, the plugin and the web app are implemented and covered by tests; there is no production deployment, though a test deployment runs on the owner's own server. Mark the stage of what a document describes truthfully; do not initialize Git on your own, call production services, or fabricate commit hashes or test results to fill in evidence tables.
- This builder supports only a subset of the Mermaid sequence diagram; do not claim that the flowcharts in the architecture document have been converted into diagrams. When unsupported syntax is encountered, explain it first and choose a suitable delivery form; never hand-edit HTML to disguise it as a compiled result.
- Installing or maintaining this skill does not mean the default trio has to be generated; only an actual document-production task enters the workflow below.

Turn a requirement and the facts of the current stage into a readable set of documents that open offline.
**The default trio: design `-overview.html` + sequence diagram `-sequence.html` + frontend integration `-frontend.md`.**
The implementation record and the completeness review are added only when explicitly requested or needed for handoff or acceptance; do not spend time padding the set.
Whether the output directory is placed under version control is decided by the project.

## Trigger Discipline

- The user names drc-document → first distinguish "generate/update the document set", "review existing documents", and "improve the skill"; do only the requested scope.
  When the conversation already makes the feature and deliverables clear, execute directly; ask only when the scope cannot be inferred.
- Named but without item-by-item specification → complete all three by default. If the user specifies only one item, do only that item; when the work is pure backend with no frontend integration, explain why and skip the frontend document.
- This skill only presents designs and facts: it makes no design decisions or approvals, and does no knowledge backfill.

## Quick Path and Stages

1. Gather the content in one pass from this requirement, the existing design or chat decisions, and the relevant source code; reuse existing material and avoid another round of requirement interviews.
2. Write the **Markdown source** directly (see [`references/markdown-authoring.md`](references/markdown-authoring.md) for how;
   the skeletons in `templates/examples/*.src.md` can be copied as-is), then use [`scripts/build_docs.py`](scripts/build_docs.py)
   to compile it into single-file HTML. Layout, cross-links, styling, sequence diagrams, and code highlighting are all handled by the builder: do not hand-write HTML
   or copy business facts out of the examples. A small requirement can be short, but all three must still be present.
3. Continuing to update the same requirement: keep the original directory, check the affected design/sequence/contract, then edit the sources in `_src/` and recompile; do not rewrite unaffected files.
4. Finally run the Step 3 self-check, return openable links to each document, and state the stage and the items to be confirmed.

| Stage | Design and sequence | Frontend integration |
|---|---|---|
| In design / pending approval | Generate the design draft immediately: goals, rules, solution, flow, boundaries; keep planned and current state separate | Interface draft + open items; examples marked "proposed, not integration-tested" |
| In implementation / completed | Check against the code and sync the actual solution and flow | Replace the draft with the actual entry points, request/response objects, and serialization; explain the differences |

The design draft does not wait for the code to be completed; this skill presents designs and does not replace drc-design's design decision and approval process.

## Directories and Naming

The directory is determined in this order: the location explicitly specified by the user → an existing directory for that topic → this repository's default `docs/designs/<topic>/`. Sources go in that directory's `_src/`, temporary previews in `.local/docs/<topic>/`. When the topic and path are already clear, reuse them directly; do not create year/month directories or ask again; clarify only when the topic itself cannot be inferred.

| What | File name | Example |
|---|---|---|
| Frontend integration | `<YYYY-MM-DD>-<topic>-frontend.md` | `2026-11-27-task-accept-frontend.md` |
| Overall design | `<YYYY-MM-DD>-<topic>-overview.html` | Same pattern |
| Sequence diagram | `<YYYY-MM-DD>-<topic>-sequence.html` | Same pattern |
| Completeness review | `<YYYY-MM-DD>-<topic>-review.html` (only produced at acceptance/reporting milestones) | Same pattern |
| Markdown source of the HTML | `_src/<same-name>.src.md` under the directory | `_src/2026-11-27-task-accept-overview.src.md` |
| Implementation record | `<YYYYMMDD>-<topic>.md` under the directory (date without hyphens) | `20261127-task-accept.md` |
| SQL/script copies | Copied in keeping the original file name in the repository | As needed |

- Month/day are zero-padded to two digits. topic is a short kebab-case name; the same feature, across days or months, **keeps the first directory and file names**, updating only the content and the "last checked" time inside the document, and does not create another set dated with the current day.
- `.src.md` is the source of truth: HTML is compiled from it; later updates edit the source and recompile, never hand-edit the HTML.

## Step 0 — Fact Gathering (no unverified numbers in the documents)

Gather according to the current stage: a design draft only checks the requirement decisions, the existing design, and the necessary code anchors; do not run builds/full test suites to produce documents or force diff statistics. Only implementation/delivery updates check the commits, code, and verification evidence below.

First confirm the repository and branch where the feature lives; an integration branch must not be mistaken for the feature branch. For each repository, record the path, branch, HEAD, comparison baseline and merge-base, uncommitted files, and check time. The baseline must be backed by branch history or a task record; if it cannot be determined, leave the cumulative numbers blank. Check on the spot:

```pwsh
git branch --show-current
git rev-parse HEAD
git merge-base <base-ref> HEAD
git log --oneline <base-ref>..HEAD
git diff --stat <base-ref>...HEAD
git status --short
```

- Replace `<base-ref>` with a verified reference. The three-dot diff uses the merge-base to isolate feature changes; uncommitted and untracked files are listed separately and not mixed into committed statistics. Read-only checks do not checkout/reset/pull or modify business code.
- Read the changed source code that affects this requirement, flow, or contract, and cite **file:line** (the position format of, e.g., `crates/hub/src/tunnel/relay.rs:98`; actual citations must be taken from the source code). Do not read unrelated code end to end for a small requirement.
- Test records must include the repository, commit/uncommitted state, date, command, and output evidence path; mark old output "passed historically, not rerun on the current version", and when the output cannot be found write "record claims pass, evidence not found". Do not deploy automatically or call write APIs for a document check.
- A design draft uses the confirmed design as its planning basis, is explicitly marked "planned/to be implemented", and only gives line numbers of existing code; do not fabricate file:line, measured successful JSON, or test results for unimplemented endpoints. Code/tests completed, pushed, deployed, and integration-tested are checked separately; deployment is recorded by environment/repository/build number or commit.

## Step 1 — Output Directory

Create it if it does not exist; if it exists → **update mode** (edit files in place, do not create a copy directory).

## Step 2 — Deliverables

**Markdown is the source of truth; HTML is the compiled product.** Each of the three HTML deliverables (overview / sequence / review) is compiled from the `.src.md` of the same name under the output directory's `_src/` (paths relative to this skill's directory):

```pwsh
python scripts/build_docs.py --src-dir <output-dir>/_src --out-dir <output-dir>
```

- Styles = `templates/_base.css` (the only style source; rules in `templates/DESIGN-SYSTEM.md`); scripts = `templates/_shared.js`. Both are inlined into every HTML by the builder byte-for-byte, and pages contain no additional CSS/JS. The complete specification of the builder, CSS, and class names is in `templates/HTML-CONTRACT.md`; change it first before changing any of them.
- All HTML is fixed light theme: no theme switch, does not follow the system appearance, and does not read or write theme preferences. The design, sequence, and frontend documents are generated by default; the rest as needed.
- Code blocks must be tagged with a language: JSON uses ```` ```json ````, curl uses ```` ```bash ````, plain text uses ```` ```text ````, and escaping is handled by the builder. Pages containing JSON/curl get `templates/_highlight.js` inlined automatically by the builder, with zero external links. Markdown deliverables (frontend, implementation record) use the same fences; the actual coloring is the reader's responsibility. See [`overview.example.html#code-examples`](templates/overview.example.html#code-examples) for a real highlighting example.
- HTML comment directives in the body (`<!-- kpi -->`, `<!-- track -->`, `<!-- decisions -->`, `<!-- scenarios -->`, `<!-- steps -->`, `<!-- cols: 3 -->`) are invisible in readers and become the corresponding components after compilation; sequence diagrams are written in the Mermaid `sequenceDiagram` subset and compiled into CSS grid diagrams. See the three examples for the actual effect: `overview.example.html`, `sequence.example.html`, `review.example.html` (sources in `templates/examples/`).

### As needed: implementation record `<YYYYMMDD>-<topic>.md`
The reader is the person taking over. The skeleton keeps Goal / Architecture / Global Constraints / File Structure / Task; Task includes Status, Depends on, Files, Interfaces, Acceptance, Evidence, Review, and Next Action; add cross-end contracts, verification mapping, and recovery/release constraints as needed. Paths and evidence are taken from the actual crates and packages; examples that have not been implemented are all marked pending/not_run.
Example: `templates/impl-record.example.md`.
Update mode: **the body maintains the current facts; the update log preserves history**. Correct outdated conclusions in the summary, contracts, numbers, verification, and to-dos, then append the date, before/after differences, and evidence at the end of the document. Do not just append new conclusions while leaving "not deployed/not committed" on the front page. Dated historical tests/decisions keep their original meaning; when superseded by later facts, mark the supersession explicitly and do not pass them off as this run's measurements.

### Default: frontend integration document `-frontend.md`
The reader is the frontend. Skeleton: integration scope (when to call / not call / throttle) → common conventions (authentication, error code determination) → one section per logical interface (TS types + parameter constraints + status values + field table; HTTP interfaces add paths and call examples as needed) → state management → display and deduplication → degradation behavior (important) → integration checklist (scenario|expected) → integration prerequisites. Example: `templates/frontend.example.md`.
In the implementation stage: paths/fields/default values come **verbatim** from the code and request/response objects, and JSON matches the actual serialization; in the design stage the contract is explicitly proposed, with open fields and integration prerequisites noted, and must not be disguised as measured. A tunnel or relay interface states honestly what the Hub sees of what travels (it reads the relayed page traffic in clear, by the owner's decision), and never shows a ticket, a token, a cookie or the private header in an example URL beyond the one-time join link, in a log line or in an answer.

### Default: design document `-overview.html`
overview is the reading entry point of the whole document set: the page hero gives the goal, scope, and current stage, and the top bar and sidebar are navigation for the documents in the same directory. Conclusions first, then the basis: the main flow is organized by stage, and each stage links to the corresponding sequence sub-diagram; scenarios link to the exception branches and acceptance items; interfaces give only a summary and the entry point to the frontend contract; status links to the review and evidence; detail pages provide links back to the specific stage/scenario. Stage numbers and message numbers inside diagrams are different granularities; do not claim they match one to one. Example: `templates/overview.example.html`. Section order (a simple requirement may merge sections, but the order does not change):

1. One-page conclusion: `<!-- kpi -->` key numbers + `<!-- cols: 3 -->` (what to do / what not to do / why this trade-off);
2. Requirements and gaps (requirement | current state | conclusion | notes) and rules;
3. Main flow: `<!-- steps -->` numbered steps (implemented steps carry file:line, planned steps are marked "planned") + one main sequence diagram, linked to the corresponding diagram in sequence;
4. For you to decide: `<!-- decisions -->`, with Q numbers matching the ❓ Qn in the chat and the first item = the recommendation; the reader selects one and copies the reply back into the conversation;
5. Degradation and boundaries: `<!-- scenarios -->`;
6. Interface summary and code (level-2 heading with anchor `{#code-examples}`);
7. Status and to-dos: `<!-- track -->` stage progress + a table of items to be confirmed.

Degradation/boundary scenarios must be directly usable for acceptance; a one-line behavior summary or an arrow path is not enough. Each scenario spells out: preconditions (environment, version/config, data and point in time) → operation steps (which end, when, doing what) → expected checks (page, interface error semantics, data/side effects). Distinguish a request that never arrived from a response lost after commit. Design drafts are marked "acceptance pending implementation, not yet executed" and must not be written as passed test cases. The sidebar, document set navigation, page chips, and footer date are generated by the builder from the front matter; do not hand-write them.

### Default: sequence diagram `-sequence.html` (dedicated hard rules, see the next section)
Diagram set structure: 00 legend and participants (`<!-- seq-legend -->` + a participant↔code mapping table) → 01 the full main chain (step numbers run through) → 02.. auxiliary chains → 0n degradation → 0n+1 boundaries (may be split into short diagrams) → scenario quick-reference table (scenario|behavior|corresponding diagram). A simple requirement may merge them, but the order does not change.
Each diagram is one ```` ```mermaid ```` fence, compiled into a CSS grid diagram with its own `role="img"` and a full-text `aria-label`; under each diagram is a step description table (step | description | interface/parameters), and diagram numbers and message numbers are numbered automatically by the builder. Example: `templates/examples/sequence.src.md` (compiled result `sequence.example.html`): the main chain, the scenario quick reference, and the notation for alt/else, opt, loop, break, par/and, critical/option, sync/async/return, self-calls, notes, and open arrows. The drawing examples do not represent business requirements, and no document is required to use every notation.

### As needed: completeness review `-review.html`
Produced at acceptance/reporting milestones: `<!-- kpi -->` conclusion numbers (change scope, number of requirements, passed/not executed) → scope conclusion → item-by-item evidence (evidence block: assertion + verdict + file:line + highlighted matching lines) → verification records → `<!-- track -->` progress → to-dos and items to be confirmed. Numbers are evidenced according to the scope actually claimed: code change statistics come from an available Git diff or a recorded file snapshot, test counts from real output, and the number of scenarios/components in a design from the corresponding specification and marked not executed. Checks with no Git, no implementation, or no run are marked not applicable/not run; do not fabricate commits or results to pad the numbers. Example: `templates/review.example.html`.

### As needed: SQL/script copies
Release SQL in the repository related to this feature is copied in under its original file name and checked for consistency with the requirement.

## Hard Rules Specific to Sequence Diagrams

Sequence diagrams are not hand-written SVG: the builder compiles the Mermaid subset into a CSS grid, and the arrows are pseudo-elements, so **"marker renamed, all arrowheads vanish" accidents structurally cannot happen**. The text discipline is unchanged, and most of it is now machine-checkable by the builder and the checker:

1. **Notation**: write only the `sequenceDiagram` subset of ```` ```mermaid ```` (participant / actor ... as, `->>`, `-->>`, `->`, `-->`, self-calls, Note over / left of / right of, alt / else, opt, loop, break, par / and, critical / option). Unsupported syntax, undeclared participants, and unclosed frames = build errors that produce no HTML. Participants get their color from `%% sys:` (`client` / `server` / `service` / `gateway` / `db` / `queue`).
2. **Mandatory check after generation**: run the Step 3 check script (SEQ_ACTORS / SEQ_VARS / SEQ_LABEL), then spot-check in a browser that arrows are visible, labels do not overlap lines, and nothing exceeds the diagram frame.
3. **Text discipline**:
   - Each message is **one short label on one line**: the builder adds the step number automatically, and the author writes only "verb + object", ≤ 28 characters (longer = warning, must be fixed); full paths, SQL, timeouts, and parameters go in the step description table / callout under the diagram; do not shrink the font or span adjacent participants;
   - Message row spacing ≥ 64 CSS px, and ≥ 92px for rows with self-calls, is guaranteed by the styles; authors should not clutter the diagram with consecutive notes or frames nested in frames; narrow screens keep the diagram's minimum width and scroll horizontally;
   - Participants ≤ 7 (more = build error); solid line = request, dashed line = return, `[New] ` prefix = blue (new / planned); the legend is generated automatically by `<!-- seq-legend -->`;
   - Message numbers correspond only to the description table under their own diagram; numbering inside branches does not mean all branches execute in sequence. overview stages link to the corresponding diagram or message range and do not correspond one to one with individual message numbers.

## Step 3 — Self-Check

- Deliverables in the same directory link to each other by relative file name.
- Compile first, then run the read-only check script (both use only the Python 3 standard library; paths relative to this skill's directory):

```pwsh
python scripts/build_docs.py --src-dir <output-dir>/_src --out-dir <output-dir>
python scripts/check_docs.py <output-dir>
```

  The builder produces no files when there is an error; the diagnostic format is `file:line: error|warning: message`; handle or explain each warning. The check script's exit code 1 means there is an error, and `--json` can save the audit result; it writes no files, does not prove business, deployment, or test correctness, and does not replace visual inspection in a browser.
- Cross-check the status/commits/counts/to-dos of the implementation record, overview, sequence, and review; when a contradiction is found, check the evidence first and do not just pick one to overwrite the others.
- Exit self-check: HTML has zero external dependencies (file:// double-click renders completely); title/footer match the current document stage, and the actually cited commits and test results match the Step 0 evidence; mark not applicable/not run when there is no commit or tests were not run. Check only the source citations the document actually claims: when there are 3 or more, spot-check at least 3; when fewer than 3, check all; a pure design draft with no source citations is marked not applicable, and teaching locations are explicitly marked illustrative and not used as implementation evidence. Sequence diagram rules (SEQ_*) pass; anchors match the table of contents; LF; code comments in English; the sources in `_src/` are present alongside the HTML; the CSS of the HTML generated this time is byte-identical to `_base.css`; fixed light theme. Spot-check in a browser at 1440 width, 390 width, and print preview, focusing on sequence diagram arrows and labels; report unfinished visual items explicitly and do not write "all passed".

## HTML Hard Rules (shared by all three types)

| Rule | Description |
|---|---|
| Single-file self-contained | The builder inlines CSS/JS, zero external links, opens offline |
| Source and product | HTML is generated only by `build_docs.py` from `.src.md`; do not hand-edit the product, and do not write HTML or inline styles in Markdown |
| Responsive + print | Breakpoints collapse the Contents sidebar; @media print hides interactive parts, expands collapsible blocks automatically, break-inside:avoid |
| a11y | Sequence diagram `role="img"` + full-text `aria-label`; top bar `aria-current`; native details / summary / radio buttons; focus-visible |
| Unified design system | Styles come only from `templates/_base.css`, inlined byte-for-byte by the builder; class names follow `templates/HTML-CONTRACT.md`. **Copying styles from previous documents is forbidden** (previous documents serve only as a reference for content structure) |
| Appearance | Fixed light theme (`color-scheme: light`): no theme switch, does not follow the system appearance, does not read or write theme preferences; `_shared.js` handles Contents highlighting, print, copy, and decisions memory, and `_highlight.js` handles offline code highlighting |
| Comment language | Code comments in English; body language follows the document |
| Line endings | LF; do not rewrite with a tool that converts the whole file to CRLF |

## Edge Cases

| Scenario | Handling |
|---|---|
| The user wants only one item | Do only the named item; leave the rest untouched |
| Updating an existing directory | Correct current facts in place + append an update record; recompile after editing the `_src/` sources; a content fix in a single diagram does not mean rewriting the whole set |
| Reviewing history only | List the actual files and missing items first; for records not found write "no record". Report factual contradictions, broken links, and insufficient evidence with a conclusion for each; do not backfill in bulk |
| No frontend surface (a Hub or gate change without a page) | Skip frontend.md; do the rest as usual |
| Small hotfix | Create the directory as usual; overview/sequence may be merged and simplified |
| Numbers in the document vs. measurements disagree | Fix the document based on the measurements and note the correction in the implementation record |

## Boundaries (with Other Skills)

- Design decisions, solution comparison, and approval → drc-design (this skill only presents)
- Knowledge backfill, project memory → out of this skill's scope

## Related Documents

- `templates/` — design system (`_base.css` + `_shared.js` + optional `_highlight.js`), specification `HTML-CONTRACT.md`, rules `DESIGN-SYSTEM.md`, the three examples (sources `examples/*.src.md` → products `*.example.html`), and Markdown deliverable examples
- `scripts/build_docs.py` — Markdown → single-file HTML builder (`--check` validates only without producing output; `--examples` recompiles the examples; unit tests `scripts/test_build_docs.py`)
- `scripts/check_docs.py` — read-only checks of style bytes, links/anchors, sequence diagram rules, fixed light theme, and code highlighting hookup (unit tests `scripts/test_check_docs.py`)
- `references/markdown-authoring.md` — Markdown authoring guide (skeletons, directives, sequence subset, common errors)
- `README.md` — installation and usage for humans
