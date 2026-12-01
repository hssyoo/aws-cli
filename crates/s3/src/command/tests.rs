use super::*;
use crate::client_config::{ClientConfig, Command};
use cli_core::SnapshotEnv;
use cli_core::client_config::{Resolved, Source};

#[test]
#[cfg_attr(
    miri,
    ignore = "opens a file without blocking, which Miri does not support"
)]
fn listing_memory_is_explicit_while_transfers_delegate_the_environment() {
    let listing = ClientConfig::new(Command::Ls);
    let options = client_options(&listing, false, None);
    assert_eq!(options.throughput_target_gbps, 10.0);
    assert_eq!(options.memory_limit_in_bytes, 2 << 30);
    assert_eq!(
        client_options(&ClientConfig::new(Command::Cp), true, None).memory_limit_in_bytes,
        0
    );
}

#[test]
#[cfg_attr(
    miri,
    ignore = "opens a file without blocking, which Miri does not support"
)]
fn client_record_preserves_transfer_socket_credentials_and_checksum_options() {
    use cli_core::client_config::{ChecksumMode, Trust};
    let client = ClientConfig {
        settings: cli_core::client_config::ClientSettings {
            trust: Resolved::new(Trust::File("trust.pem".into()), Source::Flag("--ca-bundle")),
            signing: Resolved::new(false, Source::Flag("--no-sign-request")),
            keep_alive: Resolved::new(true, Source::Profile("tcp_keepalive")),
            connect_timeout_ms: Resolved::new(5000, Source::Flag("--cli-connect-timeout")),
            request_checksum: Resolved::new(ChecksumMode::WhenRequired, Source::Default),
            response_checksum: Resolved::new(ChecksumMode::WhenRequired, Source::Default),
            ..ClientConfig::new(Command::Cp).settings
        },
        retry_attempts: Resolved::new(Some(4), Source::Env("AWS_MAX_ATTEMPTS")),
        target_gbps: Resolved::new(25.0, Source::S3("target_bandwidth")),
        part_size: Resolved::new(16 << 20, Source::S3("multipart_chunksize")),
        multipart_threshold: Some(Resolved::new(32 << 20, Source::S3("multipart_threshold"))),
        max_connections: Some(Resolved::new(3, Source::S3("max_concurrent_requests"))),
        direct_io: Some(Resolved::new(true, Source::S3("direct_io"))),
        ..ClientConfig::new(Command::Cp)
    };
    let options = client_options(&client, true, None);
    assert_client_identity_and_socket_options(&options);
    assert_client_transfer_options(&options);
}

#[cfg(unix)]
#[test]
#[cfg_attr(
    miri,
    ignore = "opens a file without blocking, which Miri does not support"
)]
fn client_record_preserves_non_unicode_trust_path_bytes() {
    use cli_core::client_config::Trust;
    use std::os::unix::ffi::OsStrExt;
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(b"ca\xff.pem"));
    let client = ClientConfig {
        settings: cli_core::client_config::ClientSettings {
            trust: Resolved::new(Trust::File(path.into()), Source::Env("AWS_CA_BUNDLE")),
            ..ClientConfig::new(Command::Ls).settings
        },
        ..ClientConfig::new(Command::Ls)
    };
    assert_eq!(
        client_options(&client, false, None).trust,
        crt::runtime::Trust::File {
            path: path.into(),
            setting: "AWS_CA_BUNDLE"
        }
    );
}

