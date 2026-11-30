//! botocore's waiter tests (tests/unit/botocore/test_waiters.py) where
//! they apply, over a json-protocol client and the in-memory transport:
//! each poll is a response, each sleep the runtime's record.
use super::*;
use crate::call::{ClientParts, UserAgentContext};
use crate::credentials::{CredentialError, CredentialSource, SigningCredentials};
use crate::endpoint::{EndpointConfig, EndpointData, EndpointInputs};
use crate::http::{Headers, HttpResponse};
use crate::testing::{FixedRuntime, InMemoryTransport};
use botocore_runtime::user_agent::{Host, Versions};
use cli_core::client_config::ClientSettings;
use model::shapes::Model;
use model::waiters::Waiters;
use std::sync::Arc;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const SERVICE: &str = r#"{
    "metadata": {"apiVersion": "2020-01-01", "protocol": "json", "jsonVersion": "1.0",
        "targetPrefix": "ZFake", "endpointPrefix": "zfake", "signingName": "zfake",
        "signatureVersion": "v4", "serviceId": "ZFake"},
    "operations": {"Get": {"name": "Get", "http": {"method": "POST", "requestUri": "/"},
        "output": {"shape": "Out"}}},
    "shapes": {
        "Out": {"type": "structure", "members": {"State": {"shape": "S"},
            "Ready": {"shape": "B"}, "Jobs": {"shape": "Jobs"}}},
        "Jobs": {"type": "list", "member": {"shape": "Job"}},
        "Job": {"type": "structure", "members": {"State": {"shape": "S"}}},
        "S": {"type": "string"}, "B": {"type": "boolean"}
    }
}"#;

const RULES: &str = r#"{"version": "1.0",
    "parameters": {"Region": {"type": "String", "builtIn": "AWS::Region", "required": false}},
    "rules": [{"conditions": [], "endpoint": {"url": "https://zfake.{Region}.example.com"},
        "type": "endpoint"}]}"#;

const PARTITIONS: &str = r#"{"version": "1.1", "partitions": [{"id": "aws",
    "regionRegex": "^(us|eu)\\-\\w+\\-\\d+$", "regions": {},
    "outputs": {"name": "aws", "dnsSuffix": "example.com", "dualStackDnsSuffix": "example.com",
        "supportsFIPS": true, "supportsDualStack": true, "implicitGlobalRegion": "us-east-1"}}]}"#;

#[derive(Debug)]
struct Keys;

impl CredentialSource for Keys {
    fn credentials(&self) -> Result<Option<SigningCredentials>, CredentialError> {
        Ok(Some(SigningCredentials {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "SECRET".into(),
            session_token: None,
            account_id: None,
        }))
    }
}

struct Fixture {
    transport: Arc<InMemoryTransport>,
    runtime: Arc<FixedRuntime>,
    client: Client,
}

fn fixture() -> TestResult<Fixture> {
    let transport = Arc::new(InMemoryTransport::new());
    let now = timestamp::Timestamp::from_unix_seconds(1_440_938_160).ok_or("clock")?;
    let runtime = Arc::new(FixedRuntime::new(now, 0.0));
    let client = Client::new(ClientParts {
        service: "zfake".into(),
        model: Arc::new(Model::from_json(SERVICE.as_bytes())?),
        endpoints: EndpointData::from_documents(
            RULES.as_bytes().to_vec(),
            PARTITIONS.as_bytes().to_vec(),
            None,
        )?,
        endpoint: EndpointConfig::new(&EndpointInputs {
            region: Some("us-west-2"),
            signing: true,
            ..EndpointInputs::default()
        }),
        config: ClientSettings::new("zfake.wait.w").into(),
        credentials: Arc::new(Keys),
        transport: transport.clone(),
        runtime: runtime.clone(),
        customizations: &[],
        parse: crate::protocol::ParseHooks::botocore(),
        user_agent: UserAgentContext {
            host: Host {
                system: "Linux".into(),
                release: "6.1".into(),
                machine: "x86_64".into(),
            },
            distribution: None,
            versions: Versions {
                cli: "2.0.0",
                crt: "0.1.0",
                rust: "1.96.0",
            },
            extras: crate::useragent::SessionExtras {
                installer: "other",
                prompt: "off",
                command: "zfake.wait.w".into(),
            },
        },
    })?;
    Ok(Fixture {
        transport,
        runtime,
        client,
    })
}

