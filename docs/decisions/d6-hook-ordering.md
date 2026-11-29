# D6. Built-ins run first within each ordering band

**Context.** botocore's handlers run in registration order within
first/middle/last bands. No registration from outside the built-in table
exists yet, but its order should be fixed before one does.

**Decision.** Within each `Order` band, built-in customizations run first,
then any other registrations in configuration order. None runs before the
core's own `First` hooks.

**Consequences.** A later registration cannot pre-empt a built-in hook of
the same band.
