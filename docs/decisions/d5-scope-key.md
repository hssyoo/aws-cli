# D5. Hooks see both service names

**Context.** botocore names a service two ways: the model directory name the
loader finds it under, and the hyphenated `serviceId` its events use. The
CLI's customizations key on either, depending on the handler.

**Decision.** `InterceptorContext` carries both. Customization scope matches
the model directory name.

**Consequences.** A hook ported from an event keyed by service id can be
checked against the same name botocore used.
