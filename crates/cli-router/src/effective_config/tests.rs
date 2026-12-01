use super::sample::{sample_transfer_value, sample_value};
use super::*;
use cli_core::client_config;
use std::collections::BTreeMap;

fn files(text: &str) -> ParsedFiles {
    ParsedFiles::parse(awscli_config::Inputs {
        config: Some(awscli_config::Contents {
            source: "config",
            bytes: text.as_bytes(),
        }),
        ..Default::default()
    })
}

fn admit_ls(env: &[(&str, &str)], config: &str) -> Option<PythonReason> {
    admit_with(env, config, false, None)
}

fn admit_with(
    env: &[(&str, &str)],
    config: &str,
    cp: bool,
    profile: Option<&str>,
) -> Option<PythonReason> {
    let scope = if cp { Scope::Transfer } else { Scope::S3 };
    admit_in(env, config, scope, profile)
}

fn admit_in(
    env: &[(&str, &str)],
    config: &str,
    scope: Scope,
    profile: Option<&str>,
) -> Option<PythonReason> {
    let env = env
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect::<BTreeMap<_, _>>();
    admit(&Inputs {
        env: &env,
        shared_files: &files(config),
        cli_profile: profile,
        cli_error_format: None,
        scope,
        boto_config_credentials: false,
    })
}

const UNSUPPORTED_ROWS: &[(Source, PythonReason)] = &[
    (Source::Env("AWS_CONFIG_FILE"), PythonReason::SharedFilePath),
    (
        Source::Env("AWS_SHARED_CREDENTIALS_FILE"),
        PythonReason::SharedFilePath,
    ),
    (
        Source::Profile("proxy_client_cert"),
        PythonReason::NetworkSetting,
    ),
    (
        Source::Env("AWS_CREDENTIAL_FILE"),
        PythonReason::CredentialForm,
    ),
    (Source::Profile("role_arn"), PythonReason::CredentialForm),
    (
        Source::Profile("source_profile"),
        PythonReason::CredentialForm,
    ),
    (
        Source::Profile("credential_source"),
        PythonReason::CredentialForm,
    ),
    (Source::Profile("mfa_serial"), PythonReason::CredentialForm),
    (Source::Profile("external_id"), PythonReason::CredentialForm),
    (
        Source::Profile("role_session_name"),
        PythonReason::CredentialForm,
    ),
    (
        Source::Profile("duration_seconds"),
        PythonReason::CredentialForm,
    ),
    (
        Source::Profile("web_identity_token_file"),
        PythonReason::CredentialForm,
    ),
    (Source::Env("AWS_ROLE_ARN"), PythonReason::CredentialForm),
    (
        Source::Env("AWS_WEB_IDENTITY_TOKEN_FILE"),
        PythonReason::CredentialForm,
    ),
    (
        Source::Env("AWS_ROLE_SESSION_NAME"),
        PythonReason::CredentialForm,
    ),
    (
        Source::Profile("sso_start_url"),
        PythonReason::CredentialForm,
    ),
    (Source::Profile("sso_region"), PythonReason::CredentialForm),
    (
        Source::Profile("sso_account_id"),
        PythonReason::CredentialForm,
    ),
    (
        Source::Profile("sso_role_name"),
        PythonReason::CredentialForm,
    ),
    (Source::Profile("sso_session"), PythonReason::CredentialForm),
    (
        Source::Profile("login_session"),
        PythonReason::CredentialForm,
    ),
    (Source::ErrorFormat, PythonReason::StructuredErrorFormat),
    (
        Source::Env("AWS_CLI_OUTPUT_ENCODING"),
        PythonReason::OutputEncoding,
    ),
    (Source::Profile("cli_history"), PythonReason::HistoryEnabled),
    (
        Source::Profile("cli_timestamp_format"),
        PythonReason::OutputFormat,
    ),
    (
        Source::Profile("cli_binary_format"),
        PythonReason::ClientSetting,
    ),
    (
        Source::Chain(
            "AWS_S3_DISABLE_EXPRESS_SESSION_AUTH",
            "s3_disable_express_session_auth",
        ),
        PythonReason::ClientSetting,
    ),
    (
        Source::S3("force_path_style"),
        PythonReason::EndpointSetting,
    ),
    (Source::S3("accelerate"), PythonReason::EndpointSetting),
    (
        Source::S3("disable_multi_region_access_points"),
        PythonReason::EndpointSetting,
    ),
    (
        Source::S3("payload_signing_enabled"),
        PythonReason::TransferSetting,
    ),
    (
        Source::Chain(
            "AWS_ENDPOINT_DISCOVERY_ENABLED",
            "endpoint_discovery_enabled",
        ),
        PythonReason::ClientSetting,
    ),
    (
        Source::Chain(
            "AWS_REQUEST_MIN_COMPRESSION_SIZE_BYTES",
            "request_min_compression_size_bytes",
        ),
        PythonReason::ClientSetting,
    ),
    (
        Source::Chain("AWS_AUTH_SCHEME_PREFERENCE", "auth_scheme_preference"),
        PythonReason::ClientSetting,
    ),
    (
        Source::Chain("AWS_ACCOUNT_ID_ENDPOINT_MODE", "account_id_endpoint_mode"),
        PythonReason::EndpointSetting,
    ),
    (
        Source::Chain("AWS_ACCOUNT_ID_ENDPOINT_MODE", "account_id_endpoint_mode"),
        PythonReason::ClientSetting,
    ),
    (
        Source::Chain(
            "AWS_DISABLE_HOST_PREFIX_INJECTION",
            "disable_host_prefix_injection",
        ),
        PythonReason::ClientSetting,
    ),
    (
        Source::Chain("AWS_CSM_ENABLED", "csm_enabled"),
        PythonReason::ClientSetting,
    ),
    (
        Source::Profile("parameter_validation"),
        PythonReason::ClientSetting,
    ),
];

