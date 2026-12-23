"""Small catalogue parser, not a general Fluent implementation.

Supports column-zero messages, indented attributes and continuations, comments,
and variables in brace expressions. Rejects unsupported or ambiguous syntax.
"""
import re
from _common import read

VARIABLE = re.compile(r'\$([a-zA-Z][a-zA-Z0-9_]*)')


def texts(path):
    """The text of each message and attribute as the file has it, each of its lines after a line feed, and the number of
    the line on which each one begins."""
    messages, begins, problems = {}, {}, []
    current = None
    attribute = ''
    for line_no, line in enumerate(read(path).splitlines(), 1):
        if not line.strip() or line.lstrip().startswith('#'):
            continue
        message = re.fullmatch(r'([a-zA-Z][a-zA-Z0-9_-]*)\s*=\s*(.*)', line)
        attr = re.fullmatch(r'\s+\.([a-zA-Z][a-zA-Z0-9_-]*)\s*=\s*(.*)', line)
        if message:
            current, text = message.groups()
            attribute = ''
            if current in messages:
                problems.append((line_no, 'duplicate message'))
            messages[current] = {'': ''}
        elif attr and current:
            attribute, text = attr.groups()
            if attribute in messages[current]:
                problems.append((line_no, 'duplicate attribute'))
            messages[current][attribute] = ''
        elif line[0].isspace() and current:
            text = line.strip()
        else:
            problems.append((line_no, 'unsupported Fluent syntax'))
            continue
        begins.setdefault((current, attribute), line_no)
        messages[current][attribute] += '\n' + text
    return messages, begins, problems


def parse(path):
    """The variables of each message and attribute."""
    messages, _, problems = texts(path)
    for attributes in messages.values():
        for key, value in attributes.items():
            attributes[key] = set().union(*(set(VARIABLE.findall(expression))
                                           for expression in re.findall(r'\{([^}]*)\}', value)))
    return messages, problems
