"""Read-only checks for drc-document HTML, Markdown, and daily links (stdlib only).

Every rule comes from templates/HTML-CONTRACT.md section 8. The script performs no writes:
it reads the documents under check, the template assets and the link targets, then prints
``error|warning|info: <file>: <detail>`` lines (or JSON with --json) and exits 1 on any error.
"""

import argparse
import collections
import json
import re
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit

GENERATOR_V2 = 'drc-document v2'
ASSETS_DIR = Path(__file__).resolve().parent.parent / 'templates'
MAX_ACTORS = 7
MAX_LABEL = 28
# Languages that make the builder inline _highlight.js: strict for v2 pages, v1 also highlighted shell.
HIGHLIGHT_LANGS = ('json', 'bash')
LEGACY_HIGHLIGHT_LANGS = HIGHLIGHT_LANGS + ('sh', 'shell', 'curl')
# Markdown directives (contract section 5): a comment still naming one of them was never compiled.
DIRECTIVES = frozenset(('kpi', 'track', 'decisions', 'scenarios', 'steps', 'cols', 'seq-legend',
                        'pagebreak', 'anchor'))
# Elements without a closing tag must not land on the open-element stack.
VOID_TAGS = frozenset(('area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta',
                       'param', 'source', 'track', 'wbr'))
# Elements whose text is verbatim content rather than prose: leftovers are not searched inside.
OPAQUE_TAGS = frozenset(('script', 'style', 'pre', 'code', 'textarea'))
MEDIA_TAGS = ('img', 'video', 'audio', 'source', 'track')
EMBED_TAGS = ('iframe', 'embed', 'object')
# Rule 8 needles and the snippet reported for each hit.
LEFTOVERS = (
    ('%%', re.compile(r'%%[^\n]{0,40}')),
    ('<!--', re.compile(r'<!--.{0,60}')),
    ('{#', re.compile(r'\{#[^}\s]{0,40}\}?')),
)
THEME_CSS = (
    ('prefers-color-scheme', 'CSS follows the system appearance (prefers-color-scheme)'),
    ('light-dark(', 'CSS uses light-dark()'),
    ('data-theme', 'CSS contains a data-theme selector'),
)
# What --legacy does to an old document, spelled out once per document in the text report:
# index 0 when the stylesheet is neither current nor v1, index 1 when it is the v1 stylesheet.
LEGACY_NOTES = (
    'Old document: differences from v2 are warnings, but the stylesheet is neither the current _base.css nor the old v1 one, so the style difference stays an error; '
    'v2-only rules are skipped (sequence, code language, leftovers)',
    'Old document: differences from v2 are warnings (broken links, missing anchors and dangling SVG references stay errors); '
    'v2-only rules are skipped (sequence, code language, leftovers)',
)
FENCE_RE = re.compile(r'^ {0,3}(`{3,}|~{3,})(.*)$')
CODE_SPAN_RE = re.compile(r'(`+)(.+?)\1(?!`)')
# Link destination: either <...> as a whole (spaces allowed) or runs of non-space characters
# where one level of balanced parentheses is allowed. The patterns capture the angle-bracket
# form in group 1 and the bare form in group 2; first_value() returns whichever matched.
BARE = r'((?:[^()\s<>]|\([^()\s<>]*\))+)'
DEST = r'(?:<([^<>\n]*)>|' + BARE + ')'
BRACKETS = r'\[(?:[^\[\]]|\[[^\[\]]*\])*\]'
IMAGE_RE = re.compile(r'!' + BRACKETS + r'\(\s*' + DEST)
LINK_RE = re.compile(r'(?<!!)' + BRACKETS + r'\(\s*' + DEST)
LINK_DEF_RE = re.compile(r'^ {0,3}\[[^\]]+\]:\s*' + DEST)
FILE_URL_RE = re.compile(r'file:///' + BARE)
HTML_IMG_RE = re.compile(r'<img\b[^>]*>', re.I)
HTML_SRC_RE = re.compile(r'(?:^|\s)src\s*=\s*(?:"([^"]*)"|\'([^\']*)\'|([^\s>]+))', re.I)
A_TAG_RE = re.compile(r'<a\b([^>]*)>', re.I)
ID_ATTR_RE = re.compile(r'(?:^|\s)id\s*=\s*(?:"([^"]*)"|\'([^\']*)\'|([^\s>]+))', re.I)


