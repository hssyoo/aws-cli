# D13. Auth selection stays closed until bearer or SigV4a

**Context.** In the Smithy client guidance (smithy.io, "Identity and
Authentication") a resolver returns a ranked list of auth options, the
client takes the first one it has both a scheme and an identity resolver
for, and identity resolution takes properties (the bucket, for S3
Express). Here (`client::auth`, `client::identity`):
- the option resolver returns exactly one option, botocore's choice;
- `choose` takes the first option whose scheme id a scheme serves, and
  does not ask whether that scheme's identity can be resolved;
- `ResolveIdentity::resolve_identity` takes no properties;
- the signer is a closed `Signer` match over none, SigV4 and S3's SigV4.

Every scheme served today (SigV4, S3 SigV4, none) uses the credential
chain or nothing, so none of these choices changes a call.

**Decision.** Keep selection closed until the first bearer or SigV4a
port. That change must, before it admits a call:
1. return the options in botocore's order of preference, not one;
2. check that the chosen scheme's identity is available wherever botocore
   checks it (a bearer scheme with no token source must not be chosen and
   then fail at send with `NoCredentials`);
3. pass identity properties to `resolve_identity`, so S3 Express and
   similar identities can be keyed by them;
4. decide where SigV4a's ECDSA P-256 comes from. The in-repo crypto has
   none, and the client may not depend on `crt` (the layer lint's `NEVER`
   rule), so either the signer is injected through a leaf-crate trait as
   the transport is ([D9](d9-http-wire-crate.md)), or a new dependency is
   decided on its own.

**Consequences.** Adding a scheme touches the places `auth.rs`'s module
comment lists. Bearer and SigV4a operations, and every other auth type,
are refused at admission and run on Python.

**Reopens when** a card ports bearer auth, SigV4a or S3 Express.
