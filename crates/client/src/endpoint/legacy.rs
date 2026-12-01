//! The one thing the legacy resolver still decides for a rule-set client:
//! whether `endpoints.json` has the FIPS or dual-stack variant asked for.
//! `ClientEndpointBridge.resolve` runs `EndpointResolver.construct_endpoint`
//! as the client is created, endpoint URL or not, and that raises
//! `EndpointVariantError` when no variant matches (regions.py
//! `_endpoint_for_partition`, `_resolve`). Nothing else of its result is
//! used, except by the s3 commands, which read the hostname a region's
//! endpoint overrides ([`Legacy::hostname`]), and the client's signer,
//! which signs with the resolution's `credentialScope` where the endpoint's
//! `authSchemes` give no region or name ([`Legacy::signing`]).
use model::value::Value;

/// `_UNSUPPORTED_DUALSTACK_PARTITIONS`, which a dual-stack lookup skips.
const NO_DUAL_STACK: [&str; 2] = ["aws-iso", "aws-iso-b"];

/// One partition, with the service's entry there.
#[derive(Clone, Debug)]
struct Partition {
    name: String,
    dns_suffix: String,
    regions: Vec<String>,
    /// `regionRegex` as the prefixes it allows before `\-\w+\-\d+$`;
    /// `None` for a pattern of another shape.
    prefixes: Option<Vec<String>>,
    defaults: Entry,
    service: Service,
}

/// A `credentialScope`: the region and the service a resolution signs
/// with, each when it names one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialScope {
    pub region: Option<String>,
    pub service: Option<String>,
}

/// An endpoint's, a service's or a partition's defaults as the resolver
/// reads them: each variant's tag set, sorted so equal sets compare equal,
/// with its `credentialScope`, and the entry's own `credentialScope`.
#[derive(Clone, Debug, Default)]
struct Entry {
    variants: Vec<(Vec<String>, Option<CredentialScope>)>,
    scope: Option<CredentialScope>,
}

impl Entry {
    /// `_retrieve_variant_data`: the first variant whose tags are `tags`.
    fn variant(&self, tags: &[String]) -> Option<&Option<CredentialScope>> {
        self.variants
            .iter()
            .find(|(set, _)| set == tags)
            .map(|(_, scope)| scope)
    }
}

/// What `construct_endpoint` resolves a region to, for the client's
/// signer: the endpoint's name and its `credentialScope`, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    pub endpoint_name: String,
    pub scope: Option<CredentialScope>,
}

/// A service's entry in a partition; `DEFAULT_SERVICE_DATA` when absent.
#[derive(Clone, Debug, Default)]
struct Service {
    endpoints: Vec<(String, Entry)>,
    /// The endpoints that name their own `hostname`, with their own
    /// `dnsSuffix` if they name one.
    hostnames: Vec<(String, String, Option<String>)>,
    defaults: Entry,
    partition_endpoint: Option<String>,
    regionalized: bool,
}

/// What the lookup found against a resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `str(EndpointVariantError)`.
    Variant(String),
    /// A `regionRegex` the native matcher does not read.
    Pattern,
}

/// The partitions of `endpoints.json`, for the service at `prefix`.
#[derive(Clone, Debug)]
pub struct Legacy {
    partitions: Vec<Partition>,
    prefix: String,
}

/// A string value, owned.
fn owned_text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

/// A `credentialScope`'s region and service; `None` for data without one.
fn credential_scope(data: &Value) -> Option<CredentialScope> {
    let scope = data.get("credentialScope")?;
    Some(CredentialScope {
        region: owned_text(scope.get("region")),
        service: owned_text(scope.get("service")),
    })
}

/// An endpoint's or defaults' [`Entry`].
fn entry(data: Option<&Value>) -> Entry {
    let Some(data) = data else {
        return Entry::default();
    };
    Entry {
        variants: variants(data),
        scope: credential_scope(data),
    }
}

/// A `variants` list's tag sets, each sorted, so equal sets compare equal,
/// with each variant's `credentialScope`.
fn variants(data: &Value) -> Vec<(Vec<String>, Option<CredentialScope>)> {
    let Some(Value::List(variants)) = data.get("variants") else {
        return Vec::new();
    };
    let tags = |variant: &Value| match variant.get("tags") {
        Some(Value::List(tags)) => tags
            .iter()
            .filter_map(|tag| owned_text(Some(tag)))
            .collect(),
        _ => Vec::new(),
    };
    variants
        .iter()
        .map(|variant| {
            let mut tags: Vec<String> = tags(variant);
            tags.sort();
            tags.dedup();
            (tags, credential_scope(variant))
        })
        .collect()
}

impl Legacy {
    pub fn parse(endpoints: &Value, prefix: &str) -> Option<Self> {
        let Some(Value::List(partitions)) = endpoints.get("partitions") else {
            return None;
        };
        Some(Self {
            partitions: partitions.iter().map(|p| partition(p, prefix)).collect(),
            prefix: prefix.to_owned(),
        })
    }

