# Markdown Authoring Guide (v2)

> Follow this when generating documents. The normative rules live in `[templates/HTML-CONTRACT.md](../templates/HTML-CONTRACT.md)`; this guide only covers "how to write, how to compile, how to fix errors".
> Complete examples: the three `.src.md` files (overview / sequence / review) under `[templates/examples/](../templates/examples/)`.

## 1. Production flow

1. Create `_src/` in the output directory and write sources per deliverable: `X-overview.src.md`, `X-sequence.src.md` (and `X-review.src.md` when needed).
   `X` = `<YYYY-MM-DD>-<topic>`, the same name as the final HTML.
2. `-frontend.md` and the implementation record are Markdown deliverables; write them directly in the output directory, uncompiled.
3. Compile (paths relative to this skill directory):

   ```pwsh
   python scripts/build_docs.py --src-dir <output directory>/_src --out-dir <output directory>
   ```

4. Check: `python scripts/check_docs.py <output directory>`; a Markdown note that references these documents may follow, and its `file:///` links are checked.
5. Updating an existing document: edit the source in `_src/` and recompile; **never hand-edit the generated HTML**.

Build rule: with any error **not a single file is written** (fix errors first); warnings do not block output, but each must be handled or explained.
Diagnostic format `{file}:{line}: {error|warning}: {message}`; add `--check` to validate without writing files. Standard library only, Python 3.8+.

## 2. The head of every source file

```yaml
---
title: Sign the Hub's welcome so a gate checks the Hub's key, not only its address
lead: Teaching sketch for the Hub, the Rust gate, the gate library and the plugin; the step the wire contract names as not built.
docset: overview
phase: Teaching example · Planned, not executed
chips: Rust, TypeScript, page-tunnel-v0
updated: 2026-12-04
docs:
  - overview: [2026-12-04-hub-signed-welcome-overview.html, Overview]
  - sequence: [2026-12-04-hub-signed-welcome-sequence.html, Sequence]
  - frontend: [2026-12-04-hub-signed-welcome-frontend.md, Frontend integration]
  - review: [2026-12-04-hub-signed-welcome-review.html, Review]
---
```

- Write `title` as a one-sentence conclusion (it goes into `<title>` and the big heading of the yellow hero area); do not repeat the same level-1 heading in the body (it would be dropped anyway).
- `docset`: `overview` / `sequence` / `review` / `design` / `page`.
- `chips` is comma-separated; the prefix `ok:` / `warn:` / `bad:` decides the colour; no prefix is neutral.
- `docs` may be omitted (the four default deliverables in the same directory are inferred from the file name). Listed files that do not exist still get links plus a warning - remove from `docs` whatever does not exist.
- Front matter supports only `key: value` and the `docs` list shown above; do not nest.

## 3. Writing the body

It is ordinary Markdown (displays correctly in GitLab / IDE / VS Code previews). The compiler recognises these:

| Write | Get |
|---|---|
| `## Heading` | A section: yellow section number + serif heading, enters the left contents automatically, anchors `#s1`, `#s2`... |
| `## Heading {#custom}`, `### Heading {#custom}` | Your own anchor (for other documents to link to) |
| A stand-alone line `<a id="x"></a>` | Stable anchor; put it on the line before the table / figure / list to link to |
| `###`, `####` | Sub-headings, anchor `#s2-1` |
| Paragraphs, `-` lists, `1.` lists, task lists `- [ ]` | As is |
| Pipe tables | Hairline tables, first column bold; wide tables scroll horizontally in their own container |
| A quote block starting with `> [!NOTE] Title` | Callout: NOTE Note / TIP Tip / IMPORTANT Important / WARNING Warning / CAUTION Blocking risk |
| `**bold**` `*italic*` ``code@@`` `[text](link)` `~~strike~~` `==highlight==` | Inline formatting |
| `---` | Horizontal rule |

