# drc-document Design System v2

> The only style source is `[_base.css](_base.css)`; this document explains why it looks the way it does, how to use it, and when it must not be touched.
> The normative definition of class names and HTML structure lives in `[HTML-CONTRACT.md](HTML-CONTRACT.md)`; when the two disagree the contract wins, then come back and fix this document.

## 1. In one sentence

**One sheet of engineering paper**: white paper, blue-black ink, one highlighter yellow, one red pen. The reader holds it to make decisions, run acceptance, and do integration,
so there are no shadow cards, gradients, or presentational motion; hierarchy comes from whitespace, hairlines, and type size. Yellow is used only where attention is needed, and red only where there is risk.

Production: write Markdown sources and let `build_docs.py` compile them into single-file HTML; no hand-written HTML or CSS inside pages.

Four things never change: fixed light, zero external links, a white code panel (the palette is decided by the stylesheet), and participant colours that differ by role.

| What the reader has to do | What the page gives back |
|---|---|
| Make decisions | Selectable decisions (copy the reply back into the chat) |
| Run acceptance | Scenario blocks collapsed in native `<details>`; evidence blocks: verdict + `file:line` + highlighted hit lines |
| Follow a flow | Sequence diagrams compiled from a Mermaid subset (CSS grid, arrows are pseudo-elements) |
| Do integration | JSON / bash code blocks with offline highlighting and one-click copy |

## 2. Readers and tone

- Readers are the project owner, frontend engineers, and whoever takes over: conclusion first, then the evidence. The first paragraph of every section must stand on its own.
- Headings state a conclusion or an action ("Returns immediately after submit; the result can be queried later", "Waiting for your decision"), never "Overview" or "Miscellaneous".
- Numbers need a source and a date; unchecked numbers are not written. Examples are always marked "Example / not implemented / not integration-tested".
- Prose is English; code, class names, `file:line`, and configuration keys stay as they are.

## 3. Colour

Colours come only from the `:root` tokens of `_base.css`; no colour values are written in pages or Markdown.

| Token | Value | Used for |
|---|---|---|
| `--bg` / `--pane` | `#ffffff` / `#f6f6f2` | Paper / secondary surface: inline code, callouts, decided decision questions |
| `--ink` / `--soft` / `--faint` | `#1a1f3d` / `#545a78` / `#6b7190` | Body text / secondary text / line numbers and small labels |
| `--line` / `--line-soft` | `#d5d8e6` / `#e8eaf2` | Separators and table rules / lighter lines |
| `--field` / `--mark` | `#ffe14d` / `#ffe98a` | Highlighter yellow: hero area, section numbers, recommended items, current contents item, evidence hit lines |
| `--pen` | `#c01030` | Red pen: risk, blocking, broken |
| `--blue` / `--blue-soft` | `#2436a8` / `#e9edfc` | Links, new / planned messages, step position |
| `--server` `--service` `--queue` `--gateway` `--client` `--store` | See `_base.css` | Participants, by role: this service / other services or external dependencies / message queue / gateway / caller / storage |
| `--ok` `--warn` `--bad` | `#1d7f4a` `#a4640a` `#c03a3a` | Status: good / attention / bad (each with a `-soft` surface) |

Usage rules:

1. **Yellow only for "needs your attention"**: the hero area, recommended items, the current contents item, evidence hit lines. Not for ordinary emphasis.
2. **Red only for risk**: blocking, broken, CAUTION. Ordinary "note" uses blue or grey.
3. Participant colours keep the same meaning in sequence diagrams and tables; one system uses one colour per page.
4. Fixed light (`color-scheme: light`). No dark mode, no listening to the system appearance, no stored theme preference - the user's explicit decision of 2026-11-04.

## 4. Fonts