fn payload() -> std::io::Result<Vec<u8>> {
    let prefix = std::env::var_os("AWS_NATIVE_FALLBACK_PREFIX")
        .ok_or_else(|| std::io::Error::other("native payload prefix missing"))?;
    std::fs::read(std::path::PathBuf::from(prefix).join("awscli-v2.blob"))
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn proxy_inputs_reach_options_for_the_selected_endpoint_scheme()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let env = cli_core::SnapshotEnv::from_pairs([
        ("HTTPS_PROXY", "http://upper:80"),
        ("http_proxy", "http://lower:80"),
    ]);
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let client = ClientConfig::new(Command::Ls);
    for (endpoint, expected) in [
        ("http://localhost:4566", "http://lower:80"),
        ("https://localhost:4566", "http://upper:80"),
    ] {
        let globals = cli_core::command::Globals {
            endpoint_url: Some(endpoint.into()),
            ..Default::default()
        };
        let context = CommandContext {
            services: crate::credentials::test_services(),
            env: &env,
            shared_files: &files,
            globals: &globals,
            client: &client,
            directory: std::path::Path::new("/"),
            payload: &bytes,
            endpoint_rules: crate::endpoint_rules::payload_rules(&bytes),
        };
        let options = runtime_options(&context, Some("bucket"), false)?;
        assert_eq!(options.proxy_url.as_deref(), Some(expected));
    }
    Ok(())
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn listing_endpoint_rule_errors_reach_the_general_handler_without_a_request()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let env = std::collections::BTreeMap::<String, String>::new();
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let mut client = ClientConfig::new(Command::Ls);
    client.use_accelerate_endpoint.value = true;
    for (bucket, region, endpoint, expected) in [
        (
            "bucket.with.dots",
            "us-east-1",
            None,
            "Path-style addressing cannot be used with S3 Accelerate",
        ),
        (
            "bucket",
            "us-east-1",
            Some("http://127.0.0.1:9"),
            "A custom endpoint cannot be combined with S3 Accelerate",
        ),
        (
            "bucket",
            "cn-north-1",
            None,
            "S3 Accelerate cannot be used in this region",
        ),
    ] {
        let globals = cli_core::command::Globals {
            region: Some(region.into()),
            endpoint_url: endpoint.map(str::to_owned),
            ..Default::default()
        };
        let context = CommandContext {
            services: crate::credentials::test_services(),
            env: &env,
            shared_files: &files,
            globals: &globals,
            client: &client,
            directory: std::path::Path::new("/"),
            payload: &bytes,
            endpoint_rules: crate::endpoint_rules::payload_rules(&bytes),
        };
        let result = runtime_options(&context, Some(bucket), false);
        let error = result.err().ok_or("expected endpoint rule failure")?;
        assert_eq!(error.category, Category::General);
        assert_eq!(error.message, expected.as_bytes());
    }
    Ok(())
}

