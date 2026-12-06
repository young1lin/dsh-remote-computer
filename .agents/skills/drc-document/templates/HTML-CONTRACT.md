# drc-document HTML Structure Contract (v2)

> Three parties share this file: the builder `scripts/build_docs.py` **produces** HTML by it, `templates/_base.css` **colours** by it,
> and `scripts/check_docs.py` **verifies** by it. Changing one requires updating the other two.
> Prose is English; Python/CSS/JS comments are always English; every file is LF, UTF-8 without BOM.

## 0. Model

- **Markdown is the source of truth**. Agents only write `<name>.src.md` (drc-design uses the spec Markdown directly) and never hand-write HTML.
- **HTML is a compiled artifact**. Single file, opens offline (double-clicking via `file://` renders completely); `<style>`, `<script>` and external links never appear in the body.
- Assets are inlined as **raw bytes**, each exactly once (comparison strips the trailing newline on both sides):

| Asset | Where | When |
|---|---|---|
| `templates/_base.css` | `<style>\n{css}\n</style>` inside `<head>` | always |
| `templates/_shared.js` | `<script>\n{js}\n</script>` before `</body>` | always |
| `templates/_highlight.js` | one more `<script>\n{js}\n</script>` right after it | only when the page contains `language-json` or `language-bash` code blocks |

- Fixed light: `<meta name="color-scheme" content="light">`; no theme button is emitted, no theme preference is read or written.

## 1. Source files

### 1.1 Front matter (file head, enclosed in `---`; only `key: value` is supported)

| Key | Required | Meaning |
|---|---|---|
| `title` | Yes (otherwise the first `#` of the body) | Page title; also goes into `<title>` and the hero `h1` |
| `lead` | No | The one sentence in the hero: which question this page answers |
| `eyebrow` | No | Small hero label; defaults to the docset label |
| `docset` | Yes | `overview` Requirements overview / `sequence` Sequence diagram / `review` Completeness review / `design` Design overview / `page` Document |
| `phase` | No | First chip, e.g. `In design · Awaiting approval` |
| `chips` | No | Comma-separated; may carry a kind prefix `ok:` / `warn:` / `bad:`; no prefix = neutral |
| `docs` | No | Document set entry list (see 1.2); when omitted it is inferred per 1.3 |
| `updated` | No | "Last checked" time; defaults to the build moment `YYYY-MM-DD HH:mm` |

In the body after the front matter, a level-1 heading (`# ...`) equal to `title` is dropped; other level-1 headings render as usual.

### 1.2 Document set (`docs`) and the top bar

```yaml
docs:
  - overview: [X-overview.html, Overview]
  - sequence: [X-sequence.html, Sequence]
  - frontend: [X-frontend.md, Frontend integration]
  - review: [X-review.html, Review]
```

- Fixed key order: `overview, sequence, frontend, review`, then anything else in writing order; the value is `[file name, label]`.
- Files missing from the output directory **still get their link**, but the builder prints `warning: document set file does not exist: ...`.

### 1.3 Automatic inference (`docs` omitted)

Strip the `-overview.html` / `-sequence.html` / `-review.html` / `-design.html` suffix from the output file name to get the prefix `X`;
the document set = `X-overview.html` Overview, `X-sequence.html` Sequence, `X-frontend.md` Frontend integration, `X-review.html` Review.
When the prefix is empty (the file name is just `overview.html`) or none of the four exists, no document set goes into the top bar.

## 2. Page skeleton (exact structure)

```html
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="light">
<meta name="generator" content="drc-document v2">
<title>{title}</title>
<style>
..._base.css...
</style>
</head>
<body class="ds-overview">
<a class="skip" href="#main">Skip to main content</a>
<header class="docbar">
  <a class="brand" href="{link to the first document set entry, or #top without a document set}">{document set title: by default the part of title before " · "}</a>
  <nav class="tabs" aria-label="Document set">
    <a href="X-overview.html" aria-current="page">Overview</a>
    <a href="X-sequence.html">Sequence</a>
    <a href="X-frontend.md" class="md">Frontend integration<i>md</i></a>
    <a href="X-review.html">Review</a>
  </nav>
  <button class="print no-print" type="button" data-print>Print / PDF</button>
</header>
<header class="hero" id="top">
  <div class="in">
    <p class="eyebrow">{eyebrow}</p>
    <h1>{title}</h1>
    <p class="lead">{lead}</p>
    <div class="chips">
      <span class="chip warn">In design · Awaiting approval</span>
      <span class="chip">2026-11-26</span>
    </div>
  </div>
</header>
<div class="shell">
  <aside class="toc">
    <p class="t">Contents</p>
    <a href="#s1"><span class="n">1</span>One-page conclusion</a>
    <p class="t">Document set</p>
    <a href="X-sequence.html">Sequence</a>
  </aside>
  <main id="main">
    ...
  </main>
</div>
<footer class="foot">
  <span>{title}</span><span>Last checked {updated}</span><span>Source file {source file name}</span>
</footer>
<script>
..._shared.js...
</script>
</body>
</html>
```