#[test]
fn unsupported_rows_keep_their_order_in_the_settings_table() {
    let actual = SETTINGS
        .iter()
        .filter_map(|setting| match setting.support {
            Support::Unsupported(reason) => Some((setting.source, reason)),
            Support::Honored(_) | Support::Ignored => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(actual, UNSUPPORTED_ROWS);
}

#[test]
fn overlapping_unsupported_settings_name_the_earlier_row() {
    let encoding = [("AWS_CLI_OUTPUT_ENCODING", "utf-8")];
    for (env, config, expected) in [
        (
            &encoding[..],
            "[default]\ncli_history = enabled\n",
            PythonReason::OutputEncoding,
        ),
        (
            &[][..],
            "[default]\ns3 =\n  force_path_style = true\n  payload_signing_enabled = true\n",
            PythonReason::EndpointSetting,
        ),
        (
            &encoding[..],
            "[default]\ns3 =\n  payload_signing_enabled = true\n",
            PythonReason::OutputEncoding,
        ),
    ] {
        assert_eq!(admit_ls(env, config), Some(expected), "{config:?}");
    }
}

fn read_names(source: Source) -> Vec<client_config::Source> {
    use client_config::Source as Read;
    match source {
        Source::Env(name) => vec![Read::Env(name)],
        Source::Profile(key) => vec![Read::Profile(key)],
        Source::Chain(name, key) => vec![Read::Env(name), Read::Profile(key)],
        Source::S3(key) => vec![Read::S3(key)],
        Source::ErrorFormat => vec![
            Read::Flag("--cli-error-format"),
            Read::Env("AWS_CLI_ERROR_FORMAT"),
            Read::Profile("cli_error_format"),
        ],
    }
}

#[test]
fn every_record_field_has_an_honored_row() {
    for field in Field::ALL {
        assert!(
            record_rows(field).next().is_some(),
            "ClientConfig {field:?} has no honored row"
        );
    }
}

#[test]
fn every_record_field_reads_exactly_its_rows_in_table_order() {
    for field in Field::ALL {
        let mut rows = record_rows(field)
            .flat_map(|row| read_names(row.source))
            .collect::<Vec<_>>();
        let mut read = field.settings().to_vec();
        if field == Field::Transfer {
            rows.sort_by_key(|source| source.setting_name());
            read.sort_by_key(|source| source.setting_name());
        }
        assert_eq!(rows, read, "{field:?}");
    }
}

#[test]
fn the_proxy_rows_are_the_spellings_the_proxy_reader_reads() {
    let rows = record_rows(Field::Proxy).collect::<Vec<_>>();
    assert!(rows.iter().all(|row| row.scope == Scope::All));
    let names = rows.iter().map(|row| row.source).collect::<Vec<_>>();
    assert_eq!(names, proxy::VARIABLES.map(Source::Env));
}

#[test]
#[expect(
    clippy::cognitive_complexity,
    reason = "one assertion group per record field"
)]
fn every_record_field_reads_rows_of_one_kind_of_source() {
    for row in record_rows(Field::CaBundle) {
        assert_eq!(row.scope, Scope::All);
        assert!(matches!(row.source, Source::Env(_) | Source::Profile(_)));
    }
    for row in record_rows(Field::Proxy) {
        assert!(matches!(row.source, Source::Env(_)));
        assert_eq!(row.matching, Match::Nonempty);
    }
    assert_eq!(record_rows(Field::Proxy).count(), proxy::VARIABLES.len());
    for row in record_rows(Field::TcpKeepalive) {
        assert_eq!(row.source, Source::Profile("tcp_keepalive"));
    }
    for (field, key) in [
        (Field::MaxAttempts, "max_attempts"),
        (Field::RetryMode, "retry_mode"),
    ] {
        let rows = record_rows(field).collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].scope, Scope::All);
        assert!(matches!(rows[0].source, Source::Chain(_, chain_key) if chain_key == key));
    }
    for row in record_rows(Field::Transfer) {
        assert_eq!(row.scope, Scope::Transfer);
        assert!(matches!(row.source, Source::S3(_)));
    }
}

