# P5. Hand-written commands port onto one registry slot

Supersedes the consequence of P3 for each command ported this way.

**Context.** P3 left the commands a customization adds on Python until a
native slot for hand-written commands existed. The registry resolved only
`[service, operation]`, so a command such as `<service> wait <waiter>`, or
one beside a service's model operations, had nowhere to go but a pinned
root, which shadows the whole service.

**Decision.** `command::Entry` is that slot. An entry is keyed by lineage at
any depth and overlaid on the roots as Python's command table is: it
supplies the node of a child its parent's table holds, adding one a table
editor added or replacing one, so a model root keeps its operations. It
declares a `command::Spec` (stream policy, the globals it honors, its
settings scope) and binds through a `Binder` to a `command::Invocation`.
The router routes an entry's command through the same stages as a model
operation, reading only the spec. The first command ported on it is
`wait` (`service_command::wait`), whose waiters run natively
(`client::waiter`, next to the paginator).

**Consequences.** `Entry` is a declared extension point (D4's exception):
the `s3` commands are the next to move onto it, which retires the router's
`Command` enum, `Verdict::Native` and the `cli-router -> s3` edge. Each
other added command is ported, or stays on Python, by its own change.
