#!/usr/bin/env python3
"""Tests for build_docs.py. Run:  python test_build_docs.py  (standard library only).

Every test builds into a temporary directory with fake assets, so the suite does
not depend on the real templates/ directory.
"""

import ast
import contextlib
import io
import os
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import build_docs as bd  # noqa: E402

B = '```'
ASSETS = {'_base.css': 'body{color:red}\n', '_shared.js': '/*shared*/\n', '_highlight.js': '/*hl*/\n'}


def page(body, front='title: Test page\ndocset: overview'):
    """Wrap a body in front matter."""
    return '---\n%s\n---\n\n%s' % (front, body)


def diagram(*lines):
    return B + 'mermaid\n' + '\n'.join(lines) + '\n' + B + '\n'


class Base(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix='drcdoc-test-')
        self.assets = os.path.join(self.root, 'assets')
        os.mkdir(self.assets)
        for name, text in ASSETS.items():
            bd.write_text(os.path.join(self.assets, name), text)

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def path(self, name):
        return os.path.join(self.root, name)

    def write(self, name, text):
        target = self.path(name)
        folder = os.path.dirname(target)
        if not os.path.isdir(folder):
            os.makedirs(folder)
        bd.write_text(target, text)
        return target

    def build(self, text, name='x-overview.src.md', extra=()):
        """Build one source; returns (exit code, diagnostics, output text or '')."""
        src = self.write('src/' + name, text)
        out = self.path('out/' + name.replace('.src.md', '.html'))
        buffer = io.StringIO()
        with contextlib.redirect_stdout(buffer):
            code = bd.main(['--input', src, '--output', out, '--assets-dir', self.assets] + list(extra))
        return code, buffer.getvalue(), (bd.read_text(out) if os.path.exists(out) else '')

    def run_cli(self, argv):
        buffer = io.StringIO()
        with contextlib.redirect_stdout(buffer):
            code = bd.main(list(argv) + ['--assets-dir', self.assets])
        return code, buffer.getvalue()


class CliTests(Base):
    def test_single_file(self):
        code, log, html = self.build(page('# Test page\n\nBody.'))
        self.assertEqual(code, 0, log)
        self.assertTrue(html.startswith('<!doctype html>\n<html lang="en">'))
        self.assertTrue(html.endswith('</html>\n'))
        self.assertIn('<p>Body.</p>', html)
        with open(self.path('out/x-overview.html'), 'rb') as handle:
            raw = handle.read()
        self.assertFalse(raw.startswith(b'\xef\xbb\xbf'))
        self.assertNotIn(b'\r', raw)

    def test_argument_errors(self):
        src = self.write('a.src.md', page('x'))
        out = self.path('o.html')
        os.mkdir(self.path('empty'))
        cases = [['--input', src], ['--input', src, '--output', out, '--examples'], ['--src-dir', self.path('.')],
                 ['--input', self.path('missing.md'), '--output', out], ['--src-dir', self.path('empty'), '--out-dir', out]]
        for argv in cases:
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as caught:
                bd.main(argv + ['--assets-dir', self.assets])
            self.assertEqual(caught.exception.code, 2, argv)
        self.assertFalse(os.path.exists(out))

    def test_check_mode_writes_nothing(self):
        code, log, html = self.build(page('Body'), extra=['--check'])
        self.assertEqual(code, 0, log)
        self.assertFalse(os.path.exists(self.path('out')))

    def test_dir_mode_error_writes_nothing(self):
        self.write('src/a.src.md', page('A good page'))
        self.write('src/b.src.md', page('A bad page\n\n<!-- nope -->\n\nParagraph', 'title: Bad\ndocset: page'))
        code, log = self.run_cli(['--src-dir', self.path('src'), '--out-dir', self.path('out')])
        self.assertEqual(code, 1)
        self.assertFalse(os.path.exists(self.path('out')))
        self.assertEqual(log, 'b.src.md:8: error: unrecognised directive: nope\n1 error(s), 0 warning(s)\n')

    def test_dir_mode_skips_plain_markdown(self):
        self.write('src/a.src.md', page('One'))
        self.write('src/README.md', '# Notes')
        code, log = self.run_cli(['--src-dir', self.path('src'), '--out-dir', self.path('out')])
        self.assertEqual(code, 0, log)
        self.assertEqual(os.listdir(self.path('out')), ['a.html'])
        self.assertIn('README.md:1: warning: only *.src.md is compiled; skipped', log)

    def test_exit_zero_with_warnings(self):
        code, log, html = self.build(page('![Figure](a.png)'))
        self.assertEqual(code, 0)
        self.assertIn('0 error(s), 1 warning(s)', log)
        self.assertIn('<code>Figure (a.png)</code>', html)

    def test_missing_assets(self):
        src = self.write('a.src.md', page('x'))
        buffer = io.StringIO()
        with contextlib.redirect_stdout(buffer):
            code = bd.main(['--input', src, '--output', self.path('o.html'), '--assets-dir', self.path('nothing')])
        self.assertEqual(code, 1)
        self.assertIn('cannot read assets', buffer.getvalue())

    def test_source_is_python_38_syntax(self):
        with open(bd.__file__, encoding='utf-8') as handle:
            ast.parse(handle.read(), feature_version=(3, 8))


