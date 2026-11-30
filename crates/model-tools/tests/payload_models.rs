//! The payload's botocore models are the in-tree AWS CLI's: every file
//! under `aws-cli/awscli/botocore/data` is the payload entry of the same
//! name, byte for byte, and the payload holds no other. The native tables
//! are derived from the payload and checked against `aws-cli/` (`cargo
//! xtask check-argparse --derived`), so a payload packed from another tree
//! would show as differences in the derivation that are none of its own.
use {awscli_argparse as _, cli_core as _, client as _, command as _, customizations as _};
use {model_tools as _, serde_json as _, service_command as _};

#[path = "payload_models/tests.rs"]
mod tests;
