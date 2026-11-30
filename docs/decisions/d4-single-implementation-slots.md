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
bundle (`credentials::Services`) has slots for STS, SSO and SSO-OIDC, each
a factory of regional clients (`RegionalClients`, botocore's
`client_creator`, which returns a `ServiceCall`), a prompter (`Prompter`),
and botocore's two caches, the credential cache and the SSO token cache
(`CredentialCache`, botocore's `JSONFileCache`). Nothing implements these
traits yet. A call that the service refuses fails with
`LoadError::Service`. These slots are the seams the assume-role, web
identity and SSO providers need, declared ahead of those providers so each
port fills a slot instead of adding a parameter to `default_resolver` and
its callers. Until then, the router hands those providers' keys to Python.
The binary (`aws-cli`) builds the bundle through one
`credentials::Factory`, a function of the command's trust, environment and
`--debug`, and injects it into both command stacks (`s3` and
`service-command`). A slot filled there therefore reaches the `s3`
commands, which have no model client. When a slot's first implementation
lands, that change decides whether it stays a trait (a second
implementation, or a test double the tests need, is in view) or becomes a
concrete type, as the decision above says.

**Exception: the registry slot.** `command::Entry` (P5) has one
production implementation, `service_command::WaitCommands`, and stays a
trait: it is the declared extension point for hand-written commands, and
its second implementation, the `s3` commands moving off the router's enum
path, is planned. If that move is dropped, this exception is revisited.
