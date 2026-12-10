from support import CheckTest
from run_all import classify_exit


class AggregateTests(CheckTest):
    def test_policy_and_operational_failures_differ(self):
        self.assertEqual(classify_exit(0), 'PASS')
        self.assertEqual(classify_exit(1), 'FAIL')
        self.assertEqual(classify_exit(2), 'NOT RUN')
        self.assertEqual(classify_exit(2, external=True), 'FAIL')
        self.assertEqual(classify_exit(4, external=True), 'FAIL')
        self.assertEqual(classify_exit(1, external=True), 'NOT RUN')