#[test]
fn the_checksum_rows_are_the_record_s_for_both_commands() {
    for (field, source) in [
        (
            Field::RequestChecksumCalculation,
            Source::Chain(
                "AWS_REQUEST_CHECKSUM_CALCULATION",
                "request_checksum_calculation",
            ),
        ),
        (
            Field::ResponseChecksumValidation,
            Source::Chain(
                "AWS_RESPONSE_CHECKSUM_VALIDATION",
                "response_checksum_validation",
            ),
        ),
    ] {
        let rows = record_rows(field).collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, source);
        assert_eq!(rows[0].scope, Scope::All);
    }
    let env = [("AWS_REQUEST_CHECKSUM_CALCULATION", "when_required")];
    let config = "[default]\nresponse_checksum_validation = never\n";
    for cp in [false, true] {
        assert_eq!(admit_with(&env, config, cp, None), None);
    }
}

#[test]
fn the_transfer_and_memory_limit_rows_are_the_record_s_cp_only() {
    let transfer = record_rows(Field::Transfer).collect::<Vec<_>>();
    assert_eq!(transfer.len(), 11);
    assert!(transfer.iter().all(|row| row.scope == Scope::Transfer));
    let memory = record_rows(Field::MemoryLimit).collect::<Vec<_>>();
    // aws-c-s3 reads the MiB variable first.
    assert_eq!(
        memory.iter().map(|row| row.source).collect::<Vec<_>>(),
        [
            Source::Env("AWS_CRT_S3_MEMORY_LIMIT_IN_MB"),
            Source::Env("AWS_CRT_S3_MEMORY_LIMIT_IN_GIB"),
        ]
    );
    assert!(memory.iter().all(|row| row.scope == Scope::Transfer));
    for setting in SETTINGS {
        if setting.source == Source::S3("payload_signing_enabled")
            && setting.scope.covers(Scope::Transfer)
        {
            assert_eq!(
                setting.support,
                Support::Unsupported(PythonReason::TransferSetting)
            );
        }
    }
}

#[test]
fn the_s3_block_s_endpoint_rows_are_the_record_s_for_both_commands() {
    let rows = record_rows(Field::S3Endpoint).collect::<Vec<_>>();
    let keys = [
        "addressing_style",
        "use_accelerate_endpoint",
        "use_dualstack_endpoint",
    ];
    assert_eq!(rows.len(), keys.len());
    for (row, key) in rows.iter().zip(keys) {
        assert_eq!(row.source, Source::S3(key));
        assert!(row.scope.covers(Scope::S3) && row.scope.covers(Scope::Transfer));
    }
    let config = "[default]\ns3 =\n  addressing_style = bogus\n  use_accelerate_endpoint = true\n\
                  [profile scalar]\ns3 = virtual\n[profile bare]\ns3 =\n";
    for cp in [false, true] {
        assert_eq!(admit_with(&[], config, cp, None), None);
    }
}

#[test]
fn the_ca_bundle_rows_are_the_record_s_environment_first() {
    let config = "[default]\nca_bundle = /profile/ca.pem\n\
                  [profile \"spaced name\"]\nca_bundle = /spaced/ca.pem\n";
    assert_eq!(admit_with(&[], config, false, None), None);
    assert_eq!(admit_with(&[], config, true, Some("spaced name")), None);
    assert_eq!(
        record_rows(Field::CaBundle)
            .map(|row| row.source)
            .collect::<Vec<_>>(),
        [
            Source::Env("AWS_CA_BUNDLE"),
            Source::Profile("ca_bundle"),
            Source::Env("REQUESTS_CA_BUNDLE"),
        ]
    );
}

