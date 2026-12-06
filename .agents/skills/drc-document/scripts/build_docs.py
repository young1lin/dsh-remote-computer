#!/usr/bin/env python3
"""Build single-file, offline HTML pages from Markdown sources (drc-document v2).

Markdown is the source of truth; every HTML page is a compiled artifact. The
structural contract shared with the style sheet and the checker lives in
templates/HTML-CONTRACT.md: change that file first, then this script.

Standard library only, Python 3.8+.
"""

import argparse
import datetime
import html
import os
import re
import sys

SKILL_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TEMPLATE_DIR = os.path.join(SKILL_DIR, 'templates')
EXAMPLES_DIR = os.path.join(TEMPLATE_DIR, 'examples')
GENERATOR = 'drc-document v2'

DOCSETS = {
    'overview': 'Requirements overview',
    'sequence': 'Sequence diagram',
    'review': 'Completeness review',
    'design': 'Design overview',
    'page': 'Document',
}
DOCSET_SUFFIX = ('-overview.html', '-sequence.html', '-review.html', '-design.html')
INFER_LABELS = (('overview', 'Overview'), ('sequence', 'Sequence'), ('frontend', 'Frontend integration'), ('review', 'Review'))
FRONT_MATTER_KEYS = ('title', 'lead', 'eyebrow', 'docset', 'phase', 'chips', 'docs', 'updated')

CALLOUTS = ('note', 'tip', 'important', 'warning', 'caution')
CALLOUT_TITLES = {'note': 'Note', 'tip': 'Tip', 'important': 'Important', 'warning': 'Warning', 'caution': 'Blocking risk'}
TABLE_DIRECTIVES = {'kpi': 2, 'track': 4, 'decisions': 6, 'scenarios': 5}

VERDICTS = {'holds': 'Holds', 'partly': 'Partly holds', 'broken': 'Broken', 'unchecked': 'Unchecked', 'planned': 'Planned'}
EVIDENCE_KEYS = ('loc', 'verdict', 'hl', 'from', 'title')
ACTOR_SYSTEMS = ('client', 'server', 'service', 'gateway', 'db', 'queue')
MAX_ACTORS = 7
MAX_LABEL = 28


class Log(object):
    """Collects diagnostics in document order and prints them on demand."""

    def __init__(self):
        self.items = []

    def error(self, name, line, message):
        self.items.append(('error', name, line or 0, message))

    def warning(self, name, line, message):
        self.items.append(('warning', name, line or 0, message))

    @property
    def has_error(self):
        return any(item[0] == 'error' for item in self.items)

    def dump(self):
        for kind, name, line, message in self.items:
            print('%s:%d: %s: %s' % (name, line, kind, message))
        errors = sum(1 for item in self.items if item[0] == 'error')
        print('%d error(s), %d warning(s)' % (errors, len(self.items) - errors))


class Source(object):
    """One Markdown source and everything derived from it."""

    def __init__(self, name, text, out_path):
        self.name = name
        self.text = text
        self.out_path = out_path
        self.out_name = os.path.basename(out_path)
        self.meta = {}
        self.blocks = []
        self.entries = []
        self.docset = ''
        self.title = ''
        self.updated = ''
        self.ids = ['top', 'main']  # ids the page skeleton owns; custom ids must not reuse them
        self.figures = 0
        self.legends = 0
        self.needs_highlight = False


def read_text(path):
    # Tolerate a BOM and any line ending: parsing always works on "\n".
    with open(path, 'r', encoding='utf-8-sig', newline='') as handle:
        return handle.read().replace('\r\n', '\n').replace('\r', '\n')


def write_text(path, text):
    with open(path, 'w', encoding='utf-8', newline='\n') as handle:
        handle.write(text)


def esc(text):
    return html.escape(text, quote=False)


def attr(text):
    return html.escape(text, quote=True)


def leading_spaces(text):
    return len(text) - len(text.lstrip(' '))


# ---------------------------------------------------------------------------
# Front matter
# ---------------------------------------------------------------------------

FM_KEY = re.compile(r'^([A-Za-z][A-Za-z0-9_-]*):\s*(.*)$')
FM_DOC = re.compile(r'^-\s*([A-Za-z][A-Za-z0-9_-]*)\s*:\s*\[([^\]]*)\]\s*$')


def split_front_matter(src, log):
    """Split `---` front matter from the body; returns (body_lines, first_line_number)."""
    lines = src.text.split('\n')
    if not lines or lines[0].strip() != '---':
        return lines, 1
    close = None
    for index in range(1, len(lines)):
        if lines[index].strip() == '---':
            close = index
            break
    if close is None:
        log.error(src.name, 1, 'front matter has no closing ---')
        return lines, 1
    meta = {}
    index = 1
    while index < close:
        stripped = lines[index].strip()
        number = index + 1
        if not stripped:
            index += 1
            continue
        match = FM_KEY.match(stripped)
        if not match:
            log.error(src.name, number, 'front matter supports key: value lines only: %s' % stripped)
            index += 1
            continue
        key, value = match.group(1), match.group(2).strip()
        if key in meta:
            log.error(src.name, number, 'duplicate front matter key: %s' % key)
        if key not in FRONT_MATTER_KEYS:
            log.warning(src.name, number, 'unrecognised front matter key: %s' % key)
        if key == 'docs':
            entries = []
            index += 1
            while index < close and lines[index].strip().startswith('-'):
                entry = FM_DOC.match(lines[index].strip())
                if not entry:
                    log.error(src.name, index + 1, 'docs entries must be written as "- key: [file name, label]": %s' % lines[index].strip())
                else:
                    parts = entry.group(2).split(',', 1)
                    label = parts[1].strip() if len(parts) > 1 and parts[1].strip() else parts[0].strip()
                    entries.append((entry.group(1), parts[0].strip(), label))
                index += 1
            meta[key] = entries
            continue
        meta[key] = value
        index += 1
    src.meta = meta
    return lines, close + 2


# ---------------------------------------------------------------------------
# Block parsing
# ---------------------------------------------------------------------------

FENCE = re.compile(r'^(`{3,}|~{3,})\s*(.*)$')
HEADING = re.compile(r'^(#{1,6})\s+(.*?)\s*#*$')
HEADING_ID = re.compile(r'\s*\{#([A-Za-z][A-Za-z0-9_.:-]*)\}\s*$')
LIST_ITEM = re.compile(r'^([-*+]|\d{1,9}[.)])(\s+)(.*)$')
ORDERED = re.compile(r'^\d{1,9}[.)]$')
ANCHOR = re.compile(r'^<a\s+id="([\w.:-]+)"\s*>\s*</a>$')
RULE = re.compile(r'^(---+|\*\*\*+|___+)$')
TABLE_SEP = re.compile(r'^\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?$')
ATTR = re.compile(r'([A-Za-z_][\w-]*)="([^"]*)"|(\S+)')
LANG = re.compile(r'^[A-Za-z0-9_+-]*$')
DIRECTIVE_WORD = re.compile(r'^([a-z][a-z0-9-]*|/[a-z][a-z0-9-]*)')
DIRECTIVE = re.compile(r'^([a-z][a-z0-9-]*|/[a-z][a-z0-9-]*)(?:\s*:\s*(.*))?$')
ANCHOR_ID = re.compile(r'^[A-Za-z][\w.:-]*$')
CALLOUT_HEAD = re.compile(r'^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*(.*)$', re.I)
TASK = re.compile(r'^\[( |x|X)\]\s+(.*)$')
HL_RANGE = re.compile(r'^\d+(?:-\d+)?$')


def starts_block(lines, index):
    stripped = lines[index].strip()
    if not stripped:
        return True
    if stripped[0] in '`~' and FENCE.match(stripped):
        return True
    if stripped.startswith('<!--') or ANCHOR.match(stripped) or HEADING.match(stripped) or RULE.match(stripped):
        return True
    if LIST_ITEM.match(stripped) or stripped.startswith('>'):
        return True
    if stripped.startswith('|') and index + 1 < len(lines) and TABLE_SEP.match(lines[index + 1]):
        return True
    return False