class SkeletonTests(Base):
    def test_assets(self):
        html = self.build(page('Body'))[2]
        self.assertEqual(html.count('body{color:red}'), 1)
        self.assertEqual(html.count('/*shared*/'), 1)
        self.assertNotIn('/*hl*/', html)
        for lang in ('json', 'bash'):
            self.assertEqual(self.build(page(B + lang + '\nx\n' + B))[2].count('/*hl*/'), 1)
        self.assertNotIn('/*hl*/', self.build(page(B + 'python\nprint(1)\n' + B))[2])

    def test_skeleton(self):
        front = ('title: Demo · Overview\nlead: One sentence\ndocset: overview\neyebrow: Custom eyebrow\nphase: In design\n'
                 'chips: ok: Reviewed,bad: Blocked,plain\nupdated: 2026-01-02 03:04')
        code, log, html = self.build(page('Body', front))
        self.assertEqual(code, 0, log)
        for fragment in ('<meta name="generator" content="drc-document v2">', '<meta name="color-scheme" content="light">',
                         '<title>Demo · Overview</title>', '<body class="ds-overview">', '<a class="skip" href="#main">Skip to main content</a>',
                         '<header class="hero" id="top">\n  <div class="in">\n',
                         '<p class="eyebrow">Custom eyebrow</p>', '<h1>Demo · Overview</h1>', '<p class="lead">One sentence</p>',
                         '<span class="chip">In design</span>', '<span class="chip ok">Reviewed</span>',
                         '<span class="chip bad">Blocked</span>', '<span class="chip">plain</span>',
                         '<button class="print no-print" type="button" data-print>Print / PDF</button>',
                         '<div class="shell">\n  <main id="main">\n<div class="intro">\n<p>Body</p>\n</div>\n  </main>\n</div>',
                         '<span>Last checked 2026-01-02 03:04</span>', '<span>Source file x-overview.src.md</span>'):
            self.assertIn(fragment, html)
        # X-overview.html is a one-member docset: the brand link is the page itself.
        self.assertIn('<a class="brand" href="x-overview.html">Demo</a>', html)
        self.assertIn('<nav class="tabs" aria-label="Document set">\n    <a href="x-overview.html" aria-current="page">Overview</a>\n  </nav>', html)
        self.assertNotIn('<aside class="toc"', html)
        # Without the X- prefix there is no docset at all.
        html = self.build(page('Body', front), name='plain.src.md')[2]
        self.assertIn('<header class="docbar">\n  <a class="brand" href="#top">Demo</a>\n', html)
        self.assertNotIn('<nav class="tabs"', html)
        self.assertNotIn('<aside class="toc"', html)
        self.assertEqual(self.build(page('x', 'title: t\ndocset: design'))[2].count('<body class="ds-design">'), 1)
        self.assertIn('<p class="eyebrow">Document</p>', self.build(page('x', 'title: t\ndocset: page'))[2])

    def test_updated(self):
        self.assertIn('Last checked 2026-07-08 09:10', self.build(page('x', 'title: t\ndocset: page\nupdated: 2026-05-06 07:08'), extra=['--updated', '2026-07-08 09:10'])[2])
        self.assertRegex(self.build(page('x', 'title: t\ndocset: page'))[2], r'Last checked \d{4}-\d{2}-\d{2} \d{2}:\d{2}')

    def test_docset_inference(self):
        for name in ('p-sequence.html', 'p-frontend.md', 'p-review.html'):
            self.write('out/' + name, 'x')
        html = self.build(page('x'), name='p-overview.src.md')[2]
        nav = html[html.index('<nav class="tabs"'):html.index('</nav>')]
        self.assertEqual(nav.count('<a '), 4)
        self.assertIn('<a href="p-overview.html" aria-current="page">Overview</a>', nav)
        self.assertIn('<a href="p-sequence.html">Sequence</a>', nav)
        self.assertIn('<a href="p-frontend.md" class="md">Frontend integration<i>md</i></a>', nav)
        self.assertIn('<a href="p-review.html">Review</a>', nav)
        self.assertEqual(nav.count('aria-current'), 1)
        self.assertIn('<a class="brand" href="p-overview.html">Test page</a>', html)
        toc = html[html.index('<aside class="toc"'):html.index('</aside>')]
        self.assertIn('<p class="t">Document set</p>\n    <a href="p-sequence.html">Sequence</a>', toc)
        self.assertEqual(toc.count('<a href="p-'), 3)
        self.assertNotIn('aria-current', toc)
        # A directory build sees the files it is about to write in the same run.
        self.write('src/p-overview.src.md', page('x'))
        self.write('src/p-sequence.src.md', page('x', 'title: t\ndocset: sequence'))
        code, log = self.run_cli(['--src-dir', self.path('src'), '--out-dir', self.path('fresh')])
        self.assertEqual(code, 0, log)
        self.assertIn('<a href="p-sequence.html">Sequence</a>', bd.read_text(self.path('fresh/p-overview.html')))
        self.assertNotIn('<a href="p-review.html">', bd.read_text(self.path('fresh/p-overview.html')))

    def test_docset_explicit(self):
        front = 'title: t\ndocset: page\ndocs:\n  - overview: [a.html, Overview]\n  - frontend: [a-frontend.md, Frontend]'
        self.write('out/a.html', 'x')
        code, log, html = self.build(page('x', front))
        self.assertEqual(code, 0)
        self.assertIn('x-overview.src.md:1: warning: document set file does not exist: a-frontend.md', log)
        self.assertIn('<a href="a.html">Overview</a>', html)
        self.assertIn('<a href="a-frontend.md">Frontend</a>', html)


