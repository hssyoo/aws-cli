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