- The `body` class is fixed as `ds-{docset}`.
- `lead` / `chips` / the "Document set" group in the contents / the top bar are omitted as a whole when empty.
- `aria-current="page"` is set only on the entry whose file name equals this page.
- The contents list only level-2 headings; the sidebar "Document set" group lists the entries other than this page.

## 3. Headings and anchors

| Source | Output |
|---|---|
| `## Heading` | Opens a new `<section class="sec" id="s{N}">` whose first line is `<div class="sechead"><span class="no">{NN}</span><h2>Heading</h2></div>`; N starts at 1, zero-padded to two digits |
| `### Heading` | `<h3 id="s{N}-{M}">Heading</h3>`; M starts at 1 within the owning section |
| `#### ` and deeper | `<h4>`..., no id |
| `## Heading {#custom}` | Uses `custom` as the id (levels 2 and 3) |
| A stand-alone `<a id="x"></a>` line | Output verbatim (stable anchor for cross-document links) |
| Content before the first `## ` | Wrapped in `<div class="intro">` |

ids from `{#id}` and `<a id>` must not repeat; a repeat = build error.

## 4. Markdown subset (any other HTML in the body is escaped and shown)

- Paragraphs; two trailing spaces or a backslash = `<br>`.
- Lists: `-` / `*` / `1.`, nesting by indentation; `- [ ]` / `- [x]` → `<li class="task"><input type="checkbox" disabled checked> ...</li>`.
- Tables: GFM pipe tables, output as `<div class="scroll"><table>...</table></div>`; `<br>` line breaks and inline formatting are allowed inside cells.
- Quotes: `> ...` → `<blockquote>`.
- Callouts: a quote whose first line is `> [!NOTE]` / `TIP` / `IMPORTANT` / `WARNING` / `CAUTION` (a same-line title is allowed) →
  `<aside class="callout note|tip|important|warning|caution"><p class="ct">Note|Tip|Important|Warning|Blocking risk[ · Title]</p>...</aside>`.
- Horizontal rule `---` → `<hr>`.
- Inline: `**bold**`, `*italic*`, ``code@@``, `[text](link)`, `~~strike~~`, `==highlight==` → `<mark>`.
- Images are not supported (single file): `![alt](path)` is output as `<code>alt (path)</code>` and prints a warning.
- Links are kept as written (relative paths, `#anchor`, `http(s)://`, `file:///` all work); external links get `rel="noopener"`, `target` is not forced.

## 5. Directives (HTML comments, invisible to readers)

A directive stands on its own line and acts on **the one block right after it**; `cols` is a paired region directive.

| Directive | Block it acts on | Output |
|---|---|---|
| `<!-- kpi -->` | Two-column table: Value \| Meaning | `<div class="kpis"><div class="kpi"><b>Value</b><span>Meaning</span></div>...</div>` |
| `<!-- track -->` | Four-column table: ID \| Stage \| Status \| Progress | See 5.1 |
| `<!-- decisions -->` | Six-column table: Q \| Question \| Rationale \| Options \| Recommended \| Status | See 5.2 |
| `<!-- scenarios -->` | Five-column table: Scenario \| Preconditions \| Steps \| Expected checks \| Status | See 5.3 |
| `<!-- steps -->` | Ordered list | See 5.4 |
| `<!-- cols: 2 -->` ... `<!-- /cols -->` | Region | `<div class="cols cols2">...</div>`, see 5.5 |
| `<!-- seq-legend -->` | None | Sequence legend `<div class="legend">...</div>`, see 6.4 |
| `<!-- pagebreak -->` | None | `<div class="pagebreak"></div>` (print page break only) |
| `<!-- anchor: id -->` | None | `<a id="id"></a>` (equivalent for authors who do not write HTML) |