def read_comment(lines, index):
    """Collect one HTML comment; returns (content, closed, next_index)."""
    text = lines[index].strip()
    start = text.index('<!--') + 4
    end = text.find('-->', start)
    if end >= 0:
        rest = text[end + 3:].strip()
        if rest:
            lines[index] = rest
            return text[start:end], True, index
        return text[start:end], True, index + 1
    parts = [text[start:]]
    index += 1
    while index < len(lines):
        position = lines[index].find('-->')
        if position >= 0:
            parts.append(lines[index][:position])
            rest = lines[index][position + 3:].strip()
            if rest:
                lines[index] = rest
                return '\n'.join(parts), True, index
            return '\n'.join(parts), True, index + 1
        parts.append(lines[index])
        index += 1
    return '\n'.join(parts), False, index


def directive_block(content, src, number, log):
    """Turn a comment into a directive block, or None when it is plain prose."""
    content = content.strip()
    if not content:
        return None
    first = content.split('\n', 1)[0].strip()
    if not DIRECTIVE_WORD.match(first):
        return None
    match = DIRECTIVE.match(first)
    if not match:
        log.error(src.name, number, 'unrecognised directive: %s' % DIRECTIVE_WORD.match(first).group(1))
        return None
    if '\n' in content:
        log.error(src.name, number, 'a directive must fit on one line: %s' % match.group(1))
        return None
    name, arg = match.group(1), (match.group(2) or '').strip()
    if name in ('kpi', 'track', 'decisions', 'scenarios', 'steps', 'seq-legend', 'pagebreak', '/cols'):
        if arg:
            log.error(src.name, number, '%s takes no argument' % name)
        return ('directive', name, '', number)
    if name == 'cols':
        if arg not in ('2', '3'):
            log.error(src.name, number, 'cols must be 2 or 3')
            return ('directive', name, '2', number)
        return ('directive', name, arg, number)
    if name == 'anchor':
        if not ANCHOR_ID.match(arg):
            log.error(src.name, number, 'anchor id must start with a letter and contain only letters, digits, - _ . :')
            return None
        return ('directive', name, arg, number)
    log.error(src.name, number, 'unrecognised directive: %s' % name)
    return None


def parse_info(info, src, number, log):
    """Split a fence info string into (language, quoted attributes, bare flags)."""
    lang, attrs, flags = '', {}, []
    for quoted, value, bare in ATTR.findall(info):
        if quoted:
            attrs[quoted] = value
        elif not lang and LANG.match(bare):
            lang = bare
        else:
            flags.append(bare)
    if not lang and info.strip():
        log.warning(src.name, number, 'fence has no language; rendered as text')
    return lang, attrs, flags


def evidence_block(lang, text, attrs, flags, src, number, log):
    """Validate the attributes of an evidence fence; returns the block."""
    verdict = attrs.get('verdict', 'unchecked')
    if verdict not in VERDICTS:
        log.error(src.name, number, 'verdict must be one of holds / partly / broken / unchecked / planned')
        verdict = 'unchecked'
    first = 1
    if 'from' in attrs:
        if not attrs['from'].isdigit() or int(attrs['from']) < 1:
            log.error(src.name, number, 'from must be an integer line number >= 1')
        else:
            first = int(attrs['from'])
    hits = set()
    for token in attrs.get('hl', '').split(','):
        token = token.strip()
        if not token:
            continue
        if not HL_RANGE.match(token):
            log.error(src.name, number, 'hl must be real line numbers such as 12-14,20')
            continue
        bounds = [int(part) for part in token.split('-')]
        hits.update(range(bounds[0], bounds[-1] + 1))
    for flag in flags:
        if flag != 'open':
            log.error(src.name, number, 'unknown evidence block flag: %s (only open is recognised)' % flag)
    for key in attrs:
        if key not in EVIDENCE_KEYS:
            log.warning(src.name, number, 'unrecognised evidence block attribute: %s' % key)
    if 'title' not in attrs:
        log.warning(src.name, number, 'evidence block lacks title (state the claim this evidence supports)')
    if 'loc' not in attrs:
        log.warning(src.name, number, 'evidence block lacks loc (write file:line)')
    data = {'verdict': verdict, 'first': first, 'loc': attrs.get('loc', ''), 'title': attrs.get('title') or attrs.get('loc', '')}
    return ('evidence', lang, text, data, hits, first, 'open' in flags, number)


def read_fence(lines, index, base, src, log):
    """Collect a fenced code block; returns (block, next_index)."""
    raw = lines[index]
    opening = FENCE.match(raw.strip())
    fence_char = opening.group(1)[0]
    fence_len = len(opening.group(1))
    number = base + index
    indent = leading_spaces(raw)
    lang, attrs, flags = parse_info(opening.group(2), src, number, log)
    if not re.match(r'[A-Za-z][\w+.\-]*', opening.group(2).strip()):
        log.warning(src.name, number, 'fence has no language; rendered as text')
    body = []
    index += 1
    closed = False
    while index < len(lines):
        stripped = lines[index].strip()
        if len(stripped) >= fence_len and stripped == fence_char * len(stripped):
            closed = True
            index += 1
            break
        line = lines[index]
        body.append(line[indent:] if line[:indent].strip() == '' else line.strip())
        index += 1
    if not closed:
        log.error(src.name, number, 'code block has no closing fence')
    text = '\n'.join(body)
    if text:
        text += '\n'
    if lang in ('mermaid', 'seq'):
        return ('seq', text, number), index
    if lang == 'svg':
        return ('svg', text, attrs, number), index
    if any(key in attrs for key in EVIDENCE_KEYS):
        return evidence_block(lang, text, attrs, flags, src, number, log), index
    return ('code', lang, text, number), index


def read_list(lines, index, base, src, log):
    """Collect a bullet or ordered list; returns (block, next_index)."""
    first = LIST_ITEM.match(lines[index].strip())
    indent = leading_spaces(lines[index])
    ordered = bool(ORDERED.match(first.group(1)))
    start = int(first.group(1)[:-1]) if ordered else 1
    delimiter = first.group(1)[-1]

    def same_kind(match):
        """True when a list item continues this list (same kind and, for numbers, same delimiter)."""
        return bool(match) and bool(ORDERED.match(match.group(1))) == ordered and (not ordered or match.group(1)[-1] == delimiter)
    content_indent = indent + len(first.group(1)) + len(first.group(2))
    items = []
    current = None
    count = len(lines)
    while index < count:
        raw = lines[index]
        stripped = raw.strip()
        if not stripped:
            nxt = index + 1
            while nxt < count and not lines[nxt].strip():
                nxt += 1
            if nxt >= count:
                index = nxt
                break
            up = lines[nxt]
            inside = leading_spaces(up) >= content_indent
            sibling = leading_spaces(up) == indent and same_kind(LIST_ITEM.match(up.strip()))
            if current is not None and (inside or sibling):
                current[0].append('')
                index += 1
                continue
            index = nxt
            break
        here = leading_spaces(raw)
        item = LIST_ITEM.match(stripped)
        if here == indent and same_kind(item):
            current = [[item.group(3)], base + index]
            items.append(current)
            index += 1
            continue
        if current is None:
            break
        if here > indent:
            current[0].append(raw[content_indent:] if here >= content_indent else stripped)
            index += 1
            continue
        if item or starts_block(lines, index):
            break
        current[0].append(stripped)
        index += 1
    parsed = []
    for text_lines, number in items:
        blocks = parse_blocks(text_lines, number, src, log)
        if blocks and blocks[0][0] == 'p':
            task = TASK.match(blocks[0][1])
            if task:
                # A leading checkbox becomes its own block; the rest stays a paragraph.
                blocks = [('task', task.group(1).lower() == 'x', task.group(2))] + blocks[1:]
        parsed.append((blocks, number))
    return (('ol' if ordered else 'ul'), parsed, start, base + index - 1), index

# ---------------------------------------------------------------------------
# Tables, quotes, paragraphs and the block loop
# ---------------------------------------------------------------------------

def split_row(text):
    """Split one table row on unescaped pipes, ignoring pipes inside code spans."""
    text = text.strip()
    if text.startswith('|'):
        text = text[1:]
    if text.endswith('|') and not text.endswith('\\|'):
        text = text[:-1]
    cells, buffer, ticks, index = [], [], 0, 0
    while index < len(text):
        char = text[index]
        if char == '\\' and index + 1 < len(text) and text[index + 1] in '|\\':
            buffer.append(text[index + 1])
            index += 2
            continue
        if char == '`':
            run = len(text[index:]) - len(text[index:].lstrip('`'))
            if ticks == 0:
                ticks = run
            elif ticks == run:
                ticks = 0
            buffer.append('`' * run)
            index += run
            continue
        if char == '|' and ticks == 0:
            cells.append(''.join(buffer).strip())
            buffer = []
        else:
            buffer.append(char)
        index += 1
    cells.append(''.join(buffer).strip())
    return cells