#[test]
fn samples_follow_the_row_s_consumer() {
    let sample = |source| {
        let setting = SETTINGS.iter().find(|setting| setting.source == source);
        setting.map(sample_value)
    };
    for (source, expected) in [
        (Source::Env("NO_PROXY"), "http://proxy.test:3128"),
        (Source::Env("no_proxy"), "http://proxy.test:3128"),
        (
            Source::Chain("AWS_USE_DUALSTACK_ENDPOINT", "use_dualstack_endpoint"),
            "value",
        ),
        (Source::S3("use_dualstack_endpoint"), "true"),
        (Source::S3("max_queue_size"), "100"),
        (Source::S3("max_bandwidth"), "10MB/s"),
        (Source::S3("disk_throughput"), "500MB/s"),
        (
            Source::Chain("AWS_SDK_UA_APP_ID", "sdk_ua_app_id"),
            "sample",
        ),
        (Source::Env("AWS_EXECUTION_ENV"), "sample"),
        (Source::Env("AWS_ENDPOINT_URL_S3"), "http://localhost:4566"),
        (Source::Profile("services"), "value"),
    ] {
        assert_eq!(sample(source), Some(expected), "{source:?}");
    }
    for row in record_rows(Field::Transfer) {
        let key = match row.source {
            Source::S3(key) => Some(key),
            Source::Env(_) | Source::Profile(_) | Source::Chain(..) | Source::ErrorFormat => None,
        };
        assert!(key.and_then(sample_transfer_value).is_some(), "{row:?}");
    }
}

/// The scopes a command can run in: an `s3` listing, an `s3` transfer, and
/// a model operation's client.
const COMMAND_SCOPES: [Scope; 3] = [Scope::S3, Scope::Transfer, Scope::Service];

/// No command meets two rows for one setting: a setting whose verdict
/// differs between clients has one row per scope, and the scopes are
/// disjoint for every command.
#[test]
fn every_row_is_unique_for_every_command_it_reaches() {
    for (index, row) in SETTINGS.iter().enumerate() {
        assert!(
            COMMAND_SCOPES
                .iter()
                .any(|&command| row.scope.covers(command)),
            "{row:?} reaches no command"
        );
        for later in &SETTINGS[index + 1..] {
            if later.source != row.source || later.matching != row.matching {
                continue;
            }
            let shared = COMMAND_SCOPES
                .iter()
                .find(|&&command| row.scope.covers(command) && later.scope.covers(command));
            assert!(
                shared.is_none(),
                "{row:?} and {later:?} both reach {shared:?}"
            );
        }
    }
}

#[test]
fn scopes_cover_the_commands_they_name() {
    assert!(
        COMMAND_SCOPES
            .iter()
            .all(|&command| Scope::All.covers(command))
    );
    assert!(Scope::S3.covers(Scope::S3) && Scope::S3.covers(Scope::Transfer));
    assert!(!Scope::S3.covers(Scope::Service));
    assert!(Scope::Transfer.covers(Scope::Transfer));
    assert!(!Scope::Transfer.covers(Scope::S3) && !Scope::Transfer.covers(Scope::Service));
    assert!(Scope::Service.covers(Scope::Service));
    assert!(!Scope::Service.covers(Scope::S3) && !Scope::Service.covers(Scope::Transfer));
}

/// The four `s3` block keys only an S3 client reads (`compute_s3_config`
/// feeds the S3 endpoint rules and the S3 signer) refuse the s3 commands
/// alone.
#[test]
fn the_s3_block_s_unsupported_keys_reach_the_s3_commands_only() {
    for (key, reason) in [
        ("force_path_style", PythonReason::EndpointSetting),
        ("accelerate", PythonReason::EndpointSetting),
        (
            "disable_multi_region_access_points",
            PythonReason::EndpointSetting,
        ),
        ("payload_signing_enabled", PythonReason::TransferSetting),
    ] {
        let config = format!("[default]\ns3 =\n  {key} = true\n");
        assert_eq!(
            admit_in(&[], &config, Scope::S3, None),
            Some(reason),
            "{key}"
        );
        assert_eq!(
            admit_in(&[], &config, Scope::Transfer, None),
            Some(reason),
            "{key}"
        );
        assert_eq!(admit_in(&[], &config, Scope::Service, None), None, "{key}");
    }
}