- **No HTML**: tags in the body are shown verbatim (only a stand-alone `<a id="x"></a>` line is excepted). No images.
- Links may use relative file names, `#anchor`, `http(s)://`, `file:///`.
- `{#id}` and `<a id>` must not share a name, and must not take the skeleton's own `top` (page head) and `main` (body). Before linking to another deliverable, confirm the anchor exists there (the checker reports ANCHOR_MISSING).

## 4. Directives: HTML comments, invisible to readers, compiled into components

A directive stands on its own line and acts on **the one block right after it** (only blank lines may sit between). An unrecognised directive, or a block of the wrong type after it, is an error.

### 4.1 Key numbers `kpi` (two-column table: Value | Meaning)

```markdown
<!-- kpi -->
| Value | Meaning |
|---|---|
| 6 | Ends that change together: contract and vectors · Hub · Rust gate · gate library · plugin · web app |
| Rust + TS | Language boundary between the Rust Hub and gates, and the TypeScript plugin and web app |
```

### 4.2 Stage progress `track` (four-column table: ID | Stage | Status | Progress)

```markdown
<!-- track -->
| ID | Stage | Status | Progress |
|---|---|---|---|
| 1 | Contract and vectors | Not implemented | 0% |
| 2 | The Hub signs its welcome | In progress | 40% |
| 3 | Both gates verify | Blocked by 2 | 0% |
```

The status text decides the colour (containing done / complete / finished / implemented -> green, unless negated as in "Not implemented"; containing current / running / in progress / blocked / paused -> the current row; anything else grey). Progress is written as `42%` or `29 / 51`.

### 4.3 Waiting for your decision `decisions` (six-column table)

```markdown
<!-- decisions -->
| Q | Question | Rationale | Options | Recommended | Status |
|---|---|---|---|---|---|
| Q3 | Demo question: how the add-machine link names the Hub key | Only used when a real task needs a new decision; the example is not one | (a) By key id, looked up at the Hub;(b) By the public key itself | b | Pending |
| Q4 | Whether a refused security check may fall back silently | A record of a settled security boundary; not asked again | (a) Fall back silently;(b) Refuse, with the code | b | Decided b |
```

- Q numbers match the chat's ❓ Qn. The letter in the Recommended column (empty = the first option) marks the recommended option: pale yellow surface + "Recommended".
  After picking, the reader presses "Copy my picks" and pastes the reply back into the chat.
- Options are written `(a) ...;(b) ...`; the separator may be `;` or `<br>`. Status is `Pending` or `Decided a`; decided questions are read-only as a whole.

### 4.4 Acceptance scenarios `scenarios` (five-column table)

```markdown
<!-- scenarios -->
| Scenario | Preconditions | Steps | Expected checks | Status |
|---|---|---|---|---|
| C1 First join {#review-case-c1} | A signed-in account, a link naming the Hub key | Join once and watch the tunnel come up | The welcome verifies; the pin keeps the key | Not executed |
| C2 Another Hub answers | A pinned machine, another Hub on the same address | Start the gate | `hub-changed`; no `machine` frame leaves the gate | Not executed |
```

The Scenario column is written `Code Name {#anchor}` (the anchor may be omitted; default `scn-1`...). Compiled into collapsible blocks, the first open by default. The Status column holds "Not executed / Passed / Blocked".

### 4.5 Numbered steps `steps` (ordered list)

```markdown
<!-- steps -->
1. **Welcome check**: the gate verifies the Hub's signature before it sends `machine` [Planned]
2. **Relay check**: the Hub strips the `/m/<machine-id>` prefix and drops DSH's `set-cookie` `crates/hub/src/tunnel/relay.rs:98` [Implemented]
3. **Recovery check**: stays open until the encoding of the key is settled [Blocked]
```

Each item: `**Title**` + `: description` + `` `file:line` `` (becomes a location tag) + `[Planned]` / `[Implemented]` / `[Blocked]`.

### 4.6 Columns `cols` (region directive, used in pairs)

```markdown
<!-- cols: 3 -->
#### What to do
- ...

#### What not to do
- ...

#### Why this trade-off
Post first, then notify...
<!-- /cols -->
```

