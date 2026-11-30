//! botocore's runtime behaviour that every native client shares, the model
//! client and the S3 commands' CRT client alike: a client's configuration
//! defaults,
//! the text of each botocore
//! exception, standard retry mode's backoff and quota, the User-Agent header
//! with its feature ids, region name validation, and the proxy routes a
//! request takes. Each item names
//! the botocore source it reproduces. Nothing here knows the CLI.

pub mod config;
pub mod exceptions;
pub mod proxy;
pub mod region;
pub mod retry;
pub mod user_agent;