def read_table(lines, index, base, src, log):
    header = split_row(lines[index])
    number = base + index
    width = len(header)
    index += 2
    rows = []
    while index < len(lines) and lines[index].strip().startswith('|'):
        cells = split_row(lines[index])
        if len(cells) > width:
            log.warning(src.name, base + index, 'table row has %d column(s) more than the header; extra columns dropped' % (len(cells) - width))
        rows.append((cells + [''] * width)[:width])
        index += 1
    return ('table', width, header, rows, number), index


def read_quote(lines, index, base, src, log):
    """Collect a blockquote, or an alert when the first line is [!NOTE] and friends."""
    inner = []
    number = base + index
    while index < len(lines) and lines[index].strip().startswith('>'):
        text = lines[index].lstrip()[1:]
        if text.startswith(' '):
            text = text[1:]
        inner.append(text)
        index += 1
    head = CALLOUT_HEAD.match(inner[0].strip())
    if head:
        blocks = parse_blocks(inner[1:], number + 1, src, log)
        return ('callout', head.group(1).lower(), head.group(2).strip(), blocks, number), index
    return ('quote', parse_blocks(inner, number, src, log), number), index


def read_paragraph(lines, index, base, src, log):
    collected = [lines[index].lstrip()]
    number = base + index
    index += 1
    while index < len(lines) and not starts_block(lines, index):
        collected.append(lines[index].lstrip())
        index += 1
    collected[-1] = collected[-1].rstrip()
    return ('p', '\n'.join(collected), number), index


def parse_blocks(lines, base, src, log):
    """Parse container lines into blocks; base is the 1-based number of lines[0]."""
    blocks = []
    index = 0
    count = len(lines)
    while index < count:
        stripped = lines[index].strip()
        number = base + index
        if not stripped:
            index += 1
            continue
        if stripped.startswith('<!--'):
            content, closed, index = read_comment(lines, index)
            if not closed:
                log.error(src.name, number, 'HTML comment is not closed (missing -->)')
            directive = directive_block(content, src, number, log)
            if directive:
                blocks.append(directive)
            continue
        anchor = ANCHOR.match(stripped)
        if anchor:
            blocks.append(('anchor', anchor.group(1), number))
            index += 1
            continue
        heading = HEADING.match(stripped)
        if heading:
            blocks.append(('h', len(heading.group(1)), heading.group(2), number))
            index += 1
            continue
        if RULE.match(stripped):
            blocks.append(('hr', number))
            index += 1
            continue
        if FENCE.match(stripped):
            block, index = read_fence(lines, index, base, src, log)
            blocks.append(block)
            continue
        if LIST_ITEM.match(stripped):
            block, index = read_list(lines, index, base, src, log)
            blocks.append(block)
            continue
        if stripped.startswith('>'):
            block, index = read_quote(lines, index, base, src, log)
            blocks.append(block)
            continue
        if stripped.startswith('|') and index + 1 < count and TABLE_SEP.match(lines[index + 1]):
            block, index = read_table(lines, index, base, src, log)
            blocks.append(block)
            continue
        block, index = read_paragraph(lines, index, base, src, log)
        blocks.append(block)
    return blocks


# ---------------------------------------------------------------------------
# Inline formatting
# ---------------------------------------------------------------------------

PLACEHOLDER = '\x00'
HIDDEN = '\x04'
HARD_BREAK = '\x03'
ESCAPED_CHAR = re.compile(r'\\([\\`*_{}\[\]()#+\-.!~=|>])')
CODE_SPAN = re.compile(r'(?<!`)(`+)(?!`)(.+?)(?<!`)\1(?!`)', re.S)
IMAGE = re.compile(r'!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)')
LINK = re.compile(r'\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)')
AUTOLINK = re.compile(r'&lt;((?:https?://|file:///)[^&\s]+)&gt;')
LOC = re.compile(r'^[\w./\\-]+\.[A-Za-z0-9]+:\d+(?:-\d+)?$')


def inline(text, note=None, loc=False):
    """Render inline Markdown; code spans are parked so the later rules cannot touch them."""
    spans, hidden = [], []

    def keep(match):
        code = match.group(2)
        if len(code) > 1 and code[0] == ' ' and code[-1] == ' ' and code.strip():
            code = code[1:-1]
        klass = ' class="loc"' if loc and LOC.match(code.strip()) else ''
        spans.append('<code%s>%s</code>' % (klass, esc(code)))
        return '%s%d%s' % (PLACEHOLDER, len(spans) - 1, PLACEHOLDER)

    def hide(match):
        hidden.append(match.group(1))
        return '%s%d%s' % (HIDDEN, len(hidden) - 1, HIDDEN)

    def image(match):
        if note:
            note('images are not supported (single file); rendered as text: %s' % match.group(2))
        return '<code>%s (%s)</code>' % (match.group(1), match.group(2))

    def anchor(url, label):
        url = url.replace('"', '&quot;')
        extra = ' rel="noopener"' if url.startswith(('http://', 'https://')) else ''
        return '<a href="%s"%s>%s</a>' % (url, extra, label)

    def link(match):
        return anchor(match.group(2), match.group(1))

    text = CODE_SPAN.sub(keep, text)
    text = ESCAPED_CHAR.sub(hide, text)
    text = re.sub(r'[ ]{2,}\n', HARD_BREAK, text)
    text = text.replace('\\\n', HARD_BREAK)
    text = esc(text)
    text = IMAGE.sub(image, text)
    text = AUTOLINK.sub(lambda m: anchor(m.group(1), m.group(1)), text)
    text = LINK.sub(link, text)
    text = re.sub(r'\*\*(?=\S)(.+?)(?<=\S)\*\*', r'<strong>\1</strong>', text)
    text = re.sub(r'(?<![\w\\])__(?=\S)(.+?)(?<=\S)__(?!\w)', r'<strong>\1</strong>', text)
    text = re.sub(r'(?<!\*)\*(?!\s)(.+?)(?<!\s)\*(?!\*)', r'<em>\1</em>', text)
    text = re.sub(r'(?<![\w_])_(?!\s)([^_\n]+?)(?<!\s)_(?![\w_])', r'<em>\1</em>', text)
    text = re.sub(r'~~(?=\S)(.+?)(?<=\S)~~', r'<del>\1</del>', text)
    text = re.sub(r'==(?=\S)(.+?)(?<=\S)==', r'<mark>\1</mark>', text)
    for index, char in enumerate(hidden):
        text = text.replace('%s%d%s' % (HIDDEN, index, HIDDEN), esc(char))
    for index, snippet in enumerate(spans):
        text = text.replace('%s%d%s' % (PLACEHOLDER, index, PLACEHOLDER), snippet)
    return text.replace(HARD_BREAK, '<br>')


def plain(text):
    """Strip inline Markdown down to plain text (titles, contents, aria labels)."""
    text = HEADING_ID.sub('', text)
    text = CODE_SPAN.sub(lambda m: m.group(2).strip(), text)
    text = IMAGE.sub(lambda m: m.group(1), text)
    text = LINK.sub(lambda m: m.group(1), text)
    text = ESCAPED_CHAR.sub(lambda m: m.group(1), text)
    for mark in ('**', '~~', '==', '`'):
        text = text.replace(mark, '')
    text = re.sub(r'(?<![\w_])_(?!\s)([^_]+?)(?<!\s)_(?![\w_])', r'\1', text)
    return re.sub(r'\s+', ' ', text.replace('*', '')).strip()


def cell(text, note=None):
    """Table cell: like inline(), but a literal <br> is a line break."""
    return inline(re.sub(r'<br\s*/?>', HARD_BREAK, text, flags=re.I), note)


def note_for(page, log, number):
    return lambda message: log.warning(page.name, number, message)


# ---------------------------------------------------------------------------
# Directives, title and the document set
# ---------------------------------------------------------------------------

def resolve(block, pending, src, log):
    """Apply the directives waiting in front of a block to that block."""
    for _, name, arg, number in pending:
        if name in TABLE_DIRECTIVES:
            wanted = TABLE_DIRECTIVES[name]
            if block[0] != 'table':
                log.error(src.name, number, '%s must be followed by a %d-column table, but another block follows' % (name, wanted))
            elif block[1] != wanted:
                log.error(src.name, number, '%s must be followed by a %d-column table, but the table has %d columns' % (name, wanted, block[1]))
            else:
                block = (name,) + block[1:]
        elif name == 'steps':
            if block[0] != 'ol':
                log.error(src.name, number, 'steps must be followed by an ordered list (1. 2. 3.), but another block follows')
            else:
                block = ('steps',) + block[1:]
    return block


