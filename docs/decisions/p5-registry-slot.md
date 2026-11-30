# P5. Hand-written commands port onto one registry slot

Supersedes the consequence of P3 for each command ported this way.

**Context.** P3 left the commands a customization adds on Python until a
native slot for hand-written commands existed. The registry resolved only
`[service, operation]`, so a command such as `<service> wait <waiter>`, or
one beside a service's model operations, had nowhere to go but a pinned
root, which shadows the whole service.

**Decision.** `command::Entry` is that slot. An entry is keyed by lineage at
any depth, the root table included, and overlaid on the roots as Python's
command table is: it supplies the node of a child its parent's table
holds, adding one a table editor added or replacing one, so a model root
keeps its operations, or it supplies a root of its own, below which the
model derives nothing. It declares a `command::Spec`: its stream policy,
the command-dependent globals it honors (`command::Global`), whether its
response goes through the `--output` formatter (`command::Output`), and
its settings scope. It binds through a `Binder` to a `command::Invocation`.
The router routes every command through one list of stages, reading only
the spec; what a command's client needs beyond every client's settings,
or takes once the session started, its invocation's stages do
(`Invocation::client`, `Invocation::session_started`). The first command
ported on it was `wait` (`service_command::wait`), whose waiters run
natively (`client::waiter`, next to the paginator); the `s3` commands
(`s3::entry`) followed, which retired the router's `Command` enum,
`Verdict::Native` and the `cli-router -> s3` edge.

**Consequences.** `Entry` is a declared extension point (D4's exception).
Each other added command is ported, or stays on Python, by its own change.
The s3 grammar is still defined in the parser crate
(`awscli_argparse::tables`), which the entry serves; moving its data into
`s3` also needs the parser's own corpus tests and `argparse-tool`, which
are built on it, rehomed.
