"""Text patterns shared by commit and privacy checks."""
import re

HAN_KANA = re.compile('[\u2e80-\u2fdf\u3040-\u30ff\u31f0-\u31ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\uff66-\uff9f\U00020000-\U0003134f]')
NON_ENGLISH = re.compile(HAN_KANA.pattern + '|[\u1100-\u11ff\u3130-\u318f\ua960-\ua97f\uac00-\ud7ff\ud7b0-\ud7ff]')
INTERNAL = re.compile(
    r'\bD-\d{2}(?:[a-z]|\.\d+)?\b|\bWP-\d{2}[a-z]?\b|\bwf\d+\b|\bworkflow\s+\d+\b'
    r'|\bs\d+\b|\bsessions?\s+(?:\d+(?:\s+and\s+\d+)?|one|two|three|four|five|six|seven|eight|nine|ten)\b'
    r'|\b(?:first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth)\s+session\b'
    r'|claude\.ai/(?:code|chat)|chatgpt\.com|Claude-Session\s*:|Session-Id\s*:'
    r'|\u7b2c\s*\d+\s*\u6b21\u4f1a\u8bdd', re.IGNORECASE)
INTERNAL_IDS = re.compile(r'\b(?:G[1-9]\d?|R[1-9]\d?|C[1-9]|P1)\b')


def internal_hits(text):
    for match in sorted([*INTERNAL.finditer(text), *INTERNAL_IDS.finditer(text)], key=lambda match: match.start()):
        value = match.group().lower()
        if value in ('s16', 's24', 's32'):
            continue
        if value == 's3' and re.search(r'(?:Amazon|AWS)\s+$', text[:match.start()], re.IGNORECASE):
            continue
        yield match


def extra_patterns(path, root):
    from _common import CouldNotRun, read
    if path is None:
        return []
    if path.resolve().is_relative_to(root.resolve()):
        raise CouldNotRun('private pattern files must be outside the repository')
    try:
        return [re.compile(line, re.IGNORECASE) for line in read(path).splitlines()
                if line.strip() and not line.startswith('#')]
    except re.error as exc:
        raise CouldNotRun(f'invalid private regular expression: {exc.msg}') from exc