def is_remote(url):
    """True for http(s) and protocol-relative URLs."""
    return bool(re.match(r'(?i)^(https?:)?//', url or ''))


def read_text(path):
    """Reads a UTF-8 document, tolerating a BOM; undecodable bytes become U+FFFD."""
    return Path(path).read_bytes().decode('utf-8-sig', errors='replace')


def strip_css_comments(css):
    return re.sub(r'/\*.*?\*/', '', css, flags=re.S)


def strip_js_comments(js):
    js = re.sub(r'/\*.*?\*/', '', js, flags=re.S)
    return re.sub(r'(?<!:)//[^\n]*', '', js)


def same(text, asset):
    """Compares an inlined block with its asset file, ignoring leading/trailing newlines."""
    return asset is not None and text.strip('\n') == asset.strip('\n')


def language_of(*attr_dicts):
    """The language of a language-* class, searching the given attribute dicts in order."""
    for attrs in attr_dicts:
        for name in ((attrs or {}).get('class') or '').split():
            if name.lower().startswith('language-') and len(name) > len('language-'):
                return name[len('language-'):].lower()
    return None


def has_class(attrs, name):
    return name in ((attrs or {}).get('class') or '').split()


def first_value(match):
    """The text of whichever alternative matched in a three-quote-style attribute regex."""
    return next(value for value in match.groups() if value is not None)


def destination(match):
    """The link target of a link match, without the optional title after it."""
    value = first_value(match).strip()
    return re.sub(r'\s+(?:"[^"]*"|\'[^\']*\')\s*$', '', value)


def directive_or_comment(body, whole):
    """Names an uncompiled directive when the comment is one, else a plain leftover comment."""
    words = body.split()
    if words:
        name = words[0].lower().rstrip(':').lstrip('/')
        if name in DIRECTIVES:
            return 'uncompiled directive: %s' % whole
    return 'HTML comment left in the body: %s' % whole


def describe_leftover(needle, snippet):
    snippet = ' '.join(snippet.split())
    if needle == '<!--':
        return directive_or_comment(snippet[4:-4] if snippet.endswith('-->') else snippet[4:], snippet)
    if needle == '%%':
        return '%% comment left in the body: %s' % snippet
    return '{#id} syntax left in the body: %s' % snippet