fn refused_copy(
    env: &std::collections::BTreeMap<String, String>,
    bytes: &[u8],
) -> Result<PreparedRuntime, CommandFailure> {
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let mut client = ClientConfig::new(Command::Cp);
    client.use_accelerate_endpoint.value = true;
    let globals = cli_core::command::Globals {
        region: Some("us-west-2".into()),
        ..Default::default()
    };
    let context = CommandContext {
        services: crate::credentials::test_services(),
        env,
        shared_files: &files,
        globals: &globals,
        client: &client,
        directory: std::path::Path::new("/"),
        payload: bytes,
        endpoint_rules: crate::endpoint_rules::payload_rules(bytes),
    };
    copy_runtime_options(&context, Some("bucket.with.dots"), false)
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn refused_endpoints_validate_the_client_before_returning_the_rule_error()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let mut prepared = refused_copy(&Default::default(), &bytes)?;
    let refusal = prepared.refusal.ok_or("expected an endpoint refusal")?;
    assert_eq!(
        refusal.message,
        "Path-style addressing cannot be used with S3 Accelerate"
    );
    assert_eq!(
        refusal.client_url.as_deref(),
        Some("https://s3.us-west-2.amazonaws.com")
    );
    prepared.options.trust = crt::runtime::Trust::Pem(b"not a certificate\n".to_vec());
    let endpoint_url = refusal.client_url.as_deref().unwrap_or_default();
    let error = validate_refused_client(&prepared.options, endpoint_url, false)
        .err()
        .ok_or("expected a client setup failure")?;
    assert_eq!(error.category, Category::General);
    assert_eq!(
        error.message,
        b"34 (AWS_ERROR_INVALID_ARGUMENT): An invalid argument was passed to a function."
    );
    Ok(())
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn refused_endpoints_validate_the_client_without_resolving_a_proxy()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let env = std::collections::BTreeMap::from([(
        "HTTPS_PROXY".to_owned(),
        "http://proxy:bad".to_owned(),
    )]);
    let prepared = refused_copy(&env, &bytes)?;
    assert_eq!(prepared.options.proxy_url, None);
    let refusal = prepared.refusal.ok_or("expected an endpoint refusal")?;
    let endpoint_url = refusal.client_url.as_deref().unwrap_or_default();
    validate_refused_client(&prepared.options, endpoint_url, false)?;
    Ok(())
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn bypass_resolution_distinguishes_configured_regions_from_the_sdk_default()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let client = ClientConfig::new(Command::Ls);
    for (flag, name, value, config, configured) in [
        (None, "AWS_REGION", "", "", false),
        (
            None,
            "AWS_DEFAULT_REGION",
            "",
            "[default]\nregion=\n",
            false,
        ),
        (Some("us-east-1"), "AWS_REGION", "", "", true),
        (None, "AWS_REGION", "us-east-1", "", true),
        (None, "AWS_DEFAULT_REGION", "us-east-1", "", true),
        (
            None,
            "AWS_REGION",
            "",
            "[default]\nregion=us-east-1\n",
            true,
        ),
    ] {
        let files = awscli_config::ParsedFiles::parse(awscli_config::Inputs {
            config: Some(awscli_config::Contents {
                bytes: config.as_bytes(),
                source: "config",
            }),
            ..Default::default()
        });
        let globals = cli_core::command::Globals {
            region: flag.map(str::to_owned),
            ..Default::default()
        };
        for bypass_list in [true, false] {
            let mut env = std::collections::BTreeMap::from([
                ("HTTPS_PROXY".to_owned(), "http://proxy:80".to_owned()),
                (name.into(), value.into()),
            ]);
            if bypass_list {
                env.insert("NO_PROXY".to_owned(), "s3.amazonaws.com".to_owned());
            }
            let context = CommandContext {
                services: crate::credentials::test_services(),
                env: &env,
                shared_files: &files,
                globals: &globals,
                client: &client,
                directory: std::path::Path::new("/"),
                payload: &bytes,
                endpoint_rules: crate::endpoint_rules::payload_rules(&bytes),
            };
            let options = runtime_options(&context, Some("bucket"), false)?;
            let bypassed = (bypass_list && !configured).then_some("s3.amazonaws.com");
            let proxy = bypassed.is_none().then_some("http://proxy:80");
            assert_eq!(options.proxy_bypass_netloc.as_deref(), bypassed, "{env:?}");
            assert_eq!(options.proxy_url.as_deref(), proxy, "{env:?}");
        }
    }
    Ok(())
}

fn assert_client_identity_and_socket_options(options: &RuntimeOptions) {
    assert!(options.no_sign_request);
    // An unsigned client asks no provider.
    assert_eq!(options.credentials, crt::credentials::Source::default());
    assert_eq!(
        options.trust,
        crt::runtime::Trust::File {
            path: "trust.pem".into(),
            setting: "--ca-bundle"
        }
    );
    assert!(options.keep_alive);
    assert_eq!(options.connect_timeout_ms, 5000);
    assert_eq!(options.max_attempts, Some(4));
}

