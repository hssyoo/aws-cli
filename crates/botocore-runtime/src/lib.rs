//! botocore's runtime behaviour that every native client shares, the model
//! client and the S3 commands' CRT client alike: the text of each botocore
//! exception, and standard retry mode's backoff and quota. Each item names
//! the botocore source it reproduces. Nothing here knows the CLI.

pub mod exceptions;
pub mod retry;
