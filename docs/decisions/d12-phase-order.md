# D12. Endpoint and auth are chosen once per call, before identity

**Context.** The public Smithy client guidance (smithy.io, "Identity and
Authentication") and smithy-rs's orchestrator (the smithy-rs design book,
"The orchestrator"; `try_attempt`) run the same order on every attempt:
resolve the auth scheme options, resolve the identity, resolve the
endpoint, sign. Endpoint resolution therefore sees the identity, and a
rule set can read from it. The port has a harder constraint: a call it
cannot run must be refused, and handed to Python, before credentials are
read or the network is touched (AGENTS.md, "Invariants"). botocore itself
resolves the endpoint once per call (`_make_api_call`,
`_resolve_endpoint_ruleset`), before it signs.

**Decision.** The orchestrator splits a call into `prepare` and `send`
(`client::orchestrator`). `prepare` runs once per call with no identity
and no transport: admission, the input hooks, the endpoint, the
serializer, and auth selection, in that order, endpoint before auth as
botocore orders them. Every refusal belongs there. `send` resolves the
identity and signs on every attempt. An endpoint input that only the
identity can give is deferred: `AWS::Auth::AccountId` is resolved without
it in `prepare`, and `send` runs the endpoint again, then the phases after
it, only when the credentials carry an account id the rule set reads
(`refresh_for_identity`). A refusal raised after credentials is a defect,
not a fallback (`orchestrator.rs`).

**Consequences.**
- A refusal can never cost a credential lookup, a prompt or a request,
  so handing a call to Python is always safe.
- The endpoint is not re-resolved per attempt. botocore does not either,
  so retries send what botocore sends.
- Each identity-dependent endpoint input needs its own deferred path in
  `send`. There is one, the account id.

**Reopens when** a second identity-dependent endpoint input is ported
(S3 Express session credentials are the likely one), when an auth scheme's
selection depends on the identity, or when botocore starts resolving the
endpoint per attempt.
