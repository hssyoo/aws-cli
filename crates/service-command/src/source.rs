//! The registry's binder for the derived commands of a [`ModelSource`],
//! which supplies their tables: admission ([`crate::admit`]), then the
//! invocation.
use crate::admit::Outcome;
use awscli_argparse::ParseResult;
use botocore_runtime::user_agent::Versions;
use cli_core::cli_error::PythonReason;
use client::endpoint::EndpointData;
use client::runtime_plugin::Customization;
use command::models::ModelSource;
use command::{Admission, Binder, Bound, Needs};

/// Every model operation the search path's models define, admitted with
/// the client's customization table, its clients trusting the payload's CA
/// bundle when nothing configures another, their credential chains walking
/// with the services [`ServiceSource::with_services`] builds.
#[derive(Debug)]
pub struct ServiceSource<'a> {
    models: ModelSource<'a>,
    customizations: &'static [&'static Customization],
    embedded_trust: Option<&'static [u8]>,
    versions: Versions<'static>,
    services: crate::invoke::ServicesFactory,
    transport: crate::invoke::TransportFactory,
    /// Each service's `wait` command, loaded once ([`Self::waiters`]).
    pub(crate) waiters: command::models::Cache<(String, Option<crate::wait::ServiceWaiters>)>,
}

impl<'a> ServiceSource<'a> {
    pub const fn new(
        models: ModelSource<'a>,
        customizations: &'static [&'static Customization],
        embedded_trust: Option<&'static [u8]>,
        versions: Versions<'static>,
    ) -> Self {
        Self {
            models,
            customizations,
            embedded_trust,
            versions,
            services: offline,
            transport: crate::invoke::offline_transport,
            waiters: command::models::Cache::new(),
        }
    }
    /// This source, its invocations' credential chains walking with the
    /// services `services` builds: the binary's, which the `s3` commands'
    /// chains walk with too. A source without them (the table tools')
    /// reaches no metadata service.
    #[must_use]
    pub fn with_services(self, services: crate::invoke::ServicesFactory) -> Self {
        Self { services, ..self }
    }
    /// This source, its invocations' clients sending through the transport
    /// `transport` builds: the binary's, over the CRT. A source without one
    /// (the table tools') sends nothing.
    #[must_use]
    pub fn with_transport(self, transport: crate::invoke::TransportFactory) -> Self {
        Self { transport, ..self }
    }
    pub const fn models(&self) -> &ModelSource<'a> {
        &self.models
    }
}

impl Binder for ServiceSource<'_> {
    /// The paging handlers' and the structured members' unpacking
    /// (`bind::precedes_unpack_failure`).
    fn precedes_unpack_failure(&self, parsed: &ParseResult<'_>) -> bool {
        let [command, operation] = parsed.lineage.as_slice() else {
            return false;
        };
        let (Some(service), Some(table)) = (
            self.models.service(&command.name),
            self.models.table(&command.name, &operation.name),
        ) else {
            return false;
        };
        let shapes = crate::bind::Shapes {
            schemas: service.model.schema(),
            service: &service.name,
            operation: &operation.name,
        };
        crate::bind::precedes_unpack_failure(table, parsed, &shapes)
    }
    /// Admission, then the invocation: the call's, or one that reports what
    /// a paging handler raised. That one makes no client, but the router
    /// judges the client settings before any invocation runs, so a setting
    /// the native route cannot honour (a non-integer `max_attempts`, a
    /// missing `ca_bundle`, an unknown `s3.addressing_style`) still routes
    /// the command first: to Python, which reports the paging error, so the
    /// output is the same, or, on a run forcing the native route, to a
    /// refusal.
    fn bind(&self, parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        // `resolve_types` compiles `--query` on `top-level-args-parsed`,
        // before the command parses its own arguments.
        let query = parsed
            .globals
            .namespace
            .string("query")
            .map(crate::query::Query::compile)
            .transpose()
            .map_err(Admission::Python)?;
        let outcome = crate::admit::admit(&self.models, self.customizations, parsed)
            .map_err(Admission::Python)?;
        let admitted = match outcome {
            Outcome::Call(admitted) => *admitted,
            Outcome::Raised { command, failure } => return Ok(self.raised(&command, failure)),
        };
        let (invocation, needs) = self.invocation(admitted, query)?;
        Ok(Bound {
            invocation: Box::new(invocation),
            needs,
        })
    }
}

impl ServiceSource<'_> {
    /// The client's customization table.
    pub const fn customizations(&self) -> &'static [&'static Customization] {
        self.customizations
    }

    /// The hyphenized service id of the root `command`, which the
    /// configured-endpoint lookup keys on.
    fn service_id(&self, command: &str) -> Option<String> {
        let service = self.models.service(command)?;
        let id = service.model.facts().hyphenized_service_id();
        Some(id.unwrap_or_else(|| command.to_owned()))
    }

    /// The invocation of a parse whose `operation-args-parsed` handler
    /// raised `failure`, for the root `command`.
    pub(crate) fn raised(
        &self,
        command: &str,
        failure: cli_core::cli_error::CommandFailure,
    ) -> Bound {
        let service = self
            .service_id(command)
            .unwrap_or_else(|| command.to_owned());
        Bound {
            invocation: Box::new(crate::invoke::Raised(failure)),
            needs: Needs {
                service: service.into(),
            },
        }
    }

    /// The invocation of `admitted`, its response searched with `query`,
    /// and what it needs.
    pub(crate) fn invocation(
        &self,
        admitted: crate::admit::Admitted,
        query: Option<crate::query::Query>,
    ) -> Result<(crate::invoke::ServiceInvocation, Needs), Admission> {
        let unsupported = Admission::Python(PythonReason::UnsupportedSubcommand);
        let service = self.models.service(&admitted.command).ok_or(unsupported)?;
        let service_id = self.service_id(&admitted.command).ok_or(unsupported)?;
        // A model client's settings scope (`Scope::Service`) assumes a
        // client that reads none of the `s3` block's settings.
        if reads_s3_settings(&admitted.endpoints) {
            return Err(Admission::Python(PythonReason::EndpointSetting));
        }
        let needs = Needs {
            service: service_id.into(),
        };
        let invocation = crate::invoke::ServiceInvocation::new(
            admitted,
            std::sync::Arc::clone(&service.model),
            self.customizations,
            needs.service.clone().into_owned(),
            self.embedded_trust,
            self.versions,
            self.services,
        )
        .with_transport(self.transport)
        .with_query(query);
        Ok((invocation, needs))
    }
}

/// The services of a source the binary gave none: no metadata service.
fn offline(
    _: client::transport::Trust,
    _: &cli_core::SnapshotEnv,
    _: bool,
) -> ::credentials::Services {
    ::credentials::Services::offline()
}

/// Whether a client with `endpoints` reads the `s3` block's settings: its
/// rule set takes an `AWS::S3::` or `AWS::S3Control::` built-in, which
/// botocore fills from them (`compute_endpoint_resolver_builtin_defaults`).
fn reads_s3_settings(endpoints: &EndpointData) -> bool {
    endpoints.parameters().iter().any(|parameter| {
        parameter
            .builtin
            .as_deref()
            .is_some_and(|builtin| builtin.starts_with("AWS::S3"))
    })
}

#[cfg(test)]
mod tests;
