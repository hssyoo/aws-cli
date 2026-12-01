//! The `s3` commands' record: the settings every client resolves
//! (`cli_core::client_config`), and the S3 client's and the transfer
//! manager's own, resolved before any native request or filesystem mutation.
use awscli_config::ParsedFiles;
use botocore_runtime::retry::RetryMode;
use cli_core::EnvMap;
use cli_core::cli_error::PythonReason;
use cli_core::client_config::{
    ChecksumMode, ClientSettings, Field, MEMORY_LIMIT_VARIABLES, Resolved, S3_ENDPOINT_KEYS,
    SettingsInputs, Source, Trust, coerce, holds_only_certificates, is_blank_path, reject_blank,
    resolve_client_arguments, resolve_globals, s3_addressing_style, trust_reason,
};
use cli_core::command::Globals;
use cli_core::endpoint_config::{AddressingStyle, S3Block};
/// What the record's transfer persona reads of the host.
pub use crt::runtime::Platform;
use crt::runtime::{
    MEMORY_LIMIT_BYTES_MIN, PART_SIZE_MAX, RETRY_ATTEMPTS_MAX, RETRY_ATTEMPTS_MIN,
    memory_limit_for_throughput,
};
use std::path::Path;
mod diagnostics;
mod transfer;
pub mod user_agent;

