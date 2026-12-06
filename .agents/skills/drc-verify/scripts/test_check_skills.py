"""Exercise valid and damaged skill trees without touching the repository."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from check_skills import check_project


class SkillStructureTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='drc-skill-check-')
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def skill(self, body='', header='name: sample\ndescription: A focused skill'):
        entry = self.root / '.agents' / 'skills' / 'sample' / 'SKILL.md'
        entry.parent.mkdir(parents=True, exist_ok=True)
        entry.write_text('---\n' + header + '\n---\n\n' + body, encoding='utf-8')
        return entry

    def test_valid_tree_accepts_folded_description_and_relative_resource(self):
        entry = self.skill('[Guide](references/guide.md)', 'name: sample\ndescription: >\n  A focused skill')
        guide = entry.parent / 'references' / 'guide.md'
        guide.parent.mkdir()
        guide.write_text('# Guide\n', encoding='utf-8')
        self.assertEqual(check_project(self.root)['status'], 'passed')

    def test_missing_resource_fails_and_example_links_are_ignored(self):
        self.skill('```text\n[Example](missing.md)\n```\nInline syntax: `[Example](placeholder.md)`.\n')
        self.assertEqual(check_project(self.root)['status'], 'passed')
        self.skill('[Real resource](missing.md)')
        self.assertEqual(check_project(self.root)['status'], 'failed')

    def test_link_cannot_escape_project_root(self):
        self.skill('[Outside](../../../../private.md)')
        report = check_project(self.root)
        self.assertTrue(any('escapes project root' in error for error in report['errors']))

    def test_mismatched_name_and_empty_description_fail(self):
        self.skill(header='name: different\ndescription: ""')
        report = check_project(self.root)
        self.assertEqual(report['status'], 'failed')
        self.assertEqual(len(report['errors']), 2)

    def test_empty_tree_is_not_a_successful_check(self):
        self.assertEqual(check_project(self.root)['status'], 'failed')

    def test_cli_has_nonzero_exit_and_parseable_report_on_damage(self):
        self.skill('[Missing](missing.md)')
        process = subprocess.run(
            [sys.executable, str(Path(__file__).with_name('check_skills.py')), '--root', str(self.root)],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(process.returncode, 1)
        self.assertEqual(json.loads(process.stdout)['status'], 'failed')
        self.assertEqual(process.stderr, '')

    def test_missing_cross_file_anchor_is_rejected(self):
        entry = self.skill('[Guide](references/guide.md#absent)')
        guide = entry.parent / 'references' / 'guide.md'
        guide.parent.mkdir()
        guide.write_text('# Guide\n', encoding='utf-8')
        self.assertEqual(check_project(self.root)['status'], 'failed')

    def test_missing_same_file_anchor_is_rejected(self):
        self.skill('# Guide\n[Valid](#guide)\n[Missing](#absent)\n')
        self.assertEqual(check_project(self.root)['status'], 'failed')

    def test_chinese_code_and_duplicate_heading_anchors_resolve(self):
        entry = self.skill(
            '[Chinese](references/guide.md#%E6%8E%A5%E5%8F%A3)\n'
            '[Code](references/guide.md#cli-drc)\n'
            '[Duplicate](references/guide.md#repeat-1)\n'
        )
        guide = entry.parent / 'references' / 'guide.md'
        guide.parent.mkdir()
        guide.write_text('# Guide\n## 接口\n## CLI `drc`\n## Repeat\n## Repeat\n', encoding='utf-8')  # cjk-ok: fixture (a non-English heading whose anchor the checker must slug)
        self.assertEqual(check_project(self.root)['status'], 'passed')

    def test_fenced_heading_is_not_an_anchor(self):
        self.skill('# Guide\n```markdown\n## Ghost\n```\n[Missing](#ghost)\n')
        self.assertEqual(check_project(self.root)['status'], 'failed')

    def test_cli_reports_missing_anchor_with_nonzero_exit(self):
        self.skill('# Guide\n[Missing](#absent)\n')
        process = subprocess.run(
            [sys.executable, str(Path(__file__).with_name('check_skills.py')), '--root', str(self.root)],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(process.returncode, 1)
        self.assertEqual(json.loads(process.stdout)['status'], 'failed')
        self.assertEqual(process.stderr, '')


if __name__ == '__main__':
    unittest.main()
