# P6. The CLI-side customization unit waits for the hook customizations

**Context.** Client-side customizations are one data struct each
([D3](d3-customizations-are-data.md)). The CLI-side ones, which change
arguments and commands, are not: a customization is spread across closed
enums and shared matches (`command::models::table`'s `Origin` and
`cross_cutting`, `command::models::argedits`'s `Handler`,
`service_command::bind`), so one touches several files.

**Decision.** Do not design the unit yet. The CLI customizations that are
handlers on botocore's events (argument rewrites, renames, injected
parameters) come last in the coverage order ([P2](p2-coverage-order.md)),
and the unit is designed with them, from the set that exists then.

**Consequences.** Until then each CLI-side customization is added in the
closed enums and matches, and the coverage ledger reads them there.

**Reopens when** the hook customizations are ported, or a CLI-side
customization needs more than the enums can carry.
