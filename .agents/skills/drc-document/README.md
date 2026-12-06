# drc-document

Write a requirement up as a set of documents that open offline: design overview, sequence diagram, and frontend integration, plus acceptance evidence and an implementation record when needed. Write Markdown; the builder compiles it into single-file HTML.

This is an [Agent Skill](https://agentskills.io): once installed in an agent's skill directory, name `drc-document` in the conversation to use it; the builder and checker can also run on their own, without an agent.

## Why It Was Written

Documents written for decision makers, frontend developers, and acceptance reviewers share common problems: numbers are not verified, planned and implemented work are mixed together, and nobody dares to touch the sequence diagrams. drc-document addresses these with three rules:

- **Markdown is the source of truth**. HTML is compiled by `scripts/build_docs.py` and the product is never hand-edited; changing a document means editing the source and recompiling.
- **Facts are layered**. Planned and implemented steps are labeled separately on the page; a conclusion without evidence must be written as "unchecked".
- **Sequence diagrams are not hand-written SVG**. Write a short Mermaid subset; the builder compiles it into a CSS grid diagram, and the arrows do not vanish just because a name changed.

## See the Result First

Open the three examples under `templates/` directly in a browser (the gateway line, no external dependencies):

| File | What it shows |
|---|---|
| `overview.example.html` | A signed Hub welcome across the Hub, the Rust gate, the gate library and the plugin, with the C1–C6 acceptance entry points |
| `sequence.example.html` | Join, the signed welcome and the page; another key; reconnect; what each end keeps; plugin release |
| `review.example.html` | Not-executed scenarios, one quoted and two planned evidence blocks, and the open decisions and to-be-verified items |

The companion `frontend.example.md` and `impl-record.example.md` use the same theme. All types, interfaces, and locations are teaching sketches, not an implemented or verified product and not a decision; the repository ships no ZIP.

## Installation

This project's adapted version lives in `<project-root>/.agents/skills/drc-document/` and is used together with the repository conventions and sibling skills. This skill alone does not carry the full project conventions; copying it into a user-level directory does not automatically bring this project's path conventions or design handoff with it.

The builder, checker, and templates can be used without an agent and need only Python 3.8+ (the scripts use only the standard library); this is judged separately from the installation scope of the project skill entry.

## Manual Compilation

```pwsh
# Compile a document set: <output-dir>/_src/*.src.md -> <output-dir>/*.html
python scripts/build_docs.py --src-dir <output-dir>/_src --out-dir <output-dir>

# Validate only, write no files
python scripts/build_docs.py --src-dir <output-dir>/_src --out-dir <output-dir> --check

# Read-only checks: styles inlined verbatim, links and anchors, sequence diagram rules, zero external dependencies
python scripts/check_docs.py <output-dir>
```

When there is an error, no files are produced; the diagnostic format is `file:line: error|warning: message`.

## How to Write

- Notation and directives: [`references/markdown-authoring.md`](references/markdown-authoring.md)
- Specification of HTML structure and class names: [`templates/HTML-CONTRACT.md`](templates/HTML-CONTRACT.md)
- Why the styles look the way they do: [`templates/DESIGN-SYSTEM.md`](templates/DESIGN-SYSTEM.md)
- Skeletons that can be copied as-is: `templates/examples/*.src.md`, `templates/frontend.example.md`, `templates/impl-record.example.md`

| Write in Markdown | Get after compilation |
|---|---|
| `<!-- kpi -->` + table | Key numbers |
| `<!-- decisions -->` + table | Clickable decision block with one-click reply copy |
| `<!-- scenarios -->` + table | Collapsible scenario block |
| `<!-- steps -->` + ordered list | Step flow with planned / implemented labels |
| ````mermaid```` sequence subset | Responsive sequence diagram |
| `rust` / `typescript` fences with attributes | Evidence block with line numbers and match highlighting |

## Directory

```text
drc-document/
├── SKILL.md                     Workflow for agents
├── scripts/
│   ├── build_docs.py            Markdown -> single-file HTML
│   ├── check_docs.py            Read-only checks
│   └── test_*.py                Unit tests
├── templates/
│   ├── _base.css  _shared.js  _highlight.js
│   ├── HTML-CONTRACT.md  DESIGN-SYSTEM.md
│   ├── examples/*.src.md        Example sources
│   └── *.example.html           Compiled examples
└── references/markdown-authoring.md
```

## Development

```pwsh
python scripts/build_docs.py --examples
python scripts/check_docs.py templates/overview.example.html
python scripts/check_docs.py templates/sequence.example.html
python scripts/check_docs.py templates/review.example.html
python scripts/check_docs.py templates/frontend.example.md
python scripts/check_docs.py templates/impl-record.example.md
python scripts/test_build_docs.py
python scripts/test_check_docs.py
```

The example sources live in `templates/examples/`, and their cross-document links are resolved in the context of the compiled `templates/`. Check the products above one by one; recursively scanning the source directory would wrongly resolve these links against the source directory.

When changing structure or class names, change `templates/HTML-CONTRACT.md` first, then the styles and scripts.

## Third-Party Components

`templates/_highlight.js` contains unmodified [Prism](https://prismjs.com) 1.30.0 (core, JSON, Bash; MIT license), with the full license text kept at the top of the file. The Noto Serif SC, Noto Sans SC, and JetBrains Mono fonts referenced by the pages are not distributed with the package and fall back to system fonts.

## License

<!-- Choose a license before release and state it here, and add a LICENSE file (for example, MIT). -->