impl Fixture {
    /// Answers the next polls with `(status, body)`, in order.
    fn respond(&self, replies: &[(u16, &str)]) {
        for (status, body) in replies {
            self.transport.respond(HttpResponse {
                status: *status,
                headers: Headers::new(),
                body: body.as_bytes().to_vec(),
            });
        }
    }

    /// `wait` of the waiter `config` (one waiter's entry), with its
    /// result, the polls sent and the seconds slept.
    fn wait(&self, config: &str) -> TestResult<(Result<(), String>, usize, Vec<u64>)> {
        let document = format!(r#"{{"version": 2, "waiters": {{"W": {config}}}}}"#);
        let waiters = Waiters::from_value(&Value::from_json(document.as_bytes())?)
            .ok_or("a version 2 file")?;
        let waiter = match waiters.get("W") {
            Some(Ok(waiter)) => Arc::clone(waiter),
            other => return Err(format!("{other:?}").into()),
        };
        let input = Value::Map(Map::new());
        let first = prepare(&self.client, &waiter, input.clone())?;
        let waited = wait(&self.client, "W", &waiter, &input, first).map_err(|error| match error {
            WaitError::Failed(text) | WaitError::Raised(text) => text,
            WaitError::Call(error) => format!("call: {error:?}"),
        });
        let slept = self.runtime.slept().iter().map(Duration::as_secs).collect();
        Ok((waited, self.transport.sent().len(), slept))
    }
}

fn waiter(max_attempts: u64, acceptors: &str) -> String {
    let entry = r#"{"operation": "Get", "delay": 5, "maxAttempts": "#;
    format!(r#"{entry}{max_attempts}, "acceptors": [{acceptors}]}}"#)
}

const READY: &str =
    r#"{"matcher": "path", "argument": "Ready", "expected": true, "state": "success"}"#;
const PENDING: &str =
    r#"{"matcher": "path", "argument": "State", "expected": "pending", "state": "retry"}"#;
const FAILED: &str =
    r#"{"matcher": "path", "argument": "State", "expected": "failed", "state": "failure"}"#;

#[test]
fn polls_until_success_sleeping_the_delay_between_polls() -> TestResult {
    let fixture = self::fixture()?;
    fixture.respond(&[
        (200, r#"{"State": "pending"}"#),
        (200, r#"{"State": "other"}"#),
        (200, r#"{"Ready": true}"#),
    ]);
    let config = waiter(5, &[READY, PENDING].join(","));
    assert_eq!(fixture.wait(&config)?, (Ok(()), 3, vec![5, 5]));
    // Every poll names `WAITER` (B) in its `m/` list.
    for (request, _) in fixture.transport.sent() {
        let agent = request.headers.get("User-Agent").unwrap_or_default();
        let metrics = agent
            .split(' ')
            .find(|part| part.starts_with("m/"))
            .unwrap_or("");
        assert!(metrics[2..].split(',').any(|code| code == "B"), "{agent}");
    }
    Ok(())
}

#[test]
fn a_failure_acceptor_ends_the_wait_with_its_explanation() -> TestResult {
    let fixture = self::fixture()?;
    fixture.respond(&[(200, r#"{"State": "failed"}"#)]);
    let (waited, polls, slept) = fixture.wait(&waiter(5, &[READY, FAILED].join(",")))?;
    assert_eq!(
        waited,
        Err(concat!(
            "Waiter W failed: Waiter encountered a terminal failure state: ",
            r#"For expression "State" we matched expected path: "failed""#
        )
        .into())
    );
    assert_eq!((polls, slept), (1, vec![]));
    Ok(())
}

#[test]
fn attempts_run_out_naming_the_acceptor_python_s_loop_was_left_at() -> TestResult {
    let fixture = self::fixture()?;
    fixture.respond(&[(200, r#"{"State": "other"}"#), (200, "{}")]);
    let (waited, polls, slept) = fixture.wait(&waiter(2, READY))?;
    assert_eq!(waited, Err("Waiter W failed: Max attempts exceeded".into()));
    assert_eq!((polls, slept), (2, vec![5]));
    // A retry matched once; the last poll matched nothing, so the loop
    // variable is the last acceptor, which is the one named.
    let fixture = self::fixture()?;
    fixture.respond(&[(200, r#"{"State": "pending"}"#), (200, "{}")]);
    let (waited, ..) = fixture.wait(&waiter(2, &[PENDING, READY].join(",")))?;
    assert_eq!(
        waited,
        Err(concat!(
            "Waiter W failed: Max attempts exceeded. Previously accepted state: ",
            r#"For expression "Ready" we matched expected path: "True""#
        )
        .into())
    );
    Ok(())
}

#[test]
fn an_error_response_matches_error_acceptors_or_fails_the_wait() -> TestResult {
    let gone = (400, r#"{"__type": "Gone", "message": "it went"}"#);
    let accept = |expected: &str, state: &str| {
        format!(r#"{{"matcher": "error", "expected": {expected}, "state": "{state}"}}"#)
    };
    let fixture = self::fixture()?;
    fixture.respond(&[gone]);
    let config = waiter(
        3,
        &[READY.to_owned(), accept(r#""Gone""#, "success")].join(","),
    );
    assert_eq!(fixture.wait(&config)?.0, Ok(()));
    let fixture = self::fixture()?;
    fixture.respond(&[gone]);
    assert_eq!(
        fixture.wait(&waiter(3, &accept("true", "failure")))?.0,
        Err(concat!(
            "Waiter W failed: Waiter encountered a terminal failure state: ",
            "Matched expected service error code: True"
        )
        .into())
    );
    let fixture = self::fixture()?;
    fixture.respond(&[gone]);
    assert_eq!(
        fixture.wait(&waiter(3, READY))?.0,
        Err("Waiter W failed: An error occurred (Gone): it went".into())
    );
    // `expected: false` accepts a response without an error.
    let fixture = self::fixture()?;
    fixture.respond(&[(200, "{}")]);
    assert_eq!(
        fixture.wait(&waiter(3, &accept("false", "success")))?.0,
        Ok(())
    );
    Ok(())
}

#[test]
fn path_all_and_path_any_need_a_non_empty_list() -> TestResult {
    let all = r#"{"matcher": "pathAll", "argument": "Jobs[].State", "expected": "done","#;
    let all = format!(r#"{all} "state": "success"}}"#);
    let any = r#"{"matcher": "pathAny", "argument": "Jobs[].State", "expected": "bad","#;
    let any = format!(r#"{any} "state": "failure"}}"#);
    let config = waiter(1, &[all, any].join(","));
    for (body, expected) in [
        (r#"{"Jobs": [{"State": "done"}, {"State": "done"}]}"#, "ok"),
        (r#"{"Jobs": []}"#, "max"),
        (
            r#"{"Jobs": [{"State": "done"}, {"State": "bad"}]}"#,
            "failure",
        ),
        (r#"{"State": "done"}"#, "max"),
    ] {
        let fixture = self::fixture()?;
        fixture.respond(&[(200, body)]);
        let got = match fixture.wait(&config)?.0 {
            Ok(()) => "ok",
            Err(text) if text.contains("terminal failure") => "failure",
            Err(text) if text.contains("Max attempts") => "max",
            Err(text) => return Err(text.into()),
        };
        assert_eq!(got, expected, "{body}");
    }
    Ok(())
}

#[test]
fn status_and_path_compare_as_python_s_equality() -> TestResult {
    let status = r#"{"matcher": "status", "expected": 200, "state": "success"}"#;
    let fixture = self::fixture()?;
    fixture.respond(&[(200, "{}")]);
    assert_eq!(fixture.wait(&waiter(1, status))?.0, Ok(()));
    // `True == 1` in Python.
    let one = r#"{"matcher": "path", "argument": "Ready", "expected": 1, "state": "success"}"#;
    let fixture = self::fixture()?;
    fixture.respond(&[(200, r#"{"Ready": true}"#)]);
    assert_eq!(fixture.wait(&waiter(1, one))?.0, Ok(()));
    Ok(())
}