class Document(HTMLParser):
    """Collects the structural facts behind the rules from one HTML page."""

    def __init__(self, text):
        super().__init__(convert_charrefs=True)
        self.ids = collections.Counter()
        self.markers = set()
        self.hidden_markers = set()
        self.generator = ''
        self.links = []
        self.styles = []
        self.scripts = []
        self.external = []
        self.theme = []
        self.copy_count = 0
        self.code_blocks = []
        self.seq_bodies = []
        self.msgs = []
        self.labels = []
        self.leftovers = []
        self.comments = []
        self.svgs = []
        self.stack = []
        self.in_body = False
        self.opaque = 0
        self.svg_depth = 0
        self.seq_depth = 0
        self.style_parts = None
        self.script_attrs = None
        self.script_parts = None
        self.pre = None
        self.label_stack = []
        self.label_skip = 0
        self.feed(text)
        self.close()

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        classes = (a.get('class') or '').split()
        if a.get('id'):
            self.ids[a['id']] += 1
        if tag == 'meta' and (a.get('name') or '').lower() == 'generator':
            self.generator += ' ' + (a.get('content') or '')
        if tag == 'body':
            self.in_body = True
        if tag == 'a' and a.get('href'):
            self.links.append(a['href'])
        # Rule 2: anything that loads a resource from outside the file.
        source = a.get('src') or (a.get('data') if tag == 'object' else None)
        if tag == 'link':
            self.external.append('<link> element (%s)' % (a.get('href') or 'no href'))
        if tag == 'script' and source:
            self.external.append('<script src="%s">' % source)
        elif tag in EMBED_TAGS and source:
            self.external.append('<%s> loads an external resource: %s' % (tag, source))
        elif tag in MEDIA_TAGS and source and is_remote(source):
            self.external.append('<%s src="%s">' % (tag, source))
        elif tag in ('img', 'source') and is_remote(a.get('srcset')):
            self.external.append('<%s srcset="%s">' % (tag, a.get('srcset')))
        if tag in OPAQUE_TAGS:
            self.opaque += 1
        if tag == 'svg':
            self.svg_depth += 1
            self.svgs.append({'refs': [], 'arrows': 0})
        elif self.svg_depth:
            self._collect_svg_refs(tag, attrs)
        if tag == 'style' and not self.svg_depth:
            self.style_parts = []
        if tag == 'script' and not self.svg_depth:
            self.script_attrs = a
            self.script_parts = []
        if 'seq-body' in classes:
            self.seq_depth += 1
            self.seq_bodies.append(a.get('style') or '')
        elif self.seq_depth and not self.svg_depth:
            if 'msg' in classes:
                self.msgs.append(a)
            if 'lbl' in classes:
                self.labels.append({'text': ''})
                self.label_stack.append(self.labels[-1])
            elif self.label_stack and 'no' in classes:
                # The step number is rendered inside the label but is not label text.
                self.label_skip += 1
        if 'copy' in classes:
            self.copy_count += 1
        if tag == 'pre':
            self.pre = {'pre': a, 'code': None}
            self.code_blocks.append(self.pre)
        elif tag == 'code' and self.pre is not None and self.pre['code'] is None:
            self.pre['code'] = a
        # Rule 3: theme switches.
        if 'data-theme' in a:
            self.theme.append('<%s> carries a data-theme attribute' % tag)
        if a.get('id') == 'theme':
            self.theme.append('a theme control with id="theme" exists')
        if tag == 'marker' and a.get('id'):
            self.markers.add(a['id'])
            if self._hidden(a):
                self.hidden_markers.add(a['id'])
        if tag not in VOID_TAGS:
            self.stack.append({'tag': tag, 'classes': classes, 'attrs': a})

    def _collect_svg_refs(self, tag, attrs):
        """Rule 5: every url(#x) / href="#x" written inside an <svg> must resolve in the page."""
        svg = self.svgs[-1]
        if tag == 'path' and has_class(dict(attrs), 'e'):
            svg['arrows'] += 1
        for name, value in attrs:
            if not value:
                continue
            svg['refs'].extend(re.findall(r'url\(\s*["\']?#([^"\')\s]+)', value))
            if name.lower().endswith('href') and value.startswith('#'):
                svg['refs'].append(value[1:])

    def _hidden(self, attrs):
        """True when the element or any open ancestor is hidden by style or the hidden attribute."""
        for a in [entry['attrs'] for entry in self.stack] + [attrs]:
            if 'display:none' in (a.get('style') or '').replace(' ', '') or 'hidden' in a:
                return True
        return False

    def handle_endtag(self, tag):
        if tag == 'pre':
            self.pre = None
        if tag == 'style' and self.style_parts is not None:
            self.styles.append(''.join(self.style_parts))
            self.style_parts = None
        if tag == 'script' and self.script_parts is not None:
            self.scripts.append({'attrs': self.script_attrs or {}, 'text': ''.join(self.script_parts)})
            self.script_parts = None
        # Close the element together with everything left open inside it.
        index = None
        for i in range(len(self.stack) - 1, -1, -1):
            if self.stack[i]['tag'] == tag:
                index = i
                break
        if index is None:
            return
        for entry in self.stack[index:]:
            if entry['tag'] in OPAQUE_TAGS:
                self.opaque = max(self.opaque - 1, 0)
            elif entry['tag'] == 'svg':
                self.svg_depth = max(self.svg_depth - 1, 0)
            if 'seq-body' in entry['classes']:
                self.seq_depth = max(self.seq_depth - 1, 0)
            if 'lbl' in entry['classes'] and self.label_stack:
                self.label_stack.pop()
            if 'no' in entry['classes']:
                self.label_skip = max(self.label_skip - 1, 0)
        del self.stack[index:]

    def handle_data(self, data):
        if self.style_parts is not None:
            self.style_parts.append(data)
            return
        if self.script_parts is not None:
            self.script_parts.append(data)
            return
        if self.label_stack and not self.label_skip:
            self.label_stack[-1]['text'] += data
        # Rule 8: uncompiled source syntax may not survive into body prose.
        if self.in_body and not self.opaque:
            for needle, pattern in LEFTOVERS:
                found = pattern.search(data)
                if found:
                    self.leftovers.append(describe_leftover(needle, found.group(0)))

    def handle_comment(self, data):
        # Verbatim blocks and inline SVG may legitimately carry comments of their own.
        if self.in_body and not self.opaque and not self.svg_depth and self.script_parts is None:
            self.comments.append(directive_or_comment(data, ' '.join(data.split())))