class SourceTests(Base):
    def test_front_matter(self):
        self.assertIn('warning: unrecognised front matter key: bogus', self.build(page('x', 'title: t\ndocset: page\nbogus: 1'))[1])
        code, log, _ = self.build(page('x', 'title: t\ndocset: page\ntitle: u'))
        self.assertEqual(code, 1)
        self.assertIn('error: duplicate front matter key: title', log)
        self.assertIn('error: front matter supports key: value lines only: just text', self.build(page('x', 'title: t\ndocset: page\njust text'))[1])
        code, log, _ = self.build('---\ntitle: t\n\nBody')
        self.assertEqual(code, 1)
        self.assertIn('error: front matter has no closing ---', log)
        self.assertIn('error: front matter lacks docset', self.build('Body\n\n## A')[1])
        self.assertIn('error: unknown docset: nope', self.build(page('x', 'title: t\ndocset: nope'))[1])

    def test_title(self):
        html = self.build('---\ndocset: page\n---\n\n# From the level-1 heading\n\nBody')[2]
        self.assertIn('<title>From the level-1 heading</title>', html)
        self.assertEqual(html.count('<h1>'), 1)
        self.assertEqual(self.build(page('# Test page\n\nBody'))[2].count('<h1>'), 1)
        self.assertEqual(self.build(page('# Another title\n\nBody'))[2].count('<h1>'), 2)
        code, log, _ = self.build('---\ndocset: page\n---\n\nBody')
        self.assertEqual(code, 1)
        self.assertIn('error: no title', log)

    def test_body_starts_after_front_matter(self):
        code, log, html = self.build(page('Paragraph\n\n<!-- nope -->'))
        self.assertNotIn('<hr>', html)
        self.assertIn('x-overview.src.md:8: error: unrecognised directive: nope', log)

    def test_sections_ids_toc(self):
        body = 'Opening.\n\n## One\n\nText\n\n## Two {#custom}\n\n### Three\n\n#### Four {#ignored}\n\nText'
        code, log, html = self.build(page(body))
        self.assertIn('<div class="intro">\n<p>Opening.</p>\n</div>', html)
        self.assertIn('<section class="sec" id="s1">\n  <div class="sechead"><span class="no">01</span><h2>One</h2></div>\n<p>Text</p>\n</section>', html)
        self.assertIn('<section class="sec" id="custom">', html)
        self.assertIn('<h3 id="s2-1">Three</h3>', html)
        self.assertIn('<h4>Four</h4>', html)
        self.assertIn('warning: {#id} is supported on level 2 and 3 headings only; ignored: ignored', log)
        self.assertIn('<a href="#s1"><span class="n">1</span>One</a>\n    <a href="#custom"><span class="n">2</span>Two</a>', html)

    def test_reserved_and_duplicate_ids(self):
        for ident in ('main', 'top'):
            code, log, _ = self.build(page('## Heading {#%s}' % ident))
            self.assertEqual(code, 1)
            self.assertIn('error: duplicate anchor: %s' % ident, log)
        code, log, _ = self.build(page('## A {#same}\n\n## B {#same}'))
        self.assertEqual(code, 1)
        self.assertIn('error: duplicate anchor: same', log)

    def test_hr_anchor_raw_html(self):
        html = self.build(page('One\n\n---\n\n<a id="k"></a>\n\n<b>verbatim</b>'))[2]
        self.assertIn('<hr>', html)
        self.assertIn('<a id="k"></a>', html)
        self.assertIn('<p>&lt;b&gt;verbatim&lt;/b&gt;</p>', html)
        self.assertEqual(self.build(page('## A {#k}\n\n<a id="k"></a>'))[0], 1)


class InlineTests(unittest.TestCase):
    def test_inline_units(self):
        self.assertEqual(bd.inline('a | b'), 'a | b')
        self.assertEqual(bd.inline('`**a**`'), '<code>**a**</code>')
        self.assertEqual(bd.inline('x [a](b#c) y'), 'x <a href="b#c">a</a> y')
        self.assertEqual(bd.inline('A_B_C'), 'A_B_C')
        self.assertEqual(bd.inline('a _b_ c'), 'a <em>b</em> c')
        self.assertEqual(bd.inline('__b__'), '<strong>b</strong>')
        self.assertEqual(bd.plain('**bold** `code` [link](u) {#id}'), 'bold code link')
        self.assertEqual(bd.split_row('| a | `x|y` | c\\|d |'), ['a', '`x|y`', 'c|d'])
        self.assertEqual(bd.parse_options('(a) One;(b) Two'), [['a', 'One'], ['b', 'Two']])
        self.assertEqual(bd.parse_options('Yes;No'), [['a', 'Yes'], ['b', 'No']])
        self.assertAlmostEqual(bd.percent('29 / 51'), 56.86, places=2)
        self.assertEqual(bd.format_percent(bd.percent('3/5')), '60')
        self.assertEqual(bd.format_percent(bd.percent('29 / 51')), '56.9')
        self.assertEqual(bd.format_percent(bd.percent('eighty percent')), '0')
        states = (bd.track_state('Completed'), bd.track_state('In progress'), bd.track_state('Not started'),
                  bd.track_state('Not implemented'), bd.track_state('Implemented'))
        self.assertEqual(states, ('done', 'current', 'later', 'later', 'done'))


