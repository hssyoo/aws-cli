"""Pytest plugin run_integ_tests.py loads: the conformance ledger's entries
as strict expected failures.

AWS_INTEG_LEDGER names the ledger. Each entry's test is marked
`xfail(strict=True)`, so one that starts passing fails the run until its
entry goes. When AWS_INTEG_LEDGER_WHOLE is set the run collects the whole
default selection, and an entry naming no collected test fails the run, so
a stale id cannot silently stop hiding anything.
"""

from __future__ import annotations

import os
from pathlib import Path

import pytest

LEDGER_ENV_VAR = "AWS_INTEG_LEDGER"
WHOLE_ENV_VAR = "AWS_INTEG_LEDGER_WHOLE"


def read_ledger(manifest: Path) -> dict[str, str]:
    """Each entry's node id and reason; a line without a reason, or a
    repeated id, is refused."""
    entries: dict[str, str] = {}
    for number, line in enumerate(
        manifest.read_text(encoding="utf-8").splitlines(), start=1
    ):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        node_id, _, reason = line.partition("#")
        node_id, reason = node_id.strip(), reason.strip()
        if not reason:
            raise pytest.UsageError(f"{manifest}:{number}: an entry names its reason")
        if node_id in entries:
            raise pytest.UsageError(f"{manifest}:{number}: duplicate node id {node_id}")
        entries[node_id] = reason
    return entries


def apply(
    items: list[pytest.Item], entries: dict[str, str], whole: bool
) -> list[str]:
    """Marks each listed item a strict expected failure; returns the ids a
    whole run did not collect."""
    collected = {item.nodeid for item in items}
    for item in items:
        reason = entries.get(item.nodeid)
        if reason is not None:
            item.add_marker(pytest.mark.xfail(reason=reason, strict=True))
    return sorted(set(entries) - collected) if whole else []


@pytest.hookimpl(trylast=True)
def pytest_collection_modifyitems(
    config: pytest.Config, items: list[pytest.Item]
) -> None:
    del config
    manifest = os.environ.get(LEDGER_ENV_VAR)
    if manifest is None:
        return
    missing = apply(items, read_ledger(Path(manifest)), WHOLE_ENV_VAR in os.environ)
    if missing:
        raise pytest.UsageError(
            "ledger entries name no collected test: " + ", ".join(missing)
        )