fn assert_client_transfer_options(options: &RuntimeOptions) {
    assert_eq!(options.throughput_target_gbps, 25.0);
    assert_eq!(options.part_size, 16 << 20);
    assert_eq!(options.multipart_upload_threshold, Some(32 << 20));
    assert_eq!(options.single_request_threshold, Some(32 << 20));
    assert_eq!(options.max_active_connections_override, 3);
    assert!(options.file_io.is_some_and(|file_io| file_io.direct_io));
    assert_eq!(
        options.request_checksum_calculation,
        crt::runtime::ChecksumMode::WhenRequired
    );
    assert_eq!(
        options.response_checksum_validation,
        crt::runtime::ChecksumMode::WhenRequired
    );
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
#[expect(
    clippy::too_many_lines,
    reason = "one table keeps every scheme and proxy setting"
)]
fn client_proxy_bypass_uses_the_configured_client_host_for_each_scheme()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let mut client = ClientConfig::new(Command::Ls);
    client.addressing_style.value = cli_core::client_config::AddressingStyle::Virtual;
    for (endpoint, bucket, no_proxy, expected_url, expected_proxy, bypassed) in [
        (
            Some("http://localhost:9"),
            None,
            true,
            "http://localhost:9",
            None,
            Some("localhost:9"),
        ),
        (
            Some("https://s3.internal.test"),
            Some("bucket"),
            true,
            "https://bucket.s3.internal.test",
            None,
            Some("s3.internal.test"),
        ),
        (
            None,
            Some("bucket"),
            true,
            "https://bucket.s3.us-west-2.amazonaws.com",
            Some("http://secure:80"),
            None,
        ),
        (
            Some("http://s3.test"),
            None,
            true,
            "http://s3.test",
            Some("http://clear:80"),
            None,
        ),
        (
            Some("https://localhost"),
            None,
            false,
            "https://localhost",
            Some("http://secure:80"),
            None,
        ),
    ] {
        let mut pairs = vec![
            ("HTTP_PROXY", "http://clear:80"),
            ("HTTPS_PROXY", "http://secure:80"),
        ];
        if no_proxy {
            pairs.push(("no_proxy", "localhost, .internal.test"));
        }
        let env = cli_core::SnapshotEnv::from_pairs(pairs);
        let globals = cli_core::command::Globals {
            region: Some("us-west-2".into()),
            endpoint_url: endpoint.map(str::to_owned),
            ..Default::default()
        };
        let context = CommandContext {
            services: crate::credentials::test_services(),
            env: &env,
            shared_files: &files,
            globals: &globals,
            client: &client,
            directory: std::path::Path::new("/"),
            payload: &bytes,
            endpoint_rules: crate::endpoint_rules::payload_rules(&bytes),
        };
        let options = runtime_options(&context, bucket, false)?;
        assert_eq!(options.endpoint_url, expected_url);
        assert_eq!(options.proxy_url.as_deref(), expected_proxy);
        assert_eq!(options.proxy_bypass_netloc.as_deref(), bypassed);
    }
    Ok(())
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn proxy_no_verify_peer_variable_changes_no_runtime_option()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let client = ClientConfig::new(Command::Ls);
    let globals = cli_core::command::Globals {
        endpoint_url: Some("https://localhost:4566".into()),
        ..Default::default()
    };
    let options = |pairs: &[(&str, &str)]| {
        let env = cli_core::SnapshotEnv::from_pairs(pairs.iter().copied());
        let context = CommandContext {
            services: crate::credentials::test_services(),
            env: &env,
            shared_files: &files,
            globals: &globals,
            client: &client,
            directory: std::path::Path::new("/"),
            payload: &bytes,
            endpoint_rules: crate::endpoint_rules::payload_rules(&bytes),
        };
        // Each call walks a chain of its own, which is equal to no other.
        runtime_options(&context, Some("bucket"), false).map(|options| RuntimeOptions {
            credentials: crt::credentials::Source::default(),
            ..options
        })
    };
    let proxy = ("HTTPS_PROXY", "http://proxy:80");
    let verified = options(&[proxy])?;
    for value in ["1", "", "false"] {
        let unverified = options(&[proxy, ("AWS_PROXY_NO_VERIFY_PEER", value)])?;
        assert_eq!(unverified, verified);
        assert!(unverified.verify_peer);
    }
    Ok(())
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn refused_endpoints_name_no_bypassed_client() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let env = std::collections::BTreeMap::from([("NO_PROXY".to_owned(), "*".to_owned())]);
    let prepared = refused_copy(&env, &bytes)?;
    assert!(prepared.refusal.is_some());
    assert_eq!(prepared.options.proxy_bypass_netloc, None);
    Ok(())
}