/// A validating match refuses a nested block where botocore's conversion
/// fails on a dictionary, and reads one as false where `ensure_boolean`
/// does.
#[test]
fn validating_matches_judge_a_nested_block_as_botocore_converts_it() {
    for (key, refused) in [
        ("request_min_compression_size_bytes", true),
        ("parameter_validation", true),
        ("csm_enabled", false),
    ] {
        let config = format!("[default]\n{key} =\n  nested = 1\n");
        let verdict = admit_in(&[], &config, Scope::Service, None);
        assert_eq!(verdict.is_some(), refused, "{key}");
    }
}

/// The names a row reads: environment variables, and profile keys (an `s3`
/// block key as `s3.<key>`).
fn row_names() -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    for setting in SETTINGS {
        for read in read_names(setting.source) {
            names.insert(match read {
                client_config::Source::Env(name) | client_config::Source::Profile(name) => {
                    name.to_owned()
                }
                client_config::Source::S3(key) => format!("s3.{key}"),
                client_config::Source::Flag(flag) => flag.to_owned(),
                _ => continue,
            });
        }
    }
    names
}

/// The quoted texts of `text`, in order.
fn quoted(text: &str) -> Vec<&str> {
    text.split('\'').skip(1).step_by(2).collect()
}

/// The entries of the dict `name` assigns at the top level of `source`: each
/// logical name with every text its entry quotes (environment variables,
/// config keys, defaults). A top-level line that opens no entry fails.
type Entries<'s> = Vec<(&'s str, Vec<&'s str>)>;

fn session_variables<'s>(source: &'s str, name: &str) -> Result<Entries<'s>, String> {
    let body = source
        .split_once(&format!("\n{name} = {{\n"))
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map_or("", |(body, _)| body);
    let mut entries: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in body
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
    {
        let top = line
            .strip_prefix("    ")
            .filter(|top| !top.starts_with(' '));
        match top {
            Some(top) if top.starts_with(['(', ')', ']']) => {}
            Some(top) => {
                let key = top
                    .strip_prefix('\'')
                    .and_then(|rest| rest.split_once("': "));
                let (key, rest) = key.ok_or(format!("unread entry {line:?}"))?;
                entries.push((key, quoted(rest)));
            }
            None => {
                let last = entries.last_mut().ok_or(format!("unread line {line:?}"))?;
                last.1.extend(quoted(line));
            }
        }
    }
    Ok(entries)
}

/// The CLI's own chains (`CLIDriver._update_config_chain`): each logical
/// name with the variables and keys its chain method names.
fn cli_chains(source: &str) -> Result<Entries<'_>, String> {
    let body = source
        .split_once("    def _update_config_chain(self):\n")
        .and_then(|(_, rest)| rest.split_once("\n    def "))
        .map_or("", |(body, _)| body);
    let calls = body.split("set_config_provider(").skip(1);
    let mut chains = Vec::new();
    for call in calls {
        let logical = quoted(call).first().copied().unwrap_or_default();
        let method = call
            .split("self.")
            .nth(1)
            .and_then(|rest| rest.split_once('('));
        let method = method.map_or("", |(method, _)| method);
        let definition = source
            .split_once(&format!("    def {method}(self):\n"))
            .and_then(|(_, rest)| rest.split("\n    def ").next())
            .ok_or(format!("no chain method {method:?} for {logical}"))?;
        let names = (definition.split("name='").skip(1))
            .filter_map(|rest| rest.split_once('\'').map(|(name, _)| name))
            .collect();
        chains.push((logical, names));
    }
    Ok(chains)
}

/// The session variables that need no row, each with why.
const NOT_APPLICABLE: &[(&str, &str)] = &[
    (
        "profile",
        "aws_profile::select picks the profile before any row is read",
    ),
    (
        "csm_host",
        "read only when csm_enabled is true, whose row routes to Python",
    ),
    (
        "csm_port",
        "read only when csm_enabled is true, whose row routes to Python",
    ),
    (
        "csm_client_id",
        "read only when csm_enabled is true, whose row routes to Python",
    ),
    (
        "cli_auto_prompt",
        "cli_error::dispose_native resolves it from the literal argv after routing",
    ),
];

/// The logical names among `every` that no row reads and that are not
/// listed; an error for a listed one a row reads, or a stale listing.
fn uncovered<'a>(
    every: impl IntoIterator<Item = (&'a str, Vec<String>)>,
    rows: &std::collections::BTreeSet<String>,
    listed: &[(&str, &str)],
) -> Result<Vec<&'a str>, String> {
    let (mut missing, mut used) = (Vec::new(), Vec::new());
    for (logical, names) in every {
        let read = names.iter().any(|name| rows.contains(name));
        let excused = listed.iter().any(|(name, _)| *name == logical);
        if read && excused {
            return Err(format!("{logical} has a row and is listed"));
        }
        if excused {
            used.push(logical);
        } else if !read {
            missing.push(logical);
        }
    }
    match listed.iter().find(|(name, _)| !used.contains(name)) {
        Some((name, _)) => Err(format!("a stale listing for {name}")),
        None => Ok(missing),
    }
}

