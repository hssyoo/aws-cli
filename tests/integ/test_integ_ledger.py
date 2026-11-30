"""Self-tests for integ_ledger.py, the integ run's strict expected failures:
each entry marks its test strict, a whole run fails on a stale entry, a
partial one does not, and an entry with no reason or a repeated id is
refused.

    python -B -m pytest -p no:cacheprovider tests/integ/test_integ_ledger.py
"""

import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))

from integ_ledger import apply, read_ledger

LEDGER = Path(__file__).resolve().parent / "integ_expected_failures.txt"


class Item:
    def __init__(self, nodeid: str) -> None:
        self.nodeid = nodeid
        self.markers: list[pytest.MarkDecorator] = []

    def add_marker(self, marker: pytest.MarkDecorator) -> None:
        self.markers.append(marker)


def ledger(tmp_path: Path, text: str) -> dict[str, str]:
    path = tmp_path / "ledger.txt"
    path.write_text(text, encoding="utf-8")
    return read_ledger(path)


def test_each_entry_is_a_strict_expected_failure(tmp_path: Path) -> None:
    entries = ledger(tmp_path, "# c\n\na.py::t  # gap\n")
    listed, other = Item("a.py::t"), Item("a.py::u")
    assert apply([listed, other], entries, whole=True) == []
    assert [marker.mark.kwargs for marker in listed.markers] == [
        {"reason": "gap", "strict": True}
    ]
    assert [marker.mark.name for marker in listed.markers] == ["xfail"]
    assert other.markers == []


def test_a_stale_entry_fails_a_whole_run_alone(tmp_path: Path) -> None:
    entries = ledger(tmp_path, "a.py::gone  # gap\na.py::t[x]  # gap\n")
    items = [Item("a.py::t[y]")]
    assert apply(items, entries, whole=True) == ["a.py::gone", "a.py::t[x]"]
    assert apply(items, entries, whole=False) == []


@pytest.mark.parametrize(
    "text",
    ["a.py::t\n", "a.py::t  #   \n", "a.py::t  # gap\na.py::t  # again\n"],
)
def test_an_entry_without_a_reason_or_twice_is_refused(
    tmp_path: Path, text: str
) -> None:
    with pytest.raises(pytest.UsageError):
        ledger(tmp_path, text)


def test_the_committed_ledger_reads() -> None:
    assert read_ledger(LEDGER)
