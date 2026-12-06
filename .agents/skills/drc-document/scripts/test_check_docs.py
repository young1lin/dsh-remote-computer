"""Tests for check_docs.py: every rule gets a failing and a passing case.

Fixtures are handwritten into a temporary directory next to small fake template assets, so the
suite depends neither on build_docs.py nor on the real templates/ directory.
"""

import ast
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

# Importing the module under test must not drop a __pycache__ entry into the scripts directory.
sys.dont_write_bytecode = True
SCRIPTS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS))

import check_docs as cd  # noqa: E402  (the path setup above has to run first)

TICK = chr(96)
FENCE = TICK * 3
CSS = ':root{--ink:#111}\nbody{color:var(--ink)}\n'
SHARED = '/* shared v2 */\n'
HIGHLIGHT = '/* highlight */\n'
V1_CSS = ':root{--v1:1}\n'
V1_SHARED = '/* shared v1 */\n'
GENERATOR = '<meta name="generator" content="drc-document v2">'


def md(*lines):
    return '\n'.join(lines) + '\n'


def style_block(css=CSS):
    return '<style>\n' + css + '</style>'


def script_block(js):
    return '<script>\n' + js + '</script>'


def page(body='', scripts=(SHARED,), css=CSS, generator=GENERATOR, head=''):
    """A minimal v2 page that satisfies every rule until a caller breaks something on purpose."""
    return ('<!doctype html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'
            '<meta name="color-scheme" content="light">\n' + generator + '\n<title>Title</title>\n'
            + style_block(css) + '\n' + head + '</head>\n<body class="ds-overview">\n'
            '<header class="hero" id="top"><h1>Title</h1></header>\n<main id="main">\n' + body
            + '\n</main>\n' + ''.join(script_block(js) for js in scripts) + '\n</body>\n</html>\n')


def v1page(body='', scripts=(V1_SHARED, HIGHLIGHT)):
    """A document from the v1 era: v1 stylesheet, no generator meta, the scripts v1 pages inlined."""
    return ('<!doctype html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n<title>v1</title>\n'
            + style_block(V1_CSS) + '\n</head>\n<body>\n<main>\n' + body + '\n</main>\n'
            + ''.join(script_block(js) for js in scripts) + '\n</body>\n</html>\n')


def code_block(language='json'):
    cls = ' class="language-%s"' % language if language else ''
    return ('<div class="code" data-lang="%s"><pre><code%s>{"a": 1}\n</code></pre>'
            '<button class="copy no-print" type="button" data-copy>Copy</button></div>\n'
            % (language or '', cls))


def seq(style, messages=()):
    return ('<figure class="figure seq"><div class="seq-body" style="%s" role="img" aria-label="Sequence diagram">'
            '<div class="stage">%s</div></div></figure>\n' % (style, ''.join(messages)))


def message(style, text, extra=''):
    """One sequence message; the step number is part of the label text."""
    return ('<div class="xrow"><div class="msg%s" style="%s"><span class="lbl"><b class="no">1</b>%s</span>'
            '</div></div>\n' % (extra, style, text))


def svg(inner):
    return '<svg viewBox="0 0 10 10" role="img" aria-label="Figure">%s</svg>\n' % inner