- A block of the wrong type after a directive = build error (prints file, line, expected and actual).
- An unrecognised directive (a comment starting with a lowercase English word that is not in the table) = build error, so a misspelt directive is not silently dropped; other plain comments are dropped silently.

### 5.1 Stage progress `track`

```html
<ol class="track">
  <li class="done"><b class="id">1</b><span class="name">Contract and vectors</span><span class="bar"><i style="width:100%"></i></span><span class="count">Complete</span></li>
  <li class="current"><b class="id">2</b><span class="name">The Hub signs its welcome</span><span class="bar"><i style="width:56.9%"></i></span><span class="count">29 / 51</span></li>
  <li class="later"><b class="id">3</b><span class="name">Both gates verify</span><span class="bar"><i style="width:0%"></i></span><span class="count">Do last</span></li>
</ol>
```

- Status text containing `done` / `complete` / `finished` / `implemented` → `done`, unless negated (`not`, `never`, `pending`, `to be`, `incomplete`, `unimplemented`); containing `current` / `running` / `in progress` / `blocked` / `paused` → `current`; anything else → `later`.
- Progress column: `42%`, `29 / 51`, `3/5` → a percentage is computed (one decimal, none for whole numbers); unparseable → 0%.

### 5.2 Decision block `decisions`

Options column: `(a) Option one;(b) Option two` (separated by `;`, or `<br>`). The Recommended column holds a letter (empty = no recommendation). Status column: `Pending` (default) or `Decided a`.

```html
<div class="decisions" data-decisions>
  <div class="decision" id="q3">
    <div class="d-head"><span class="qno">Q3</span><b>Whether to end the session automatically after a timeout</b><span class="pill warn">Pending</span></div>
    <p class="d-why">Rationale: why you need to decide</p>
    <div class="d-opts">
      <label class="opt is-rec"><input type="radio" name="q3" value="a"><span class="k">a</span><span class="tx">Hand back to a human</span><i class="rec">Recommended</i></label>
      <label class="opt"><input type="radio" name="q3" value="b"><span class="k">b</span><span class="tx">End directly</span></label>
    </div>
  </div>
  <div class="decision is-decided" id="q4">
    <div class="d-head"><span class="qno">Q4</span><b>...</b><span class="pill ok">Decided a</span></div>
    <p class="d-why">...</p>
    <div class="d-opts">
      <label class="opt is-pick"><input type="radio" name="q4" value="a" disabled checked><span class="k">a</span><span class="tx">...</span></label>
      <label class="opt"><input type="radio" name="q4" value="b" disabled><span class="k">b</span><span class="tx">...</span></label>
    </div>
  </div>
  <div class="d-foot no-print">
    <button class="btn" type="button" data-copy-decisions>Copy my picks</button>
    <button class="btn ghost" type="button" data-reset-decisions>Restore recommendations</button>
    <span class="d-hint" aria-live="polite">Pick, then copy and paste the reply back into the chat; no pick = as recommended.</span>
  </div>
</div>
```

- The id comes from the Q column: `Q3` → `q3` (lowercase); a repeat on the same page = error.
- `d-foot` is output only while a pending item exists; once everything is decided the block is read-only.
- Decided items: the letter in the status replaces the Recommended column, the chosen option gets `is-pick` and `checked`, and every radio button is `disabled`.

### 5.3 Acceptance scenarios `scenarios`

The Scenario column may carry an anchor: `C1 Normal acceptance {#review-case-c1}` (default id is `scn-{number}`). The first scenario is `open` by default.

```html
<div class="scns">
  <details class="scn" open>
    <summary><b>C1</b><span>Normal acceptance</span><span class="pill warn">Not executed</span></summary>
    <dl class="scn-body">
      <dt>Preconditions</dt><dd>...</dd>
      <dt>Steps</dt><dd>...</dd>
      <dt>Expected checks</dt><dd>...</dd>
    </dl>
  </details>
</div>
```

- The token before the first space of the Scenario column goes into `<b>`, the rest into `<span>`.
- Status text → pill kind: containing `not executed` / `not run` / `not verified` / `unverified` / `pending` / `to be` → `pill warn` (negated forms are matched first); containing `failed` / `not passed` / `blocked` → `pill bad`; containing `passed` / `executed` / `verified` → `pill ok`; empty → `pill mut` showing "Not executed".