def apply_directives(blocks, src, log):
    """Attach directives to the block that follows them and lay out cols regions."""
    out, pending, cols = [], [], None

    def close_cols():
        out.append(('cols', cols[0], cols[1], cols[2]))

    for block in blocks:
        if block[0] == 'directive':
            name, arg, number = block[1], block[2], block[3]
            if name == 'cols':
                if cols is not None:
                    log.error(src.name, number, 'cols regions cannot nest')
                elif pending:
                    log.error(src.name, pending[0][3], 'directive has no block to act on')
                else:
                    cols = [int(arg), [], number]
                continue
            if name == '/cols':
                if cols is None:
                    log.error(src.name, number, 'stray <!-- /cols -->')
                else:
                    if pending:
                        log.error(src.name, pending[0][3], 'directive has no block to act on')
                        pending = []
                    close_cols()
                    cols = None
                continue
            if name in ('anchor', 'seq-legend', 'pagebreak'):
                block = (name, arg, number)
            else:
                pending.append(block)
                continue
        if pending:
            block = resolve(block, pending, src, log)
            pending = []
        if cols is not None:
            if block[0] == 'h' and block[1] <= 3:
                log.error(src.name, block[3], 'cols region is not closed (missing <!-- /cols -->)')
                close_cols()
                cols = None
            else:
                # A level 4-6 heading opens a card; other blocks join the open cell.
                if block[0] == 'h':
                    cols[1].append([block])
                elif cols[1] and cols[1][-1][0][0] == 'h':
                    cols[1][-1].append(block)
                else:
                    cols[1].append([block])
                continue
        out.append(block)
    if cols is not None:
        log.error(src.name, cols[2], 'cols region is not closed (missing <!-- /cols -->)')
        close_cols()
    if pending:
        log.error(src.name, pending[0][3], 'directive has no block to act on')
    return out


def prepare(src, log, fallback_updated, override):
    """Front matter, title, blocks and directives for one source."""
    lines, start = split_front_matter(src, log)
    docset = src.meta.get('docset', '').strip()
    if not docset:
        log.error(src.name, 1, 'front matter lacks docset')
    elif docset not in DOCSETS:
        log.error(src.name, 1, 'unknown docset: %s (choose from %s)' % (docset, ' / '.join(DOCSETS)))
    src.docset = docset if docset in DOCSETS else 'page'
    src.updated = override or src.meta.get('updated', '').strip() or fallback_updated
    title = src.meta.get('title', '').strip()
    kept = []
    # Body lines start after the closing ---; keep their real line numbers.
    for block in parse_blocks(lines[start - 1:], start, src, log):
        # The first level-1 heading is the title when front matter has none;
        # a heading equal to the title is dropped.
        if block[0] == 'h' and block[1] == 1:
            text = plain(HEADING_ID.sub('', block[2]))
            if not title or text == title:
                title = title or text
                continue
        kept.append(block)
    if not title:
        log.error(src.name, 1, 'no title: front matter lacks title and the body has no level-1 heading')
        title = '(untitled)'
    src.title = title
    src.blocks = apply_directives(kept, src, log)


def docset_entries(src, out_dir, future, log):
    """Explicit front matter wins; otherwise infer the four-piece set from the output name."""
    docs = src.meta.get('docs')
    if docs is not None:
        entries = []
        for key, target, label in docs:
            if target not in future and not os.path.exists(os.path.join(out_dir, target)):
                log.warning(src.name, 1, 'document set file does not exist: %s' % target)
            entries.append((key, target, label))
        return entries
    stem = src.out_name
    for suffix in DOCSET_SUFFIX:
        if stem.endswith(suffix) and len(stem) > len(suffix):
            stem = stem[:-len(suffix)]
            break
    else:
        return []
    entries = []
    for key, label in INFER_LABELS:
        target = '%s-%s.%s' % (stem, key, 'md' if key == 'frontend' else 'html')
        if target in future or os.path.exists(os.path.join(out_dir, target)):
            entries.append((key, target, label))
    return entries


def register_id(page, log, ident, number):
    if ident in page.ids:
        log.error(page.name, number, 'duplicate anchor: %s' % ident)
    page.ids.append(ident)


# ---------------------------------------------------------------------------
# Sequence diagrams (Mermaid sequenceDiagram subset -> CSS grid rows)
# ---------------------------------------------------------------------------

SEQ_ACTOR = re.compile(r'^(participant|actor)\s+([A-Za-z_][\w\-.]*)\s*(?:as\s+(\S(?:.*?\S)?))?\s*$', re.I)
# The source actor is lazy and the longest arrow is tried first, so P-->A is not read as actor "P-".
SEQ_MSG = re.compile(r'^([A-Za-z_][\w\-.]*?)\s*(-->>|-->|->>|->)\s*([A-Za-z_][\w\-.]*)\s*:\s*(.*?)\s*$', re.S)
SEQ_NOTE = re.compile(r'^note\s+(over|left\s+of|right\s+of)\s+([A-Za-z_][\w\-.]*(?:\s*,\s*[A-Za-z_][\w\-.]*)*)\s*:\s*(.*?)\s*$', re.I | re.S)
SEQ_FRAME = re.compile(r'^(alt|opt|loop|break|par|critical)\s+(.*?)\s*$', re.I)
SEQ_BRANCH = re.compile(r'^(else|and|option)\b\s*(.*?)\s*$', re.I)
SEQ_SYS = re.compile(r'^%%\s*sys\s*:\s*(.*?)\s*$', re.I)
SEQ_TITLE = re.compile(r'^%%\s*title\s*:\s*(.*?)\s*$', re.I)
SEQ_BRANCHES = {'alt': 'else', 'par': 'and', 'critical': 'option'}


class Sequence(object):
    """Parser state for one diagram; rows nest through open frames."""

    def __init__(self, page, log):
        self.page, self.log = page, log
        self.actors, self.systems, self.title = [], {}, ''
        self.rows, self.stack, self.aria = [], [], []

    def slot(self, name, number):
        for index, (ident, _) in enumerate(self.actors):
            if ident == name:
                return index
        self.log.error(self.page.name, number, 'undeclared participant: %s (declare it first with participant %s as Display name)' % (name, name))
        self.actors.append((name, name))
        return len(self.actors) - 1

    def target(self):
        if self.stack:
            return self.stack[-1][3][-1]
        return self.rows

    def parse(self, text, base):
        for offset, raw in enumerate(text.split('\n')):
            number = base + offset + 1
            line = raw.strip()
            if not line:
                continue
            found = SEQ_SYS.match(line)
            if found:
                for pair in found.group(1).split(','):
                    name, _, system = pair.strip().partition('=')
                    if system.strip() not in ACTOR_SYSTEMS:
                        self.log.error(self.page.name, number, 'unknown participant colour: %s (choose from %s)' % (system.strip(), ' / '.join(ACTOR_SYSTEMS)))
                    else:
                        self.systems[name.strip()] = system.strip()
                continue
            found = SEQ_TITLE.match(line)
            if found:
                self.title = found.group(1).strip()
                continue
            if line.startswith('%%'):
                continue
            low = line.lower()
            if low == 'sequencediagram' or low.split(' ')[0] in ('autonumber', 'activate', 'deactivate'):
                continue
            found = SEQ_ACTOR.match(line)
            if found:
                name, label = found.group(2), (found.group(3) or found.group(2)).strip()
                if any(ident == name for ident, _ in self.actors):
                    self.log.error(self.page.name, number, 'participant declared twice: %s' % name)
                else:
                    self.actors.append((name, label))
                continue
            found = SEQ_NOTE.match(line)
            if found:
                names = [part.strip() for part in found.group(2).split(',')]
                self.target().append(('note', re.sub(r'\s+', '', found.group(1).lower()),
                                      [self.slot(name, number) for name in names], found.group(3).strip(), number))
                continue
            found = SEQ_MSG.match(line)
            if found:
                self.target().append(('msg', self.slot(found.group(1), number), self.slot(found.group(3), number),
                                      found.group(4).strip(), found.group(2), number))
                continue
            found = SEQ_FRAME.match(line)
            if found:
                frame = ('frame', found.group(1).lower(), found.group(2).strip(), [[]], [found.group(2).strip()], number)
                self.target().append(frame)
                self.stack.append(frame)
                continue
            found = SEQ_BRANCH.match(line)
            if found:
                if not self.stack:
                    self.log.error(self.page.name, number, '%s outside any frame (alt / par / critical must come first)' % found.group(1).lower())
                else:
                    frame = self.stack[-1]
                    if SEQ_BRANCHES.get(frame[1]) != found.group(1).lower():
                        self.log.error(self.page.name, number, 'inside a %s frame use %s, got %s' % (frame[1], SEQ_BRANCHES.get(frame[1], 'end'), found.group(1).lower()))
                    frame[3].append([])
                    frame[4].append((found.group(1).lower(), found.group(2).strip()))
                continue
            if low == 'end':
                if self.stack:
                    self.stack.pop()
                else:
                    self.log.error(self.page.name, number, 'stray end')
                continue
            self.log.error(self.page.name, number, 'unsupported sequence syntax: %s' % line)
        for frame in self.stack:
            self.log.error(self.page.name, frame[5], 'frame is not closed (missing end): %s' % frame[1])
        if not self.actors:
            self.log.error(self.page.name, base, 'the sequence diagram declares no participant')
        elif len(self.actors) > MAX_ACTORS:
            self.log.error(self.page.name, base, 'more than %d participants (%d now); split the diagram' % (MAX_ACTORS, len(self.actors)))


