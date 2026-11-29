# P2. Coverage order

**Context.** Operations run natively only when everything they reach is
implemented: the protocol, the customizations in scope, the argument
shapes. The work could be ordered many ways.

**Decision.** Protocols first, so every protocol's operations can be
admitted. After that, the blockers that unlock the most operations, taken
greedily from the measured list of what each blocker holds back.

**Consequences.** The order follows measurements of the shipped models, not
a service list, and changes when they do.