### 5.4 Numbered steps `steps`

List item form: `**Title**: description ```crates/hub/src/relay.rs:42``` [Implemented]`` (location format only; real locations must be checked against the source). Bold is the title; the text after `:` or ` — ` is the description;
tokens shaped like `path.ext:line` inside inline code become `<code class="loc">`; the bracket tags `[Planned]` → `is-plan` + `<span class="pill warn">Planned</span>`, `[Implemented]` → `is-done` + `<span class="pill ok">Implemented</span>`, `[Blocked]` → `is-blocked` + `<span class="pill bad">Blocked</span>`.

```html
<ol class="steps">
  <li class="step is-plan"><span class="no">1</span><div class="sb"><b>Title</b><p>Description</p><code class="loc">crates/hub/src/relay.rs:42</code><span class="pill warn">Planned</span></div></li>
</ol>
```

### 5.5 Columns `cols`

Inside the region: every level 4-6 heading opens a new cell that lasts until the next heading of the same or higher level; content before the first heading becomes one cell each.
A cell that starts with a heading gets `card`.

```html
<div class="cols cols3">
  <div class="cell card"><h4>What to do</h4><ul>...</ul></div>
  <div class="cell card"><h4>What not to do</h4>...</div>
  <div class="cell"><p>...</p></div>
</div>
```

## 6. Code, evidence, figures

### 6.1 Ordinary code blocks

```html
<div class="code" data-lang="json"><pre><code class="language-json">...escaped source...
</code></pre><button class="copy no-print" type="button" data-copy>Copy</button></div>
```

- The source is kept verbatim (long numbers, placeholders, indentation); only `&` `<` `>` are escaped.
- A fence without a language → `language-text` plus a warning. Only `json` / `bash` triggers inlining `_highlight.js`.

### 6.2 Evidence block (fence with attributes)

````text
``rust loc="crates/hub/src/tunnel/relay.rs:98" verdict="holds" title="The official page relayed unchanged (format sketch)" hl="100-102,108" from="98" open
...source code...
``
````

```html
<details class="ev" open>
  <summary><i class="dot holds"></i><span class="t">The official page relayed unchanged (format sketch)</span><span class="v holds">Holds</span><code class="loc">crates/hub/src/tunnel/relay.rs:98</code></summary>
  <pre class="src"><code><span class="ln"><i>98</i>First line
</span><span class="ln hit"><i>99</i>...
</span>...</code></pre>
</details>
```

- `verdict`: `holds` Holds / `partly` Partly holds / `broken` Broken / `unchecked` Unchecked (default) / `planned` Planned.
- `from`: real line number of the first code line (default 1); `hl` uses real line numbers; `open` is a valueless switch attribute.
- One `<span class="ln">` per line, each line ends with `\n`; evidence blocks do not trigger the highlight script.

### 6.3 SVG fence (hand-drawn state machines / architecture sketches)

````text
``svg caption="Figure 1 · Task state machine"
<svg viewBox="0 0 940 322" role="img" aria-label="...">...</svg>
``
````

Output `<figure class="figure"><div class="scroll">{svg}</div><figcaption>{caption}</figcaption></figure>`.
Sanitising rules: `<script>`, `<foreignObject>`, `<style>`, every `on*` attribute and every `href` / `xlink:href` not starting with `#` are removed;
every `id="x"` inside the SVG is rewritten to `id="fig{N}-x"` together with every `url(#x)` and `href="#x"` / `xlink:href="#x"` in that SVG;
a missing `role="img"` or `aria-label` is added (aria-label taken from the caption); a missing caption prints a warning.

### 6.4 Sequence diagrams (```mermaid``` or ```seq```, a Mermaid sequenceDiagram subset)

Supported lines (keywords are case-insensitive, leading and trailing whitespace is free; indentation is for human eyes only):

