//! What a botocore client is built from (`botocore.config.Config` and the
//! session's scoped configuration), as plain values: the settings the
//! native model client reads, without a record of where each came from or
//! of the command that asked for the client.
use crate::retry::RetryMode;
use crate::user_agent::{Feature, Features};

/// `request_checksum_calculation` and `response_checksum_validation`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChecksumMode {
    #[default]
    WhenSupported,
    WhenRequired,
}

/// A client's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfig {
    /// Whether requests are signed: `--no-sign-request` turns it off.
    pub signing: bool,
    /// The `s3` block's `payload_signing_enabled`, when set.
    pub payload_signing: Option<bool>,
    /// The retry mode the client runs.
    pub retry_mode: RetryMode,
    /// `max_attempts`, when configured.
    pub max_attempts: Option<u64>,
    pub request_checksum: ChecksumMode,
    pub response_checksum: ChecksumMode,
    /// The connect and read timeouts in milliseconds, 0 for none.
    pub connect_timeout_ms: u32,
    pub read_timeout_ms: u32,
    /// `user_agent_appid` and `AWS_EXECUTION_ENV`, as the User-Agent
    /// reports them.
    pub app_id: Option<Vec<u8>>,
    pub execution_env: Option<Vec<u8>>,
    /// Whether an endpoint is configured for the client's service.
    pub endpoint_override: bool,
    /// The agentic callers the environment names.
    pub agentic_callers: Features,
}

impl ClientConfig {
    /// The User-Agent feature ids the settings decide ([`client_features`]).
    pub fn user_agent_features(&self) -> Features {
        client_features(
            self.agentic_callers,
            self.endpoint_override,
            self.request_checksum,
            self.response_checksum,
        )
    }
}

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
