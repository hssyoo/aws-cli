# D1. The per-call state bag stays small

**Context.** The Smithy reference architecture keeps client and operation
configuration in a layered, type-keyed bag that every interceptor can read.
The port needed somewhere for a call's hooks to keep state between hook
points (checksums, feature ids), and for customizations to supply setting
defaults. No caller yet reads layered configuration at call time.

**Decision.** Keep two things: `Slots`, typed per-call state the hooks of one
call share (`client::config_bag`), and the `SettingDefault` enum a
customization declares. Add layers only when a call-time reader exists. If a
plugin-visible context is ever needed, it is keyed by name and holds `Value`s,
not Rust types.

**Consequences.** A hook cannot read arbitrary client configuration through
the bag; what a hook needs is passed explicitly. A future layered bag is an
addition, not a rewrite of the hooks.
