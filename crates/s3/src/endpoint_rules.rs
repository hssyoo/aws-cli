//! The S3 rule set and the partitions it reads, loaded as botocore's
//! `Loader` loads them, over the CLI's model search path
//! (`model::source`, so `AWS_DATA_PATH` and `~/.aws/models` apply), and
//! evaluated by the client's endpoint module, which both client stacks
//! share (`client::endpoint::evaluate_rules`).
use client::endpoint::LegacyDocument;
use endpoint_rules::{DecodeError, EvalError, Outcome, Partitions, Program};
use model::source::{Kind, LoadError, Source, load_data_bytes, load_service_bytes};
use std::sync::Arc;
/// A rule parameter's value, of one of the kinds the S3 client gives
/// (`String`, `Boolean`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamValue<'a> {
    String(&'a str),
    Boolean(bool),
}
/// The parameters of one resolution, each by the name the rule set gives
/// it, as botocore's `EndpointRulesetResolver` hands the provider its
/// parameter dict. A parameter left out is unset, which a rule set's
/// default then fills; a name given twice takes its last value; a name the
/// rule set does not declare is dropped.
pub type Parameters<'a> = &'a [(&'a str, ParamValue<'a>)];
#[derive(Debug)]
#[non_exhaustive]
pub enum RulesError {
    /// A document the search path does not hold or cannot read.
    Load(LoadError),
    /// The rule set or the partitions the engine refuses.
    Rules(DecodeError),
    /// An evaluation that reaches neither an endpoint nor a rule's error.
    Evaluate(EvalError),
}
impl std::fmt::Display for RulesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(error) => error.fmt(f),
            Self::Rules(error) => error.fmt(f),
            Self::Evaluate(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for RulesError {}
impl From<LoadError> for RulesError {
    fn from(error: LoadError) -> Self {
        Self::Load(error)
    }
}
/// A service's decoded rule set, the partitions it reads and the legacy
/// `endpoints.json`, shared by every evaluation for a command.
#[derive(Clone)]
pub struct Rules {
    program: Arc<Program>,
    partitions: Arc<Partitions>,
    /// Parsed only for a client endpoint it may override
    /// ([`Rules::legacy_hostname`]).
    legacy: Arc<LegacyDocument>,
}
impl PartialEq for Rules {
    /// The same rule set and partitions; `endpoints.json`, which only
    /// [`Rules::legacy_hostname`] reads, is the same file's for both.
    fn eq(&self, other: &Self) -> bool {
        self.program == other.program && self.partitions == other.partitions
    }
}
impl Eq for Rules {}
impl std::fmt::Debug for Rules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rules")
            .field("parameters", &self.program.params().len())
            .finish_non_exhaustive()
    }
}
impl Rules {
    /// The service's latest `endpoint-rule-set-1`, `partitions` and
    /// `endpoints` from `source`, as botocore's client creation loads
    /// them; the rule set decodes before the partitions, so a bad rule set
    /// is the error reported when both are bad.
    pub fn load(source: &impl Source, service: &str) -> Result<Self, RulesError> {
        let (_, rules) = load_service_bytes(source, service, Kind::EndpointRuleSet)?;
        let partitions = load_data_bytes(source, "partitions")?;
        let endpoints = load_data_bytes(source, "endpoints")?;
        Ok(Self {
            program: Arc::new(Program::decode(&rules).map_err(RulesError::Rules)?),
            partitions: Arc::new(Partitions::decode(&partitions).map_err(RulesError::Rules)?),
            legacy: Arc::new(LegacyDocument::new(endpoints, service)),
        })
    }
    /// Evaluates the rule set for `parameters`.
    pub fn resolve(&self, parameters: Parameters<'_>) -> Result<Outcome, RulesError> {
        let owned: Vec<(&str, client::endpoint::ParamValue)> = parameters
            .iter()
            .map(|&(name, value)| {
                let value = match value {
                    ParamValue::String(text) => client::endpoint::ParamValue::String(text.into()),
                    ParamValue::Boolean(flag) => client::endpoint::ParamValue::Boolean(flag),
                };
                (name, value)
            })
            .collect();
        client::endpoint::evaluate_rules(
            &self.program,
            &self.partitions,
            owned.iter().map(|(name, value)| (*name, value)),
        )
        .map_err(RulesError::Evaluate)
    }
    /// The hostname `endpoints.json` gives `region`'s endpoint with no
    /// variant, where that endpoint names one
    /// (`client::endpoint::LegacyDocument::hostname`).
    pub fn legacy_hostname(&self, region: &str) -> Option<String> {
        self.legacy.hostname(region)
    }
}
/// The rule set of `payload`'s own data, for a test's command context;
/// `None` for a payload without one. Leaked, so a context can borrow it.
#[cfg(test)]
pub(crate) fn payload_rules(payload: &[u8]) -> Option<&'static Rules> {
    let view = pyload::View::new(payload).ok()?;
    let rules = Rules::load(
        &model::payload::PayloadSource::botocore(view),
        crate::endpoint::SERVICE,
    )
    .ok()?;
    Some(Box::leak(Box::new(rules)))
}
#[cfg(test)]
mod tests;
