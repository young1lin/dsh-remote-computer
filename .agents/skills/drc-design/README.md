# drc-design

This repository installs the project-adapted edition: look up facts, settle the remaining decisions, and split the implementation into tasks, continuing under existing authorization. The repository ships no ZIP; this directory is the currently installed edition and keeps the provenance note.

The design and implementation templates use the same example of the gateway line: a signed Hub welcome, the step the wire contract names as not built, so that a gate checks the Hub's key instead of pinning only its address. All product paths and types are teaching sketches and no decision; the implementation template directly includes the status, dependency, acceptance, evidence, review, and next-step fields.

This is an [Agent Skill](https://agentskills.io): once installed in an agent's skills directory it takes effect automatically when a user arrives with a new requirement or a defect.

## What problem it solves

- **Settle the contract first, then proceed under authorization**. Key product or security decisions need to be explicit; existing authorization is not re-approved task by task.
- **Whatever can be looked up is not asked of the user**. What the knowledge base, code, or database can answer, the agent looks up itself; only business decisions are left to the user, and every question comes with a recommended answer.
- **Technical decisions that belong in the design stage are not dragged into implementation**: API compatibility, migration ordering, which ends change (Hub, Rust gate, gate library, plugin, web app), a ticket's lifetime and binding, transactions and remote calls, the failure direction of switches.
- **Decisions are traceable**: every decision in the spec carries its rationale and every fact carries evidence; rejected options are not proposed again.

## Three levels

| Level | When | Output |
|---|---|---|
| spike | Feasibility question | A few sentences of conclusion |
| bounded | Small change to an existing flow | Brief impact and verification; executed under existing authorization |
| architectural | New module / interface change / DDL / cross-domain | spec + implementation document written to disk |

## Installation

This adapted edition is used through a project-level path: `<project root>/.agents/skills/drc-design/`. Keep this repository's `AGENTS.md`, `docs/`, and the sibling skill directories; project constraints and workflow hand-offs are located through these relative paths.

This skill was originally delivered as a single ZIP; that archive is no longer maintained, and this directory is the edition to copy. It holds this skill only, not the whole pipeline or the project conventions. Do not unpack it into a user-level generic skills directory and treat it as a stand-alone, project-adapted edition. When migrating a project, migrate the conventions and the required sibling skills together, and verify the resource links.

This repository has already filled in `[references/project-constraints.md](references/project-constraints.md)`: storage paths, execution entry points, coding guards, and the technical decisions that must be checked at the design stage.

The format of the implementation document (level-2 headings, a Files / Interfaces section for each Task, `- [ ]` step lines) is the input interface for the executing side and can plug into your own implementation skill without depending on a specific tool.

## Files

```text
drc-design/
├── SKILL.md                            Workflow and gates
├── references/project-constraints.md   Hard-constraint checklist filled in per project
└── templates/
    ├── spec.example.md                 Design document template (fictional example; compiles directly to HTML with drc-document)
    └── implement.example.md            Implementation document template (fictional example)
```

The spec is ordinary Markdown (plus a few HTML comment directives). To view the design draft in a browser or send it to a decision maker for approval,
compile it into single-file HTML with the sibling drc-document skill; it also works without that skill - the Markdown preview in an IDE is the final reading experience.

## License

<!-- Choose a license before publishing and state it here, and add a LICENSE file (for example MIT). -->