    /// `construct_endpoint`'s hostname for `region` with no variant, where
    /// the endpoint it resolves to names one: the endpoint's `hostname`,
    /// expanded (`_expand_template`) with the service, the endpoint name and
    /// its `dnsSuffix`, else the partition's. `None` where the partition's
    /// or the service's default template applies, for a region no partition
    /// takes, and for a template naming another field.
    pub fn hostname(&self, region: &str) -> Option<String> {
        let (partition, name) = self.resolution(region, false).ok()??;
        let (_, template, suffix) = partition
            .service
            .hostnames
            .iter()
            .find(|(endpoint, ..)| *endpoint == name)?;
        let suffix = suffix.as_deref().unwrap_or(&partition.dns_suffix);
        let hostname = template
            .replace("{service}", &self.prefix)
            .replace("{region}", &name)
            .replace("{dnsSuffix}", suffix);
        (!hostname.contains(['{', '}'])).then_some(hostname)
    }

    /// The partition and endpoint name `_endpoint_for_partition` resolves
    /// `region` to: each partition in order (dual-stack skipping iso and
    /// iso-b), then the `aws` partition forced.
    fn resolution(
        &self,
        region: &str,
        dual_stack: bool,
    ) -> Result<Option<(&Partition, String)>, Refusal> {
        for partition in &self.partitions {
            if dual_stack && NO_DUAL_STACK.contains(&partition.name.as_str()) {
                continue;
            }
            if let Some(name) = partition.endpoint_name(region, false)? {
                return Ok(Some((partition, name)));
            }
        }
        match self
            .partitions
            .iter()
            .find(|partition| partition.name == "aws")
        {
            Some(aws) => Ok(aws.endpoint_name(region, true)?.map(|name| (aws, name))),
            None => Ok(None),
        }
    }

    /// `construct_endpoint`'s variant check for `region`, which is set:
    /// each partition in order (dual-stack skipping iso and iso-b), then
    /// the `aws` partition forced, as `ClientEndpointBridge.resolve` retries.
    pub fn check(&self, region: &str, dual_stack: bool, fips: bool) -> Result<(), Refusal> {
        let mut tags: Vec<&str> = Vec::new();
        tags.extend(dual_stack.then_some("dualstack"));
        tags.extend(fips.then_some("fips"));
        if tags.is_empty() {
            return Ok(());
        }
        let mut sorted: Vec<String> = tags.iter().map(|tag| (*tag).to_owned()).collect();
        sorted.sort();
        let variant =
            |partition: &Partition, name: &str| {
                let found = partition
                    .entries(name)
                    .iter()
                    .any(|entry| entry.variant(&sorted).is_some());
                let list: Vec<String> = tags.iter().map(|tag| format!("'{tag}'")).collect();
                found.then_some(()).ok_or_else(|| Refusal::Variant(format!(
                "Unable to construct a modeled endpoint with the following variant(s) [{}]: ",
                list.join(", ")
            )))
            };
        match self.resolution(region, dual_stack)? {
            Some((partition, name)) => variant(partition, &name),
            None => Ok(()),
        }
    }
}

impl Legacy {
    /// What `construct_endpoint` resolves `region` to, for the client's
    /// signer: the partition and endpoint name [`Self::check`] finds, and
    /// the first `credentialScope` `_resolve` merges, from the variant asked
    /// for of the endpoint, the service's defaults and the partition's
    /// defaults, then from the endpoint, the service's defaults and the
    /// partition's defaults themselves. `None` when no partition takes
    /// `region`, where botocore assumes an endpoint (`_assume_endpoint`).
    ///
    /// # Errors
    /// [`Refusal::Pattern`] for a partition pattern the matcher cannot read.
    pub fn signing(
        &self,
        region: &str,
        dual_stack: bool,
        fips: bool,
    ) -> Result<Option<Resolution>, Refusal> {
        let Some((partition, name)) = self.resolution(region, dual_stack)? else {
            return Ok(None);
        };
        let mut tags: Vec<String> = Vec::new();
        tags.extend(dual_stack.then(|| "dualstack".to_owned()));
        tags.extend(fips.then(|| "fips".to_owned()));
        let entries = partition.entries(&name);
        let variants = entries
            .iter()
            .filter(|_| !tags.is_empty())
            .filter_map(|entry| entry.variant(&tags));
        let scope = variants
            .chain(entries.iter().map(|entry| &entry.scope))
            .find_map(Option::as_ref)
            .cloned();
        Ok(Some(Resolution {
            endpoint_name: name,
            scope,
        }))
    }
}

