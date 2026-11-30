# D3. A customization is a static data struct

**Context.** smithy-rs's runtime plugins (`RuntimePlugin`) are trait
objects that contribute configuration, runtime components and per-operation
overrides, and only smithy-rs's maintainers define them. In the Smithy
client guidance (smithy.io) a plugin is a function that modifies a client's
configuration. The CLI's customizations are known at build time and scoped by
service and operation.

**Decision.** `client::runtime_plugin::Customization` is a static struct:
its scope, setting defaults, endpoint built-ins, interceptors, retry
classifiers, long-polling flag and the Python handlers it replaces. There is
no `runtime_components` hook and no operation-override layer; operation
scope is a filter each phase applies.

**Consequences.** The table of customizations is plain data that tests and
the coverage ledger can read. A customization that needs to replace a
runtime component is a design change, not a new field.
