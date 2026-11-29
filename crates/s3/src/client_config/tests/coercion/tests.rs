use super::*;

#[test]
fn transfer_pipeline_converts_all_supplied_keys_and_routes_invalid_stages_to_python()
-> Result<(), PythonReason> {
    let config = resolved(
        concat!(
            "[default]\ns3 =\n  preferred_transfer_client = crt\n",
            "  multipart_threshold = 64MB\n  multipart_chunksize = 16MiB\n",
            "  max_concurrent_requests = 20\n  max_queue_size = 1_000\n",
            "  max_bandwidth = 50MB/s\n  target_bandwidth = 100Gb/s\n",
            "  io_chunksize = 1MB\n  should_stream = no\n",
            "  disk_throughput = 1GB/s\n  direct_io = no\n"
        ),
        &[],
        Command::Cp,
    )?;
    assert_transfer_pipeline_values(&config);
    assert_transfer_pipeline_io(&config);
    for entries in [
        "io_chunksize = 8M\n  target_bandwidth = fast",
        "multipart_chunksize = 0\n  max_bandwidth = fast",
        "preferred_transfer_client = bogus\n  max_queue_size = 0",
        "max_concurrent_requests = ten",
        "target_bandwidth = 1b/s",
        "preferred_transfer_client = Crt",
        "direct_io = maybe\n  max_queue_size = -5",
    ] {
        assert_eq!(
            resolved(&format!("[default]\ns3 =\n  {entries}\n"), &[], Command::Cp),
            Err(PythonReason::TransferSetting)
        );
    }
    let crt = resolved(
        "[default]\ns3 =\n  preferred_transfer_client = crt\n",
        &[],
        Command::Cp,
    )?;
    assert_unset_transfer_pipeline(&crt);
    Ok(())
}
#[test]
fn transfer_client_choice_reaches_the_persona_or_python() -> Result<(), PythonReason> {
    for (text, persona) in [
        ("auto", Persona::NewlyEligible),
        ("crt", Persona::CrtPreferred),
    ] {
        let block = format!("[default]\ns3 =\n  preferred_transfer_client = {text}\n");
        assert_eq!(
            resolved(&block, &[], Command::Cp)?.persona,
            Some(Resolved::new(
                persona,
                Source::S3("preferred_transfer_client")
            ))
        );
    }
    for text in [
        "default",
        "classic",
        "Auto",
        "CRT",
        "Default",
        "s3transfer",
        "\"crt\"",
    ] {
        let block = format!("[default]\ns3 =\n  preferred_transfer_client = {text}\n");
        assert_eq!(
            resolved(&block, &[], Command::Cp),
            Err(PythonReason::TransferSetting),
            "{text:?}"
        );
    }
    Ok(())
}
#[test]
fn memory_tiers_match_the_current_crt_graph() {
    for (throughput, bytes) in [
        (0.1, 256 << 20),
        (4.999, 256 << 20),
        (5.0, 512 << 20),
        (9.999, 512 << 20),
        (10.0, 2 << 30),
        (24.999, 2 << 30),
        (25.0, 4 << 30),
        (74.999, 4 << 30),
        (75.0, 8 << 30),
        (100.0, 16 << 30),
        (200.0, 24 << 30),
    ] {
        assert_eq!(
            memory_limit_for_throughput(throughput),
            bytes,
            "{throughput}"
        );
    }
}
#[test]
fn nested_blocks_and_scalar_s3_keep_their_distinct_fallback_reasons() {
    for (key, reason) in [
        ("max_attempts", PythonReason::RetrySetting),
        ("retry_mode", PythonReason::RetrySetting),
        ("tcp_keepalive", PythonReason::NetworkSetting),
        ("ca_bundle", PythonReason::NetworkSetting),
        (
            "request_checksum_calculation",
            PythonReason::TransferSetting,
        ),
        (
            "response_checksum_validation",
            PythonReason::TransferSetting,
        ),
        ("sdk_ua_app_id", PythonReason::UserAgentSetting),
    ] {
        for command in [Command::Ls, Command::Cp] {
            assert_eq!(
                resolved(
                    &format!("[default]\n{key} =\n  key = value\n"),
                    &[],
                    command
                ),
                Err(reason)
            );
        }
    }
    for value in ["", "true", "auto"] {
        assert_eq!(
            resolved(&format!("[default]\ns3 = {value}\n"), &[], Command::Ls),
            Err(PythonReason::EndpointSetting)
        );
    }
}

fn assert_transfer_pipeline_values(config: &ClientConfig) {
    assert_eq!(
        config.multipart_threshold.as_ref().map(|v| v.value),
        Some(64 << 20)
    );
    assert_eq!(config.part_size.value, 16 << 20);
    assert_eq!(config.max_connections.as_ref().map(|v| v.value), Some(20));
    assert_eq!(
        config.target_gbps.value,
        coerce::bytes_to_gbps((100 << 30) / 8)
    );
}

fn assert_transfer_pipeline_io(config: &ClientConfig) {
    assert_eq!(
        config.disk_throughput_gbps.as_ref().map(|v| v.value),
        Some(coerce::bytes_to_gbps(1 << 30))
    );
    assert_eq!(config.should_stream.as_ref().map(|v| v.value), Some(false));
    assert_eq!(config.direct_io.as_ref().map(|v| v.value), Some(false));
    assert!(config.ignored.max_queue_size);
    assert!(config.ignored.io_chunksize);
    assert!(config.ignored.max_bandwidth);
}

fn assert_unset_transfer_pipeline(crt: &ClientConfig) {
    assert_eq!(crt.part_size.value, 0);
    assert!(crt.multipart_threshold.is_none());
    assert!(crt.max_connections.is_none());
    assert!(crt.should_stream.is_none());
    assert!(crt.disk_throughput_gbps.is_none());
    assert!(crt.direct_io.is_none());
}
