"""Self-tests for run.py: a script's temp files never outlive its run.

    python3 -B -m unittest discover -s tests/diff -p test_run.py
"""

import os
import sys
import tempfile
import unittest
from pathlib import Path

import run

# What localstub does for each CA: a .pem and a .p12 with delete=False,
# never removed. Also a read-only directory, which removal must get past.
LEAKER = """
import os, sys, tempfile
for suffix in (".pem", ".p12"):
    tempfile.NamedTemporaryFile(prefix=sys.argv[1], suffix=suffix, delete=False)
locked = tempfile.mkdtemp(prefix=sys.argv[1])
open(os.path.join(locked, "f"), "w").close()
os.chmod(locked, 0o500)
sys.exit(int(sys.argv[2]))
"""


class OwnTemp(unittest.TestCase):
    def script(self, status: int) -> tuple[int, list[str]]:
        """The leaking script's status under `run_in_own_tmp`, and the new
        entries of the system temp directory named by it or the runner."""
        system = Path(tempfile.gettempdir())
        probe = f"leak-probe-{os.getpid()}-"
        ours = (probe, "awscli-diff-")
        before = {entry.name for entry in system.iterdir()}
        code = run.run_in_own_tmp([sys.executable, "-c", LEAKER, probe, str(status)])
        new = [
            entry.name
            for entry in system.iterdir()
            if entry.name not in before and entry.name.startswith(ours)
        ]
        return code, new

    def test_a_passing_script_leaves_nothing(self) -> None:
        self.assertEqual(self.script(0), (0, []))

    def test_a_failing_script_keeps_its_status_and_leaves_nothing(self) -> None:
        self.assertEqual(self.script(3), (3, []))


if __name__ == "__main__":
    unittest.main()
