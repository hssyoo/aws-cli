# D14. The S3 endpoint pieces and the crt split wait for S3 convergence

**Context.** Two command stacks resolve S3 endpoints. The model client's
core built-ins (`client::endpoint`, `CORE_BUILTINS`) are the region, FIPS,
dual-stack, the global-endpoint flags, `SDK::Endpoint` and the account id
pair; the `AWS::S3::` and `AWS::S3Control::` built-ins botocore fills from
the `s3` settings block (path style, accelerate, ARN region, multi-region
access points) exist only in the `s3` stack (`s3::endpoint`). A rule set
that needs a built-in nobody supplies is refused, so `s3api` and
`s3control` run on Python. The text that turns a rule set's error into
botocore's message is written twice: `client::endpoint::rule_error_text`
and `s3::endpoint`'s `RULE_TRANSLATIONS`, and neither has an `s3control`
branch.

The `crt` crate holds more than CRT bindings: the listing client, the S3
parts of botocore's retries, redirects, the debug logger, the process lock
and the transport. Its `RuntimeOptions` mixes HTTP fields (timeouts,
proxy, trust) with S3 transfer fields (part size, thresholds, throughput,
memory limit), which the generic transports fill with defaults.

**Decision.** None of these is split or merged now. They are steps of S3
convergence, the record the S3 convergence change writes: the S3
built-ins become a customization's (`Customization::builtins`) in the S3
customization bundle, the rule-error translation becomes one table keyed
by service with that bundle, and `crt` splits into bindings and an S3
client, with its options split to match, once the botocore-side S3 calls
run through the model client.

**Consequences.** Until then a fix to S3 endpoint behaviour or to a rule
error's text may need making in both stacks, and the S3 control-plane
commands stay on Python.

**Reopens when** the S3 customization bundle is ported, or when a defect
is fixed in one of the two copies and not the other.