const TARGET_GBPS_LIST: f64 = 10.0;
/// The floor upstream applies when `crt` is preferred
/// (`MINIMUM_TARGET_THROUGHPUT_GBPS`).
const TARGET_GBPS_CRT_PREFERRED_MIN: f64 = 10.0;
/// The target upstream gives a newly eligible host the CRT has no estimate
/// for (`UNTUNED_TARGET_THROUGHPUT_GBPS`): the 256 MiB tier.
const TARGET_GBPS_UNTUNED: f64 = 4.0;
/// The target s3transfer falls back to when the CRT has no recommendation
/// (`_get_crt_throughput_target_gbps`).
const TARGET_GBPS_UNRECOMMENDED: f64 = 10.0;
const ATTEMPTS_DEFAULT: u32 = 3;
const PART_SIZE_DEFAULT: u64 = 8 << 20;
const MULTIPART_THRESHOLD_DEFAULT: u64 = 8 << 20;
const CONNECTIONS_DEFAULT: u32 = 10;
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Command {
    #[default]
    Ls,
    Cp,
    Mv,
    Rm,
    Sync,
}
impl Command {
    /// Whether the command builds a transfer manager.
    ///
    /// `s3 cp`, `s3 mv`, `s3 rm`, and `s3 sync` build one and `s3 ls` does not.
    /// The commands that build one resolve the same persona and transfer
    /// configuration.
    pub const fn transfers(self) -> bool {
        matches!(self, Self::Cp | Self::Mv | Self::Rm | Self::Sync)
    }
    /// The command's lineage as the User-Agent names it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ls => "s3.ls",
            Self::Cp => "s3.cp",
            Self::Mv => "s3.mv",
            Self::Rm => "s3.rm",
            Self::Sync => "s3.sync",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Persona {
    CrtPreferred,
    Tuned,
    NewlyEligible,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MemoryLimit {
    #[default]
    Tier,
    Override(u64),
}
/// The settings `s3 cp`'s CRT persona does not support and runs without, which
/// upstream names in one warning when it builds the transfer manager, before
/// any transfer starts (`warn_unsupported_settings`). The record collects them
/// while it resolves; `s3 cp` prints the warning once per command, straight to
/// stderr and whatever the output flags, and the command's status does not
/// change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IgnoredSettings {
    /// `max_bandwidth`, which the CRT client has no knob for.
    pub max_bandwidth: bool,
    /// `max_queue_size`, a classic transfer manager setting.
    pub max_queue_size: bool,
    /// `io_chunksize`, a classic transfer manager setting.
    pub io_chunksize: bool,
    /// `retry_mode = adaptive`, which the CRT client runs as its standard
    /// strategy.
    pub retry_mode_adaptive: bool,
    /// A `max_attempts` the CRT's standard strategy cannot express, which
    /// then keeps its own default.
    pub max_attempts: Option<u64>,
}
/// Upstream's warning, one line, with the settings in upstream's order: the
/// transfer keys in `UNSUPPORTED_OPTIONS` order, then the retry mode, then the
/// attempt count. Nothing is written when no setting is ignored.
impl std::fmt::Display for IgnoredSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut values = Vec::new();
        for (set, name) in [
            (self.max_bandwidth, "max_bandwidth"),
            (self.max_queue_size, "max_queue_size"),
            (self.io_chunksize, "io_chunksize"),
            (self.retry_mode_adaptive, "retry_mode = adaptive"),
        ] {
            if set {
                values.push(name.to_owned());
            }
        }
        if let Some(attempts) = self.max_attempts {
            debug_assert!(crt_attempts(attempts).is_none());
            values.push(format!(
                "max_attempts = {attempts} (must be between {RETRY_ATTEMPTS_MIN} and \
                    {RETRY_ATTEMPTS_MAX})"
            ));
        }
        if values.is_empty() {
            return Ok(());
        }
        writeln!(
            f,
            "warning: The following configuration values are not supported by the 'crt' s3 \
                transfer client and will be ignored: {}.",
            values.join(", ")
        )
    }
}
/// The `s3` commands' record: the settings every client resolves, and the
/// S3 client's and the transfer manager's own.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientConfig {
    pub command: Command,
    pub settings: ClientSettings,
    /// The attempts the CRT's standard strategy makes, which a configured
    /// `max_attempts` sets within its range.
    pub retry_attempts: Resolved<Option<u32>>,
    pub addressing_style: Resolved<AddressingStyle>,
    pub use_accelerate_endpoint: Resolved<bool>,
    pub use_dualstack_endpoint: Resolved<bool>,
    pub persona: Option<Resolved<Persona>>,
    pub target_gbps: Resolved<f64>,
    pub part_size: Resolved<u64>,
    pub multipart_threshold: Option<Resolved<u64>>,
    pub max_connections: Option<Resolved<u32>>,
    pub should_stream: Option<Resolved<bool>>,
    pub disk_throughput_gbps: Option<Resolved<f64>>,
    pub direct_io: Option<Resolved<bool>>,
    pub memory_limit: Resolved<MemoryLimit>,
    pub ignored: IgnoredSettings,
}
impl Default for ClientConfig {
    fn default() -> Self {
        Self::new(Command::Ls)
    }
}
impl ClientConfig {
    pub fn new(command: Command) -> Self {
        let cp = command.transfers();
        Self {
            command,
            settings: ClientSettings::new(command.label()),
            retry_attempts: Resolved::new(
                Some(ATTEMPTS_DEFAULT),
                if cp { Source::Persona } else { Source::Default },
            ),
            addressing_style: Resolved::default(),
            use_accelerate_endpoint: Resolved::default(),
            use_dualstack_endpoint: Resolved::default(),
            persona: cp.then_some(Resolved::new(Persona::NewlyEligible, Source::Default)),
            target_gbps: Resolved::new(
                if cp {
                    TARGET_GBPS_UNTUNED
                } else {
                    TARGET_GBPS_LIST
                },
                if cp { Source::Persona } else { Source::Default },
            ),
            part_size: Resolved::new(
                if cp { PART_SIZE_DEFAULT } else { 0 },
                if cp { Source::Persona } else { Source::Default },
            ),
            multipart_threshold: cp
                .then_some(Resolved::new(MULTIPART_THRESHOLD_DEFAULT, Source::Persona)),
            max_connections: cp.then_some(Resolved::new(CONNECTIONS_DEFAULT, Source::Persona)),
            should_stream: None,
            disk_throughput_gbps: None,
            direct_io: None,
            memory_limit: Resolved::default(),
            ignored: IgnoredSettings::default(),
        }
    }
    /// The `s3` block's endpoint rule inputs, which the S3 endpoint resolver
    /// combines with the endpoint settings `endpoint_config` reads.
    pub fn s3_block(&self) -> S3Block {
        S3Block {
            addressing_style: self.addressing_style.value,
            use_accelerate_endpoint: self.use_accelerate_endpoint.value,
            use_dualstack_endpoint: self.use_dualstack_endpoint.value,
        }
    }
    /// The CRT buffers unaligned parts even when direct file I/O was requested.
    pub fn download_direct_io(&self, page_size: u64) -> bool {
        self.direct_io.as_ref().is_some_and(|setting| setting.value)
            && page_size != 0
            && self.part_size.value.is_multiple_of(page_size)
    }
    pub fn memory_bytes(&self) -> u64 {
        match self.memory_limit.value {
            MemoryLimit::Tier => memory_limit_for_throughput(self.target_gbps.value),
            MemoryLimit::Override(bytes) => bytes,
        }
    }
    /// The attempts botocore's standard retries make per request of a botocore
    /// client: the configured count, or its default. `s3 cp` lists, heads a
    /// single download, and deletes a moved object with a botocore client
    /// whatever client runs its transfers, so its CRT persona makes those with
    /// the count it ignores for the transfers.
    pub fn botocore_attempts(&self) -> u64 {
        self.settings
            .max_attempts
            .as_ref()
            .map_or(u64::from(ATTEMPTS_DEFAULT), |configured| configured.value)
    }
    /// The user agent's inputs for the record, whether the command
    /// uploads and the provider its chain found
    /// ([`Self::user_agent_features`]), besides the host facts and versions
    /// [`botocore_runtime::user_agent::render`] takes.
    pub fn user_agent_inputs(
        &self,
        uploads: bool,
        credentials: Option<&str>,
    ) -> botocore_runtime::user_agent::Inputs<'_> {
        let settings = &self.settings;
        botocore_runtime::user_agent::Inputs {
            execution_env: settings.execution_env.as_ref().map(|v| v.value.as_slice()),
            features: self.user_agent_features(uploads, credentials),
            retry_mode: settings.retry_mode().value,
            app_id: settings.app_id.as_ref().map(|v| v.value.as_slice()),
            extras: botocore_runtime::user_agent::Extras {
                installer: botocore_runtime::user_agent::INSTALLER,
                prompt: botocore_runtime::user_agent::PROMPT,
                command: &settings.command,
            },
        }
    }
    /// The feature ids upstream's requests of the same command register that
    /// native can know, besides the retry mode's: the checksum settings for
    /// both commands; for `s3 ls` the paginator and the credential provider
    /// that answered, `credentials` (botocore's `METHOD`; `None` for an
    /// unsigned client or a chain that found none); for the transfer
    /// commands the transfer, its CRT client, and CRC64NVME on uploads that
    /// calculate checksums; a configured endpoint; and the agentic callers.
    /// Whether the command uploads and which provider answered are the
    /// facts the record cannot know.
    pub fn user_agent_features(
        &self,
        uploads: bool,
        credentials: Option<&str>,
    ) -> botocore_runtime::user_agent::Features {
        use botocore_runtime::user_agent::Feature;
        let mut features = self.settings.user_agent_features();
        match self.command {
            Command::Ls => {
                debug_assert!(!uploads, "a listing uploads nothing");
                features.insert(Feature::Paginator);
                if let Some(method) = credentials {
                    let provider = ::credentials::chain::features(method);
                    features.extend(provider.iter().copied());
                }
            }
            Command::Cp | Command::Mv | Command::Rm | Command::Sync => {
                features.extend(self.transfer_features(uploads).iter());
            }
        }
        features
    }
    fn transfer_features(&self, uploads: bool) -> botocore_runtime::user_agent::Features {
        use botocore_runtime::user_agent::Feature;
        let mut features = botocore_runtime::user_agent::Features::default();
        features.insert(Feature::S3Transfer);
        if let Some(persona) = &self.persona {
            features.insert(match persona.value {
                Persona::CrtPreferred => Feature::S3TransferCrtExplicit,
                Persona::Tuned | Persona::NewlyEligible => Feature::S3TransferCrtAuto,
            });
        }
        if uploads && self.settings.request_checksum.value == ChecksumMode::WhenSupported {
            features.insert(Feature::FlexibleChecksumsReqCrc64);
        }
        features
    }
}
#[derive(Debug)]
pub struct Inputs<'a, E: EnvMap> {
    pub env: &'a E,
    pub files: &'a ParsedFiles,
    pub globals: &'a Globals,
    pub command: Command,
    pub directory: &'a Path,
    pub platform: Platform,
    /// Whether the payload embeds botocore's bundle ([`CACERT_ENTRY_NAME`]).
    /// The trust store nothing configures is that bundle when it does, and
    /// the CRT's platform store when it does not, as in a system-payload
    /// build, which packs only the endpoint models. The caller that holds the
    /// payload answers, so this crate never reads the payload.
    pub embedded_trust: bool,
}
impl<'a, E: EnvMap> Inputs<'a, E> {
    /// The inputs of the settings every client resolves, for the S3 client.
    pub fn settings(&self) -> SettingsInputs<'a, E> {
        SettingsInputs {
            env: self.env,
            files: self.files,
            globals: self.globals,
            directory: self.directory,
            embedded_trust: self.embedded_trust,
            service: S3_SERVICE,
            command: self.command.label(),
        }
    }
}
/// The S3 client's service, as the configured-endpoint lookup names it.
const S3_SERVICE: &str = "s3";
/// Resolve supported values before any native request or filesystem mutation.
pub fn resolve<E: EnvMap>(inputs: &Inputs<'_, E>) -> Result<ClientConfig, PythonReason> {
    resolve_with_probe(inputs, || inputs.platform)
}
/// Defers the platform probe until validated transfer settings require it.
/// Settings resolve in the order upstream raises their errors, so the first
/// value only Python can use names the reason: botocore's client converts and
/// validates the retry settings and the keepalive switch while it computes its
/// arguments, then the CA bundle when it builds its endpoint, all before the
/// transfer configuration is built. The field readers run in [`Field::ALL`]
/// order. `s3 cp`'s CRT persona then decides which retry settings its client
/// honors, and validates the bundle chain once more for its request serializer.
/// The bundle's contents come last, once the persona that decides who loads
/// them is known.
pub fn resolve_with_probe<E: EnvMap>(
    inputs: &Inputs<'_, E>,
    probe: impl FnOnce() -> Platform,
) -> Result<ClientConfig, PythonReason> {
    let settings = inputs.settings();
    let mut config = ClientConfig::new(inputs.command);
    config.settings = cli_core::client_config::ClientSettings::new(settings.command);
    resolve_globals(&mut config.settings, inputs.globals)?;
    resolve_endpoint(&settings, &mut config)?;
    resolve_client_arguments(&settings, &mut config.settings)?;
    transfer::resolve(inputs, &mut config, probe)?;
    transfer::memory(inputs, &mut config)?;
    cli_core::client_config::user_agent::resolve(&settings, &mut config.settings)?;
    resolve_retry_attempts(&mut config)?;
    if inputs.command.transfers() {
        resolve_serializer_trust(&settings)?;
    }
    resolve_trust_contents(&settings, &config)?;
    Ok(config)
}
fn resolve_endpoint<E: EnvMap>(
    inputs: &SettingsInputs<'_, E>,
    config: &mut ClientConfig,
) -> Result<(), PythonReason> {
    if inputs.property("s3").is_some() {
        return Err(Field::S3Endpoint.reason());
    }
    let [_, accelerate_key, dualstack_key] = S3_ENDPOINT_KEYS;
    if let Some(style) = s3_addressing_style(inputs)? {
        config.addressing_style = style;
    }
    for (key, output) in [
        (accelerate_key, &mut config.use_accelerate_endpoint),
        (dualstack_key, &mut config.use_dualstack_endpoint),
    ] {
        if let Some(value) = inputs.nested(key) {
            *output = Resolved::new(coerce::boolean(value), Source::S3(key));
        }
    }
    Ok(())
}
fn resolve_serializer_trust<E: EnvMap>(inputs: &SettingsInputs<'_, E>) -> Result<(), PythonReason> {
    if inputs.globals.ca_bundle.is_none() {
        return Ok(());
    }
    let Ok(Some(value)) = inputs.first_os(Field::CaBundle) else {
        return Ok(());
    };
    if !is_blank_path(value.value) {
        return Ok(());
    }
    Err(reject_blank(&value))
}
fn resolve_trust_contents<E: EnvMap>(
    inputs: &SettingsInputs<'_, E>,
    config: &ClientConfig,
) -> Result<(), PythonReason> {
    let trust = &config.settings.trust;
    let Trust::File(path) = &trust.value else {
        return Ok(());
    };
    let source = trust.source;
    debug_assert!(
        !matches!(source, Source::Default | Source::Persona),
        "a trust file always has a supplier"
    );
    debug_assert!(config.command == Command::Ls || config.persona.is_some());
    if let Some(persona) = &config.persona {
        if !crt_loads_trust(source) {
            return Err(PythonReason::NetworkSetting);
        }
        if persona.value == Persona::CrtPreferred {
            return Ok(());
        }
    }
    if holds_only_certificates(inputs.directory, path) {
        return Ok(());
    }
    Err(trust_reason(source))
}
fn crt_loads_trust(source: Source) -> bool {
    match source {
        Source::Flag(_) | Source::Profile(_) => true,
        Source::Env(name) => name == "AWS_CA_BUNDLE",
        Source::S3(_) | Source::Default | Source::Persona => false,
    }
}
fn resolve_retry_attempts(config: &mut ClientConfig) -> Result<(), PythonReason> {
    match config.persona.as_ref().map(|persona| persona.value) {
        None => resolve_botocore_attempts(config, Source::Default),
        Some(Persona::NewlyEligible) => resolve_botocore_attempts(config, Source::Persona),
        Some(Persona::CrtPreferred | Persona::Tuned) => {
            resolve_crt_persona_attempts(config);
            Ok(())
        }
    }
}
fn resolve_botocore_attempts(
    config: &mut ClientConfig,
    default_source: Source,
) -> Result<(), PythonReason> {
    if config.settings.retry_mode().value == RetryMode::Adaptive {
        return Err(PythonReason::RetrySetting);
    }
    let Some(configured) = &config.settings.max_attempts else {
        config.retry_attempts = Resolved::new(Some(ATTEMPTS_DEFAULT), default_source);
        return Ok(());
    };
    let attempts = crt_attempts(configured.value).ok_or(PythonReason::RetrySetting)?;
    config.retry_attempts = Resolved::new(Some(attempts), configured.source);
    Ok(())
}
fn resolve_crt_persona_attempts(config: &mut ClientConfig) {
    config.ignored.retry_mode_adaptive = config.settings.retry_mode().value == RetryMode::Adaptive;
    let Some(configured) = &config.settings.max_attempts else {
        config.retry_attempts = Resolved::new(None, Source::Default);
        return;
    };
    if let Some(attempts) = crt_attempts(configured.value) {
        config.retry_attempts = Resolved::new(Some(attempts), configured.source);
    } else {
        config.ignored.max_attempts = Some(configured.value);
        config.retry_attempts = Resolved::new(None, Source::Persona);
    }
}
fn crt_attempts(attempts: u64) -> Option<u32> {
    u32::try_from(attempts)
        .ok()
        .filter(|attempts| (RETRY_ATTEMPTS_MIN..=RETRY_ATTEMPTS_MAX).contains(attempts))
}
const fn part_size_max(pool_bytes: u64) -> u64 {
    let half = pool_bytes / 2;
    if half < PART_SIZE_MAX {
        half
    } else {
        PART_SIZE_MAX
    }
}
const _: () = {
    assert!(TARGET_GBPS_UNTUNED < TARGET_GBPS_CRT_PREFERRED_MIN);
    assert!(TARGET_GBPS_LIST > 0.0);
    assert!(TARGET_GBPS_UNRECOMMENDED > 0.0);
    assert!(ATTEMPTS_DEFAULT >= RETRY_ATTEMPTS_MIN);
    assert!(ATTEMPTS_DEFAULT <= RETRY_ATTEMPTS_MAX);
    assert!(PART_SIZE_DEFAULT <= part_size_max(MEMORY_LIMIT_BYTES_MIN));
    assert!(MULTIPART_THRESHOLD_DEFAULT >= PART_SIZE_DEFAULT);
};
#[cfg(test)]
mod tests;
