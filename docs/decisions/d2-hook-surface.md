# D2. Hooks are botocore's modify positions plus one observe point

**Context.** The Smithy client guidance (smithy.io, "Interceptors") and
smithy-rs define about twenty interceptor hooks with read and mutate
wrappers. botocore, whose behaviour the CLI must reproduce, fires events at
fewer positions.

**Decision.** `client::interceptors::Intercept` has typed methods for the
positions botocore fires events at: before serialization, the endpoint
built-ins, before the retry loop, before signing, before transmit, a
short-circuited transmit, before deserialization, before an attempt
completes and before the call completes. Read-only points share one
`observe(HookPoint, &ctx)`. The guidance's other hook names
are reserved positions in the docs. An `observe` error is logged under
`--debug` and otherwise ignored. Retry classification is a separate
component (`ClassifyRetry`), not a hook.

**Consequences.** Each hook takes typed arguments and has a botocore event
to be checked against. A new position is added when a customization needs
it, with the botocore event it stands for.