class Reporter(object):
    """Collects the diagnostics of one document, dropping exact duplicates."""

    def __init__(self):
        self.items = []

    def add(self, level, code, detail):
        item = {'level': level, 'code': code, 'detail': detail}
        if item not in self.items:
            self.items.append(item)


def local_target(source, href, base=None):
    """Resolves a local href to (absolute target, fragment); None for anything non-local.

    ``base`` overrides the directory relative paths resolve against. Markdown sources kept in a
    ``_src`` folder are compiled into their parent, so their links resolve against the parent.
    """
    parts = urlsplit(href.strip())
    if parts.scheme and parts.scheme != 'file':
        return None
    if parts.netloc and parts.netloc != 'localhost':
        return None
    raw = unquote(parts.path)
    if re.match(r'^/[A-Za-z]:/', raw):
        raw = raw[1:]
    target = Path(raw) if raw else source
    if raw and not target.is_absolute():
        target = (Path(base) if base is not None else source.parent) / target
    return target.resolve(), unquote(parts.fragment)


def anchor_set(target, cache):
    """Fragments a link may point at in ``target``: ids for HTML, <a id> for Markdown, else None."""
    key = str(target)
    if key not in cache:
        suffix = target.suffix.lower()
        if suffix in ('.html', '.htm'):
            cache[key] = set(Document(read_text(target)).ids)
        elif suffix == '.md':
            ids = set()
            for attrs in A_TAG_RE.findall(read_text(target)):
                found = ID_ATTR_RE.search(attrs)
                if found:
                    ids.add(first_value(found))
            cache[key] = ids
        else:
            cache[key] = None
    return cache[key]


def check_links(path, hrefs, reporter, missing_code, cache, base_dir=None, same_dir=False,
                md_anchors=False):
    """Rule 4: local link targets exist (in the same directory when asked) and anchors resolve.

    Anchors into a Markdown target (<a id>) are only required of v2 pages; Markdown deliverables
    and the daily note keep the old behaviour of existence plus anchors into HTML targets.
    """
    folder = Path(base_dir if base_dir is not None else path.parent).resolve()
    for href in sorted(set(hrefs)):
        try:
            local = local_target(path, href, base_dir)
            if local is None:
                continue
            target, anchor = local
            if not target.exists():
                reporter.add('error', missing_code, 'link target does not exist: %s' % href)
                continue
            if same_dir and not urlsplit(href.strip()).scheme and target.parent != folder:
                reporter.add('error', missing_code, 'link target must be in the same directory as this document: %s' % href)
            if anchor and target.is_file():
                if target.suffix.lower() == '.md' and not md_anchors:
                    continue
                anchors = anchor_set(target, cache)
                if anchors is not None and anchor not in anchors:
                    reporter.add('error', 'ANCHOR_MISSING', 'anchor does not exist: %s' % href)
        except (ValueError, OSError) as exc:
            reporter.add('error', missing_code, 'link cannot be resolved: %s (%s)' % (href, exc))


