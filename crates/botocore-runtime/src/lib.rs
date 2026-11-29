//! botocore's runtime behaviour that every native client shares, the model
//! client and the S3 commands' CRT client alike: the text of each botocore
//! exception, standard retry mode's backoff and quota, and the User-Agent
//! header with its feature ids. Each item names
//! the botocore source it reproduces. Nothing here knows the CLI.

pub mod exceptions;
pub mod retry;
pub mod user_agent;