class BlockTests(Base):
    def test_inline(self):
        body = '**bold** *italic* `code` ~~del~~ ==mark== [ext](https://e.example/a) [int](other.html) [titled](x.html "t") <https://a.example/b> `*verbatim*` \\*not italic\\*'
        html = self.build(page(body))[2]
        for fragment in ('<strong>bold</strong>', '<em>italic</em>', '<code>code</code>', '<del>del</del>', '<mark>mark</mark>',
                         '<a href="https://e.example/a" rel="noopener">ext</a>', '<a href="other.html">int</a>',
                         '<a href="x.html">titled</a>', '<a href="https://a.example/b" rel="noopener">https://a.example/b</a>',
                         '<code>*verbatim*</code>', '*not italic*'):
            self.assertIn(fragment, html)

    def test_hard_breaks(self):
        self.assertIn('<p>Line one<br>Line two<br>Line three</p>', self.build(page('Line one  \nLine two\\\nLine three'))[2])

    def test_lists(self):
        html = self.build(page('- One\n  - Nested\n- [x] Done\n- [ ] Not done\n\n3. Three\n4. Four\n\n1) Paren'))[2]
        self.assertIn('<ul>\n<li>One\n<ul>\n<li>Nested</li>\n</ul></li>', html)
        self.assertIn('<li class="task"><input type="checkbox" disabled checked> Done</li>', html)
        self.assertIn('<li class="task"><input type="checkbox" disabled> Not done</li>\n</ul>', html)
        self.assertIn('<ol start="3">\n<li>Three</li>\n<li>Four</li>\n</ol>', html)
        self.assertIn('<ol>\n<li>Paren</li>\n</ol>', html)

    def test_tables(self):
        code, log, html = self.build(page('| a | b |\n|---|---|\n| `x\\|y` | 1<br>2 |\n| Only |\n| 1 | 2 | 3 |'))
        self.assertIn('<th>a</th>\n<th>b</th>', html)
        self.assertIn('<td><code>x|y</code></td>\n<td>1<br>2</td>', html)
        self.assertIn('<td>Only</td>\n<td></td>', html)
        self.assertIn('<td>1</td>\n<td>2</td>\n</tr>', html)
        self.assertIn('warning: table row has 1 column(s) more than the header; extra columns dropped', log)

    def test_quotes_and_callouts(self):
        html = self.build(page('> [!NOTE]\n> Content\n\n> [!TIP] Custom title\n> Content\n\n> Plain quote **bold**'))[2]
        self.assertIn('<aside class="callout note">\n<p class="ct">Note</p>\n<p>Content</p>\n</aside>', html)
        self.assertIn('<aside class="callout tip">\n<p class="ct">Tip · Custom title</p>', html)
        self.assertIn('<blockquote>\n<p>Plain quote <strong>bold</strong></p>\n</blockquote>', html)
        html = self.build(page('> [!CAUTION]\n> x\n\n> [!IMPORTANT]\n> x\n\n> [!WARNING]\n> x'))[2]
        for fragment in ('callout caution">\n<p class="ct">Blocking risk</p>', 'callout important">\n<p class="ct">Important</p>',
                         'callout warning">\n<p class="ct">Warning</p>'):
            self.assertIn(fragment, html)


