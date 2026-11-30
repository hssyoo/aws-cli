# D16. Errors, paginators and waiters keep botocore's shapes and data

**Context.** The Smithy clients model errors as typed exceptions per
operation, read pagination from the `paginated` trait, and build waiters
from the `waitable` trait (smithy.io client guidance; smithy-rs;
smithy-java). botocore predates those traits. It reads `service-2.json`,
`paginators-1.json` and `waiters-2.json`, and its errors are one
`ClientError` holding the parsed response dict.

**Decision.** Follow botocore, as [P1](p1-byte-identity.md) requires.
- The model is the C2J model botocore reads. Its traits are stored as
  botocore's reading of them, in typed slots addressed by Smithy ids
  (`model::schema::known`), and an unknown key refuses the operation.
- A service error is one `ServiceError`: botocore's `Error` map,
  `ResponseMetadata` and the modelled members, in botocore's key order
  (`client::error`). `CallError` names each botocore exception class.
- The paginator is botocore's `paginate.py` over the typed paginators
  file, and the waiter is `waiter.py` over the waiters file, with
  Python's JMESPath semantics (`client::paginate`, `client::waiter`).

**Consequences.** The CLI's formatters read the error as they read
botocore's `ClientError.response`; typed per-operation errors would only
be flattened back. A Smithy-model front-end would have to lower its
traits into botocore's slots, so it cannot represent a model whose
`jsonName` and `xmlName` differ (`known.rs` says so); the alternative,
Smithy traits with a botocore view per protocol, stays open there.

**Reopens when** botocore reads Smithy models or traits directly, or a
model the slots cannot represent ships.
