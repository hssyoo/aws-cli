# P4. Operations with event streams stay on Python

**Context.** Event-stream operations need streaming bodies and framing that
the native client does not implement.

**Decision.** An operation that reaches an event stream is refused natively
and runs on Python. Streaming blob payloads are a separate case and may run
natively.

**Consequences.** Event streams need their own design (a body type that
streams, framing, signing per frame) before any is admitted.