#[test]
fn user_agent_reports_the_compiling_rustc_release() {
    let version = cli_core::client_config::user_agent::NATIVE_VERSIONS.rust;
    let release = version
        .split_once('-')
        .map_or(version, |(release, _)| release);
    let parts: Vec<&str> = release.split('.').collect();
    assert_eq!(parts.len(), 3, "{version}");
    assert!(
        parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())),
        "{version}"
    );
}

#[test]
#[cfg_attr(
    miri,
    ignore = "opens a file without blocking, which Miri does not support"
)]
fn a_moves_source_delete_names_no_crt_transfer_feature() {
    use crate::client_config::Persona;
    let split = |agent: &str| {
        let (features, rest): (Vec<_>, Vec<_>) =
            agent.split(' ').partition(|part| part.starts_with("m/"));
        let codes: Vec<String> = features
            .iter()
            .flat_map(|part| part["m/".len()..].split(','))
            .map(str::to_owned)
            .collect();
        (codes, rest.join(" "))
    };
    for (persona, crt) in [(Persona::CrtPreferred, "Ae"), (Persona::Tuned, "Ag")] {
        let client = ClientConfig {
            persona: Some(Resolved::new(persona, Source::Default)),
            ..ClientConfig::new(Command::Mv)
        };
        let (record, record_rest) = split(&client_options(&client, false, None).user_agent);
        let (delete, delete_rest) = split(&source_delete_user_agent(&client));
        assert!(record.iter().any(|code| code == crt), "{record:?}");
        let expected: Vec<String> = record.into_iter().filter(|code| code != crt).collect();
        assert_eq!(delete, expected);
        assert!(delete.iter().any(|code| code == "G"), "{delete:?}");
        assert_eq!(delete_rest, record_rest);
        assert!(delete_rest.contains("md/command#s3.mv"), "{delete_rest}");
    }
}