def seq_rows(nodes, seq, out, indent):
    """Emit the rows of one nesting level; messages are numbered across the whole diagram."""
    count = len(seq.actors)
    labels = [label for _, label in seq.actors]
    for node in nodes:
        if node[0] == 'msg':
            _, a, b, text, arrow, number = node
            seq.number += 1
            classes = ['msg']
            if arrow in ('-->>', '-->'):
                classes.append('ret')
            if b < a:
                classes.append('rtl')
            if arrow in ('->', '-->'):
                classes.append('open')
            if text.startswith('[New] '):
                classes.append('new')
                text = text[6:]
            if len(text) > MAX_LABEL:
                seq.log.warning(seq.page.name, number, 'label longer than %d characters (%d now): %s' % (MAX_LABEL, len(text), text))
            if a == b:
                classes.append('self')
                out.append('%s<div class="xrow tall"><div class="%s" style="--x0:%d"><span class="lbl"><b class="no">%d</b>%s</span></div></div>'
                            % (indent, ' '.join(classes), a, seq.number, esc(text)))
                seq.aria.append('%d %s self-call %s' % (seq.number, labels[a], text))
                continue
            x0, width = min(a, b), abs(a - b)
            if x0 == 0:
                classes.append('edge-l')
            if x0 + width == count - 1:
                classes.append('edge-r')
            out.append('%s<div class="xrow"><div class="%s" style="--x0:%d;--w:%d"><span class="lbl"><b class="no">%d</b>%s</span></div></div>'
                        % (indent, ' '.join(classes), x0, width, seq.number, esc(text)))
            seq.aria.append('%d %s to %s %s' % (seq.number, labels[a], labels[b], text))
        elif node[0] == 'note':
            side, x0 = node[1], min(node[2])
            width = max(node[2]) - x0 + 1
            klass = 'xnote'
            if side == 'leftof' and x0 > 0:
                klass += ' side l'
            elif side == 'rightof' and x0 < count - 1:
                klass += ' side r'
            out.append('%s<div class="xrow"><div class="%s" style="--x0:%d;--w:%d"><span>%s</span></div></div>'
                        % (indent, klass, x0, width, esc(node[3])))
            seq.aria.append('Note %s' % node[3])
        else:
            _, kind, text, branches, marks = node[:5]
            out.append('%s<div class="xframe">' % indent)
            out.append('%s  <div class="xtab"><b>%s</b>%s</div>' % (indent, kind, esc(text)))
            for position, branch in enumerate(branches):
                if position:
                    out.append('%s  <div class="xdiv"><b>%s</b>%s</div>' % (indent, marks[position][0], esc(marks[position][1])))
                seq_rows(branch, seq, out, indent + '  ')
            out.append('%s</div>' % indent)


def render_seq(block, page, log):
    text, number = block[1], block[2]
    seq = Sequence(page, log)
    seq.number = 0
    seq.parse(text, number)
    page.figures += 1
    register_id(page, log, 'fig-%d' % page.figures, number)
    rows = []
    seq_rows(seq.rows, seq, rows, '    ')
    count = len(seq.actors)
    aria = 'Sequence diagram: participants %s; %s' % (', '.join(label for _, label in seq.actors), '; '.join(seq.aria))
    out = ['<figure class="figure seq" id="fig-%d">' % page.figures,
           '<figcaption><b>Figure %d</b>%s</figcaption>' % (page.figures, ' ' + esc(seq.title) if seq.title else ''),
           '<div class="scroll">',
           '<div class="seq-body" style="--n:%d" role="img" aria-label="%s">' % (count, attr(aria)),
           '  <div class="actors">']
    for name, label in seq.actors:
        system = seq.systems.get(name)
        out.append('    <div class="actor%s"><b>%s</b></div>' % (' ' + system if system else '', esc(label)))
    out.append('  </div>')
    out.append('  <div class="stage">')
    out.append('    ' + ''.join('<i class="life" style="--i:%d"></i>' % index for index in range(count)))
    out.extend(rows)
    out.extend(['  </div>', '</div>', '</div>', '</figure>'])
    return '\n'.join(out)


# ---------------------------------------------------------------------------
# SVG figures (hand-drawn state machines and architecture sketches)
# ---------------------------------------------------------------------------

SVG_STRIP = re.compile(r'<(script|style|foreignObject)\b[^>]*>.*?</\1\s*>', re.I | re.S)
SVG_LEFTOVER = re.compile(r'<(script|foreignObject)\b', re.I)
SVG_EVENT = re.compile(r'''\s+on[a-zA-Z]+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)''')
SVG_HREF = re.compile(r'''\s(xlink:)?href\s*=\s*("([^"]*)"|'([^']*)')''', re.I)
SVG_ROOT = re.compile(r'<svg\b([^>]*)>', re.I | re.S)
SVG_ID = re.compile(r'\bid\s*=\s*"([^"]+)"')


def render_svg(block, page, log):
    text, attrs, number = block[1], block[2], block[3]
    caption = attrs.get('caption', '').strip()
    svg = SVG_STRIP.sub('', text.strip())
    root = SVG_ROOT.search(svg)
    closing = svg.lower().rfind('</svg>')
    if not root or root.start() != 0 or closing < 0 or svg[closing + 6:].strip():
        log.error(page.name, number, 'an SVG fence may hold only one <svg>...</svg> element')
        return ''
    if SVG_LEFTOVER.search(svg):
        log.error(page.name, number, 'SVG has an unclosed <script> / <foreignObject>; cannot sanitise it safely')
    svg = SVG_EVENT.sub('', svg)
    svg = SVG_HREF.sub(lambda m: m.group(0) if (m.group(3) or m.group(4) or '').startswith('#') else '', svg)
    page.figures += 1
    prefix = 'fig%d-' % page.figures
    seen = []
    for ident in SVG_ID.findall(svg):
        if ident in seen:
            log.error(page.name, number, 'duplicate id inside the SVG: %s' % ident)
        else:
            seen.append(ident)
    # Rewrite ids with a per-figure prefix so several figures cannot collide.
    for ident in sorted(set(seen), key=len, reverse=True):
        edge = r'(?![\w.\-])'
        svg = svg.replace('id="%s"' % ident, 'id="%s"' % (prefix + ident))
        svg = re.sub(r'url\(#' + re.escape(ident) + r'\)' + edge, lambda m, new=prefix + ident: 'url(#' + new + ')', svg)
        svg = re.sub(r'(xlink:)?href\s*=\s*"#' + re.escape(ident) + '"' + edge,
                     lambda m, new=prefix + ident: (m.group(1) or '') + 'href="#' + new + '"', svg)
        register_id(page, log, prefix + ident, number)
    head = root.group(1)
    extra = ''
    has_label = bool(re.search(r'\saria-label\s*=', head))
    if not re.search(r'\srole\s*=', head):
        extra += ' role="img"'
    if not has_label:
        # The caption names the image for screen readers; the figure number is the fallback.
        extra += ' aria-label="%s"' % (attr(caption) if caption else 'Figure %d' % page.figures)
    # Re-read the root tag after sanitising so the splice offset is still valid.
    svg = '<svg' + SVG_ROOT.search(svg).group(1) + extra + '>' + svg[SVG_ROOT.search(svg).end():]
    if not caption:
        log.warning(page.name, number, 'SVG fence lacks caption' + ('' if has_label else ', nor aria-label (screen readers only get the figure number)'))
    figure = '<figure class="figure"><div class="scroll">%s</div>%s</figure>' % (
        svg, '<figcaption>%s</figcaption>' % esc(caption) if caption else '')
    return figure