| Role | Font stack | Used for |
|---|---|---|
| Display | Noto Serif SC -> Source Han Serif -> Songti SC -> Microsoft YaHei -> serif | Headings, large step numbers; weight 900 |
| Body | Noto Sans SC -> PingFang SC -> Microsoft YaHei -> system-ui | Body text, tables, component text; 15.5px / 1.8 |
| Monospace | JetBrains Mono -> Cascadia -> Consolas | Code, `file:line`, numbers, small labels (tabular numbers) |

- No web fonts are loaded; only fonts already installed on the system are used; headings stay readable even when falling back to Microsoft YaHei.
- Body line width is capped at 46em; headings use `text-wrap: balance`.
- The monospace font handles everything that has to be "checked character by character": interface paths, field names, commits, numbers.

## 5. Layout skeleton

```text
docbar (dark blue, sticky)    document set title · document set tabs (current page on yellow) · print
hero (yellow page head)       eyebrow · one-sentence title · lead · chips
shell                         left: toc (sticky contents + document set)   right: single-column body
  section.sec                 hairline separators; yellow section number + serif heading
foot                          title · last checked time · source file name
```

- The whole skeleton is generated by the builder; authors only write front matter and body.
- Maximum width 1280px; contents column 236px; below 1040px the contents collapse, below 720px multiple columns become one and the top bar splits into two rows.
- Between sections there is a 1px hairline + whitespace, not cards. Only things that are "self-contained and need a boundary" get a border:
  KPIs, decision questions, scenarios, code, evidence, sequence diagrams.

## 6. Components

They are all written as HTML comments or fences in Markdown and are invisible or degrade naturally in readers; the normative rules are in sections 5 and 6 of the contract, the quick reference is
`[../references/markdown-authoring.md](../references/markdown-authoring.md)`.

| Component | Written as | Use it for | Do not use it for |
|---|---|---|---|
| Key numbers `kpis` | `<!-- kpi -->` + two-column table | 3-5 numbers on the first screen that must be remembered | More than 6, long sentences |
| Columns `cols` | `<!-- cols: 2|3 -->` ... `<!-- /cols -->` | What to do / what not to do / why; side-by-side comparison | Ordinary body text |
| Stage progress `track` | `<!-- track -->` + four-column table | Completion state of stages | Fine-grained task checklists |
| Waiting for your decision `decisions` | `<!-- decisions -->` + six-column table | Questions the user must settle, numbered like the chat's ❓ Qn | Explanations that already have a conclusion (write them as a plain table) |
| Scenarios `scenarios` | `<!-- scenarios -->` + five-column table | Acceptance scenarios that can be executed directly | One-sentence behaviour descriptions |
| Numbered steps `steps` | `<!-- steps -->` + ordered list | Numbered steps of one path; implemented ones carry `file:line` | Unordered checklists |
| Callouts | `> [!NOTE|TIP|IMPORTANT|WARNING|CAUTION]` | Supplementary information the reader must know | The main body |
| Code | ````json```` and the like | Request / response / command, with a language tag and a copy button | Content without a language |
| Evidence | ````rust loc=... verdict=... hl=...```` (same for TS) | "Claim + verdict + code lines" | Non-code evidence |
| Sequence diagram | ````mermaid```` | Cross-system / cross-process interaction | Call hierarchy inside one process |

Behaviour of decisions: the first option = recommended, on a pale yellow surface with "Recommended"; picks are stored in the local browser (keyed by file path);
"Copy my picks" produces a one-line reply (`Q3 (a) Hand back to a human; ...`) to paste back into the chat; "Restore recommendations" clears the selection. Decided questions are read-only as a whole.

## 7. Sequence diagrams

- Written as a subset of Mermaid `sequenceDiagram` and compiled by the builder into a CSS grid: one row of participants (`.actors`), lifelines (`.life`),
  one row per message (`.xrow > .msg`, position from `--x0` / `--w`), arrows are `.msg::after`. No SVG, no markers.