// botocore walks its credential chain as it creates a signing client, so a
// provider that fails is the command's failure before any request, and an
// unsigned client asks no provider.
#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn a_signing_client_walks_the_credential_chain_as_it_is_prepared()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let globals = cli_core::command::Globals {
        endpoint_url: Some("http://localhost:4566".into()),
        ..Default::default()
    };
    let signed = ClientConfig::new(Command::Ls);
    let unsigned = ClientConfig {
        settings: cli_core::client_config::ClientSettings {
            signing: Resolved::new(false, Source::Flag("--no-sign-request")),
            ..ClientConfig::new(Command::Ls).settings
        },
        ..ClientConfig::new(Command::Ls)
    };
    let partial = cli_core::SnapshotEnv::from_pairs([("AWS_ACCESS_KEY_ID", "AKIDENV")]);
    let keys = cli_core::SnapshotEnv::from_pairs([
        ("AWS_ACCESS_KEY_ID", "AKIDENV"),
        ("AWS_SECRET_ACCESS_KEY", "env-secret"),
    ]);
    let prepare = |env, client| {
        let context = CommandContext {
            services: crate::credentials::test_services(),
            env,
            shared_files: &files,
            globals: &globals,
            client,
            directory: std::path::Path::new("/"),
            payload: &bytes,
            endpoint_rules: crate::endpoint_rules::payload_rules(&bytes),
        };
        copy_runtime_options(&context, Some("bucket"), false)
    };
    let error = prepare(&partial, &signed)
        .err()
        .ok_or("a partial key pair must stop the chain")?;
    assert_eq!(error.category, Category::General);
    assert_eq!(
        String::from_utf8_lossy(&error.message),
        "Partial credentials found in env, missing: AWS_SECRET_ACCESS_KEY"
    );
    let prepared = prepare(&partial, &unsigned)?;
    assert_eq!(
        prepared.options.credentials,
        crt::credentials::Source::default()
    );
    // The listing's User-Agent names the provider the walk found, and an
    // unsigned client's none.
    let features = |agent: &str| -> Vec<String> {
        let codes = agent.split(' ').find_map(|part| part.strip_prefix("m/"));
        codes.map_or_else(Vec::new, |codes| {
            codes.split(',').map(str::to_owned).collect()
        })
    };
    assert!(!features(&prepared.options.user_agent).contains(&"g".to_owned()));
    let prepared = prepare(&keys, &signed)?;
    let walked = features(&prepared.options.user_agent);
    assert!(walked.contains(&"g".to_owned()), "{walked:?}");
    let crt::credentials::Source::Delegate(delegate) = prepared.options.credentials else {
        return Err("a signing client signs through its chain".into());
    };
    let (answered, answers) = std::sync::mpsc::channel();
    delegate.credentials(crt::credentials::Query::new(move |view| {
        let _ = answered.send(view.map(|view| view.access_key_id.to_owned()));
    }));
    assert_eq!(
        answers.recv_timeout(std::time::Duration::from_secs(10))?,
        Some("AKIDENV".into())
    );
    Ok(())
}
/// The `--debug` credentials line names the provider the walk found, by
/// its `METHOD`, not the one the inputs predict, and no secret: the
/// environment's keys answer for the ambient profile, the config file for
/// `--profile work`, which skips them.
#[test]
fn the_credentials_debug_line_names_the_walked_provider_without_secrets()
-> Result<(), Box<dyn std::error::Error>> {
    let files = awscli_config::ParsedFiles::parse(awscli_config::Inputs {
        config: Some(awscli_config::Contents {
            source: "config",
            bytes:
                b"[profile work]\naws_access_key_id = AKIDWORK\naws_secret_access_key = hidden\n",
        }),
        ..Default::default()
    });
    let env = SnapshotEnv::from_pairs([
        ("AWS_ACCESS_KEY_ID", "AKIDENV"),
        ("AWS_SECRET_ACCESS_KEY", "hidden"),
    ]);
    for (profile, line) in [
        (None, "Credential source: env (profile: default)"),
        (
            Some("work"),
            "Credential source: config-file (profile: work)",
        ),
    ] {
        let globals = Globals {
            profile: profile.map(str::to_owned),
            ..Default::default()
        };
        let client = ClientConfig::default();
        let ctx = CommandContext {
            services: crate::credentials::test_services(),
            env: &env,
            shared_files: &files,
            globals: &globals,
            directory: Path::new("."),
            payload: &[],
            endpoint_rules: crate::endpoint_rules::payload_rules(&[]),
            client: &client,
        };
        let chain = signing_credentials(&ctx)?.ok_or("a signing client walks its chain")?;
        let name = profile.unwrap_or("default");
        assert_eq!(walked_line(chain.method(), name), line);
        assert!(!line.contains("hidden"));
    }
    assert_eq!(
        walked_line(None, "default"),
        "Credential source: none found (profile: default)"
    );
    Ok(())
}

#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn payload_cli_bundle_is_raw_complete_and_borrowed() -> Result<(), Box<dyn std::error::Error>> {
    let prefix = std::env::var_os("AWS_NATIVE_FALLBACK_PREFIX")
        .ok_or("AWS_NATIVE_FALLBACK_PREFIX must name the declared payload")?;
    let payload = std::fs::read(std::path::PathBuf::from(prefix).join("awscli-v2.blob"))?;
    let view = pyload::View::new(&payload)?;
    let packs_cli = view.find(b"awscli/data/cli.json")?.is_some();
    let Some(pem) = cli_core::client_config::embedded_ca_bundle(&payload) else {
        assert!(!packs_cli);
        return Ok(());
    };
    assert!(packs_cli);
    let marker = b"-----BEGIN CERTIFICATE-----";
    assert!(
        pem.windows(marker.len())
            .filter(|part| *part == marker)
            .count()
            > 100
    );
    assert!(pem.ends_with(b"\n"));
    assert!(pem.trim_ascii_end().ends_with(b"-----END CERTIFICATE-----"));
    assert_eq!(
        Some(pem.as_ptr()),
        cli_core::client_config::embedded_ca_bundle(&payload).map(<[u8]>::as_ptr)
    );
    let runtime = crt::Runtime::new(crt::RuntimeOptions {
        endpoint_url: "https://localhost".into(),
        no_sign_request: true,
        event_loop_count: 1,
        trust: crt::runtime::Trust::Pem(pem.to_vec()),
        ..Default::default()
    })?;
    drop(runtime);
    Ok(())
}

