//! The request and response the call pipeline passes around, as botocore's
//! `AWSPreparedRequest` and its HTTP response hold them: `http-wire`'s,
//! which every transport sends.
pub use http_wire::{Headers, HttpRequest, HttpResponse, Method, Url};