def scan_markdown(text):
    """Splits Markdown into (fences without a language, link targets, image sources).

    Fenced code is skipped so that examples inside it are not taken for links; inline code spans
    are dropped for the same reason. Fences come back as (line number, reason) pairs.
    """
    fences = []
    links = []
    images = []
    fence = None
    for number, line in enumerate(text.splitlines(), 1):
        mark = FENCE_RE.match(line)
        if fence is not None:
            if (mark and mark.group(1)[0] == fence[0] and len(mark.group(1)) >= fence[1]
                    and not mark.group(2).strip()):
                fence = None
            continue
        if mark:
            if not mark.group(2).split():
                fences.append((number, ': fence has no language'))
            fence = (mark.group(1)[0], len(mark.group(1)), number)
            continue
        rest = CODE_SPAN_RE.sub('', line)
        defined = LINK_DEF_RE.match(rest)
        if defined:
            links.append(destination(defined))
        for image in IMAGE_RE.finditer(rest):
            images.append(first_value(image).strip())
        rest = IMAGE_RE.sub('', rest)
        for link in LINK_RE.finditer(rest):
            links.append(destination(link))
        rest = LINK_RE.sub('', rest)
        links.extend(match.group(0) for match in FILE_URL_RE.finditer(rest))
        for tag in HTML_IMG_RE.findall(rest):
            source = HTML_SRC_RE.search(tag)
            if source:
                images.append(first_value(source))
    if fence is not None:
        fences.append((fence[2], ': fence opened here is never closed'))
    return fences, links, images


def check_markdown(path, daily, legacy, cache):
    """Markdown deliverables (fences, links, images) or the daily note (file:/// links only)."""
    reporter = Reporter()
    fences, links, images = scan_markdown(read_text(path))
    if not daily:
        for number, why in fences:
            reporter.add('warning' if legacy else 'error', 'MD_FENCE_LANG', 'line %d%s' % (number, why))
        for source in images:
            if is_remote(source):
                reporter.add('error', 'EXTERNAL_REF', 'remote image: %s' % source)
    base = path.parent.parent if path.parent.name == '_src' else None
    missing = 'DAILY_LINK_MISSING' if daily else 'MD_LINK_MISSING'
    check_links(path, links, reporter, missing, cache, base_dir=base)
    return reporter.items