Every `####` (through `######`) heading opens a cell; 2 or 3 columns, collapsing to one on narrow screens.

### 4.7 Others

| Directive | Effect |
|---|---|
| `<!-- seq-legend -->` | Outputs the sequence legend (place it before the first figure; once per document set) |
| `<!-- anchor: id -->` | Equivalent to `<a id="id"></a>` |
| `<!-- pagebreak -->` | Page break here when printing |

## 5. Code and evidence

- Code blocks must carry a language: ````rust````, ````typescript````, ````json````, ````bash````, ````sql````... No language = warning.
- JSON and curl are highlighted offline (green keys, values coloured by type). The source is kept verbatim.
- **Evidence blocks**: fences with attributes, compiled into "claim + verdict + `file:line` + numbered source", with hit lines highlighted:

``````markdown
````rust loc="Illustrative: crates/drc-client-core/src/" verdict="planned" title="Teaching sketch: verify the Hub's welcome over the connection id" hl="2" from="1" open
pub fn verify_welcome(welcome: &WelcomeAuth, connection_id: &str, key: &PublicKey) -> Result<(), Refused> {
    key.verify(connection_id.as_bytes(), &welcome.signature).map_err(|_| Refused::AnotherKey)
}
````
``````

  - `verdict`: `holds` Holds / `partly` Partly holds / `broken` Broken / `unchecked` Unchecked / `planned` Planned
  - `from` = real line number of the first code line; `hl` = real line numbers to highlight (`12-14,20`); `open` = expanded by default
  - Copy the code verbatim, never edit or invent it; do not pair unchecked code with "Holds"

## 6. Sequence diagrams: the Mermaid subset

One fence per diagram, compiled into a CSS-drawn sequence diagram (no SVG, no markers). Figure numbers `fig-1`, `fig-2`... are automatic.

```markdown
``mermaid
sequenceDiagram
%% title: Full main path
%% sys: U=client, T=server, DB=db, W=service
participant G as Rust gate or TS gate library
participant H as Rust Hub
participant S as Account store
participant P as TS plugin

G->>H: Send the join ticket
H->>H: Check ticket and allowlist
alt Admitted
  H->>S: Register the machine
  S-->>H: Stored
  H-->>G: tunnel-ready
  H->>P: Relay the page request
else Refused
  H-->>G: Close with code 1008
end
Note over H,P: The Hub forwards DSH's official page and nothing more
``
```

| Line | Meaning |
|---|---|
| `participant A as Display name` | Declares a participant (`as` may be omitted); **declare before use** |
| `%% sys: U=client, T=server` | Colour (optional): `client` caller / frontend, `server` this service, `service` other services or external dependencies, `gateway` gateway, `db` storage, `queue` message queue |
| `%% title: Figure title` | Figure title; without it the caption is only "Figure n" |
| `A->>B: Text` | Request (solid line, filled arrow) |
| `A-->>B: Text` | Return (dashed) |
| `A->B:` / `A-->B:` | Open arrow (async / signal) |
| `A->>A:` | Self-call |
| `Note over A,B:` / `Note left of A:` / `Note right of A:` | Note |
| `alt` / `else` / `opt` / `loop` / `break` / `par` / `and` / `critical` / `option` ... `end` | Frames, nestable |

- Each message is written as "verb + object" only, <= 28 characters; the step number is added automatically; the `[New] ` prefix = blue (new / planned).
- Full paths, SQL, timeouts, and parameters go in the **step explanation table below the figure** (Step | Description | Interface / parameters); step numbers match the figure.
- Participants <= 7. `activate` / `autonumber` may be written but are ignored; other unsupported syntax is an error.
- `Note left of` the first participant and `Note right of` the last participant are treated as `over`, to keep the note inside the frame.

## 7. Hand-drawn figures (state machines / architecture sketches)

```markdown
``svg caption="Figure 3 · Task state machine"
<svg viewBox="0 0 940 322" role="img" aria-label="...">
  ...
</svg>
``
```

