# D7. No separate runtime-API crate yet

**Context.** smithy-rs splits a runtime-API crate
(`aws-smithy-runtime-api`) from the runtime so plugins can depend on the API
alone.

**Decision.** No split now. If a public plugin API ever exists, split a
narrow plugin-API crate (the data model and the hook names), not the whole
runtime surface.

**Consequences.** The client's types stay in one crate, except the HTTP
wire types and the transport trait, which [D9](d9-http-wire-crate.md) moves
to a leaf crate. The CLI's internals are not a public API.