# ---------------------------------------------------------------------------
# Rendering
# ---------------------------------------------------------------------------

LEGEND = ('<div class="legend"><span><i class="lg solid"></i>Request</span><span><i class="lg dash"></i>Return</span>'
          '<span><i class="lg open"></i>Async / open arrow</span><span><i class="lg new"></i>New / planned</span>'
          '<span><b class="no">1</b>Step number, keyed to the explanation table below the figure</span></div>')
STEP_TAG = re.compile(r'\s*\[(Implemented|Planned|Blocked)\]\s*$', re.I)
STEP_STATES = {'planned': ('is-plan', '<span class="pill warn">Planned</span>'),
               'implemented': ('is-done', '<span class="pill ok">Implemented</span>'),
               'blocked': ('is-blocked', '<span class="pill bad">Blocked</span>')}
STEP_HEAD = re.compile(r'^\*\*(.+?)\*\*\s*(?::\s*|\s+—\s+|\s*—\s*)?(.*)$', re.S)
STEP_PLAIN = re.compile(r'^(.+?):\s*(.*)$', re.S)
DONE_WORDS = ('done', 'complete', 'finished', 'implemented')
CURRENT_WORDS = ('current', 'running', 'in progress', 'blocked', 'paused')
# A negated done word ("not done", "incomplete", "unimplemented") stays later, as the source did.
NEGATED = re.compile(r'\b(?:not|never|pending|to be|to-be)\b|\b(?:un|in)\w*(?:done|complete|finished|implemented)')
PERCENT = re.compile(r'^\s*(\d+(?:\.\d+)?)\s*(?:%|/\s*(\d+(?:\.\d+)?))?\s*$')
OPTION_SPLIT = re.compile(r'\s*(?:;|<br\s*/?>)\s*(?=\([A-Za-z]\))', re.I)
OPTION_LETTER = re.compile(r'^\(([A-Za-z])\)\s*(.*)$', re.S)
DECIDED = re.compile(r'^[Dd]ecided\s*([A-Za-z])$')
SCN_HEAD = re.compile(r'^(\S+)\s*(.*)$', re.S)


def format_percent(value):
    text = '%.1f' % value
    return text[:-2] if text.endswith('.0') else text


def track_state(text):
    low = text.lower()
    if NEGATED.search(low):
        return 'later'
    if any(word in low for word in DONE_WORDS):
        return 'done'
    if any(word in low for word in CURRENT_WORDS):
        return 'current'
    return 'later'


def percent(text):
    found = PERCENT.match(text)
    if not found:
        return 0.0
    value = float(found.group(1))
    if found.group(2):
        total = float(found.group(2))
        return 0.0 if total == 0 else value / total * 100.0
    return value


def parse_options(text):
    """'(a) One;(b) Two' -> [['a', 'One'], ['b', 'Two']]; letters default to a, b, c by position."""
    text = re.sub(r'\s+', ' ', text.strip())
    if not text:
        return []
    parts = [part for part in OPTION_SPLIT.split(text) if part.strip()]
    if not any(OPTION_LETTER.match(part.strip()) for part in parts):
        parts = [part for part in re.split(r'\s*;\s*|<br\s*/?>', text, flags=re.I) if part.strip()]
    options = []
    for part in parts:
        found = OPTION_LETTER.match(part.strip())
        if found:
            options.append([found.group(1).lower(), found.group(2).strip()])
        else:
            options.append([chr(ord('a') + len(options)), part.strip()])
    return options


def render_kpi(block, page, log):
    note = note_for(page, log, block[4])
    out = ['<div class="kpis">']
    for cells in block[3]:
        out.append('<div class="kpi"><b>%s</b><span>%s</span></div>' % (inline(cells[0], note), cell(cells[1], note)))
    out.append('</div>')
    return '\n'.join(out)


def render_track(block, page, log):
    note = note_for(page, log, block[4])
    out = ['<ol class="track">']
    for cells in block[3]:
        state = track_state(cells[2])
        out.append('<li class="%s"><b class="id">%s</b><span class="name">%s</span><span class="bar"><i style="width:%s%%"></i></span>'
                   '<span class="count">%s</span></li>' % (state, inline(cells[0], note), inline(cells[1], note),
                                                          format_percent(percent(cells[3])), inline(cells[3], note)))
    out.append('</ol>')
    return '\n'.join(out)


def render_decisions(block, page, log):
    note = note_for(page, log, block[4])
    number = block[4]
    out = ['<div class="decisions" data-decisions>']
    pending_any = False
    for position, cells in enumerate(block[3], 1):
        qno, question, why, options_text, recommended, status = cells
        qid = plain(qno).strip().lower() or 'q%d' % position
        if not qno.strip():
            log.warning(page.name, number, 'decision %d has no Q number; id falls back to %s' % (position, qid))
        register_id(page, log, qid, number)
        found = DECIDED.match(status.strip())
        pick = found.group(1).lower() if found else ''
        recommended = plain(recommended).strip().lower()
        options = parse_options(cell_plain(options_text))
        if pick and pick not in [option[0] for option in options]:
            log.warning(page.name, number, '%s: the status names option %s, which is not in the options column' % (qid.upper(), pick))
        if not pick and recommended and recommended not in [option[0] for option in options]:
            log.warning(page.name, number, '%s: the recommended %s is not in the options column' % (qid.upper(), recommended))
        out.append('  <div class="decision%s" id="%s">' % (' is-decided' if pick else '', attr(qid)))
        pill = ('<span class="pill ok">%s</span>' % esc(status.strip())) if pick else '<span class="pill warn">Pending</span>'
        out.append('    <div class="d-head"><span class="qno">%s</span><b>%s</b>%s</div>'
                   % (esc(plain(qno).strip().upper()), inline(question_plain(question), note), pill))
        if why.strip():
            out.append('    <p class="d-why">%s</p>' % cell(why, note))
        out.append('    <div class="d-opts">')
        for letter, text in options:
            klass, tail = 'opt', ''
            if pick:
                if letter == pick:
                    klass += ' is-pick'
            elif recommended and letter == recommended:
                klass += ' is-rec'
                tail = '<i class="rec">Recommended</i>'
            state = ' disabled checked' if pick and letter == pick else (' disabled' if pick else '')
            out.append('      <label class="%s"><input type="radio" name="%s" value="%s"%s>'
                       '<span class="k">%s</span><span class="tx">%s</span>%s</label>'
                       % (klass, attr(qid), letter, state, letter, cell(text, note), tail))
        out.append('    </div>')
        out.append('  </div>')
        pending_any = pending_any or not pick
    if pending_any:
        out.append('  <div class="d-foot no-print">')
        out.append('    <button class="btn" type="button" data-copy-decisions>Copy my picks</button>')
        out.append('    <button class="btn ghost" type="button" data-reset-decisions>Restore recommendations</button>')
        out.append('    <span class="d-hint" aria-live="polite">Pick, then copy and paste the reply back into the chat; no pick = as recommended.</span>')
        out.append('  </div>')
    out.append('</div>')
    return '\n'.join(out)


def question_plain(text):
    # The question column is a short title: markup is kept but line breaks are not.
    return re.sub(r'\s+', ' ', text.strip())


def cell_plain(text):
    return text