/// Every botocore session variable, every `s3` config variable and every
/// chain the CLI adds has a row that reads one of its names, or is listed
/// as needing none: a variable upstream adds then fails here, where the
/// native route would otherwise silently ignore it.
#[test]
fn every_session_variable_has_a_row_or_is_listed() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../aws-cli/awscli");
    let botocore = std::fs::read_to_string(root.join("botocore/configprovider.py"))?;
    let cli = std::fs::read_to_string(root.join("clidriver.py"))?;
    let session = session_variables(&botocore, "BOTOCORE_DEFAUT_SESSION_VARIABLES")?;
    let s3 = session_variables(&botocore, "DEFAULT_S3_CONFIG_VARS")?;
    let chains = cli_chains(&cli)?;
    assert!(session.len() >= 30 && s3.len() >= 6 && chains.len() >= 7);
    let s3 = s3.into_iter().map(|(logical, names)| {
        let names = names
            .iter()
            .flat_map(|name| [(*name).to_owned(), format!("s3.{name}")]);
        (logical, names.collect::<Vec<_>>())
    });
    let every = (session
        .into_iter()
        .map(|(logical, names)| (logical, owned(&names))))
    .chain(s3)
    .chain(
        chains
            .into_iter()
            .map(|(logical, names)| (logical, owned(&names))),
    );
    let missing = uncovered(every, &row_names(), NOT_APPLICABLE)?;
    assert_eq!(missing, Vec::<&str>::new(), "variables with no row");
    Ok(())
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The completeness check's own evasions all fail: a new variable no row
/// reads, one listed although a row reads it, a stale listing, an entry
/// or chain the scan cannot read, and a table the scan cannot find.
#[test]
fn the_settings_check_fails_closed() {
    let rows = row_names();
    let new = [("brand_new", owned(&["brand_new", "AWS_BRAND_NEW"]))];
    assert_eq!(uncovered(new.clone(), &rows, &[]), Ok(vec!["brand_new"]));
    let region = [("region", owned(&["region", "AWS_REGION"]))];
    assert!(uncovered(region, &rows, &[("region", "x")]).is_err());
    assert!(uncovered(new.clone(), &rows, &[("brand_new", "x"), ("gone", "x")]).is_err());
    let source = "\nT = {\n    'a': ('a', 'AWS_A',\n        None),\n    # note\n}\n";
    assert_eq!(
        session_variables(source, "T"),
        Ok(vec![("a", vec!["a", "AWS_A"])])
    );
    assert_eq!(session_variables(source, "U"), Ok(Vec::new()));
    let unread = "\nT = {\n    \"a\": ('a', 'AWS_A'),\n}\n";
    assert!(session_variables(unread, "T").is_err());
    let cli = "    def _update_config_chain(self):\n        x.set_config_provider(\n            \
               'output', self._construct_missing()\n        )\n\n    def other(self):\n";
    assert!(cli_chains(cli).is_err());
}

