# D9. The HTTP wire types and the one transport trait live in a leaf crate

Supersedes the part of [D7](d7-no-runtime-api-crate.md) that keeps all of
the client's types in one crate. D7's decision, no runtime-API crate, stands.

**Context.** The model client and the credential providers that ask the
container's endpoint or the instance metadata service both send HTTP
requests. The credentials crate may not depend on the client, so each had
its own request and response types, its own transport trait and its own
transport error, and the client's signer borrowed its URL type from the
credentials crate's instance metadata module. A transport for the
metadata services had to exist before the credential chain was walked,
apart from any client, so both command stacks could walk the chain once,
for real.

**Decision.** A leaf crate, `http-wire`, holds the request and response
values (headers, method, URL), where a URL connects and what it sends
(`Location`), what a transport's TLS connections trust (`Trust`), the one
`Transport` trait with its `Timeouts` and `TransportError`, and the
`Connector` that opens a metadata service's session. It has no network
and no dependencies. The client re-exports the types at their old paths.
The CRT implements the trait, in `crt`, for the client and for the
metadata services alike; the binary builds both and hands them in, so
the client does not depend on `crt`.

**Consequences.**
- One transport trait and one error enum. The enum is exhaustive, so a new
  outcome makes every sender's mapping say what it means.
- Credentials and client share the types, which `http-wire` owns. This
  does not make the two independent: the client depends on `credentials`
  (it signs with the chain's credentials, `client/src/credentials.rs`).
  Neither reaches the CLI: `credentials` stands on the process's facts
  (`process`), not on `cli-core`. The layer lint rules out the reverse
  edge, credentials on the client, and the client reaching `cli-core`,
  the argument parser or the CRT by any path (`NEVER`, checked
  transitively). An earlier wording said neither depended on the other;
  that was wrong.
- The crate is an internal layer, not a plugin API (D7).