class Fixture(unittest.TestCase):
    """A temporary workspace holding the fake template assets and the documents under test."""

    def setUp(self):
        holder = tempfile.TemporaryDirectory(prefix='drcdoc-check-')
        self.addCleanup(holder.cleanup)
        self.root = Path(holder.name)
        self.docs = self.root / 'docs'
        self.docs.mkdir()
        self.assets = self.root / 'assets'
        self.write(self.assets / '_base.css', CSS)
        self.write(self.assets / '_shared.js', SHARED)
        self.write(self.assets / '_highlight.js', HIGHLIGHT)
        self.write(self.assets / 'legacy' / '_base.v1.css', V1_CSS)
        self.write(self.assets / 'legacy' / '_shared.v1.js', V1_SHARED)

    @staticmethod
    def write(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(str(path), 'w', encoding='utf-8', newline='\n') as handle:
            handle.write(text)
        return path

    def issues(self, path, legacy=False, daily=False):
        """The issues of one document, named relative to docs/ or by absolute path.

        daily=True checks it the way the CLI checks its second positional argument.
        """
        path = Path(path)
        if not path.is_absolute():
            path = self.docs / path
        return cd.audit([path], daily=path if daily else None, assets_dir=self.assets,
                        legacy=legacy)[0]['issues']

    @staticmethod
    def codes(issues):
        return [issue['code'] for issue in issues]

    @staticmethod
    def errors(issues):
        return [issue for issue in issues if issue['level'] == 'error']

    def assertIssue(self, issues, code, level='error'):
        found = [issue for issue in issues if issue['code'] == code]
        self.assertTrue(found, 'expected %s among %r' % (code, issues))
        for issue in found:
            self.assertEqual(issue['level'], level, issue)
        return found

    def assertClean(self, issues, code):
        self.assertNotIn(code, self.codes(issues), issues)


class TestPageKind(Fixture):

    def test_valid_page_has_no_issues(self):
        self.assertEqual(self.issues(self.write(self.docs / 'a.html', page())), [])

    def test_v2_page_is_detected_by_generator(self):
        # The generator decides: v2 rules run even while the stylesheet is still the v1 one.
        path = self.write(self.docs / 'a.html', page(css=V1_CSS, body='<p>%% sys: APP=app</p>'))
        issues = self.issues(path)
        self.assertIssue(issues, 'STYLE_MISMATCH')
        self.assertIssue(issues, 'DIRECTIVE_LEFTOVER')

    def test_current_stylesheet_without_generator_is_reported(self):
        path = self.write(self.docs / 'a.html', page(generator=''))
        issues = self.issues(path)
        self.assertEqual([(issue['level'], issue['code']) for issue in issues],
                         [('error', 'STYLE_MISMATCH')])


class TestRule1StyleAndAssets(Fixture):

    def test_style_must_match_base_css(self):
        broken = self.write(self.docs / 'a.html', page(css=CSS + '/* extra */\n'))
        self.assertIssue(self.issues(broken), 'STYLE_MISMATCH')
        self.assertClean(self.issues(self.write(self.docs / 'b.html', page())), 'STYLE_MISMATCH')

    def test_style_comparison_ignores_only_outer_newlines(self):
        tolerant = page().replace(style_block(), '<style>\n' + CSS + '\n\n</style>')
        self.assertEqual(self.issues(self.write(self.docs / 'a.html', tolerant)), [])
        inner = page().replace('color:var(--ink)', 'color: var(--ink)')
        self.assertIssue(self.issues(self.write(self.docs / 'b.html', inner)), 'STYLE_MISMATCH')

    def test_exactly_one_style_block(self):
        two = self.write(self.docs / 'a.html', page(head=style_block()))
        self.assertIssue(self.issues(two), 'STYLE_MISMATCH')
        zero = self.write(self.docs / 'b.html', page().replace(style_block(), ''))
        self.assertIssue(self.issues(zero), 'STYLE_MISMATCH')

    def test_shared_js_is_inlined_once(self):
        for number, scripts in enumerate(((), (SHARED, SHARED), ('/* other */\n',))):
            path = self.write(self.docs / ('a%d.html' % number), page(scripts=scripts))
            self.assertIssue(self.issues(path), 'ASSET_MISMATCH')
        self.assertClean(self.issues(self.write(self.docs / 'ok.html', page())), 'ASSET_MISMATCH')

    def test_copy_button_needs_shared_js(self):
        broken = self.write(self.docs / 'a.html', page(body=code_block('text'), scripts=()))
        found = self.assertIssue(self.issues(broken), 'ASSET_MISMATCH')
        self.assertTrue(any('.copy' in issue['detail'] for issue in found), found)
        fine = self.write(self.docs / 'b.html', page(body=code_block('text')))
        self.assertClean(self.issues(fine), 'ASSET_MISMATCH')

    def test_highlight_required_for_json_and_bash(self):
        for number, language in enumerate(('json', 'bash')):
            path = self.write(self.docs / ('a%d.html' % number), page(body=code_block(language)))
            self.assertIssue(self.issues(path), 'HIGHLIGHT_MISSING')
        fine = self.write(self.docs / 'b.html',
                          page(body=code_block('json') + code_block('bash'),
                               scripts=(SHARED, HIGHLIGHT)))
        self.assertEqual(self.issues(fine), [])

    def test_highlight_forbidden_without_json_or_bash(self):
        for number, language in enumerate(('text', 'sh')):
            path = self.write(self.docs / ('a%d.html' % number),
                              page(body=code_block(language), scripts=(SHARED, HIGHLIGHT)))
            self.assertIssue(self.issues(path), 'ASSET_MISMATCH')

    def test_highlight_must_be_the_current_file_exactly_once(self):
        stale = self.write(self.docs / 'a.html',
                           page(body=code_block('json'), scripts=(SHARED, '/* stale */\n')))
        self.assertIssue(self.issues(stale), 'HIGHLIGHT_MISSING')
        twice = self.write(self.docs / 'b.html',
                           page(body=code_block('bash'), scripts=(SHARED, HIGHLIGHT, HIGHLIGHT)))
        self.assertIssue(self.issues(twice), 'HIGHLIGHT_MISSING')


class TestRule2External(Fixture):

    def test_external_elements_are_errors(self):
        heads = ('<link rel="stylesheet" href="x.css">', '<script src="a.js"></script>',
                 '<img src="data:image/png;base64,AA" srcset="https://example.com/a2x.png 2x" alt="">',
                 '<img src="https://example.com/a.png" alt="">', '<img src="//example.com/a.png" alt="">',
                 '<iframe src="a.html"></iframe>')
        for number, head in enumerate(heads):
            path = self.write(self.docs / ('a%d.html' % number), page(head=head))
            self.assertIssue(self.issues(path), 'EXTERNAL_REF')

    def test_external_css_is_error(self):
        rules = ('@import url(x.css);\n', '@import "x.css";\n', '.a{background:url(http://x/y.png)}\n',
                 '.a{background:url(//x/y.png)}\n', '.a{background:url("https://x/y.png")}\n')
        for number, rule in enumerate(rules):
            path = self.write(self.docs / ('a%d.html' % number), page(css=CSS + rule))
            self.assertIssue(self.issues(path), 'EXTERNAL_REF')

    def test_local_resources_are_fine(self):
        css = '/* @import url(http://comment.example/x.css) */\n' + CSS
        head = '<img src="data:image/png;base64,AA" alt="">'
        path = self.write(self.docs / 'a.html', page(css=css, head=head))
        self.assertClean(self.issues(path), 'EXTERNAL_REF')


class TestRule3Theme(Fixture):

    def test_theme_controls_are_errors(self):
        cases = (
            page(body='<div data-theme="dark">x</div>'),
            page(body='<button id="theme" type="button">Switch</button>'),
            page(scripts=(SHARED, "localStorage.setItem('theme', 'dark')\n")),
            page(scripts=(SHARED, "window.sessionStorage.getItem('doc-theme')\n")),
            page(css=CSS + '@media (prefers-color-scheme:dark){body{color:#fff}}\n'),
            page(css=CSS + 'body{color:light-dark(#000, #fff)}\n'),
            page(css=CSS + ':root[data-theme="dark"]{--ink:#fff}\n'),
            page(scripts=(SHARED, "matchMedia('(prefers-color-scheme: dark)')\n")),
        )
        for number, html in enumerate(cases):
            path = self.write(self.docs / ('a%d.html' % number), html)
            self.assertIssue(self.issues(path), 'THEME_CONTROL')

    def test_fixed_light_page_is_clean(self):
        css = CSS + '/* prefers-color-scheme is deliberately not used */\n'
        self.write(self.assets / '_base.css', css)
        html = page(body='<span id="theme-note">Note</span>', css=css,
                    scripts=(SHARED, "localStorage.setItem('drcdoc-decisions:1', '{}')\n"))
        path = self.write(self.docs / 'a.html', html)
        self.assertEqual(self.issues(path), [])


class TestRule4Links(Fixture):

    def test_relative_link_target_must_exist(self):
        self.write(self.docs / 'b.html', page())
        broken = self.write(self.docs / 'a.html', page(body='<p><a href="nope.html">x</a></p>'))
        self.assertIssue(self.issues(broken), 'LINK_MISSING')
        fine = self.write(self.docs / 'c.html', page(body='<p><a href="b.html">x</a></p>'))
        self.assertClean(self.issues(fine), 'LINK_MISSING')

    def test_non_local_links_are_skipped(self):
        body = '<a href="https://example.com/x">External</a><a href="mailto:a@b.c">Mail</a><a href="#top">Top</a>'
        path = self.write(self.docs / 'a.html', page(body=body))
        self.assertEqual(self.issues(path), [])

    def test_relative_links_stay_in_the_same_directory(self):
        self.write(self.root / 'parent.html', page())
        self.write(self.docs / 'sub' / 'c.html', page())
        up = self.write(self.docs / 'a.html', page(body='<a href="../parent.html">x</a>'))
        found = self.assertIssue(self.issues(up), 'LINK_MISSING')
        self.assertTrue(any('same directory' in issue['detail'] for issue in found), found)
        down = self.write(self.docs / 'b.html', page(body='<a href="sub/c.html">x</a>'))
        self.assertIssue(self.issues(down), 'LINK_MISSING')

    def test_anchor_must_exist_in_html_or_markdown_target(self):
        self.write(self.docs / 'b.html', page(body='<section id="s1"></section>'))
        self.write(self.docs / 'f.md', md('# Title', '', '<a id="api-submit"></a>', '', 'Body'))
        bad = self.write(self.docs / 'a.html', page(
            body='<a href="#nope">a</a><a href="b.html#nope">b</a><a href="f.md#nope">c</a>'))
        self.assertEqual(len(self.assertIssue(self.issues(bad), 'ANCHOR_MISSING')), 3)
        good = self.write(self.docs / 'c.html', page(
            body='<a href="#top">a</a><a href="b.html#s1">b</a><a href="f.md#api-submit">c</a>'
                 '<a href="f.md">d</a>'))
        self.assertClean(self.issues(good), 'ANCHOR_MISSING')

    def test_file_urls_are_checked_for_existence(self):
        target = self.write(self.docs / 'b.html', page())
        good = '<a href="%s">x</a>' % target.as_uri()
        self.assertEqual(self.issues(self.write(self.docs / 'a.html', page(body=good))), [])
        missing = '<a href="%s">x</a>' % (self.docs / 'nope.html').as_uri()
        self.assertIssue(self.issues(self.write(self.docs / 'c.html', page(body=missing))),
                         'LINK_MISSING')


class TestRule5IdsAndSvg(Fixture):

    def test_ids_must_be_unique(self):
        dup = self.write(self.docs / 'a.html', page(body='<div id="x"></div><p id="x"></p>'))
        self.assertIssue(self.issues(dup), 'DUP_ID')
        unique = self.write(self.docs / 'b.html', page(body='<div id="x"></div><p id="y"></p>'))
        self.assertClean(self.issues(unique), 'DUP_ID')

    def test_svg_references_must_resolve_in_the_page(self):
        arrow = '<path class="e" d="M0 0L1 1" marker-end="url(#ar)"/>'
        dangling = self.write(self.docs / 'a.html', page(body=svg(arrow)))
        self.assertIssue(self.issues(dangling), 'SVG_REF')
        resolved = self.write(self.docs / 'b.html', page(body=svg(
            '<defs><marker id="ar"></marker><linearGradient id="grad"/></defs>' + arrow
            + '<rect fill="url(#grad)"/><use href="#shape"/><rect id="shape"/>')))
        self.assertClean(self.issues(resolved), 'SVG_REF')
        link = self.write(self.docs / 'c.html', page(body=svg('<a href="#nope"><text>y</text></a>')))
        self.assertIssue(self.issues(link), 'SVG_REF')

    def test_stylesheet_marker_rule_only_bites_when_arrows_exist(self):
        css = CSS + 'svg .e{fill:none;marker-end:url(#ar)}\n'
        arrow = '<path class="e" d="M0 0L1 1"/>'
        marker = '<defs><marker id="ar"></marker></defs>'
        hidden = '<g style="display:none"><marker id="ar"></marker></g>'
        for number, body in enumerate((svg(arrow), svg(hidden + arrow))):
            path = self.write(self.docs / ('a%d.html' % number), page(css=css, body=body))
            self.assertIssue(self.issues(path), 'SVG_REF')
        for number, body in enumerate((svg(marker + arrow), '<p>No figure</p>')):
            path = self.write(self.docs / ('b%d.html' % number), page(css=css, body=body))
            self.assertClean(self.issues(path), 'SVG_REF')


class TestRule6Sequence(Fixture):

    def test_at_most_seven_actors(self):
        eight = self.write(self.docs / 'a.html', page(body=seq('--n:8')))
        self.assertIssue(self.issues(eight), 'SEQ_ACTORS')
        for number, style in enumerate(('--n:7', '--n:4')):
            path = self.write(self.docs / ('b%d.html' % number), page(body=seq(style)))
            self.assertClean(self.issues(path), 'SEQ_ACTORS')

    def test_messages_carry_their_variables(self):
        good = seq('--n:2', [message('--x0:0;--w:1', 'Submit'), message('--x0:1', 'Validate', ' self')])
        path = self.write(self.docs / 'a.html', page(body=good))
        self.assertClean(self.issues(path), 'SEQ_VARS')
        bad = seq('--n:2', [message('--x0:0', 'Submit'), message('--w:1', 'Return'),
                            message('--w:1', 'Validate', ' self')])
        found = self.assertIssue(self.issues(self.write(self.docs / 'b.html', page(body=bad))),
                                 'SEQ_VARS')
        self.assertEqual({issue['detail'] for issue in found},
                         {'.msg lacks --w', '.msg lacks --x0'})
        no_count = self.write(self.docs / 'c.html', page(body=seq('', [message('--x0:0;--w:1', 'x')])))
        self.assertIssue(self.issues(no_count), 'SEQ_VARS')

    def test_label_over_28_characters_is_only_a_warning(self):
        # The step number rendered inside the label does not count towards the limit.
        body = seq('--n:2', [message('--x0:0;--w:1', 'x' * 29)])
        issues = self.issues(self.write(self.docs / 'a.html', page(body=body)))
        self.assertIssue(issues, 'SEQ_LABEL', 'warning')
        self.assertEqual(self.errors(issues), [])
        body = seq('--n:2', [message('--x0:0;--w:1', 'x' * 28)])
        self.assertClean(self.issues(self.write(self.docs / 'b.html', page(body=body))), 'SEQ_LABEL')


class TestRule7Code(Fixture):

    def test_code_must_name_its_language(self):
        blocks = ('<pre><code>x</code></pre>', '<pre>x</pre>', '<pre class="language-json"><code>x</code></pre>')
        for number, block in enumerate(blocks):
            path = self.write(self.docs / ('a%d.html' % number), page(body=block))
            self.assertIssue(self.issues(path), 'CODE_LANG')

    def test_evidence_and_labelled_code_pass(self):
        body = '<details class="ev"><pre class="src"><code>x</code></pre></details>' \
               + code_block('text') + code_block('java')
        path = self.write(self.docs / 'a.html', page(body=body))
        self.assertClean(self.issues(path), 'CODE_LANG')


class TestRule8Leftovers(Fixture):

    def test_uncompiled_source_in_prose_is_error(self):
        bodies = ('<p>%% sys: APP=app</p>', '<p>Use {#custom} to set the id</p>', '<!-- kpi -->',
                  '<!-- cols: 2 -->', '<!-- Plain note -->', '<p>&lt;!-- track --&gt;</p>')
        directives = 0
        for number, body in enumerate(bodies):
            path = self.write(self.docs / ('a%d.html' % number), page(body=body))
            found = self.assertIssue(self.issues(path), 'DIRECTIVE_LEFTOVER')
            directives += sum('uncompiled directive' in issue['detail'] for issue in found)
        self.assertEqual(directives, 3, bodies)

    def test_verbatim_content_and_head_are_not_scanned(self):
        block = code_block('text').replace('{"a": 1}', '{#x} %% &lt;!-- kpi --&gt;')
        body = ('<p>Growth 50%</p>' + block + '<p>Written with <code>{#id}</code> and <code>%%</code></p>'
                + svg('<!-- drawn by hand --><circle/>')
                + '<pre class="src"><code><!-- source comment --></code></pre>')
        path = self.write(self.docs / 'a.html', page(body=body, head='<!-- head note -->'))
        self.assertEqual(self.issues(path), [])


class TestLegacy(Fixture):

    OLD_BODY = ('<p>Old document</p>\n<!-- v1 note -->\n<pre><code>No language</code></pre>\n<p>%% kept</p>\n'
                '<div class="seq-body"><div class="msg">v1</div></div>')

    def test_v1_document_only_warns_under_legacy(self):
        path = self.write(self.docs / 'a.html', v1page(body=self.OLD_BODY))
        issues = self.issues(path, legacy=True)
        self.assertEqual(self.errors(issues), [])
        self.assertIssue(issues, 'STYLE_MISMATCH', 'warning')
        self.assertIssue(issues, 'ASSET_MISMATCH', 'warning')
        for code in ('CODE_LANG', 'DIRECTIVE_LEFTOVER', 'SEQ_VARS', 'SEQ_ACTORS'):
            self.assertClean(issues, code)

    def test_v1_document_fails_without_legacy(self):
        path = self.write(self.docs / 'a.html', v1page(body=self.OLD_BODY))
        issues = self.issues(path)
        self.assertIssue(issues, 'STYLE_MISMATCH')
        self.assertIssue(issues, 'ASSET_MISMATCH')
        self.assertIssue(issues, 'CODE_LANG')
        self.assertClean(issues, 'DIRECTIVE_LEFTOVER')

    def test_legacy_keeps_integrity_errors(self):
        body = ('<link rel="stylesheet" href="x.css"><a href="missing.html">x</a><a href="#nope">y</a>'
                + svg('<path marker-end="url(#ar)" d="M0 0"/>') + '<p id="d"></p><p id="d"></p>')
        path = self.write(self.docs / 'a.html', v1page(body=body))
        issues = self.issues(path, legacy=True)
        # Broken links, missing anchors and dangling SVG references are the only errors left.
        self.assertEqual(sorted(issue['code'] for issue in self.errors(issues)),
                         ['ANCHOR_MISSING', 'LINK_MISSING', 'SVG_REF'])
        for code in ('EXTERNAL_REF', 'DUP_ID'):
            self.assertIssue(issues, code, 'warning')
        strict = self.issues(path)
        for code in ('EXTERNAL_REF', 'DUP_ID', 'LINK_MISSING', 'ANCHOR_MISSING', 'SVG_REF'):
            self.assertIssue(strict, code)

    def test_v1_highlight_missing_only_warns_under_legacy(self):
        path = self.write(self.docs / 'a.html', v1page(body=code_block('json'), scripts=(V1_SHARED,)))
        self.assertIssue(self.issues(path, legacy=True), 'HIGHLIGHT_MISSING', 'warning')
        self.assertIssue(self.issues(path), 'HIGHLIGHT_MISSING')

    def test_v1_page_with_identical_shared_js_only_warns_about_style(self):
        path = self.write(self.docs / 'a.html', v1page(scripts=(SHARED,)))
        issues = self.issues(path, legacy=True)
        self.assertEqual([issue['code'] for issue in issues if issue['level'] != 'info'],
                         ['STYLE_MISMATCH'])

    def test_unrecognised_old_style_stays_an_error_under_legacy(self):
        path = self.write(self.docs / 'a.html', page(generator='', css='body{color:#000}\n'))
        self.assertIssue(self.issues(path, legacy=True), 'STYLE_MISMATCH')

    def test_theme_control_on_old_page_warns_under_legacy(self):
        path = self.write(self.docs / 'a.html',
                          page(generator='', css='@media (prefers-color-scheme:dark){:root{--x:1}}\n'))
        self.assertIssue(self.issues(path, legacy=True), 'THEME_CONTROL', 'warning')
        self.assertIssue(self.issues(path), 'THEME_CONTROL')

    def test_v2_page_stays_strict_under_legacy(self):
        path = self.write(self.docs / 'a.html', page(body='<p>%% x</p>'))
        self.assertIssue(self.issues(path, legacy=True), 'DIRECTIVE_LEFTOVER')

    def test_old_page_may_link_across_directories_under_legacy(self):
        self.write(self.root / 'parent.html', v1page())
        path = self.write(self.docs / 'a.html', v1page(body='<a href="../parent.html">x</a>'))
        self.assertClean(self.issues(path, legacy=True), 'LINK_MISSING')


class TestMarkdown(Fixture):

    def test_fences_need_a_language(self):
        text = md('# Title', '', FENCE, 'plain', FENCE, '', FENCE + 'json', '{}', FENCE)
        found = self.assertIssue(self.issues(self.write(self.docs / 'a.md', text)), 'MD_FENCE_LANG')
        self.assertTrue(any('line 3' in issue['detail'] for issue in found), found)

    def test_labelled_fences_pass(self):
        text = md('# Title', '', FENCE + 'json', '{}', FENCE, '', FENCE + 'bash', 'curl x', FENCE, '',
                  '~~~text', 'x', '~~~', '', FENCE + 'java loc="A.java:1"', 'x', FENCE, '',
                  TICK * 4 + 'markdown', FENCE, 'inner', FENCE, TICK * 4)
        path = self.write(self.docs / 'a.md', text)
        self.assertClean(self.issues(path), 'MD_FENCE_LANG')

    def test_unclosed_fence_is_reported(self):
        path = self.write(self.docs / 'a.md', md(FENCE + 'json', '{'))
        self.assertIssue(self.issues(path), 'MD_FENCE_LANG')

    def test_fences_only_warn_under_legacy(self):
        path = self.write(self.docs / 'a.md', md(FENCE, 'plain', FENCE))
        issues = self.issues(path, legacy=True)
        self.assertIssue(issues, 'MD_FENCE_LANG', 'warning')
        self.assertEqual(self.errors(issues), [])

    def test_link_targets_must_exist(self):
        missing = 'file:///' + (self.docs / 'nope.html').as_uri()[8:]
        text = md('[Overview](missing.html)', '[With space](<no file.md>)', '', 'See ' + missing)
        path = self.write(self.docs / 'a.md', text)
        self.assertEqual(len(self.assertIssue(self.issues(path), 'MD_LINK_MISSING')), 3)

    def test_existing_links_pass(self):
        self.write(self.docs / 'a.html', page())
        self.write(self.docs / 'b(1).html', page())
        self.write(self.docs / 'b.md', md('# Title'))
        self.write(self.docs / 'my file.md', md('# Title'))
        # Anchors into a Markdown target are only required of v2 pages: here existence is enough.
        text = md('[Overview](a.html)', '[Anchor](a.html#top)', '[Source](b.md#any-anchor)', '', '[Parentheses](b(1).html)',
                  '[With space](<my file.md>)', '[With title](<my file.md> "Title")', '',
                  'file:///' + (self.docs / 'a.html').as_uri()[8:], '',
                  '[External](https://example.com/x)', '[ref]: a.html', '',
                  'Example ' + TICK + '[x](nope.html)' + TICK, '',
                  FENCE + 'text', '[y](nope2.html)', FENCE)
        path = self.write(self.docs / 'a.md', text)
        self.assertEqual(self.issues(path), [])

    def test_anchor_into_html_target_is_checked(self):
        self.write(self.docs / 'a.html', page())
        broken = self.write(self.docs / 'a.md', md('[Overview](a.html#nope)'))
        self.assertIssue(self.issues(broken), 'ANCHOR_MISSING')
        fine = self.write(self.docs / 'b.md', md('[Overview](a.html#top)'))
        self.assertClean(self.issues(fine), 'ANCHOR_MISSING')

    def test_external_images_are_errors(self):
        remote = md('![x](https://e.com/a.png)', '![y](//e.com/b.png)',
                    '<img src="https://e.com/c.png" alt="">')
        path = self.write(self.docs / 'a.md', remote)
        self.assertEqual(len(self.assertIssue(self.issues(path), 'EXTERNAL_REF')), 3)
        local = md('![x](fig.png)', '<img src="fig.png" alt="">')
        path = self.write(self.docs / 'b.md', local)
        self.assertClean(self.issues(path), 'EXTERNAL_REF')

    def test_src_sources_link_against_their_output_directory(self):
        self.write(self.docs / 'a.html', page())
        self.write(self.docs / '_src' / 'a.src.md', md('# Source', '', '[Sequence](a.html)'))
        rows = cd.audit([self.docs], assets_dir=self.assets)
        source = [row for row in rows if row['path'].name == 'a.src.md']
        self.assertEqual(len(source), 1)
        self.assertClean(source[0]['issues'], 'MD_LINK_MISSING')

    def test_directory_mode_checks_html_and_md_only(self):
        self.write(self.docs / 'a.html', page())
        self.write(self.docs / 'b.md', md('# Title'))
        for name in ('x.sql', 'x.py', 'notes.txt'):
            self.write(self.docs / name, 'ignored\n')
        rows = cd.audit([self.docs], assets_dir=self.assets)
        self.assertEqual([row['path'].name for row in rows], ['a.html', 'b.md'])


class TestDaily(Fixture):

    def setUp(self):
        super(TestDaily, self).setUp()
        self.target = self.write(self.docs / 'a.html', page())
        self.link = 'file:///' + self.target.as_uri()[8:]

    def daily(self, *lines):
        return self.write(self.root / '11-24.md', md(*lines))

    def test_daily_link_target_must_exist(self):
        missing = 'file:///' + (self.docs / 'nope.html').as_uri()[8:]
        path = self.daily('- [ ] Task name', '', 'Done', missing)
        self.assertIssue(self.issues(path, daily=True), 'DAILY_LINK_MISSING')

    def test_daily_passes_and_skips_the_fence_rule(self):
        path = self.daily('- [ ] Task name', '\t- [x] v3', '', 'Done', self.link, '', FENCE, 'plain', FENCE)
        self.assertEqual(self.issues(path, daily=True), [])

    def test_daily_anchor_is_checked(self):
        path = self.daily('See ' + self.link + '#nope')
        self.assertIssue(self.issues(path, daily=True), 'ANCHOR_MISSING')

    def test_daily_outside_the_attachment_directory_is_still_checked(self):
        path = self.daily('See ' + self.link)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cd.main([str(self.docs), str(path), '--assets-dir', str(self.assets)])
        self.assertEqual(code, 0)
        self.assertEqual(out.getvalue().splitlines()[-1], 'info: summary: 2 file(s); 0 errors; 0 warnings')


class TestCli(Fixture):

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        argv = [str(arg) for arg in args] + ['--assets-dir', str(self.assets)]
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cd.main(argv)
        return code, out.getvalue()

    def test_json_shape_and_counts(self):
        self.write(self.docs / 'a.html', page())
        self.write(self.docs / 'broken.html', page(css=V1_CSS))
        code, out = self.run_main(self.docs, '--json')
        data = json.loads(out)
        self.assertEqual(code, 1)
        self.assertEqual(set(data), {'errors', 'warnings', 'items'})
        self.assertEqual((data['errors'], data['warnings']), (1, 0))
        self.assertEqual(len(data['items']), 1)
        item = data['items'][0]
        self.assertEqual(set(item), {'level', 'code', 'file', 'detail'})
        self.assertEqual((item['level'], item['code']), ('error', 'STYLE_MISMATCH'))
        self.assertTrue(item['file'].endswith('broken.html'), item)
        self.assertTrue(item['detail'])

    def test_text_lines_and_summary(self):
        self.write(self.docs / 'a.html', page())
        code, out = self.run_main(self.docs / 'a.html')
        lines = out.splitlines()
        self.assertEqual(code, 0)
        self.assertEqual(lines[-1], 'info: summary: 1 file(s); 0 errors; 0 warnings')
        self.assertTrue(lines[0].startswith('info: ') and lines[0].endswith(': ok'), lines)
        broken = self.write(self.docs / 'broken.html', page(body='<a href="nope.html">x</a>'))
        code, out = self.run_main(broken)
        self.assertEqual(code, 1)
        self.assertTrue(out.splitlines()[0].startswith('error: '), out)

    def test_warnings_alone_exit_zero(self):
        body = seq('--n:2', [message('--x0:0;--w:1', 'x' * 40)])
        self.write(self.docs / 'a.html', page(body=body))
        code, out = self.run_main(self.docs / 'a.html')
        self.assertEqual(code, 0)
        self.assertEqual(len([line for line in out.splitlines() if line.startswith('warning: ')]), 1)

    def test_default_assets_directory_is_templates(self):
        self.assertEqual(cd.ASSETS_DIR, SCRIPTS.parent / 'templates')
        self.assertEqual(cd.Assets(cd.ASSETS_DIR).missing(False), [])

    def test_argument_errors(self):
        self.write(self.docs / 'a.html', page())
        self.write(self.docs / 'b.html', page())
        daily = self.write(self.root / '11-24.md', md('- [ ] Task'))
        bare = self.root / 'bare'
        for name in ('_base.css', '_shared.js', '_highlight.js'):
            self.write(bare / name, CSS if name.endswith('.css') else SHARED)
        assets = ['--assets-dir', str(self.assets)]
        cases = (
            [str(self.docs / 'nope.html')] + assets,               # the path does not exist
            [str(self.docs / 'a.html'), str(self.docs / 'b.html')] + assets,  # daily must be Markdown
            [str(self.docs), str(daily), str(self.docs)] + assets,  # three positional arguments
            [str(self.docs), '--legacy', '--assets-dir', str(bare)],  # --legacy needs the v1 stylesheet
        )
        for number, argv in enumerate(cases):
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as raised:
                    cd.main(argv)
            self.assertEqual(raised.exception.code, 2, number)

    def test_real_cli_exit_codes(self):
        old = self.write(self.docs / 'old.html', v1page())
        command = [sys.executable, str(SCRIPTS / 'check_docs.py'), str(old),
                   '--assets-dir', str(self.assets)]
        legacy = subprocess.run(command + ['--legacy'], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.assertEqual((legacy.returncode, legacy.stderr), (0, b''))
        strict = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.assertEqual((strict.returncode, strict.stderr), (1, b''))


class TestSourceConstraints(unittest.TestCase):
    """The rules for the two source files themselves: UTF-8 without BOM, LF, Python 3.8, read-only."""

    SOURCES = (SCRIPTS / 'check_docs.py', SCRIPTS / 'test_check_docs.py')

    def test_utf8_without_bom_and_lf(self):
        for path in self.SOURCES:
            raw = path.read_bytes()
            self.assertFalse(raw.startswith(b'\xef\xbb\xbf'), path.name)
            self.assertNotIn(b'\r\n', raw, path.name)
            raw.decode('utf-8')

    def test_python_38_syntax(self):
        for path in self.SOURCES:
            source = path.read_text(encoding='utf-8')
            ast.parse(source, filename=str(path), feature_version=(3, 8))
            for needle in ('remove' + 'prefix', 'remove' + 'suffix'):
                self.assertNotIn(needle, source, path.name)

    def test_checker_only_reads(self):
        source = (SCRIPTS / 'check_docs.py').read_text(encoding='utf-8')
        for forbidden in ('.write(', '.write_text(', '.write_bytes(', 'open(', 'shutil', 'unlink(',
                          'mkdir(', 'os.remove', 'os.rename'):
            self.assertNotIn(forbidden, source)


if __name__ == '__main__':
    unittest.main()