#[test]
#[cfg_attr(
    miri,
    ignore = "opens a file without blocking, which Miri does not support"
)]
fn only_an_embedded_trust_takes_the_payload_bundle() {
    use crate::client_config::{ClientConfig, Command};
    use cli_core::client_config::{CACERT_ENTRY_NAME, Resolved, Source, Trust, embedded_ca_bundle};
    use pyload::format::{flags, testing};
    let pem = b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    let bundle = testing::entry(CACERT_ENTRY_NAME.as_bytes(), pem, flags::RESOURCE);
    let with = testing::blob(&[bundle], false, 2);
    let without = testing::blob(&[testing::entry(b"a", b"{}", flags::RESOURCE)], false, 2);
    assert!(embedded_ca_bundle(&with).is_some());
    assert!(embedded_ca_bundle(&without).is_none());
    let file = crt::runtime::Trust::File {
        path: "ca.pem".into(),
        setting: "AWS_CA_BUNDLE",
    };
    let env = std::collections::BTreeMap::<String, String>::new();
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let globals = cli_core::command::Globals::default();
    for (trust, source, payload, expected) in [
        (
            Trust::Platform,
            Source::Default,
            &with,
            crt::runtime::Trust::Platform,
        ),
        (
            Trust::Embedded,
            Source::Default,
            &with,
            crt::runtime::Trust::Pem(pem.to_vec()),
        ),
        (
            Trust::Embedded,
            Source::Default,
            &without,
            crt::runtime::Trust::Platform,
        ),
        (
            Trust::File("ca.pem".into()),
            Source::Env("AWS_CA_BUNDLE"),
            &with,
            file,
        ),
    ] {
        let client = ClientConfig {
            settings: cli_core::client_config::ClientSettings {
                trust: Resolved::new(trust, source),
                ..ClientConfig::new(Command::Ls).settings
            },
            ..ClientConfig::new(Command::Ls)
        };
        let context = crate::command::CommandContext {
            services: crate::credentials::test_services(),
            env: &env,
            shared_files: &files,
            globals: &globals,
            client: &client,
            directory: std::path::Path::new("/"),
            payload,
            endpoint_rules: crate::endpoint_rules::payload_rules(payload),
        };
        let mut options = client_options(&client, false, None);
        embedded_ca(&context, &mut options);
        assert_eq!(options.trust, expected, "{:?}", client.settings.trust);
    }
}