/// Why the credential rows of `settings` are not the chain's table
/// `providers`, if they are not: each key or variable a provider reads
/// natively must have a credentials row, each one a provider refuses (a
/// provider the chain lacks, or a native one's `refused`) must send the
/// invocation to Python, no key may be both, no credential row may
/// name anything no provider reads, a chain row's variable and key must be
/// one provider's, and every credential row reaches every command with any
/// value. The boto config provider's variable has no row:
/// `credentials_need_python` asks whether its file supplies credentials
/// (`boto_config_credentials`).
fn credential_rows_mismatch(
    providers: &[credentials::chain::ProviderInfo],
    settings: &[Setting],
) -> Option<String> {
    use std::collections::BTreeSet;
    let names = |native: bool| -> BTreeSet<String> {
        providers
            .iter()
            .flat_map(|info| {
                let keys = info
                    .profile_keys
                    .iter()
                    .map(|key| (Source::Profile(key), *key));
                let variables = info.variables.iter().map(|name| (Source::Env(name), *name));
                let read = move |(_, name): &(Source, &str)| info.reads_natively(name) == native;
                keys.chain(variables).filter(read)
            })
            .filter(|(source, _)| *source != Source::Env("BOTO_CONFIG"))
            .map(|(source, _)| format!("{source:?}"))
            .collect()
    };
    let (native, python) = (names(true), names(false));
    if let Some(both) = native.intersection(&python).next() {
        return Some(format!("{both} is read natively and refused"));
    }
    let credential = |support: Support| {
        support == CREDENTIALS_ROW || support == Support::Unsupported(PythonReason::CredentialForm)
    };
    for setting in settings
        .iter()
        .filter(|setting| credential(setting.support))
    {
        if setting.scope != Scope::All || setting.matching != Match::Present {
            return Some(format!(
                "{setting:?} does not reach every command with any value"
            ));
        }
        if let Source::Chain(name, key) = setting.source {
            let paired = providers
                .iter()
                .any(|info| info.variables.contains(&name) && info.profile_keys.contains(&key));
            if !paired {
                return Some(format!("{setting:?} pairs two providers' settings"));
            }
        }
    }
    // A chain row stands for its variable and its key.
    let rows = |support: Support| -> BTreeSet<String> {
        settings
            .iter()
            .filter(|setting| setting.support == support)
            .flat_map(|setting| match setting.source {
                Source::Chain(name, key) => vec![Source::Env(name), Source::Profile(key)],
                source => vec![source],
            })
            .map(|source| format!("{source:?}"))
            .collect()
    };
    let honored = rows(CREDENTIALS_ROW);
    if honored != native {
        return Some(format!(
            "credential rows {honored:?}, native providers' {native:?}"
        ));
    }
    let refused = rows(Support::Unsupported(PythonReason::CredentialForm));
    (refused != python).then(|| format!("refused rows {refused:?}, missing providers' {python:?}"))
}

#[test]
fn the_credential_rows_are_the_chains_providers() {
    let mismatch = credential_rows_mismatch(credentials::chain::PROVIDERS, SETTINGS);
    assert_eq!(mismatch, None);
}

/// A credential row reaching every command with any value.
const fn row(source: Source, support: Support) -> Setting {
    Setting {
        source,
        support,
        matching: Match::Present,
        scope: Scope::All,
    }
}

/// The settings table without the rows for `sources`.
fn without(sources: &[Source]) -> Vec<Setting> {
    SETTINGS
        .iter()
        .copied()
        .filter(|setting| !sources.contains(&setting.source))
        .collect()
}

/// The check above attacked: each change below to the table or the rows
/// must be caught.
#[test]
fn a_credential_row_out_of_step_with_the_chain_is_caught() {
    use credentials::chain::{PROVIDERS, ProviderInfo};
    let refused = Support::Unsupported(PythonReason::CredentialForm);
    let mut evasions: Vec<(&str, Vec<ProviderInfo>, Vec<Setting>)> = Vec::new();
    // 1. A native provider's key whose row is dropped.
    evasions.push((
        "dropped",
        PROVIDERS.to_vec(),
        without(&[Source::Env("AWS_ACCOUNT_ID")]),
    ));
    // 2. A native provider's key refused instead of honored.
    let mut flipped = without(&[Source::Profile("credential_process")]);
    flipped.push(row(Source::Profile("credential_process"), refused));
    evasions.push(("refused native key", PROVIDERS.to_vec(), flipped));
    // 3. A missing provider's key honored.
    let mut honored = without(&[Source::Profile("role_arn")]);
    honored.push(row(Source::Profile("role_arn"), CREDENTIALS_ROW));
    evasions.push(("honored missing key", PROVIDERS.to_vec(), honored));
    // 4. A credential row for a key no provider reads.
    let mut stray = SETTINGS.to_vec();
    stray.push(row(Source::Profile("aws_nonexistent_key"), CREDENTIALS_ROW));
    evasions.push(("stray row", PROVIDERS.to_vec(), stray));
    // 5. A provider ported in the table, its rows left refusing.
    let mut ported = PROVIDERS.to_vec();
    for info in &mut ported {
        if info.method == "login" {
            info.native = true;
        }
    }
    evasions.push(("ported, rows unchanged", ported, SETTINGS.to_vec()));
    // 6. A refusal narrowed to the s3 commands, so model commands run it.
    let mut narrowed = without(&[Source::Profile("sso_session")]);
    narrowed.push(Setting {
        scope: Scope::S3,
        ..row(Source::Profile("sso_session"), refused)
    });
    evasions.push(("narrowed scope", PROVIDERS.to_vec(), narrowed));
    // 7. A refusal that only some values engage.
    let mut partial = without(&[Source::Profile("mfa_serial")]);
    partial.push(Setting {
        matching: Match::Nonempty,
        ..row(Source::Profile("mfa_serial"), refused)
    });
    evasions.push(("partial match", PROVIDERS.to_vec(), partial));
    // 8. A chain row pairing one provider's variable with another's key.
    let mut crossed = SETTINGS.to_vec();
    crossed.push(row(
        Source::Chain("AWS_METADATA_SERVICE_TIMEOUT", "aws_session_token"),
        CREDENTIALS_ROW,
    ));
    evasions.push(("crossed chain row", PROVIDERS.to_vec(), crossed));
    // 9. A key both a native and a missing provider claim.
    let mut claimed = PROVIDERS.to_vec();
    for info in &mut claimed {
        if info.method == "sso" {
            info.profile_keys = &["aws_access_key_id"];
        }
    }
    evasions.push(("claimed twice", claimed, SETTINGS.to_vec()));
    for (name, providers, settings) in evasions {
        assert!(
            credential_rows_mismatch(&providers, &settings).is_some(),
            "{name} was not caught"
        );
    }
}