class DirectiveTests(Base):
    def test_kpi(self):
        html = self.build(page('<!-- kpi -->\n| Value | Meaning |\n|---|---|\n| 4 | Interfaces |\n| **0** | Blockers |'))[2]
        self.assertIn('<div class="kpis">\n<div class="kpi"><b>4</b><span>Interfaces</span></div>\n'
                      '<div class="kpi"><b><strong>0</strong></b><span>Blockers</span></div>\n</div>', html)
        self.assertIn('error: kpi must be followed by a 2-column table, but another block follows', self.build(page('<!-- kpi -->\nParagraph'))[1])
        self.assertIn('error: kpi must be followed by a 2-column table, but the table has 3 columns',
                      self.build(page('<!-- kpi -->\n| a | b | c |\n|---|---|---|\n| 1 | 2 | 3 |'))[1])

    def test_track(self):
        rows = ('| ID | Stage | Status | Progress |\n|---|---|---|---|\n| S0 | Fixture | Completed | 100% |\n| S1 | Main path | In progress | 29 / 51 |\n'
                '| S2 | Wrap-up | Not started | - |\n| S3 | Integration | done | 3/5 |\n| S4 | Release | Paused | 42% |\n| S5 | Other | Complete | eighty percent |')
        html = self.build(page('<!-- track -->\n' + rows))[2]
        self.assertIn('<ol class="track">\n<li class="done"><b class="id">S0</b><span class="name">Fixture</span>'
                      '<span class="bar"><i style="width:100%"></i></span><span class="count">100%</span></li>', html)
        self.assertIn('<li class="current"><b class="id">S1</b><span class="name">Main path</span>'
                      '<span class="bar"><i style="width:56.9%"></i></span><span class="count">29 / 51</span></li>', html)
        self.assertIn('<li class="later"><b class="id">S2</b>', html)
        self.assertIn('<li class="done"><b class="id">S3</b>', html)
        self.assertIn('<span class="bar"><i style="width:60%"></i></span><span class="count">3/5</span>', html)
        self.assertIn('<li class="current"><b class="id">S4</b>', html)
        self.assertIn('<span class="bar"><i style="width:42%"></i></span><span class="count">42%</span>', html)
        self.assertIn('<li class="done"><b class="id">S5</b><span class="name">Other</span><span class="bar"><i style="width:0%"></i></span>', html)

    def test_decisions(self):
        head = '| Q | Question | Rationale | Options | Recommended | Status |\n|---|---|---|---|---|---|\n'
        rows = head + '| Q1 | Retry or not | Affects throughput | (a) Retry;(b) Fail fast | a | Pending |\n| Q2 | Timeout | - | (a) 3s;(b) 5s | b | Decided a |\n'
        code, log, html = self.build(page('<!-- decisions -->\n' + rows))
        self.assertEqual(code, 0, log)
        self.assertIn('<div class="decisions" data-decisions>\n  <div class="decision" id="q1">', html)
        self.assertIn('<div class="d-head"><span class="qno">Q1</span><b>Retry or not</b><span class="pill warn">Pending</span></div>\n'
                      '    <p class="d-why">Affects throughput</p>', html)
        self.assertIn('<label class="opt is-rec"><input type="radio" name="q1" value="a"><span class="k">a</span>'
                      '<span class="tx">Retry</span><i class="rec">Recommended</i></label>', html)
        self.assertIn('<label class="opt"><input type="radio" name="q1" value="b"><span class="k">b</span><span class="tx">Fail fast</span></label>', html)
        self.assertIn('<div class="decision is-decided" id="q2">', html)
        self.assertIn('<span class="pill ok">Decided a</span>', html)
        self.assertIn('<label class="opt is-pick"><input type="radio" name="q2" value="a" disabled checked>', html)
        self.assertIn('<input type="radio" name="q2" value="b" disabled>', html)
        self.assertIn('<div class="d-foot no-print">\n    <button class="btn" type="button" data-copy-decisions>Copy my picks</button>', html)
        html = self.build(page('<!-- decisions -->\n' + head + '| Q1 | x | y | Yes;No | a | Decided b |\n'))[2]
        self.assertNotIn('d-foot', html)
        self.assertIn('<span class="k">a</span><span class="tx">Yes</span></label>', html)
        self.assertIn('<label class="opt is-pick"><input type="radio" name="q1" value="b" disabled checked><span class="k">b</span><span class="tx">No</span></label>', html)
        code, log, _ = self.build(page('<!-- decisions -->\n' + head + '| Q1 | x | y | (a) One | z | Pending |\n| Q1 | Duplicate | y | (a) One |  | Pending |\n'))
        self.assertEqual(code, 1)
        self.assertIn('error: duplicate anchor: q1', log)
        self.assertIn('warning: Q1: the recommended z is not in the options column', log)

    def test_scenarios(self):
        rows = ('| Scenario | Preconditions | Steps | Expected | Status |\n|---|---|---|---|---|\n| C1 Normal {#ok} | Yes | Do | 200 | Executed |\n'
                '| C2 Timeout | No | Do | Timeout | Failed |\n| C3 To verify | No | Do | x | To be verified |\n| C4 Empty | No | Do | x |  |\n'
                '| C5 Skipped | No | Do | x | Not executed |')
        html = self.build(page('<!-- scenarios -->\n' + rows))[2]
        self.assertIn('<details class="scn" id="ok" open>\n    <summary><b>C1</b><span>Normal</span><span class="pill ok">Executed</span></summary>', html)
        self.assertIn('<dt>Preconditions</dt><dd>Yes</dd>\n      <dt>Steps</dt><dd>Do</dd>\n      <dt>Expected checks</dt><dd>200</dd>', html)
        self.assertIn('<details class="scn" id="scn-2">\n    <summary><b>C2</b><span>Timeout</span><span class="pill bad">Failed</span></summary>', html)
        self.assertIn('<span class="pill warn">To be verified</span>', html)
        # "Not executed" contains a done word but must stay a warning.
        self.assertIn('<span class="pill warn">Not executed</span>', html)
        self.assertIn('<span class="pill mut">Not executed</span>', html)
        self.assertEqual(html.count('<details class="scn"'), 5)

    def test_steps(self):
        body = '<!-- steps -->\n1. **Create order**: create `Order.java:88` [Implemented]\n2. **Push**: emit event [Planned]\n3. Persist: write row [Blocked]\n4. Plain text without separator\n'
        code, log, html = self.build(page(body))
        self.assertEqual(code, 0, log)
        self.assertIn('<ol class="steps">\n<li class="step is-done"><span class="no">1</span><div class="sb"><b>Create order</b>\n'
                      '<p>create <code class="loc">Order.java:88</code></p>\n<span class="pill ok">Implemented</span></div></li>', html)
        self.assertIn('<li class="step is-plan"><span class="no">2</span><div class="sb"><b>Push</b>\n<p>emit event</p>\n<span class="pill warn">Planned</span></div></li>', html)
        self.assertIn('<li class="step is-blocked"><span class="no">3</span><div class="sb"><b>Persist</b>\n<p>write row</p>\n<span class="pill bad">Blocked</span></div></li>', html)
        self.assertIn('<li class="step"><span class="no">4</span><div class="sb"><b>Plain text without separator</b></div></li>\n</ol>', html)
        self.assertIn('error: steps must be followed by an ordered list', self.build(page('<!-- steps -->\n- Not ordered'))[1])

    def test_cols(self):
        body = '<!-- cols: 3 -->\nLeading paragraph\n\n#### Alpha\n\n- 1\n\n#### Beta\n\nText\n\n<!-- /cols -->\n\nAfter'
        code, log, html = self.build(page(body))
        self.assertEqual(code, 0, log)
        self.assertIn('<div class="cols cols3">\n<div class="cell">\n<p>Leading paragraph</p>\n</div>\n'
                      '<div class="cell card">\n<h4>Alpha</h4>\n<ul>\n<li>1</li>\n</ul>\n</div>\n'
                      '<div class="cell card">\n<h4>Beta</h4>\n<p>Text</p>\n</div>\n</div>\n<p>After</p>', html)
        self.assertIn('error: cols region is not closed', self.build(page('<!-- cols: 2 -->\n#### Alpha\n\nText\n'))[1])
        self.assertIn('error: cols regions cannot nest', self.build(page('<!-- cols: 2 -->\n<!-- cols: 2 -->\nx\n\n<!-- /cols -->'))[1])
        self.assertIn('error: stray <!-- /cols -->', self.build(page('Text\n\n<!-- /cols -->'))[1])
        self.assertIn('error: cols region is not closed', self.build(page('<!-- cols: 2 -->\n#### Alpha\n\n## Level two\n'))[1])
        self.assertIn('error: cols must be 2 or 3', self.build(page('<!-- cols: 4 -->\nx\n\n<!-- /cols -->'))[1])

    def test_other_directives(self):
        code, log, html = self.build(page('<!-- seq-legend -->\n\n<!-- pagebreak -->\n\n<!-- anchor: tail -->\n\n'
                                          '<!-- A comment written in passing -->\n\n<!--\nFilling guide: spans lines\n-->\n\nText'))
        self.assertEqual(code, 0, log)
        self.assertIn('<div class="legend"><span><i class="lg solid"></i>Request</span><span><i class="lg dash"></i>Return</span>'
                      '<span><i class="lg open"></i>Async / open arrow</span><span><i class="lg new"></i>New / planned</span>'
                      '<span><b class="no">1</b>Step number, keyed to the explanation table below the figure</span></div>', html)
        self.assertIn('<div class="pagebreak"></div>', html)
        self.assertIn('<a id="tail"></a>', html)
        self.assertNotIn('<!--', html)
        self.assertNotIn('A comment written in passing', html)
        self.assertNotIn('Filling guide', html)
        self.assertIn('warning: seq-legend appears once per document', self.build(page('<!-- seq-legend -->\n\n<!-- seq-legend -->'))[1])
        self.assertIn('error: anchor id', self.build(page('<!-- anchor: 1bad -->'))[1])
        self.assertIn('error: unrecognised directive: kpis', self.build(page('<!-- kpis -->'))[1])
        self.assertIn('error: unrecognised directive: keep', self.build(page('<!-- keep this short when editing -->'))[1])
        self.assertIn('error: directive has no block to act on', self.build(page('<!-- kpi -->'))[1])
        self.assertIn('error: a directive must fit on one line: cols', self.build(page('<!-- cols: 2\nspanning lines -->\nx'))[1])
        self.assertIn('error: HTML comment is not closed', self.build(page('<!-- never closed\n\nText'))[1])