def render_scenarios(block, page, log):
    note = note_for(page, log, block[4])
    out = ['<div class="scns">']
    for position, cells in enumerate(block[3], 1):
        scene = cells[0]
        found = HEADING_ID.search(scene)
        ident = found.group(1) if found else 'scn-%d' % position
        register_id(page, log, ident, block[4])
        label = HEADING_ID.sub('', scene).strip()
        head = SCN_HEAD.match(label)
        code, name = (head.group(1), head.group(2)) if head else ('', label)
        status = cells[4].strip().lower()
        # Negated forms are matched first: English spells "not executed" with the done word inside.
        if any(word in status for word in ('not executed', 'not run', 'not verified', 'unverified', 'pending', 'to be')):
            pill = '<span class="pill warn">%s</span>' % esc(cells[4].strip())
        elif any(word in status for word in ('failed', 'not passed', 'blocked')):
            pill = '<span class="pill bad">%s</span>' % esc(cells[4].strip())
        elif any(word in status for word in ('passed', 'executed', 'verified')):
            pill = '<span class="pill ok">%s</span>' % esc(cells[4].strip())
        elif cells[4].strip():
            pill = '<span class="pill mut">%s</span>' % esc(cells[4].strip())
        else:
            pill = '<span class="pill mut">Not executed</span>'
        out.append('  <details class="scn" id="%s"%s>' % (attr(ident), ' open' if position == 1 else ''))
        out.append('    <summary><b>%s</b><span>%s</span>%s</summary>' % (esc(code), inline(name, note), pill))
        out.append('    <dl class="scn-body">')
        for term, value in zip(('Preconditions', 'Steps', 'Expected checks'), cells[1:4]):
            out.append('      <dt>%s</dt><dd>%s</dd>' % (term, cell(value, note)))
        out.append('    </dl>')
        out.append('  </details>')
    out.append('</div>')
    return '\n'.join(out)


def render_step(blocks, page, log, position, number):
    note = note_for(page, log, number)
    state, pill, text = '', '', ''
    if blocks and blocks[0][0] == 'p':
        text = blocks[0][1]
        blocks = blocks[1:]
        found = STEP_TAG.search(text)
        if found:
            state, pill = STEP_STATES[found.group(1).lower()]
            text = text[:found.start()] + text[found.end():]
    # Bold title first; otherwise the text before the first colon or dash is the title.
    head = STEP_HEAD.match(text.strip()) or STEP_PLAIN.match(text.strip())
    title, description = (head.group(1).strip(), head.group(2).strip()) if head else (text.strip(), '')
    body = ['<b>%s</b>' % inline(title, note)] if title else []
    if description:
        body.append('<p>%s</p>' % inline(description, note, loc=True))
    body.extend(render_block(part, page, log) for part in blocks)
    if pill:
        body.append(pill)
    return '<li class="step%s"><span class="no">%d</span><div class="sb">%s</div></li>' % (
        ' ' + state if state else '', position, '\n'.join(body))


def render_list(block, page, log):
    kind, items, start = block[0], block[1], block[2]
    tag = 'ol' if kind in ('ol', 'steps') else 'ul'
    opener = '<ol class="steps">' if kind == 'steps' else '<%s%s>' % (tag, ' start="%d"' % start if tag == 'ol' and start != 1 else '')
    out = [opener]
    for position, (blocks, number) in enumerate(items, start):
        if kind == 'steps':
            out.append(render_step(blocks, page, log, position, number))
            continue
        note = note_for(page, log, number)
        task = blocks[0][0] == 'task'
        if task:
            head = '<input type="checkbox" disabled%s> %s' % (' checked' if blocks[0][1] else '', inline(blocks[0][2], note))
            blocks = blocks[1:]
        elif blocks and blocks[0][0] == 'p':
            head = inline(blocks[0][1], note)
            blocks = blocks[1:]
        else:
            head = ''
        parts = [head] + [render_block(part, page, log) for part in blocks]
        out.append('<li%s>%s</li>' % (' class="task"' if task else '', '\n'.join(part for part in parts if part)))
    out.append('</%s>' % tag)
    return '\n'.join(out)


def render_cols(block, page, log):
    out = ['<div class="cols cols%d">' % block[1]]
    for cell_blocks in block[2]:
        out.append('<div class="cell%s">' % (' card' if cell_blocks[0][0] == 'h' else ''))
        out.append(render_blocks(cell_blocks, page, log))
        out.append('</div>')
    out.append('</div>')
    return '\n'.join(out)


def render_heading(block, page, log, default_id=None):
    _, level, text, number = block
    ident = default_id
    found = HEADING_ID.search(text)
    if found:
        if level in (2, 3):
            ident = found.group(1)
        else:
            log.warning(page.name, number, '{#id} is supported on level 2 and 3 headings only; ignored: %s' % found.group(1))
        text = text[:found.start()] + text[found.end():]
    if ident:
        register_id(page, log, ident, number)
    return ident, inline(text, note_for(page, log, number)), level


def render_block(block, page, log):
    kind = block[0]
    if kind == 'p':
        return '<p>%s</p>' % inline(block[1], note_for(page, log, block[2]))
    if kind in ('ul', 'ol', 'steps'):
        return render_list(block, page, log)
    if kind == 'h':
        ident, inner, level = render_heading(block, page, log)
        return '<h%d%s>%s</h%d>' % (level, ' id="%s"' % attr(ident) if ident else '', inner, level)
    if kind == 'hr':
        return '<hr>'
    if kind == 'quote':
        return '<blockquote>\n%s\n</blockquote>' % render_blocks(block[1], page, log)
    if kind == 'callout':
        title = block[2]
        head = CALLOUT_TITLES[block[1]] + (' · ' if title else '')
        return '<aside class="callout %s">\n<p class="ct">%s%s</p>\n%s\n</aside>' % (
            block[1], head, inline(title, note_for(page, log, block[4])) if title else '', render_blocks(block[3], page, log))
    if kind == 'table':
        note = note_for(page, log, block[4])
        out = ['<div class="scroll">', '<table>', '<thead>', '<tr>']
        out.extend('<th>%s</th>' % cell(part, note) for part in block[2])
        out.extend(['</tr>', '</thead>', '<tbody>'])
        for cells in block[3]:
            out.append('<tr>')
            out.extend('<td>%s</td>' % cell(part, note) for part in cells)
            out.append('</tr>')
        out.extend(['</tbody>', '</table>', '</div>'])
        return '\n'.join(out)
    if kind in TABLE_DIRECTIVES:
        return {'kpi': render_kpi, 'track': render_track, 'decisions': render_decisions, 'scenarios': render_scenarios}[kind](block, page, log)
    if kind == 'code':
        lang = block[1] or 'text'
        if lang in ('json', 'bash'):
            page.needs_highlight = True
        return ('<div class="code" data-lang="%s"><pre><code class="language-%s">%s</code></pre>'
                '<button class="copy no-print" type="button" data-copy>Copy</button></div>') % (esc(lang), esc(lang), esc(block[2]))
    if kind == 'evidence':
        data, hits, first = block[3], block[4], block[5]
        verdict = data['verdict']
        lines = block[2].split('\n')
        if lines and lines[-1] == '':
            lines.pop()
        beyond = sorted(hit for hit in hits if hit < first or hit >= first + len(lines))
        if beyond:
            log.warning(page.name, block[7], 'hl names lines outside the code: %s' % ', '.join(str(hit) for hit in beyond))
        # One span per line, concatenated without extra newlines: this is a <pre>.
        spans = ''.join('<span class="ln%s"><i>%d</i>%s\n</span>' % (
            ' hit' if first + offset in hits else '', first + offset, esc(line)) for offset, line in enumerate(lines))
        return '\n'.join([
            '<details class="ev"%s>' % (' open' if block[6] else ''),
            '  <summary><i class="dot %s"></i><span class="t">%s</span><span class="v %s">%s</span>%s</summary>' % (
                verdict, esc(data['title']), verdict, VERDICTS[verdict],
                '<code class="loc">%s</code>' % esc(data['loc']) if data['loc'] else ''),
            '  <pre class="src"><code>%s</code></pre>' % spans,
            '</details>'])
    if kind == 'seq':
        return render_seq(block, page, log)
    if kind == 'svg':
        return render_svg(block, page, log)
    if kind == 'cols':
        return render_cols(block, page, log)
    if kind == 'anchor':
        register_id(page, log, block[1], block[2])
        return '<a id="%s"></a>' % attr(block[1])
    if kind == 'pagebreak':
        return '<div class="pagebreak"></div>'
    if kind == 'seq-legend':
        page.legends += 1
        if page.legends > 1:
            log.warning(page.name, block[2], 'seq-legend appears once per document')
        return LEGEND
    return ''


def render_blocks(blocks, page, log):
    return '\n'.join(render_block(block, page, log) for block in blocks)