def check_html(path, assets, legacy, cache):
    """Rules 1-8 for a v2 page; old documents keep rules 1-5 and skip what only v2 defines."""
    reporter = Reporter()
    doc = Document(read_text(path))

    # Page kind: v2 is declared by the generator meta. A page inlining the current stylesheet
    # without that meta is a broken v2 build; anything else is a historical document.
    style_ok = len(doc.styles) == 1 and same(doc.styles[0], assets.css)
    if GENERATOR_V2 in doc.generator:
        kind = 'v2'
    elif style_ok and not same(assets.css, assets.legacy_css):
        kind = 'v2'
        reporter.add('error', 'STYLE_MISMATCH',
                     'stylesheet is the current _base.css but <meta name="generator" content="%s"> is missing' % GENERATOR_V2)
    else:
        kind = 'old'
    historical = kind == 'old' and legacy
    # The v1 stylesheet is the only recognised historical style. Under --legacy the differences
    # of an old document are warnings, except broken links, missing anchors and dangling SVG
    # references; a stylesheet that is neither current nor v1 stays an error.
    recognised = any(same(css, assets.legacy_css) for css in doc.styles)
    level = 'warning' if historical else 'error'
    if historical:
        reporter.add('info', 'LEGACY', LEGACY_NOTES[recognised])

    # Rule 1: one <style> equal to _base.css, one _shared.js, _highlight.js exactly when needed.
    if not style_ok:
        if len(doc.styles) != 1:
            detail = 'expected exactly one <style> block, found %d' % len(doc.styles)
        else:
            only = doc.styles[0]
            if recognised:
                detail = 'stylesheet is the old v1 _base.css, not the current templates/_base.css'
            elif only.replace('\r\n', '\n') == (assets.css or '').replace('\r\n', '\n'):
                detail = 'stylesheet differs from _base.css only in line endings (LF expected); inline it verbatim'
            else:
                detail = 'stylesheet matches neither templates/_base.css nor the old v1 legacy/_base.v1.css; inline it verbatim'
        if kind == 'old' and not legacy:
            detail += ' (add --legacy for a historical audit)'
        reporter.add('warning' if historical and recognised else 'error', 'STYLE_MISMATCH', detail)
    inline = [script for script in doc.scripts if not script['attrs'].get('src')]
    shared = [script for script in inline if same(script['text'], assets.shared)]
    highlight = [script for script in inline if same(script['text'], assets.highlight)]
    if len(shared) != 1:
        detail = 'expected exactly one inlined _shared.js; blocks matching the current file: %d' % len(shared)
        if not shared and any(same(script['text'], assets.legacy_shared) for script in inline):
            detail += ' (the inlined script is the old v1 _shared.js)'
        reporter.add(level, 'ASSET_MISMATCH', detail)
    languages = []
    for block in doc.code_blocks:
        if kind == 'v2':
            languages.append(language_of(block['code']))
        else:
            languages.append(language_of(block['code'], block['pre']))
    wanted = HIGHLIGHT_LANGS if kind == 'v2' else LEGACY_HIGHLIGHT_LANGS
    if any(name in wanted for name in languages):
        if len(highlight) != 1:
            reporter.add(level, 'HIGHLIGHT_MISSING',
                         'page has json/bash code blocks; expected exactly one inlined _highlight.js, blocks matching the current file: %d'
                         % len(highlight))
    elif highlight:
        reporter.add(level, 'ASSET_MISMATCH', 'page has no json/bash code block; _highlight.js must not be inlined')
    if doc.copy_count and len(shared) != 1:
        reporter.add(level, 'ASSET_MISMATCH', '.copy buttons depend on _shared.js, which the page does not inline')

    # Rules 2-5: every finding is an error unless the page is historical under --legacy;
    # broken links, missing anchors and dangling SVG references stay errors even then.
    # Rule 2: zero external dependencies.
    for css in doc.styles:
        clean = strip_css_comments(css)
        if re.search(r'@import\b', clean):
            reporter.add(level, 'EXTERNAL_REF', 'CSS contains @import')
        found = re.search(r'url\(\s*["\']?(?:https?:)?//[^)]*\)?', clean, re.I)
        if found:
            reporter.add(level, 'EXTERNAL_REF', 'CSS references an external resource: %s' % found.group(0))
    for item in doc.external:
        reporter.add(level, 'EXTERNAL_REF', 'external dependency: %s' % item)

    # Rule 3: fixed light, no theme control and no theme preference storage.
    for css in doc.styles:
        clean = strip_css_comments(css)
        for needle, detail in THEME_CSS:
            if needle in clean:
                reporter.add(level, 'THEME_CONTROL', detail)
    for detail in doc.theme:
        reporter.add(level, 'THEME_CONTROL', detail)
    for script in doc.scripts:
        js = strip_js_comments(script['text'])
        for needle in ('prefers-color-scheme', 'light-dark(', 'data-theme'):
            if needle in js:
                reporter.add(level, 'THEME_CONTROL', 'inline script contains %s' % needle)
        for key in re.findall(r'\b(?:localStorage|sessionStorage)\.(?:getItem|setItem|removeItem)'
                              r'\(\s*["\']([^"\']+)["\']', js):
            if 'theme' in key.lower():
                reporter.add(level, 'THEME_CONTROL', 'inline script reads or writes a theme preference: %s' % key)

    # Rule 4: relative links stay in the same directory and their anchors exist.
    check_links(path, doc.links, reporter, 'LINK_MISSING', cache, same_dir=(kind == 'v2'),
                md_anchors=(kind == 'v2'))

    # Rule 5: ids are unique; every reference written inside an <svg> resolves in the page.
    for name, count in sorted(doc.ids.items()):
        if count > 1:
            reporter.add(level, 'DUP_ID', 'id occurs %d times: %s' % (count, name))
    for index, svg in enumerate(doc.svgs, 1):
        for ref in sorted(set(svg['refs'])):
            if ref not in doc.ids:
                reporter.add('error', 'SVG_REF', '<svg> %d references a missing id: #%s' % (index, ref))
            elif ref in doc.hidden_markers:
                reporter.add('error', 'SVG_REF', '<svg> %d references a hidden marker: #%s' % (index, ref))
    # v1 convention: arrows are drawn by the stylesheet, so a CSS url(#x) needs a visible marker
    # as soon as one <svg> actually contains arrows.
    if any(svg['arrows'] for svg in doc.svgs):
        refs = set()
        for css in doc.styles:
            refs.update(re.findall(r'url\(\s*["\']?#([^"\')\s]+)', strip_css_comments(css)))
        for ref in sorted(refs):
            if ref not in doc.markers:
                reporter.add('error', 'SVG_REF', 'arrow marker missing: url(#%s)' % ref)
            elif ref in doc.hidden_markers:
                reporter.add('error', 'SVG_REF', 'arrow marker hidden: url(#%s)' % ref)

    if kind == 'v2':
        # Rule 6: sequence figures.
        for index, style in enumerate(doc.seq_bodies, 1):
            count = re.search(r'--n\s*:\s*(\d+)', style)
            if not count:
                reporter.add('error', 'SEQ_VARS', '.seq-body %d lacks --n' % index)
            elif int(count.group(1)) > MAX_ACTORS:
                reporter.add('error', 'SEQ_ACTORS', 'sequence diagram %d has %s participants, more than %d'
                             % (index, count.group(1), MAX_ACTORS))
        for attrs in doc.msgs:
            style = attrs.get('style') or ''
            missing = []
            if not re.search(r'--x0\s*:', style):
                missing.append('--x0')
            if not re.search(r'--w\s*:', style) and 'self' not in (attrs.get('class') or '').split():
                missing.append('--w')
            if missing:
                reporter.add('error', 'SEQ_VARS', '.msg lacks %s' % ' and '.join(missing))
        for label in doc.labels:
            text = ' '.join(label['text'].split())
            if len(text) > MAX_LABEL:
                reporter.add('warning', 'SEQ_LABEL', 'sequence label has %d characters, more than %d: %s'
                             % (len(text), MAX_LABEL, text[:40]))

    # Rule 7: every pre > code names its language; copy buttons need _shared.js.
    # An old page is only held to it when --legacy was not given.
    if kind == 'v2' or not legacy:
        for index, block in enumerate(doc.code_blocks, 1):
            if has_class(block['pre'], 'src'):
                continue
            if block['code'] is None:
                reporter.add('error', 'CODE_LANG', 'code block %d: <pre> without <code>' % index)
            elif languages[index - 1] is None:
                reporter.add('error', 'CODE_LANG', 'code block %d: <code> lacks a language-* class' % index)

    if kind == 'v2':
        # Rule 8: nothing uncompiled survives into the body.
        for detail in doc.leftovers + doc.comments:
            reporter.add('error', 'DIRECTIVE_LEFTOVER', detail)
    return reporter.items


