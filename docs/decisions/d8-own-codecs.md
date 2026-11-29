# D8. Our own codecs

**Context.** The design asked whether the published Smithy schema-serde
crates could serve the wire protocols, measured against the parity suites
by a time-boxed trial: few new dependencies and no loss of fidelity.

**Decision.** The trial failed both criteria. Those crates pull in an async
runtime and about thirty other crates, and their reader API returns parsed
numbers and timestamps, which loses the spelling botocore keeps (`1.0`
against `1`, a timestamp's text). The port keeps its own codecs: each
protocol turns bytes into a wire tree and back, and one schema walker maps a
`(Schema, &Value)` pair onto it, with the codec and the client protocol kept
separate. The trait names follow smithy-rs, and the doc comments name where
they deliberately differ (scalars carried as text, schema-ordered
structures, ordered documents).

**Consequences.** Revisit if the schema crate's runtime dependency becomes
optional and it gains raw-text scalar and ordered-document reads.
