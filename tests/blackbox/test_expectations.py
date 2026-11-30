"""Self-tests for the ledger reader's native-gap categories: each of the
three is a native-route expected failure, the old `parity-gap` and an
accepted divergence without its recorded reason or owner are refused, a
native divergence is skipped off the native route on its platform alone,
a `native_only` marker names one category, and the committed ledger reads.

    python3 -B -m unittest discover -s tests/blackbox -p test_expectations.py
"""

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parents[1]))

from expectations import (
    NATIVE_GAPS,
    ExpectationKind,
    native_only_marker_valid,
    read_expectations,
)

LEDGER = Path(__file__).resolve().parent / "failures.txt"


def read(text: str):
    """The ledger `text`'s entries, or None when the reader refuses it."""
    with tempfile.TemporaryDirectory() as directory:
        ledger = Path(directory) / "ledger.txt"
        ledger.write_text(text, encoding="utf-8")
        try:
            return read_expectations(ledger)
        except SystemExit:
            return None


class NativeGaps(unittest.TestCase):
    def test_each_kind_fails_on_the_native_route_alone(self) -> None:
        text = (
            "a.py::t1  # unported: no reader\n"
            "a.py::t2  # defect: wrong text\n"
            "a.py::t3  # accepted-divergence: no proxy; accepted: no login "
            "leaks; owner: credentials\n"
        )
        entries = read(text)
        self.assertIsNotNone(entries)
        self.assertEqual({entry.kind for entry in entries}, set(NATIVE_GAPS))
        for entry in entries:
            self.assertTrue(entry.expects_failure(python_router=False))
            self.assertFalse(entry.expects_failure(python_router=True))

    def test_evasions_are_refused(self) -> None:
        for text in (
            "a.py::t  # parity-gap: the old category\n",
            "a.py::t  # accepted-divergence: no reason recorded\n",
            "a.py::t  # accepted-divergence: x; accepted:   \n",
            "a.py::t  # accepted-divergence: x accepted: no separator\n",
            "a.py::t  # Defect: case matters\n",
            "a.py::t  # unported: x\na.py::t  # defect: twice\n",
            # An owner is required, nonempty, and last.
            "a.py::t  # accepted-divergence: x; accepted: y\n",
            "a.py::t  # accepted-divergence: x; accepted: y; owner:  \n",
            "a.py::t  # accepted-divergence: x; owner: s3; accepted: y\n",
            "a.py::t  # native-divergence: x; accepted: y\n",
            "a.py::t  # native-divergence: x; owner: s3\n",
            # A platform is a native divergence's alone, after its owner.
            "a.py::t  # accepted-divergence: x; accepted: y; owner: s3; "
            "platform: win32\n",
            "a.py::t  # native-divergence: x; accepted: y; platform: win32; "
            "owner: s3\n",
            "a.py::t  # native-divergence: x; accepted: y; owner: s3; "
            "platform: \n",
            "a.py::t  # native-divergence: x; accepted: y; owner: s3; "
            "platform: win32; linux\n",
        ):
            self.assertIsNone(read(text), text)

    def test_a_native_divergence_is_skipped_off_native_on_its_platform(
        self,
    ) -> None:
        entries = read(
            "a.py::t1  # native-divergence: x; accepted: y; owner: s3\n"
            "a.py::t2  # native-divergence: x; accepted: y; owner: s3; "
            "platform: win32\n"
            "a.py::t3  # accepted-divergence: x; accepted: y; owner: s3\n"
        )
        self.assertIsNotNone(entries)
        every, windows, accepted = entries
        self.assertEqual((every.owner, windows.platform), ("s3", "win32"))
        self.assertEqual(every.reason, "x; accepted: y")
        for platform in ("linux", "win32"):
            self.assertTrue(every.skips_off_native(platform))
            self.assertFalse(accepted.skips_off_native(platform))
        self.assertTrue(windows.skips_off_native("win32"))
        self.assertFalse(windows.skips_off_native("linux"))
        for router in (False, True):
            self.assertFalse(every.expects_failure(python_router=router))

    def test_a_native_only_marker_names_one_category(self) -> None:
        self.assertTrue(native_only_marker_valid((), {"route": "which ran"}))
        for args, kwargs in (
            ((), {}),
            ((True,), {}),
            ((True,), {"route": "x"}),
            ((), {"route": ""}),
            ((), {"route": "  "}),
            ((), {"route": True}),
            ((), {"divergence": "x"}),
            ((), {"route": "x", "condition": "y"}),
        ):
            self.assertFalse(native_only_marker_valid(args, kwargs), kwargs)

    def test_the_committed_ledger_reads_with_no_parity_gap(self) -> None:
        entries = read_expectations(LEDGER)
        kinds = {entry.kind for entry in entries}
        self.assertTrue(kinds <= set(NATIVE_GAPS) | {
            ExpectationKind.LAUNCHER_DIFFERENCE,
            ExpectationKind.UPSTREAM_ISSUE,
            ExpectationKind.NATIVE_DIVERGENCE,
        })
        self.assertTrue(NATIVE_GAPS <= kinds)


if __name__ == "__main__":
    unittest.main()