class Assets(object):
    """Template files a v2 page must inline verbatim, read once per run."""

    def __init__(self, directory):
        self.directory = Path(directory)
        self.css = self._read('_base.css')
        self.shared = self._read('_shared.js')
        self.highlight = self._read('_highlight.js')
        self.legacy_css = self._read('legacy', '_base.v1.css')
        self.legacy_shared = self._read('legacy', '_shared.v1.js')

    def _read(self, *parts):
        try:
            return read_text(self.directory.joinpath(*parts))
        except OSError:
            return None

    def missing(self, legacy):
        """Asset files the run needs but cannot read."""
        names = ['_base.css', '_shared.js', '_highlight.js']
        if legacy:
            names.append('legacy/_base.v1.css')
        return [self.directory / name for name in names
                if self._read(*name.split('/')) is None]


def audit(targets, daily=None, assets_dir=None, legacy=False):
    """Checks every document under ``targets`` (files or directories); returns the result rows."""
    assets = Assets(assets_dir or ASSETS_DIR)
    cache = {}
    files = set()
    for target in targets:
        found = sorted(target.rglob('*')) if target.is_dir() else [target]
        files.update(p for p in found if p.is_file() and p.suffix.lower() in ('.html', '.md'))
    if daily is not None:
        files.add(daily)
    daily_key = daily.resolve() if daily is not None else None
    rows = []
    for path in sorted(files, key=lambda p: str(p).lower()):
        is_daily = daily_key is not None and path.resolve() == daily_key
        if path.suffix.lower() == '.html':
            issues = check_html(path, assets, legacy, cache)
        else:
            issues = check_markdown(path, is_daily, legacy, cache)
        rows.append({'path': path, 'issues': issues})
    return rows


