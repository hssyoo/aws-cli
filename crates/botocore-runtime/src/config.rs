//! botocore's client configuration behaviour (`botocore.config.Config` and
//! the session's scoped configuration): the checksum modes, the default
//! timeouts, and the User-Agent feature ids a client's settings decide.
//! The model client's record of those settings is `client::ClientConfig`.
use crate::user_agent::{Feature, Features};

/// `request_checksum_calculation` and `response_checksum_validation`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChecksumMode {
    #[default]
    WhenSupported,
    WhenRequired,
}

/// The connect and read timeouts, in milliseconds, when nothing configures
/// them: botocore's `DEFAULT_TIMEOUT` of 60 s (endpoint.py).
pub const DEFAULT_TIMEOUT_MS: u32 = 60_000;

/// The feature ids every client's requests register that its settings
/// decide: the agentic callers, a configured endpoint
/// (`ClientArgsCreator.compute_client_args`), and the two checksum modes
/// (`_register_checksum_config_feature_ids`), which every client registers
/// as it is built.
pub fn client_features(
    agentic_callers: Features,
    endpoint_override: bool,
    request_checksum: ChecksumMode,
    response_checksum: ChecksumMode,
) -> Features {
    let mut features = agentic_callers;
    if endpoint_override {
        features.insert(Feature::EndpointOverride);
    }
    features.insert(match request_checksum {
        ChecksumMode::WhenSupported => Feature::FlexibleChecksumsReqWhenSupported,
        ChecksumMode::WhenRequired => Feature::FlexibleChecksumsReqWhenRequired,
    });
    features.insert(match response_checksum {
        ChecksumMode::WhenSupported => Feature::FlexibleChecksumsResWhenSupported,
        ChecksumMode::WhenRequired => Feature::FlexibleChecksumsResWhenRequired,
    });
    features
}
