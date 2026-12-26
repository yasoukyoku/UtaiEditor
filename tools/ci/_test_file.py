"""Run the tests of one Python file for run_tests.py, in the process of this script: _test_file.py FILE RESULT.

The counts go to RESULT as JSON at the very end, so a process that ends before leaves none, whatever its exit code."""
import json
import os
from pathlib import Path
import sys
import unittest

file, counts = Path(sys.argv[1]), Path(sys.argv[2])
if os.name == 'nt':
    path = sys.path.copy()
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'dev'))
    from electron_checks import end_children_with_this_process
    # However this process ends, the programs that the tests started end with it, and a crash shows no box.
    end_children_with_this_process()
    # The tests load the scripts of their own tree, which with --root is not the tree of this script.
    sys.path[:] = path
    del sys.modules['electron_checks'], sys.modules['electron_package']
# Both streams go to run_tests.py through one pipe. Line by line, what a test prints stands beside its name.
sys.stdout.reconfigure(encoding='utf-8', errors='backslashreplace', line_buffering=True)
sys.stderr.reconfigure(encoding='utf-8', errors='backslashreplace')
result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.discover(str(file.parent), pattern=file.name))
counts.write_text(json.dumps({'tests': result.testsRun, 'failures': len(result.failures), 'errors': len(result.errors),
                              'skipped': len(result.skipped), 'successful': result.wasSuccessful()}), encoding='utf-8')
