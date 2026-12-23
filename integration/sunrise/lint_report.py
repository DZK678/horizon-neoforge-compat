#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Judge `cargo clippy --message-format json` of a patched Sunrise tree. A lint in a file the
patch changes fails; one in Sunrise's own code is only listed. Clippy grows new lints between
the pin and the installed compiler, and the pin cannot change."""
import argparse
import json
from pathlib import Path
import posixpath
import sys

HERE = Path(__file__).resolve().parent
if sys.path[0] != str(HERE.parent):
    sys.path.insert(0, str(HERE.parent))

from sunrise import check


def judge(lines, names):
    """The rendered lints as (in patched files, in others), each once."""
    ours, others, finished = {}, {}, False
    for line in lines:
        entry = json.loads(line)
        if entry['reason'] == 'build-finished':
            finished = entry['success']
        if entry['reason'] != 'compiler-message' or not entry['message']['spans']:
            continue
        message = entry['message']
        files = {posixpath.normpath(span['file_name']) for span in message['spans'] if span['is_primary']}
        target = ours if files & set(names) else others
        target[message['rendered']] = True
    if not finished:
        raise RuntimeError('Clippy did not finish: not a lint result')
    return list(ours), list(others)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('messages', type=Path)
    args = parser.parse_args()
    with args.messages.open(encoding='utf-8') as lines:
        ours, others = judge(lines, check.patch_files(check.PATCH))
    print(f'{len(others)} lints in files the patch does not change:', *others, sep='\n')
    if ours:
        raise RuntimeError('\n'.join([f'{len(ours)} lints in patched files:', *ours]))
    print('PASS: no lint in the files the patch changes')


if __name__ == '__main__':
    try:
        main()
    except RuntimeError as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
