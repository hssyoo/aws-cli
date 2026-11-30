# P1. Byte identity, relaxed only with a recorded reason

**Context.** The native route replaces the Python CLI command by command, and
users must not be able to tell which route ran.

**Decision.** Output, exit status and requests are byte-identical to the
Python CLI, checked by the differential and blackbox harnesses. A difference
is accepted only when it is recorded, with its reason, in one of the
expected-difference lists (`tests/diff/known-differences.json`,
`tests/blackbox/failures.txt`, `tests/blackbox/upstream-failures.txt`,
`tests/integ/integ_expected_failures.txt`). An unrecorded difference is a
defect.

**Consequences.** These lists only shrink to fix a regression, never grow to
hide one. An entry that records a deliberate divergence says so.