The builder removes scripts, event attributes, and external links, and prefixes internal ids so several figures cannot collide.
Apart from this fence and a stand-alone `<a id>` line, HTML anywhere else is escaped and shown.

## 8. Skeleton of each document type

### overview (Requirements overview)

Hero page head (from front matter) -> 01 One-page conclusion (`kpi` + `cols: 3`: what to do / what not to do / why this trade-off) -> 02 Requirements and gaps (Requirement | Current state | Conclusion | Notes) ->
03 Main flow (`steps` + one main sequence diagram, linked to the matching figure in sequence) -> 04 Waiting for your decision (`decisions`) -> 05 Degradation and boundaries (`scenarios`) ->
06 Interface summary and code (level-2 heading with anchor `{#code-examples}`) -> 07 Status and todos (`track` + a to-confirm table). Small requirements may be merged; the order does not change.

### sequence (sequence diagram set)

00 Legend and participants (`seq-legend` + a participant <-> code mapping table) -> 01 Full main path -> 02.. auxiliary paths -> 0n degradation -> 0n+1 boundaries ->
scenario quick-reference table (Scenario | Behaviour | Figure).

### review (Completeness review)

`kpi` conclusion numbers -> scope conclusion -> evidence item by item (evidence blocks) -> verification log -> `track` -> todos and open items.

### design (design overview for drc-design)

The spec Markdown of drc-design compiles directly once front matter (`docset: design`) is added:
`python scripts/build_docs.py --input <spec.md> --output <spec.html>`.

## 9. Cross-links

- HTML to HTML, HTML to Markdown: relative file names, e.g. `2026-11-26-x-sequence.html#fig-2`.
- Markdown deliverables link to HTML sections: `#s3` (automatic) or `{#custom}`.
- Notes outside the repository link to these files with absolute `file:///` links (URL-encode any Chinese characters in paths).
- After writing links, run the checker: LINK_MISSING / ANCHOR_MISSING are both errors.

## 10. Common errors

Wording follows the builder's actual output; the list below is by category.

| Diagnostic | Cause | Fix |
|---|---|---|
| Unrecognised directive | The comment starts with a lowercase English word that is not a directive | Use a directive name from section 4, or avoid comments of that shape |
| Wrong block type after a directive | Something else sits between the directive and its block | Directive on its own line, immediately followed by its block |
| Duplicate anchor | `{#id}` or `<a id>` names collide, or take the skeleton's `top` / `main` | Rename one |
| Undeclared participant | A message uses a name that was never declared with `participant` | Declare it first; check case and spaces |
| Frame not closed / branch outside a frame | `alt`, `loop`, etc. lack `end`, or `else` sits outside a frame | Add `end`, move the branch inside the frame |
| More than 7 participants | The diagram is too wide | Split the diagram, or merge peripheral systems into "External" |
| Unsupported sequence syntax | A keyword outside the subset was used | Use a form from the table in section 6 |
| Label longer than 28 characters (warning) | The message text is too long | Shorten to "verb + object"; put details in the explanation table |
| Fence has no language; rendered as text (warning) | The code block has no language | Add one; write `text` for plain text |
| Document set file does not exist (warning) | `docs` lists a file that does not exist | Remove it from `docs` or add the file |
| Images are not supported (single file); rendered as text (warning) | `![alt](path)` was written | A single file cannot hold images; use text or a table |
| SVG fence lacks caption (warning) | The `svg` fence has no caption | Add a caption; at least give the `<svg>` an `aria-label` |
| An SVG fence may hold only one `<svg>...</svg>` element | Several figures in one fence | One fence per figure |
| SVG has an unclosed `<script>` / `<foreignObject>` | The SVG has an unclosed script or foreign content; residue remains after sanitising | Remove it. Closed `<script>` / `<style>` / `<foreignObject>`, `on*` event attributes, and links not starting with `#` are removed silently at compile time |
| Duplicate id inside the SVG | ids inside several figures collide | Prefix each figure's ids |
