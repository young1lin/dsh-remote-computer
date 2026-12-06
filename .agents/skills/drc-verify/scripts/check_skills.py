#!/usr/bin/env python3
"""Read-only checks for this repository's skill headers and local resources.

This is not a complete YAML parser or an agent behavior evaluator.
"""

import argparse
import json
import re
from pathlib import Path
from urllib.parse import unquote, urlsplit


def prose_lines(text, strip_code=True):
    """Exclude fenced examples and optionally remove inline code spans."""
    fence = None
    for line in text.splitlines():
        marker = re.match(r"^\s*(`{3,}|~{3,})(.*)$", line)
        if marker:
            token, suffix = marker.groups()
            if fence is None:
                fence = token
            elif token[0] == fence[0] and len(token) >= len(fence) and not suffix.strip():
                fence = None
            continue
        if fence is None:
            yield re.sub(r'(`+).*?\1', '', line) if strip_code else line


def markdown_anchors(text):
    """Read ATX heading anchors used by project Markdown, including duplicates."""
    anchors = set()
    for line in prose_lines(text, strip_code=False):
        heading = re.match(r'^[ ]{0,3}#{1,6}[ \t]+(.+?)\s*$', line)
        if not heading:
            continue
        title = re.sub(r'[ \t]+#+[ \t]*$', '', heading[1])
        title = re.sub(r'\[([^\]]+)\]\([^)]*\)', r'\1', title)
        title = title.replace('`', '').replace('*', '')
        base = re.sub(r'[^\w\- ]', '', title.lower()).replace(' ', '-')
        candidate = base
        index = 0
        while candidate in anchors:
            index += 1
            candidate = base + '-' + str(index)
        anchors.add(candidate)
    return anchors


def within(path, root):
    """Keep resource checks inside the project, including on Python 3.8."""
    try:
        path.relative_to(root)
        return True
    except ValueError:
        return False


def check_project(root):
    root = Path(root).resolve()
    errors = []
    skills = []
    checked = 0
    directory = root / '.agents' / 'skills'
    entries = sorted(directory.glob('*/SKILL.md'))
    if not entries:
        errors.append('No project SKILL.md entries found')
    documents = {path for path in [root / 'AGENTS.md', root / 'docs' / 'SKILLS.md'] if path.is_file()}
    for entry in entries:
        relative = entry.relative_to(root).as_posix()
        if not within(entry.resolve(), root):
            errors.append(relative + ': skill entry escapes project root')
            continue
        try:
            text = entry.read_text(encoding='utf-8-sig')
        except (OSError, UnicodeError) as error:
            errors.append(relative + ': ' + str(error))
            continue
        header = re.match(r'\A---\n(.*?)\n---(?:\n|\Z)', text, re.S)
        if not header:
            errors.append(relative + ': missing delimited frontmatter')
        else:
            name = re.search(r'^name:\s*([a-z0-9]+(?:-[a-z0-9]+)*)\s*$', header[1], re.M)
            if not name or name[1] != entry.parent.name or len(name[1]) > 64:
                errors.append(relative + ': name must match its folder in hyphen-case')
            else:
                skills.append(name[1])
            description = re.search(r'^description:[ \t]*(.*)$', header[1], re.M)
            value = description[1].strip() if description else ''
            if value in ('>', '>-', '|', '|-'):
                tail = header[1][description.end():]
                value = '\n'.join(re.findall(r'^[ \t]+(.+)$', tail, re.M)).strip()
            if not value.strip('\'"'):
                errors.append(relative + ': description is required')
        documents.add(entry)
        documents.update(entry.parent.glob('references/**/*.md'))

    if len(set(skills)) != len(skills):
        errors.append('Duplicate skill names')
    anchor_cache = {}
    for document in sorted(documents):
        relative = document.relative_to(root).as_posix()
        if not within(document.resolve(), root):
            errors.append(relative + ': resource escapes project root')
            continue
        try:
            text = document.read_text(encoding='utf-8-sig')
        except (OSError, UnicodeError) as error:
            errors.append(relative + ': ' + str(error))
            continue
        checked += 1
        for line in prose_lines(text):
            for match in re.finditer(r'\[[^\]]*\]\(([^)]+)\)', line):
                target = match[1].strip().strip('<>')
                parsed = urlsplit(target)
                if parsed.scheme or parsed.netloc or not (parsed.path or parsed.fragment):
                    continue
                destination = (document.parent / unquote(parsed.path)).resolve() if parsed.path else document.resolve()
                if not within(destination, root):
                    errors.append(relative + ': link escapes project root: ' + target)
                elif not destination.exists():
                    errors.append(relative + ': missing resource: ' + target)
                elif parsed.fragment and destination.suffix.lower() == '.md':
                    try:
                        if destination not in anchor_cache:
                            anchor_cache[destination] = markdown_anchors(destination.read_text(encoding='utf-8-sig'))
                        if unquote(parsed.fragment) not in anchor_cache[destination]:
                            errors.append(relative + ': missing Markdown anchor: ' + target)
                    except (OSError, UnicodeError) as error:
                        errors.append(relative + ': cannot read Markdown target: ' + str(error))
    return {
        'status': 'failed' if errors else 'passed',
        'scope': 'project_skill_structure',
        'skill_count': len(entries),
        'skills': sorted(skills),
        'checked_markdown': checked,
        'product_tests': 'not_run',
        'errors': errors,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parents[4])
    args = parser.parse_args()
    report = check_project(args.root)
    print(json.dumps(report, ensure_ascii=True, indent=2))
    return 0 if report['status'] == 'passed' else 1


if __name__ == '__main__':
    raise SystemExit(main())