thread_local! {
    /// The `--debug` and the client's command label of each walk
    /// [`recording`] built the services of.
    static WALKS: std::cell::RefCell<Vec<(bool, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn recording(
    inputs: &crate::credentials::CommandInputs<
        '_,
        std::collections::BTreeMap<String, String>,
        cli_core::client_config::ClientSettings,
    >,
) -> ::credentials::Services {
    let walk = (inputs.debug, inputs.settings.command.clone());
    WALKS.with(|walks| walks.borrow_mut().push(walk));
    ::credentials::Services::offline()
}

/// A command that signs walks its chain with the services the context's
/// factory builds, the binary's, given the command's `--debug`; an
/// unsigned command builds none.
#[test]
fn the_chain_walks_with_the_services_the_context_injects() -> Result<(), CommandFailure> {
    let env = std::collections::BTreeMap::from([
        ("AWS_ACCESS_KEY_ID".to_owned(), "AKID".to_owned()),
        ("AWS_SECRET_ACCESS_KEY".to_owned(), "SECRET".to_owned()),
    ]);
    let files = awscli_config::ParsedFiles::parse(Default::default());
    let globals = cli_core::command::Globals {
        debug: true,
        ..Default::default()
    };
    let mut client = ClientConfig::new(Command::Ls);
    for signing in [true, false] {
        client.settings.signing.value = signing;
        let context = CommandContext {
            services: crate::credentials::Factory::new(recording),
            env: &env,
            shared_files: &files,
            globals: &globals,
            client: &client,
            directory: std::path::Path::new("/"),
            payload: &[],
            endpoint_rules: crate::endpoint_rules::payload_rules(&[]),
        };
        signing_credentials(&context)?;
    }
    assert_eq!(
        WALKS.with(|walks| walks.take()),
        [(true, "s3.ls".to_owned())]
    );
    Ok(())
}

/// A rule set that answers every bucket with endpoint headers, which no
/// client sends.
const HEADERS_RULES: &str = concat!(
    r#"{"version":"1.0","#,
    r#""parameters":{"Region":{"type":"String","builtIn":"AWS::Region"}},"#,
    r#""rules":[{"conditions":[],"type":"endpoint","#,
    r#""endpoint":{"url":"https://h.example","headers":{"x-amz-a":["b"]}}}]}"#,
);

/// One endpoint outcome, one verdict: for a rule set and parameters the
/// client leaves to Python, the s3 commands' admission refuses with the
/// reason a model command names for the model client's resolution of the
/// same parameters (`client::endpoint::resolve`; `endpoint_data` and
/// `endpoint_headers` in `service_command::admit::reason`). The shipped
/// rule set reads an endpoint with userinfo with `parseURL`, which the
/// engine leaves to Python; a data-path rule set gives headers.
#[test]
#[cfg_attr(miri, ignore = "reads the payload and a directory")]
fn s3_and_the_model_client_leave_the_same_endpoints_to_python()
-> Result<(), Box<dyn std::error::Error>> {
    use client::admission::Unsupported;
    let bytes = payload()?;
    let view = pyload::View::new(&bytes)?;
    let dir = std::env::temp_dir().join(format!("s3-verdicts-{}", std::process::id()));
    let version = dir.join("s3").join("2006-03-01");
    std::fs::create_dir_all(&version)?;
    std::fs::write(version.join("endpoint-rule-set-1.json"), HEADERS_RULES)?;
    let cases = [
        (
            None,
            Some("http://user@localhost:4566"),
            Unsupported::EndpointData,
            PythonReason::EndpointData,
        ),
        (
            Some(dir.as_os_str()),
            None,
            Unsupported::EndpointHeaders,
            PythonReason::EndpointHeaders,
        ),
    ];
    let outcome = cases
        .into_iter()
        .try_for_each(|(data_path, endpoint, refusal, reason)| {
            let source =
                model::search::SearchSource::for_cli(view, data_path, &|path| Some(path.to_vec()))?;
            let rules = crate::endpoint_rules::Rules::load(&source, "s3")?;
            let files = awscli_config::ParsedFiles::parse(Default::default());
            let globals = cli_core::command::Globals {
                region: Some("us-west-2".into()),
                endpoint_url: endpoint.map(str::to_owned),
                ..Default::default()
            };
            let s3 = EndpointInputs {
                env: &std::collections::BTreeMap::<String, String>::new(),
                shared_files: &files,
                globals: &globals,
                client: &ClientConfig::new(Command::Ls),
                rules: &rules,
            }
            .admit(&[Some("bucket")]);
            let model = model::shapes::Model::load(&source, "s3")?;
            let data =
                client::endpoint::EndpointData::load(&source, "s3", model.schema().service())?;
            let mut params = client::endpoint::EndpointParams::default();
            let options = crate::endpoint::Options {
                endpoint,
                ..Default::default()
            };
            for (name, value) in crate::endpoint::parameters("us-west-2", Some("bucket"), options) {
                params.set(name, value);
            }
            let model_client = match client::endpoint::resolve(&data, &params) {
                Err(client::error::CallError::Unsupported(unsupported)) => Some(unsupported),
                _ => None,
            };
            assert_eq!(model_client.as_ref(), Some(&refusal), "{endpoint:?}");
            assert_eq!(s3, Err(reason), "{endpoint:?}");
            assert_eq!(s3.err(), model_client.as_ref().map(python_reason));
            Ok::<_, Box<dyn std::error::Error>>(())
        });
    std::fs::remove_dir_all(&dir)?;
    outcome
}