class CodeTests(Base):
    def test_code_blocks(self):
        code, log, html = self.build(page(B + 'json\n{"a": "<&>"}\n' + B + '\n\n' + B + '\nPlain text\n' + B))
        self.assertIn('<div class="code" data-lang="json"><pre><code class="language-json">{"a": "&lt;&amp;&gt;"}\n</code></pre>'
                      '<button class="copy no-print" type="button" data-copy>Copy</button></div>', html)
        self.assertIn('<div class="code" data-lang="text"><pre><code class="language-text">Plain text\n</code></pre>', html)
        self.assertIn('warning: fence has no language', log)
        self.assertIn('error: code block has no closing fence', self.build(page(B + 'java\nx\n'))[1])

    def test_evidence(self):
        fence = B + 'java loc="A.java:9" verdict="partly" title="Claim" hl="8,10" from="7" open\nif (a < b) {\n  x();\n}\ny();\n' + B
        code, log, html = self.build(page(fence))
        self.assertEqual(code, 0, log)
        self.assertIn('<details class="ev" open>\n  <summary><i class="dot partly"></i><span class="t">Claim</span>'
                      '<span class="v partly">Partly holds</span><code class="loc">A.java:9</code></summary>\n  <pre class="src"><code>'
                      '<span class="ln"><i>7</i>if (a &lt; b) {\n</span><span class="ln hit"><i>8</i>  x();\n</span>'
                      '<span class="ln"><i>9</i>}\n</span><span class="ln hit"><i>10</i>y();\n</span></code></pre>\n</details>', html)
        self.assertIn('error: verdict must be one of holds / partly / broken / unchecked / planned',
                      self.build(page(B + 'java loc="A.java" verdict="nope"\nx\n' + B))[1])
        self.assertIn('error: hl must be real line numbers such as 12-14,20', self.build(page(B + 'java loc="A.java" hl="2-x"\nx\n' + B))[1])
        self.assertIn('error: from must be an integer line number >= 1', self.build(page(B + 'java loc="A.java" from="0"\nx\n' + B))[1])
        code, log, html = self.build(page(B + 'java loc="X.java:1" verdict="planned" hl="3"\nx\n' + B))
        self.assertIn('<details class="ev">\n  <summary><i class="dot planned"></i><span class="t">X.java:1</span><span class="v planned">Planned</span>', html)
        self.assertIn('warning: evidence block lacks title', log)
        self.assertIn('warning: hl names lines outside the code: 3', log)
        self.assertIn('warning: evidence block lacks loc', self.build(page(B + 'java title="Only a title"\nx\n' + B))[1])

    def test_svg(self):
        svg = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><defs><marker id="m"></marker></defs>'
               '<rect id="m2" onclick="evil()" fill="url(#m)"/><use xlink:href="#m"/><a href="https://evil.example">x</a></svg>')
        code, log, html = self.build(page(B + 'svg caption="State machine"\n' + svg + '\n' + B))
        self.assertEqual(code, 0, log)
        self.assertIn('<figure class="figure"><div class="scroll"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" role="img" aria-label="State machine">', html)
        self.assertIn('<marker id="fig1-m">', html)
        self.assertIn('<rect id="fig1-m2" fill="url(#fig1-m)"/>', html)
        self.assertIn('xlink:href="#fig1-m"', html)
        self.assertIn('<a>x</a>', html)
        self.assertIn('<figcaption>State machine</figcaption></figure>', html)
        self.assertNotIn('onclick', html)
        # Scripts, event handlers and external links are removed without failing the build.
        code, log, html = self.build(page(B + 'svg\n<svg onload="x()"><script>evil()</script><a href="https://evil.example">x</a></svg>\n' + B))
        self.assertEqual(code, 0, log)
        self.assertIn('x-overview.src.md:6: warning: SVG fence lacks caption, nor aria-label (screen readers only get the figure number)', log)
        self.assertIn('<svg role="img" aria-label="Figure 1">', html)
        body = html.split('<script>')[0]
        for leftover in ('onload', '<script', 'evil.example'):
            self.assertNotIn(leftover, body)
        self.assertIn('error: SVG has an unclosed <script> / <foreignObject>; cannot sanitise it safely',
                      self.build(page(B + 'svg\n<svg><script>evil()</svg>\n' + B))[1])
        self.assertIn('error: an SVG fence may hold only one <svg>...</svg> element', self.build(page(B + 'svg caption="c"\nText<svg></svg>\n' + B))[1])