/// The per-key half of the check attacked: a provider's `refused` keys
/// out of step with their rows must be caught, and the same tables with
/// their rows brought into step must pass.
#[test]
fn a_refused_key_out_of_step_with_its_row_is_caught() {
    use credentials::chain::{PROVIDERS, ProviderInfo};
    let refused = Support::Unsupported(PythonReason::CredentialForm);
    let mut evasions: Vec<(&str, Vec<ProviderInfo>, Vec<Setting>)> = Vec::new();
    // 10. A key a native provider refuses, its row left honoring it.
    let mut process_refused = PROVIDERS.to_vec();
    for info in &mut process_refused {
        if info.method == "custom-process" {
            info.refused = &["credential_process"];
        }
    }
    evasions.push((
        "refused key honored",
        process_refused.clone(),
        SETTINGS.to_vec(),
    ));
    // 11. A partly native provider whose supported keys are left refusing.
    // The keys it shares with web identity stay refused, so only the
    // per-key check, not the intersection, can catch this.
    let shared_and_mfa: &[&str] = &["role_arn", "role_session_name", "mfa_serial"];
    let mut assume_role = PROVIDERS.to_vec();
    for info in &mut assume_role {
        if info.method == "assume-role" {
            info.native = true;
            info.refused = shared_and_mfa;
        }
    }
    evasions.push((
        "supported key refused",
        assume_role.clone(),
        SETTINGS.to_vec(),
    ));
    for (name, providers, settings) in evasions {
        assert!(
            credential_rows_mismatch(&providers, &settings).is_some(),
            "{name} was not caught"
        );
    }
    // Positive controls.
    let mut flipped = without(&[Source::Profile("credential_process")]);
    flipped.push(row(Source::Profile("credential_process"), refused));
    assert_eq!(credential_rows_mismatch(&process_refused, &flipped), None);
    let supported = [
        "source_profile",
        "credential_source",
        "external_id",
        "duration_seconds",
    ];
    let mut ported = without(&supported.map(Source::Profile));
    ported.extend(supported.map(|key| row(Source::Profile(key), CREDENTIALS_ROW)));
    assert_eq!(credential_rows_mismatch(&assume_role, &ported), None);
}

/// The validations botocore runs as it creates any client, an s3 command's
/// included, refuse the s3 commands as they do a model operation.
#[test]
fn every_client_s_validations_refuse_the_s3_commands() {
    for (env, config) in [
        (&[][..], "[default]\ncli_timestamp_format = bogus\n"),
        (&[][..], "[default]\ncli_binary_format = bogus\n"),
        (&[("AWS_S3_DISABLE_EXPRESS_SESSION_AUTH", "maybe")][..], ""),
        (&[("AWS_REQUEST_MIN_COMPRESSION_SIZE_BYTES", "0")][..], ""),
        (&[][..], "[default]\naccount_id_endpoint_mode = bogus\n"),
    ] {
        assert!(admit_ls(env, config).is_some(), "{env:?} {config:?}");
    }
    for (env, config) in [
        (&[][..], "[default]\ncli_timestamp_format = wire\n"),
        (
            &[][..],
            "[default]\ncli_binary_format = raw-in-base64-out\n",
        ),
        (&[("AWS_S3_DISABLE_EXPRESS_SESSION_AUTH", "TRUE")][..], ""),
        (
            &[("AWS_REQUEST_MIN_COMPRESSION_SIZE_BYTES", "10240")][..],
            "",
        ),
        (&[][..], "[default]\naccount_id_endpoint_mode = disabled\n"),
    ] {
        assert_eq!(admit_ls(env, config), None, "{env:?} {config:?}");
    }
}