| Syntax | Meaning |
|---|---|
| `sequenceDiagram` | Optional first line |
| `participant A as Display name` / `actor A as Display name` | Participants, placed in order of appearance; `as` may be omitted |
| `%% sys: U=client, T=server` | Participant colour (optional): `client` caller / frontend, `server` this service, `service` other services or external dependencies, `gateway` gateway, `db` storage, `queue` message queue |
| `%% title: Full main path` | Figure title |
| `A->>B: Text` | Request: solid line, filled arrow |
| `A-->>B: Text` | Return: dashed line, filled arrow |
| `A->B: Text` / `A-->B: Text` | Open arrow (solid / dashed) |
| `A->>A: Text` | Self-call |
| `Note over A,B: Text` / `Note left of A: Text` / `Note right of A: Text` | Note |
| `alt Condition` ... `else Condition` ... `end` | Conditional frame |
| `opt Condition` ... `end`, `loop Condition` ... `end`, `break Condition` ... `end` | Single frames |
| `par Condition` ... `and Condition` ... `end`, `critical Condition` ... `option Condition` ... `end` | Parallel / critical frames |
| `%% anything else` | Comment, ignored |

- Message text starting with `[New] ` → the message gets the `new` class (new / planned) and the prefix is removed from the label.
- Messages are numbered automatically 1, 2, 3... (continuous across the whole diagram, across frames); the step number goes into the label.
- Undeclared participants, unclosed frames, `else`/`and`/`option` outside a frame, more than 7 participants = build error.
- Labels over 28 characters = warning (full paths and parameters belong in the explanation table below the figure).
- `activate` / `deactivate` / `autonumber` are accepted and ignored; other unsupported syntax = build error.

```html
<figure class="figure seq" id="fig-2">
<figcaption><b>Figure 2</b> Full main path</figcaption>
<div class="scroll">
<div class="seq-body" style="--n:4" role="img" aria-label="Sequence diagram: participants Rust gate, Rust Hub, Account store;1 Rust gate to Rust Hub Verify the welcome;...">
  <div class="actors">
    <div class="actor client"><b>Rust gate</b></div>
    <div class="actor server"><b>Rust Hub</b></div>
    <div class="actor db"><b>Account store</b></div>
    <div class="actor"><b>TS gate library</b></div>
  </div>
  <div class="stage">
    <i class="life" style="--i:0"></i><i class="life" style="--i:1"></i><i class="life" style="--i:2"></i><i class="life" style="--i:3"></i>
    <div class="xrow"><div class="msg" style="--x0:0;--w:1"><span class="lbl"><b class="no">1</b>Verify the welcome</span></div></div>
    <div class="xrow"><div class="msg ret" style="--x0:0;--w:1"><span class="lbl"><b class="no">3</b>tunnel-ready</span></div></div>
    <div class="xrow tall"><div class="msg self" style="--x0:1"><span class="lbl"><b class="no">4</b>Check the pin</span></div></div>
    <div class="xrow"><div class="xnote" style="--x0:1;--w:2"><span>Nothing leaves a refused gate</span></div></div>
    <div class="xframe">
      <div class="xtab"><b>alt</b>Valid parameters</div>
      <div class="xrow">...</div>
      <div class="xdiv"><b>else</b>Invalid parameters</div>
      <div class="xrow">...</div>
    </div>
  </div>
</div>
</div>
</figure>
```

- `--n` = number of participants; `.life --i` = participant index (from 0).
- Messages: `--x0` = the smaller of the two endpoint indices, `--w` = index difference (>=1); `rtl` when the target is on the left (right to left); `ret` for dashed lines; `open` for open arrows.
- Self-call: `--x0` only (index of the participant).
- Notes: `over A,B` uses the two endpoint indices as `--x0` and `--x0 + --w - 1`; `left of A` / `right of A` cover that participant only and add the `side` class plus `l` / `r`.
- Figure numbers `fig-{n}` follow page order; without `%% title` the `<figcaption>` holds only `<b>Figure n</b>`.
- Overflow guard: `edge-l` when a message's `--x0` is 0; `edge-r` when `--x0 + --w` equals "number of participants - 1" (both may apply); an `.xrow` containing a self-call gets `tall`.
- `Note left of <first participant>` and `Note right of <last participant>` are handled as `Note over` (without the `side` class).
- `<!-- seq-legend -->` outputs:

```html
<div class="legend"><span><i class="lg solid"></i>Request</span><span><i class="lg dash"></i>Return</span><span><i class="lg open"></i>Async / open arrow</span><span><i class="lg new"></i>New / planned</span><span><b class="no">1</b>Step number, keyed to the explanation table below the figure</span></div>
```

## 7. Builder CLI