class SequenceTests(Base):
    def test_basic(self):
        body = diagram('sequenceDiagram', '%% title: Main path', 'participant A as Alpha', 'participant B as Beta', 'participant C as Gamma',
                       '%% sys: A=client, B=server', 'A->>B: Request', 'B-->>A: Return', 'A->C: Open', 'B-->C: Dashed open', 'B->>B: Self-check',
                       'autonumber', 'activate B', 'deactivate B', 'A->>B: [New] Added')
        code, log, html = self.build(page(body))
        self.assertEqual(code, 0, log)
        self.assertIn('<figure class="figure seq" id="fig-1">\n<figcaption><b>Figure 1</b> Main path</figcaption>', html)
        self.assertIn('style="--n:3" role="img" aria-label="Sequence diagram: participants Alpha, Beta, Gamma; 1 Alpha to Beta Request; 2 Beta to Alpha Return; 3 Alpha to Gamma Open; '
                      '4 Beta to Gamma Dashed open; 5 Beta self-call Self-check; 6 Alpha to Beta Added"', html)
        self.assertIn('<div class="actor client"><b>Alpha</b></div>\n    <div class="actor server"><b>Beta</b></div>\n    <div class="actor"><b>Gamma</b></div>', html)
        self.assertIn('<i class="life" style="--i:0"></i><i class="life" style="--i:1"></i><i class="life" style="--i:2"></i>', html)
        for fragment in ('<div class="msg edge-l" style="--x0:0;--w:1"><span class="lbl"><b class="no">1</b>Request</span></div>',
                         '<div class="msg ret rtl edge-l" style="--x0:0;--w:1"><span class="lbl"><b class="no">2</b>Return</span></div>',
                         '<div class="msg open edge-l edge-r" style="--x0:0;--w:2"><span class="lbl"><b class="no">3</b>Open</span></div>',
                         '<div class="msg ret open edge-r" style="--x0:1;--w:1"><span class="lbl"><b class="no">4</b>Dashed open</span></div>',
                         '<div class="msg new edge-l" style="--x0:0;--w:1"><span class="lbl"><b class="no">6</b>Added</span></div>'):
            self.assertIn(fragment, html)
        self.assertIn('<div class="xrow tall"><div class="msg self" style="--x0:1"><span class="lbl"><b class="no">5</b>Self-check</span></div></div>', html)

    def test_frames_and_notes(self):
        body = diagram('participant A as Alpha', 'participant B as Beta', 'participant C as Gamma',
                       'Note over A: Sticky note', 'Note over A,C: Spans three', 'Note left of A: Left', 'Note right of B: Right', 'Note right of C: End',
                       'alt Condition one', 'A->>B: One', 'else Condition two', 'opt Optional', 'B->>C: Two', 'end', 'end',
                       'par Parallel', 'A->>B: Three', 'and Branch', 'B->>C: Four', 'end',
                       'loop Loop', 'critical Critical', 'option Option', 'C->>A: Five', 'end', 'end',
                       'break Interrupt', 'A->>B: Six', 'end')
        code, log, html = self.build(page(body))
        self.assertEqual(code, 0, log)
        self.assertIn('<div class="xnote" style="--x0:0;--w:1"><span>Sticky note</span></div>', html)
        self.assertIn('<div class="xnote" style="--x0:0;--w:3"><span>Spans three</span></div>', html)
        self.assertIn('<div class="xnote" style="--x0:0;--w:1"><span>Left</span></div>', html)
        self.assertIn('<div class="xnote side r" style="--x0:1;--w:1"><span>Right</span></div>', html)
        self.assertIn('<div class="xnote" style="--x0:2;--w:1"><span>End</span></div>', html)
        self.assertNotIn('side l', html)
        self.assertIn('<div class="xframe">\n      <div class="xtab"><b>alt</b>Condition one</div>\n'
                      '      <div class="xrow"><div class="msg edge-l" style="--x0:0;--w:1"><span class="lbl"><b class="no">1</b>One</span></div></div>\n'
                      '      <div class="xdiv"><b>else</b>Condition two</div>\n      <div class="xframe">\n        <div class="xtab"><b>opt</b>Optional</div>', html)
        for number, text in enumerate(['One', 'Two', 'Three', 'Four', 'Five', 'Six'], 1):
            self.assertIn('<b class="no">%d</b>%s</span>' % (number, text), html)
        for fragment in ('<b>par</b>Parallel', '<div class="xdiv"><b>and</b>Branch</div>', '<b>loop</b>Loop', '<b>critical</b>Critical',
                         '<div class="xdiv"><b>option</b>Option</div>', '<b>break</b>Interrupt'):
            self.assertIn(fragment, html)
        self.assertEqual(html.count('<div class="xframe">'), 6)
        # Without a title the caption holds the figure number only.
        self.assertIn('<figcaption><b>Figure 1</b></figcaption>', self.build(page(diagram('participant A as Alpha', 'A->>A: x')))[2])

    def test_errors_and_warnings(self):
        def log_of(*lines):
            return self.build(page(diagram(*lines)))
        self.assertEqual(log_of('A->>B: x')[0], 1)
        self.assertIn('error: undeclared participant: A', log_of('A->>B: x')[1])
        self.assertIn('error: participant declared twice: A', log_of('participant A as Alpha', 'participant A as Beta')[1])
        self.assertIn('error: frame is not closed (missing end): alt', log_of('participant A as Alpha', 'alt Condition', 'A->>A: x')[1])
        self.assertIn('error: else outside any frame', log_of('participant A as Alpha', 'else Branch')[1])
        self.assertIn('error: inside a par frame use and, got else', log_of('participant A as Alpha', 'par Parallel', 'A->>A: x', 'else Wrong')[1])
        self.assertIn('error: stray end', log_of('participant A as Alpha', 'end')[1])
        self.assertIn('error: more than 7 participants (8 now); split the diagram', log_of(*['participant P%d as Actor%d' % (i, i) for i in range(8)])[1])
        self.assertIn('error: unsupported sequence syntax: A->>B', log_of('participant A as Alpha', 'A->>B')[1])
        self.assertIn('error: unknown participant colour: nope', log_of('%% sys: A=nope')[1])
        self.assertIn('error: the sequence diagram declares no participant', log_of()[1])
        self.assertIn('warning: label longer than 28 characters (29 now)', log_of('participant A as Alpha', 'A->>A: ' + 'x' * 29)[1])
        code, log, html = log_of('participant A as Alpha', 'A->>A: ' + 'x' * 28)
        self.assertEqual(code, 0, log)
        self.assertNotIn('warning:', log)

    def test_regressions(self):
        body = diagram('participant P as Library', 'participant V as Service', 'participant S-1 as Dash', 'participant A as Alpha',
                       'P-->V: Dashed open', 'S-1->>V: Hyphenated', 'A->>V: Single')
        code, log, html = self.build(page(body))
        self.assertEqual(code, 0, log)
        self.assertIn('<div class="actor"><b>Alpha</b></div>', html)
        self.assertIn('<div class="msg ret open edge-l" style="--x0:0;--w:1"><span class="lbl"><b class="no">1</b>Dashed open</span></div>', html)
        self.assertIn('<div class="msg rtl" style="--x0:1;--w:1"><span class="lbl"><b class="no">2</b>Hyphenated</span></div>', html)
        self.assertIn('<div class="msg rtl edge-r" style="--x0:1;--w:2"><span class="lbl"><b class="no">3</b>Single</span></div>', html)


if __name__ == '__main__':
    unittest.main(verbosity=1)