impl Partition {
    /// The data `_resolve` merges for the endpoint `name`, in its order:
    /// the endpoint's own (empty when the service lists none of that
    /// name), the service's defaults, the partition's defaults.
    fn entries(&self, name: &str) -> [&Entry; 3] {
        static EMPTY: Entry = Entry {
            variants: Vec::new(),
            scope: None,
        };
        let endpoint = self
            .service
            .endpoints
            .iter()
            .find(|(endpoint, _)| endpoint == name)
            .map_or(&EMPTY, |(_, entry)| entry);
        [endpoint, &self.service.defaults, &self.defaults]
    }

    /// `_endpoint_for_partition`: the endpoint name a resolution uses in
    /// this partition, `None` when the partition does not take the region.
    fn endpoint_name(&self, region: &str, force: bool) -> Result<Option<String>, Refusal> {
        let service = &self.service;
        if service.endpoints.iter().any(|(name, _)| name == region) {
            return Ok(Some(region.to_owned()));
        }
        if !(force || self.regions.iter().any(|name| name == region) || self.matches(region)?) {
            return Ok(None);
        }
        Ok(Some(match &service.partition_endpoint {
            Some(endpoint) if !service.regionalized => endpoint.clone(),
            _ => region.to_owned(),
        }))
    }

    /// `re.match(regionRegex, region)` for the shape every partition uses:
    /// a prefix, then `-`, a word, `-` and digits.
    fn matches(&self, region: &str) -> Result<bool, Refusal> {
        let prefixes = self.prefixes.as_ref().ok_or(Refusal::Pattern)?;
        let word = |part: &str| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        };
        Ok(prefixes.iter().any(|prefix| {
            let Some(rest) = region
                .strip_prefix(prefix.as_str())
                .and_then(|r| r.strip_prefix('-'))
            else {
                return false;
            };
            matches!(rest.split_once('-'), Some((name, digits))
                if word(name) && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        }))
    }
}

fn partition(value: &Value, prefix: &str) -> Partition {
    let service = value
        .get("services")
        .and_then(|services| services.get(prefix));
    let endpoints = match service.and_then(|service| service.get("endpoints")) {
        Some(Value::Map(map)) => map
            .iter()
            // Bundled data, which `Value::from_json` reads into `Str` keys.
            .map(|(name, data)| (name.text().into_owned(), entry(Some(data))))
            .collect(),
        _ => Vec::new(),
    };
    let hostnames = match service.and_then(|service| service.get("endpoints")) {
        Some(Value::Map(map)) => map
            .iter()
            .filter_map(|(name, data)| {
                let hostname = owned_text(data.get("hostname"))?;
                Some((
                    name.text().into_owned(),
                    hostname,
                    owned_text(data.get("dnsSuffix")),
                ))
            })
            .collect(),
        _ => Vec::new(),
    };
    let regions = match value.get("regions") {
        Some(Value::Map(map)) => map.keys().map(|key| key.text().into_owned()).collect(),
        _ => Vec::new(),
    };
    Partition {
        name: owned_text(value.get("partition")).unwrap_or_default(),
        dns_suffix: owned_text(value.get("dnsSuffix")).unwrap_or_default(),
        regions,
        prefixes: owned_text(value.get("regionRegex")).and_then(|regex| prefixes(&regex)),
        defaults: entry(value.get("defaults")),
        service: Service {
            endpoints,
            hostnames,
            defaults: entry(service.and_then(|service| service.get("defaults"))),
            partition_endpoint: owned_text(
                service.and_then(|service| service.get("partitionEndpoint")),
            ),
            regionalized: !matches!(
                service.and_then(|s| s.get("isRegionalized")),
                Some(Value::Bool(false))
            ),
        },
    }
}

/// The literal prefixes `^<prefix>\-\w+\-\d+$` allows: `<prefix>` of
/// lowercase letters, digits, `\-`, and groups `(a|b)` of them.
fn prefixes(regex: &str) -> Option<Vec<String>> {
    let body = regex.strip_prefix('^')?.strip_suffix(r"\-\w+\-\d+$")?;
    let mut out = vec![String::new()];
    let mut rest = body;
    while !rest.is_empty() {
        let (choices, tail): (Vec<&str>, &str) = if let Some(group) = rest.strip_prefix('(') {
            let (inside, tail) = group.split_once(')')?;
            (inside.split('|').collect(), tail)
        } else if let Some(tail) = rest.strip_prefix(r"\-") {
            (vec!["-"], tail)
        } else {
            let end = rest.find(['(', '\\']).unwrap_or(rest.len());
            (vec![&rest[..end]], &rest[end..])
        };
        let plain = |choice: &&str| {
            choice
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if choices.is_empty() || !choices.iter().all(plain) || choices.iter().any(|c| c.is_empty())
        {
            return None;
        }
        out = out
            .iter()
            .flat_map(|head| choices.iter().map(move |c| format!("{head}{c}")))
            .collect();
        rest = tail;
    }
    Some(out)
}
