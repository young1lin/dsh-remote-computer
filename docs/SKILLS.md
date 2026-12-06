# Project Skills

The project skills live under `.agents/skills/`, all named with the `drc-` prefix. Each one is read
per task, not loaded whole; [AGENTS.md](../AGENTS.md) maps the current work to the skill to load,
and the skills stay the authority on scope and exit conditions. A skill is executed by the current
model: no background executor, CI service or resident agent is part of this repository.

## The Five Skills

| Skill | Entry point | For |
| --- | --- | --- |
| drc-workflow | [SKILL.md](../.agents/skills/drc-workflow/SKILL.md) | Advancing an authorized task: select the ready items, implement, verify, review, fix failures, record completion, continue from a task record. A new contract is designed on demand; a status query alone does not start the pipeline. |
| drc-design | [SKILL.md](../.agents/skills/drc-design/SKILL.md) | New capabilities, contract changes and untriaged defects: look up the facts, compare options, settle the decisions, split the implementation work. |
| drc-verify | [SKILL.md](../.agents/skills/drc-verify/SKILL.md) | Selecting and running the checks proportionate to a change, before a pass conclusion. A documentation or skill check never passes itself off as a product test. |
| drc-review | [SKILL.md](../.agents/skills/drc-review/SKILL.md) | Reviewing a design, a feature contract or a code change, and self-review before a delivery. It authorizes no deployment and widens no scope. |
| drc-document | [SKILL.md](../.agents/skills/drc-document/SKILL.md) | On request: an offline document set for one topic (a design overview, a sequence diagram, a frontend integration note, a completeness review), Markdown as the source and HTML as the compiled output. |

There is one kind of skill in this repository. A user reaches a machine through the Hub's web page
and the plugin's page, not through a skill or a command line.

## Sources of Each Skill

Paths are relative to the skill's directory.

| Skill | Sources |
| --- | --- |
| drc-workflow | `SKILL.md`; `references/implementation.md` (implementation methods), `references/task-record.md` (the task record: status, dependencies, acceptance, evidence, review, next action), `references/dsh-adapter.md` (the DSH adaptation reference) |
| drc-design | `SKILL.md`, `README.md`; `references/project-constraints.md`; `templates/spec.example.md` and `templates/implement.example.md` |
| drc-verify | `SKILL.md`; `references/checks.md` (which check proves which kind of change), `references/live-verification.md` (a running Hub and gate); `scripts/check_skills.py` with `scripts/test_check_skills.py` |
| drc-review | `SKILL.md`; a review reads [the architecture](ARCHITECTURE.md), [the features](FEATURES.md) and the diff under review |
| drc-document | `SKILL.md`, `README.md`; `references/markdown-authoring.md`; `templates/` (the design system, the HTML contract, the CSS and JS bases, the Markdown and HTML examples); `scripts/build_docs.py` (the builder), `scripts/check_docs.py` and their tests |

The product specification is owned by [ARCHITECTURE.md](ARCHITECTURE.md) and
[FEATURES.md](FEATURES.md). A standalone design argument goes under `docs/designs/`; a skill
never carries a parallel copy of the specification.

## How a Task Advances

Read the goal and the task record, select the task whose dependencies are satisfied, implement,
verify, review, record the completion, then take the next task. A failure or a blocking review
returns to implementation and is verified again after the fix. A decision that changes the product
is written down with its evidence.

The exit conditions of each stage are the orchestrator's. A subagent's report is a claim until the
lead has read the diff and re-run the decisive check. A verification that lacks an implementation
or an environment stays incomplete.

## Runnable Checks

From the repository root. Python needs only the standard library, and none of these tools is on
the path of the Hub, the gate or the plugin at run time.

```bash
python .agents/skills/drc-verify/scripts/check_skills.py
python -m unittest discover -s .agents/skills/drc-verify/scripts -p test_check_skills.py
```

The first command is the third check of the `docs` gate of `node scripts/verify-all.mjs`. It
validates the required entry metadata, the relative resources of each skill and the local Markdown
heading anchors, excluding code examples. It is not a full YAML or Markdown renderer, it does not
check external URLs or HTML anchors, and it does not execute a skill body.