```pwsh
python scripts/build_docs.py --input <source.md> --output <artifact.html> [--updated "..."] [--check]
python scripts/build_docs.py --src-dir <output directory>/_src --out-dir <output directory>
python scripts/build_docs.py --examples [--out-dir <temporary directory>]
```

- Paths are relative to this skill directory. `--src-dir`: every `*.md` in the directory is compiled into `--out-dir` under the same name with `.src.md` replaced by `.html`
  (a source named `X-overview.src.md` → `X-overview.html`; front matter `docset` is still required).
- `--examples`: `templates/examples/*.src.md` → `templates/<name>.example.html`; with `--out-dir` the files go into that directory (names unchanged).
- `--check`: parse and validate only, write nothing. `--assets-dir`: overrides the assets directory (for tests); default `../templates` next to the script directory.
- Diagnostic format: `{file}:{line}: {error|warning}: {message}`; one summary line at the end. Any error → exit code 1 and **no artifact written**; warnings only → exit code 0.
- Reads UTF-8 (tolerates a BOM), writes UTF-8 without BOM, LF. Standard library only, Python 3.8+; output ends with LF.

## 8. Checker requirements (`check_docs.py`, read-only, standard library)

CLI: `check_docs.py <output directory or file> [<note.md>] [--legacy] [--json]`, exit code 1 = at least one error. The second positional argument is optional: a Markdown note that references these deliverables, of which only the `file:///` links are checked.

HTML (v2, `meta[name=generator]` contains `drc-document v2`):
1. Exactly one `<style>` whose content matches `_base.css` byte for byte (trailing newline removed); exactly one inlined `_shared.js`;
   exactly one `_highlight.js` when `language-json` / `language-bash` is present, none otherwise.
2. Zero external dependencies: no `<link>`, no `<script src>`, no `@import` / `url(http` in CSS, no `<img src="http`.
3. Fixed light: no `prefers-color-scheme` / `light-dark(` in CSS, no theme control on the page (`data-theme`, `id="theme"`).
4. Links: the file of a relative `href` exists in the same directory, and `#anchor` exists in the target file (`<a id>` in HTML and in same-directory `*.md` both count).
5. ids unique across the page; every `url(#x)` / `href="#x"` inside an `<svg>` resolves in the page.
6. Sequence: `--n` of `.seq-body` <= 7; every `.msg` carries `--x0` and `--w` (`.self` needs only `--x0`); `.lbl` text > 28 characters = warning.
7. Code: `pre > code` must have `language-*` (`pre.src` excepted); `.copy` may only appear on a page that has `_shared.js`.
8. No leftovers: `%%`, `<!--`, `{#` and uncompiled directive names never appear in the body.

Markdown deliverables (`-frontend.md`, implementation records, ...): every fence has a language; relative and `file:///` link targets exist; no remote images.
Note: `file:///` link targets exist.

`--legacy`: historical audit switch; skips rules 6-8, which only apply to v2; a stylesheet difference is a warning only when it matches `legacy/_base.v1.css` in the assets directory (not distributed with this skill), otherwise it stays an error.
Broken links, missing anchors and dangling SVG arrow references are errors in every case.

## 9. Class name index (CSS knows only these; extend this table before adding a component)

Skeleton `skip docbar brand tabs print hero in eyebrow lead chips chip(.ok/.warn/.bad) shell toc t n main foot ds-*`;
sections `sec sechead no intro`; prose `scroll callout(.note/.tip/.important/.warning/.caution) ct task legend`;
code `code copy language-*`; evidence `ev dot t v loc src ln hit`;
figures `figure seq figcaption seq-body actors actor(.client/.server/.service/.gateway/.db/.queue) stage life xrow(.tall) msg(.ret/.rtl/.open/.new/.self/.edge-l/.edge-r) lbl no xnote(.side.l/.r) xframe xtab xdiv lg(.solid/.dash/.open/.new)`;
directive output `kpis kpi`, `track id name bar count done current later`, `decisions decision(.is-decided) d-head qno d-why d-opts opt(.is-rec/.is-pick) k tx rec d-foot btn(.ghost) d-hint`,
`scns scn scn-body`, `steps step(.is-plan/.is-done/.is-blocked) sb loc pill(.ok/.warn/.bad/.mut)`, `cols cols2 cols3 cell card`, `pagebreak`.
Shared parts: `pill`, `callout`, `scroll`, `figure`.
