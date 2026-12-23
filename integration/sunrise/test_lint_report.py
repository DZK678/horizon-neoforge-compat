# SPDX-License-Identifier: MIT
import json
import unittest

from sunrise import lint_report


def lint(path, text='warning: x'):
    return json.dumps({'reason': 'compiler-message', 'message': {
        'rendered': text, 'spans': [{'file_name': path, 'is_primary': True}]}})


DONE = json.dumps({'reason': 'build-finished', 'success': True})


class LintReportTests(unittest.TestCase):
    def test_only_patched_files_count_and_each_lint_once(self):
        client = 'crates/sunrise-client-lib/../sunrise-client/src/net.rs'
        ours, others = lint_report.judge(
            [lint(client, 'a'), lint(client, 'a'), lint('crates/other.rs', 'b'), DONE],
            ['crates/sunrise-client/src/net.rs'])
        self.assertEqual((ours, others), (['a'], ['b']))

    def test_an_unfinished_run_is_no_result(self):
        for end in ([], [json.dumps({'reason': 'build-finished', 'success': False})]):
            with self.assertRaisesRegex(RuntimeError, 'did not finish'):
                lint_report.judge([lint('a.rs'), *end], [])


if __name__ == '__main__':
    unittest.main()