- Solid line with a filled arrow = request; dashed = return; `->` / `-->` = open arrow (async / signal); the `[New] ` prefix = blue (new / planned).
- Frames: `alt / else`, `opt`, `loop`, `break`, `par / and`, `critical / option` -> dark blue label + thin border, nestable; divider lines carry a diamond and hatching.
- Notes: yellow surface; `over` is centred between the participants it spans, `left of` / `right of` hug one side of a lifeline.
- Geometric constraints (guaranteed by the stylesheet): row pitch >= 64px, rows with a self-call >= 92px; labels sit above the message line on a white surface that covers the lifeline;
  every participant is at least 150px wide, narrow screens scroll horizontally.
- What authors must keep: participants <= 7; labels <= 28 characters; `left of` the first participant and `right of` the last participant are treated as `over`
  (to keep the note inside the frame); labels at the first and last participant align inward automatically.
- Every figure carries `role="img"` and a full-text `aria-label` (participant list + each message), with a step explanation table below the figure.

## 8. Code

- White panel, thin border, language tag in the top right corner; "Copy" appears on hover.
- JSON: keys green bold, strings `#a31515`, numbers `#1750eb`, booleans `#7a3e9d`, null grey italic; indent guides + brackets coloured by depth.
  This palette was specified by the user and is not changed.
- Highlighting is done offline by `[_highlight.js](_highlight.js)`; the builder inlines it only when the page has json / bash code.
- Long lines wrap (`pre-wrap`); source inside evidence blocks does not wrap and scrolls horizontally, so line numbers stay aligned.

## 9. Responsive, print, accessibility

- Responsive: breakpoints in section 5; sequence diagrams and wide tables scroll horizontally inside their own containers, the page itself never gets a horizontal scrollbar.
  Below 720px: the top bar takes two rows (brand and print button on one, tabs spread across a full row without sliding), `--bar-h` changes to 85px in step and anchor offsets follow;
  code blocks put the language tag and the "Copy" button side by side on one row above the code; tables with three or more columns get a minimum width and scroll horizontally, two-column tables wrap as usual;
  the conclusion and code location of evidence blocks fold onto the line under the heading instead of squeezing the heading into a vertical stack.
- Print / save as PDF: top bar, contents, and buttons are hidden; every collapsed block opens automatically; external links get their URL appended; key components are not cut across pages.
- Accessibility: skip-to-content link, visible keyboard focus, native `<details>` / `<summary>` / radio buttons, `aria-label` on sequence diagrams,
  yellow surfaces always carry blue-black text (contrast 12:1 or better).
- The script (`[_shared.js](_shared.js)`) only enhances: contents highlighting (the last section is highlighted at the bottom of the page), print, copy, decision memory.
  With JS disabled the page content is complete and readable, only these four conveniences are gone.

## 10. Things that must not be done

1. No inline styles, `<style>`, or new colour values in pages or Markdown; for a new style change `_base.css` and the contract first.
2. No external fonts, CDNs, images, or scripts; no `@import`, `url(`, `prefers-color-scheme`.
3. No dark mode, theme switching, or following the system appearance.
4. Do not change the code highlighting palette or turn the code panel dark.
5. No cards inside cards, shadows, gradients, corner radii over 12px, or decorative icons.
6. Do not squeeze an eighth participant, labels over 28 characters, full URLs, or SQL into a sequence diagram.
7. Do not copy styles from earlier documents; styles come only from `_base.css`.

## 11. Process for changing styles

1. To change structure or class names, change `[HTML-CONTRACT.md](HTML-CONTRACT.md)` first, then `_base.css` / `_shared.js`.
2. Recompile the examples and run the tests (inside this skill directory):

   ```pwsh
   python scripts/build_docs.py --examples
   python scripts/test_build_docs.py
   python scripts/test_check_docs.py
   ```

3. Walk through the three examples in a browser: 1440 wide, 390 wide, print preview; focus on sequence-diagram labels and arrows.
4. Changes affect only **newly generated / explicitly revised** pages; delivered pages are not re-skinned in passing (rule in SKILL.md, "Edge cases").