def render_main(page, log):
    intro, sections, current = [], [], None
    for block in page.blocks:
        if block[0] == 'h' and block[1] == 2:
            current = {'heading': block, 'parts': []}
            sections.append(current)
        elif current is None:
            intro.append(block)
        else:
            current['parts'].append(block)
    out = []
    if intro:
        out.extend(['<div class="intro">', render_blocks(intro, page, log), '</div>'])
    sub = 0
    toc = []
    for position, section in enumerate(sections, 1):
        ident, inner, _ = render_heading(section['heading'], page, log, 's%d' % position)
        out.extend(['<section class="sec" id="%s">' % attr(ident),
                    '  <div class="sechead"><span class="no">%02d</span><h2>%s</h2></div>' % (position, inner)])
        toc.append((position, ident, plain(section['heading'][2])))
        for block in section['parts']:
            if block[0] == 'h' and block[1] == 3:
                sub += 1
                block = ('h', 3, block[2], block[3])
                ident3, inner3, _ = render_heading(block, page, log, 's%d-%d' % (position, sub))
                out.append('<h3 id="%s">%s</h3>' % (attr(ident3), inner3))
            else:
                out.append(render_block(block, page, log))
        out.append('</section>')
    return '\n'.join(out), toc


def render_page(page, css, shared, highlight, log):
    entries = page.entries
    title = page.title
    brand = title.split(' · ')[0].strip() or title
    out = ['<!doctype html>', '<html lang="en">', '<head>', '<meta charset="utf-8">',
           '<meta name="viewport" content="width=device-width, initial-scale=1">',
           '<meta name="color-scheme" content="light">',
           '<meta name="generator" content="%s">' % GENERATOR,
           '<title>%s</title>' % esc(title), '<style>', css, '</style>', '</head>',
           '<body class="ds-%s">' % page.docset,
           '<a class="skip" href="#main">Skip to main content</a>',
           '<header class="docbar">',
           '  <a class="brand" href="%s">%s</a>' % (attr(entries[0][1] if entries else '#top'), esc(brand))]
    if entries:
        out.append('  <nav class="tabs" aria-label="Document set">')
        for _, target, label in entries:
            current = ' aria-current="page"' if target == page.out_name else ''
            if target.lower().endswith('.md'):
                out.append('    <a href="%s" class="md"%s>%s<i>md</i></a>' % (attr(target), current, esc(label)))
            else:
                out.append('    <a href="%s"%s>%s</a>' % (attr(target), current, esc(label)))
        out.append('  </nav>')
    out.extend(['  <button class="print no-print" type="button" data-print>Print / PDF</button>', '</header>'])
    eyebrow = page.meta.get('eyebrow', '').strip() or DOCSETS[page.docset]
    out.extend(['<header class="hero" id="top">', '  <div class="in">',
                '    <p class="eyebrow">%s</p>' % esc(eyebrow), '    <h1>%s</h1>' % esc(title)])
    lead = page.meta.get('lead', '').strip()
    if lead:
        out.append('    <p class="lead">%s</p>' % esc(lead))
    chips = []
    if page.meta.get('phase', '').strip():
        chips.append(('', page.meta['phase'].strip()))
    for chip in page.meta.get('chips', '').split(','):
        chip = chip.strip()
        if not chip:
            continue
        kind = ''
        for prefix in ('ok:', 'warn:', 'bad:'):
            if chip.lower().startswith(prefix):
                kind, chip = prefix[:-1], chip[len(prefix):].strip()
        chips.append((kind, chip))
    if chips:
        out.append('    <div class="chips">')
        out.extend('      <span class="chip%s">%s</span>' % (' ' + kind if kind else '', esc(text)) for kind, text in chips)
        out.append('    </div>')
    out.extend(['  </div>', '</header>'])
    main_html, toc = render_main(page, log)
    others = [(target, label) for _, target, label in entries if target != page.out_name]
    out.append('<div class="shell">')
    if toc or others:
        out.append('  <aside class="toc">')
        if toc:
            out.append('    <p class="t">Contents</p>')
            out.extend('    <a href="#%s"><span class="n">%d</span>%s</a>' % (attr(ident), number, esc(text))
                       for number, ident, text in toc)
        if others:
            out.append('    <p class="t">Document set</p>')
            out.extend('    <a href="%s">%s</a>' % (attr(target), esc(label)) for target, label in others)
        out.append('  </aside>')
    out.extend(['  <main id="main">', main_html, '  </main>', '</div>'])
    out.extend(['<footer class="foot">', '  <span>%s</span><span>Last checked %s</span><span>Source file %s</span>' % (
        esc(title), esc(page.updated), esc(page.name)), '</footer>'])
    out.extend(['<script>', shared, '</script>'])
    if page.needs_highlight:
        out.extend(['<script>', highlight, '</script>'])
    out.extend(['</body>', '</html>', ''])
    return '\n'.join(out)


# ---------------------------------------------------------------------------
# Command line
# ---------------------------------------------------------------------------

def collect_sources(args, parser, log):
    """Return (sources, output directory); every source knows its planned artifact."""
    if args.input:
        if not os.path.isfile(args.input):
            parser.error('source file not found: %s' % args.input)
        return [Source(os.path.basename(args.input), read_text(args.input), args.output)], os.path.dirname(os.path.abspath(args.output))
    if args.examples:
        out_dir, folder, tail = args.out_dir or TEMPLATE_DIR, EXAMPLES_DIR, '.example.html'
    else:
        out_dir, folder, tail = args.out_dir, args.src_dir, '.html'
    if not os.path.isdir(folder):
        parser.error('source directory not found: %s' % folder)
    sources = []
    for name in sorted(os.listdir(folder)):
        if not name.endswith('.md'):
            continue
        if not name.endswith('.src.md'):
            # Only *.src.md is a source; other Markdown (the frontend doc) ships as is.
            log.warning(name, 1, 'only *.src.md is compiled; skipped')
            continue
        sources.append(Source(name, read_text(os.path.join(folder, name)), os.path.join(out_dir, name[:-len('.src.md')] + tail)))
    if not sources:
        parser.error('no .src.md sources in the directory: %s' % folder)
    return sources, out_dir


def main(argv=None):
    parser = argparse.ArgumentParser(prog='build_docs.py', description='Markdown source -> single-file offline HTML (drc-document v2)')
    parser.add_argument('--input', help='one Markdown source')
    parser.add_argument('--output', help='artifact path for --input')
    parser.add_argument('--src-dir', help='source directory: every *.md in it is compiled into --out-dir')
    parser.add_argument('--out-dir', help='artifact directory (required with --src-dir, optional with --examples)')
    parser.add_argument('--examples', action='store_true', help='compile templates/examples/*.src.md')
    parser.add_argument('--check', action='store_true', help='validate only; write nothing')
    parser.add_argument('--assets-dir', help='assets directory (default: ../templates next to the script directory)')
    parser.add_argument('--updated', help='override the "Last checked" time, e.g. "2026-11-26 18:00"')
    args = parser.parse_args(argv)
    if sum(1 for chosen in (args.input, args.src_dir, args.examples) if chosen) != 1:
        parser.error('choose exactly one of --input, --src-dir, --examples')
    if args.input and not args.output:
        parser.error('--input needs --output')
    if args.src_dir and not args.out_dir:
        parser.error('--src-dir needs --out-dir')
    log = Log()
    sources, out_dir = collect_sources(args, parser, log)
    assets = args.assets_dir or TEMPLATE_DIR
    try:
        # Assets are compared byte for byte with the trailing newline removed.
        loaded = [read_text(os.path.join(assets, name)).rstrip('\n') for name in ('_base.css', '_shared.js', '_highlight.js')]
    except OSError as problem:
        print('error: cannot read assets: %s' % problem)
        return 1
    now = datetime.datetime.now().strftime('%Y-%m-%d %H:%M')
    for src in sources:
        prepare(src, log, now, args.updated)
    future = set(src.out_name for src in sources)
    results = []
    for src in sources:
        src.entries = docset_entries(src, out_dir, future, log)
        try:
            results.append((src, render_page(src, loaded[0], loaded[1], loaded[2], log)))
        except Exception as problem:  # A malformed tree must not silently pass.
            if os.environ.get('DRCDOC_DEBUG'):
                raise
            log.error(src.name, 0, 'internal error (please report): %s: %s' % (type(problem).__name__, problem))
    log.dump()
    if log.has_error:
        return 1
    if args.check:
        return 0
    for src, document in results:
        folder = os.path.dirname(src.out_path)
        if folder and not os.path.isdir(folder):
            os.makedirs(folder)
        write_text(src.out_path, document)
        print('wrote %s' % src.out_path)
    return 0


if __name__ == '__main__':
    sys.exit(main())
