//! What a client is built from (`botocore.config.Config` and the session's
//! scoped configuration), as plain values: the settings the client reads,
//! without a record of where each came from or of the command that asked
//! for the client. The CLI resolves its settings into it
//! (`service_command::client_config`).
#[doc(inline)]
pub use botocore_runtime::config::ChecksumMode;
use botocore_runtime::config::{DEFAULT_TIMEOUT_MS, client_features};
use botocore_runtime::retry::RetryMode;
use botocore_runtime::user_agent::Features;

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

/// botocore's settings when nothing configures any: signed requests,
/// `standard` retries with the service's attempts, `when_supported`
/// checksums and 60 s timeouts.
impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            signing: true,
            payload_signing: None,
            retry_mode: RetryMode::Standard,
            max_attempts: None,
            request_checksum: ChecksumMode::default(),
            response_checksum: ChecksumMode::default(),
            connect_timeout_ms: DEFAULT_TIMEOUT_MS,
            read_timeout_ms: DEFAULT_TIMEOUT_MS,
            app_id: None,
            execution_env: None,
            endpoint_override: false,
            agentic_callers: Features::default(),
        }
    }
}
