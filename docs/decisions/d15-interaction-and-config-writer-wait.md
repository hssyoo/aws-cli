# D15. The interaction slot and the config writer wait for the credential forms

**Context.** botocore and the CLI read the terminal and write files in a
few places: the MFA prompt of assume-role, the SSO login flow, and the
JSON caches for assumed-role credentials and SSO tokens, plus
`aws configure`, which writes the config and credentials files. Here the
command context (`command::spec::Context`) carries the environment, the
shared files, the globals, the directory and the two output streams, but
no terminal or prompter. TTY checks are made where they are needed
(`aws-cli`'s invocation, the `s3` download diagnostics). The credential
services bundle declares a prompter and the two caches
([D4](d4-single-implementation-slots.md), "declared extension points"),
and nothing implements them. `awscli-config` only reads.

**Decision.** Add no interaction slot and no writer now. Each arrives with
its first user, a credential form that needs it (assume-role with
`mfa_serial`, SSO, web identity), which also fills the matching services
slot. Until then the router hands those forms, and `aws configure`, to
Python.

**Consequences.** The ad hoc TTY checks stay until the slot exists; the
slot's port moves them behind it. Nothing in the native route prompts or
writes a config or cache file.

**Reopens when** the first credential form that prompts or caches is
ported, or a native command needs to write the config files.