def counts(rows):
    errors = sum(issue['level'] == 'error' for row in rows for issue in row['issues'])
    warnings = sum(issue['level'] == 'warning' for row in rows for issue in row['issues'])
    return errors, warnings


def format_text(rows):
    lines = []
    for row in rows:
        if any(issue['level'] != 'info' for issue in row['issues']):
            for issue in row['issues']:
                lines.append('%s: %s: %s' % (issue['level'], row['path'], issue['detail']))
        else:
            lines.append('info: %s: ok' % row['path'])
    errors, warnings = counts(rows)
    lines.append('info: summary: %d file(s); %d errors; %d warnings' % (len(rows), errors, warnings))
    return '\n'.join(lines)


def format_json(rows):
    errors, warnings = counts(rows)
    items = [{'level': issue['level'], 'code': issue['code'], 'file': str(row['path']),
              'detail': issue['detail']}
             for row in rows for issue in row['issues'] if issue['level'] != 'info']
    return json.dumps({'errors': errors, 'warnings': warnings, 'items': items},
                      ensure_ascii=False, indent=2)


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, 'reconfigure'):
            stream.reconfigure(encoding='utf-8', newline='\n')
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('paths', nargs='+', type=Path, metavar='PATH',
                        help='output directory or a single HTML/Markdown file; an optional second positional argument is a Markdown note that references these documents')
    parser.add_argument('--legacy', action='store_true',
                        help='historical audit: differences between an old document and v2 are warnings (except a stylesheet that is neither current nor v1) and v2-only rules are skipped; '
                             'broken links, missing anchors and dangling SVG references stay errors')
    parser.add_argument('--json', action='store_true',
                        help='print {"errors","warnings","items":[{"level","code","file","detail"}]}')
    parser.add_argument('--assets-dir', type=Path, default=ASSETS_DIR,
                        help='directory holding _base.css, _shared.js, _highlight.js and legacy/_base.v1.css'
                             '(default: ../templates next to the script directory)')
    args = parser.parse_args(argv)
    if len(args.paths) > 2:
        parser.error('at most two positional arguments: <output directory or file> [<note.md>]; run several files one at a time')
    for target in args.paths:
        if not target.exists():
            parser.error('path does not exist: %s' % target)
    daily = args.paths[1] if len(args.paths) == 2 else None
    if daily is not None and not (daily.is_file() and daily.suffix.lower() == '.md'):
        parser.error('the second positional argument must be a Markdown note file: %s' % daily)
    unreadable = Assets(args.assets_dir).missing(args.legacy)
    if unreadable:
        parser.error('asset files missing: %s' % ', '.join(str(path) for path in unreadable))
    rows = audit(args.paths[:1], daily, args.assets_dir, args.legacy)
    if not rows:
        parser.error('no HTML/Markdown documents found: %s' % args.paths[0])
    print(format_json(rows) if args.json else format_text(rows))
    return 1 if counts(rows)[0] else 0


if __name__ == '__main__':
    raise SystemExit(main())
