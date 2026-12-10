from support import CheckTest, FIXTURES
from _fluent import parse


class FluentTests(CheckTest):
    def test_missing_message(self):
        self.assert_cli_finding(self.cli('check_fluent.py', root=FIXTURES / 'fluent-missing'), 'FLUENT_IDS')

    def test_multiline_expression(self):
        root = self.scratch()
        path = root / 'ui.ftl'
        path.write_text('one = {\n    $value\n    }\n    .action = Use { $next }\n')
        catalogue, problems = parse(path)
        self.assertEqual(problems, [])
        self.assertEqual(catalogue, {'one': {'': {'value'}, 'action': {'next'}}})
