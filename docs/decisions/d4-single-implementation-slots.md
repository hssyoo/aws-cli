# D4. A slot with one implementation is a concrete type

**Context.** The reference architecture puts a trait object in every
runtime-component slot. Several slots have exactly one implementation here.

**Decision.** Use a concrete type where one implementation exists (the
standard retry strategy, the endpoint resolver, the auth option resolver)
and a trait object where two or more do (the wire protocol, auth schemes,
identity resolution, transport, runtime).

**Consequences.** Adding a second implementation turns the slot into a
trait in the same change, with both implementations as its evidence. Until
then there is no unused indirection.

**Exception: declared extension points.** The credential chain's services
bundle (`credentials::Services`) has slots for STS, SSO, SSO-OIDC, a
prompter and a credential cache, typed by the traits `ServiceCall`,
`Prompter` and `CredentialCache`, which nothing implements yet. They are
the seams the assume-role, web identity and SSO providers need, declared
ahead of those providers so each port fills a slot rather than adding a
parameter to `default_resolver` and its callers. When a slot's first
implementation lands, that change decides whether it stays a trait (a
second implementation, or a test double the tests need, is in view) or
becomes a concrete type, as the decision above says.

**Exception: the registry slot.** `command::Entry` (P5) has one
production implementation, `service_command::WaitCommands`, and stays a
trait: it is the declared extension point for hand-written commands, and
its second implementation, the `s3` commands moving off the router's enum
path, is planned. If that move is dropped, this exception is revisited.
