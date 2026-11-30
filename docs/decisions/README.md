# Decision records

Short records of the design decisions the Rust port is built on. Each says
what was decided, why, and what follows from it. Code comments cite them by
number ("decision D3"). A record changes only by a new record that
supersedes it.

| Record | Decision |
|---|---|
| [D1](d1-config-bag-scope.md) | The per-call state bag stays small: typed slots plus setting defaults |
| [D2](d2-hook-surface.md) | Hooks are botocore's modify positions plus one observe point |
| [D3](d3-customizations-are-data.md) | A customization is a static data struct, not a runtime-plugin trait |
| [D4](d4-single-implementation-slots.md) | A slot with one implementation is a concrete type |
| [D5](d5-scope-key.md) | Hooks see both the model directory name and the service id |
| [D6](d6-hook-ordering.md) | Built-ins run first within each ordering band |
| [D7](d7-no-runtime-api-crate.md) | No separate runtime-API crate until a plugin API exists |
| [D8](d8-own-codecs.md) | Our own codecs: bytes to a wire tree plus one schema walker |
| [D9](d9-http-wire-crate.md) | The HTTP wire types and the one transport trait live in a leaf crate (supersedes part of D7) |
| [D10](d10-expat-xml-reader.md) | One expat-compatible XML reader, in a leaf crate |
| [P1](p1-byte-identity.md) | Byte identity with the Python CLI, relaxed only with a recorded reason |
| [P2](p2-coverage-order.md) | Coverage order: protocols first, then the blockers that unlock most |
| [P3](p3-no-command-adding-ports.md) | Commands a customization adds are not ported |
| [P4](p4-event-streams-refused.md) | Operations with event streams stay on Python |
| [P5](p5-registry-slot.md) | Hand-written commands port onto one registry slot (supersedes part of P3) |
