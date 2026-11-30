# D17. Observability is out of scope; `--debug` parity is not established

**Context.** The Smithy client guidance (smithy.io) and smithy-rs give
clients a tracer and meter API with a no-op default, and read-only
interceptor points. The native client has the read-only points
(`Intercept::observe`, [D2](d2-hook-surface.md)) but does not run them
(`client::orchestrator`, "Not yet run"), and has no tracing or metrics
API. `--debug` is a native global: it turns on native diagnostics and the
CRT's debug logger on stderr (`cli_core::command`). botocore's `--debug`
log is a different text.

**Decision.** A tracing or metrics API is out of scope: the CLI has no
caller for one. The `observe` points fire with their first user, CLI
history, which runs on Python today. `--debug` output is not held to byte
identity with botocore's log. What is checked is that it goes to stderr,
keeps stdout clean and names the request's URL (the blackbox
`test_global_arguments.py` cases); no diff corpus row passes `--debug`.

**Consequences.** A user comparing `--debug` logs between the routes sees
different text. Tooling that parses botocore's debug log is not supported
on the native route.

**Reopens when** CLI history or another observer is ported, or byte
identity of `--debug` output is required (then the log becomes a diffed
stage and the gaps go into the expected-difference lists).
