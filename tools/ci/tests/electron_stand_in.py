"""Stands in for node, npm and the scripts of tools/dev in test_shell_electron.py, as a program and as a function."""
import json
import os
from pathlib import Path
import sys


def stand_in(answers, command, directory, environment):
    """What the program does for a command in a folder; returns its exit code and its output. It writes down how it was
    called in calls.txt of the folder of the answers (with the folder of the programs, when the variable is set), does
    what the runner relies on, and answers with the [status, output] of the first entry of answers.json whose name is
    part of the command."""
    words = ' '.join(command)
    programs = environment.get('UTAI_TEST_PROGRAMS')
    with (answers / 'calls.txt').open('a', encoding='utf-8') as calls:
        calls.write(words + (f' | programs {programs}' if programs else '') + '\n')
    prepared = json.loads((answers / 'answers.json').read_text(encoding='utf-8'))
    status, output = next((answer for name, answer in prepared.items() if name in words), (0, ''))
    if command[:2] == ['npm', 'ci']:
        (directory / 'node_modules').mkdir()
    if '--output-file' in command:
        checked = json.loads((answers / 'eslint.json').read_text(encoding='utf-8'))
        found = [{'filePath': str(directory / path), 'messages': messages} for path, messages in checked.items()]
        if found:
            Path(command[command.index('--output-file') + 1]).write_text(json.dumps(found), encoding='utf-8')
    if '--outDir' in command and status == 0:
        build = Path(command[command.index('--outDir') + 1])
        build.mkdir()
        (build / 'main.cjs').write_text('', encoding='utf-8')
    return status, output + '\n'


if __name__ == '__main__':
    exit_code, text = stand_in(Path(sys.argv[1]), sys.argv[2:], Path.cwd(), os.environ)
    print(text, end='')
    sys.exit(exit_code)
