use super::*;
use cli_core::client_config::ClientSettings;

/// A client reads the `s3` block's settings when its rule set takes S3's
/// built-ins, as s3's and s3control's do and sts's does not.
#[test]
fn a_rule_set_with_s3_built_ins_reads_the_s3_settings() -> crate::testing::Result<()> {
    crate::testing::with_models(|models| {
        for (command, reads) in [("s3api", true), ("s3control", true), ("sts", false)] {
            let service = models.service(command).ok_or(command)?;
            let schema = service.model.schema().service();
            let endpoints = EndpointData::load(models.search(), &service.name, schema)
                .map_err(|error| format!("{command}: {error:?}"))?;
            assert_eq!(reads_s3_settings(&endpoints), reads, "{command}");
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })?
}

/// The bound invocation names its service's configured-endpoint id.
#[test]
fn a_bound_operation_needs_its_service_s_client() -> crate::testing::Result<()> {
    let files = crate::testing::files("", "");
    let verdict = crate::testing::route(&["sts", "get-caller-identity"], &[], &files)?;
    let cli_router::Verdict::Run(run) = verdict else {
        return Err(format!("not native: {verdict:?}").into());
    };
    assert_eq!(
        run.needs,
        Needs {
            service: "sts".into(),
        }
    );
    Ok(())
}

fn prompter_under_debug(
    inputs: &::credentials::CommandInputs<'_, cli_core::SnapshotEnv, ClientSettings>,
) -> ::credentials::Services {
    let mut services = ::credentials::Services::offline();
    services.prompter = inputs.debug.then(|| std::sync::Arc::new(Silent) as _);
    services
}

#[derive(Debug)]
struct Silent;

impl ::credentials::Prompter for Silent {
    fn prompt(&self, _: &str) -> Result<String, ::credentials::LoadError> {
        Ok(String::new())
    }
}

/// Whether the services the invocation of `zjson ping` walks with under
/// `--debug` have a prompter, its source given `services` or nothing.
fn prompts(services: Option<crate::invoke::ServicesFactory>) -> crate::testing::Result<bool> {
    crate::testing::with_models(|models| {
        let mut source = crate::testing::source(models, &customizations::TABLE);
        if let Some(services) = services {
            source = source.with_services(services);
        }
        let parsed = crate::testing::parsed(&source, &["zjson", "ping"]);
        let Outcome::Call(admitted) =
            crate::admit::admit(&source.models, source.customizations, &parsed)
                .map_err(|reason| format!("{reason:?}"))?
        else {
            return Err("raised".into());
        };
        let (invocation, _) = source
            .invocation(*admitted, None)
            .map_err(|_| "not admitted")?;
        let env = cli_core::SnapshotEnv::default();
        let services = invocation.services.services(&::credentials::CommandInputs {
            trust: client::transport::Trust::Platform,
            env: &env,
            debug: true,
            settings: &ClientSettings::new("zjson.ping"),
        });
        Ok::<_, Box<dyn std::error::Error>>(services.prompter.is_some())
    })?
}

/// The source's invocations build their services with the factory the
/// binary gives the source; a source given none builds the offline bundle.
#[test]
fn an_invocation_walks_with_its_source_s_services() -> crate::testing::Result<()> {
    let debug_only = crate::invoke::ServicesFactory::new(prompter_under_debug);
    assert!(prompts(Some(debug_only))?);
    assert!(!prompts(None)?);
    Ok(())
}
