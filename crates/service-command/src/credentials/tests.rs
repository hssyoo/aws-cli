use super::*;
use http_wire::{
    Connector, Headers, HttpRequest, HttpResponse, Timeouts, Transport, TransportError,
};
use std::sync::{Arc, Mutex};

fn files(config: &str) -> ParsedFiles {
    ParsedFiles::parse(awscli_config::Inputs {
        config: Some(awscli_config::Contents {
            source: "config",
            bytes: config.as_bytes(),
        }),
        ..Default::default()
    })
}

fn ambient() -> Selected {
    Selected {
        name: "default".into(),
        explicit: false,
    }
}

/// A connector whose sessions answer every request with `body` and note
/// each URL they are sent.
#[derive(Debug)]
struct Answering {
    body: &'static str,
    sent: Arc<Mutex<Vec<String>>>,
}

impl Connector for Answering {
    fn session(&self, _base_url: &str, _proxies: bool) -> Arc<dyn Transport> {
        Arc::new(Self {
            body: self.body,
            sent: Arc::clone(&self.sent),
        })
    }
}

impl Transport for Answering {
    fn send(&self, request: &HttpRequest, _: Timeouts) -> Result<HttpResponse, TransportError> {
        self.sent
            .lock()
            .map_err(|_| TransportError::Connect)?
            .push(request.url.to_string());
        Ok(HttpResponse {
            status: 200,
            headers: Headers::new(),
            body: self.body.as_bytes().to_vec(),
        })
    }
}

/// A walk that reaches the container provider asks the container's
/// endpoint through the walk's own services, and signs with what it
/// answers: the model client fetches as the s3 commands do.
#[test]
fn a_walk_that_reaches_the_container_asks_it_through_the_services() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let connector = Answering {
        body: r#"{"AccessKeyId": "AKIDCONTAINER", "SecretAccessKey": "s", "Token": "t",
            "Expiration": "2099-01-01T00:00:00Z"}"#,
        sent: Arc::clone(&sent),
    };
    let env = SnapshotEnv::from_pairs([(
        "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        "http://127.0.0.1:9/creds",
    )]);
    let chain = LazyChain::new(
        &env,
        &files(""),
        ambient(),
        Services::new(Arc::new(connector)),
    );
    let found = chain.credentials();
    assert!(
        matches!(&found, Ok(Some(found)) if found.access_key_id == "AKIDCONTAINER"),
        "{found:?}"
    );
    assert_eq!(chain.method(), Some("container-role"));
    assert_eq!(
        sent.lock().map(|sent| sent.clone()).ok(),
        Some(vec!["http://127.0.0.1:9/creds".to_owned()])
    );
}

/// With no way to the services, a walk that reaches the instance metadata
/// provider finds nothing, as one whose service cannot be reached does.
#[test]
fn a_walk_with_no_route_to_the_instance_finds_nothing() {
    let chain = LazyChain::new(
        &SnapshotEnv::default(),
        &files(""),
        ambient(),
        Services::offline(),
    );
    assert!(matches!(chain.credentials(), Ok(None)));
    assert_eq!(chain.method(), None);
}

/// Building the source runs nothing; the first request for credentials
/// walks the chain once and names the provider that answered.
#[test]
#[cfg(unix)]
fn the_chain_is_walked_once_on_the_first_request() -> std::io::Result<()> {
    let directory = std::env::temp_dir().join(format!("lazy-chain-{}", std::process::id()));
    std::fs::create_dir_all(&directory)?;
    let runs = directory.join("runs");
    let script = directory.join("process.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho run >> {}\nprintf '{{\"Version\": 1, \"AccessKeyId\": \"k\", \
             \"SecretAccessKey\": \"s\"}}'\n",
            runs.display()
        ),
    )?;
    let mut permissions = std::fs::metadata(&script)?.permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&script, permissions)?;
    let config = format!("[default]\ncredential_process = {}\n", script.display());
    let chain = LazyChain::new(
        &SnapshotEnv::default(),
        &files(&config),
        ambient(),
        Services::offline(),
    );
    assert!(!runs.exists());
    assert_eq!(chain.method(), None);
    let first = chain.credentials();
    assert!(
        matches!(&first, Ok(Some(found)) if found.access_key_id == "k"),
        "{first:?}"
    );
    let _ = chain.credentials();
    assert_eq!(std::fs::read_to_string(&runs)?.lines().count(), 1);
    assert_eq!(chain.method(), Some("custom-process"));
    std::fs::remove_dir_all(&directory)
}

/// `load` is the walk `create_client` makes for any call: it names the
/// provider it found before anything signs, raises a provider's error,
/// and walks once, whatever asks after it.
#[test]
fn load_walks_the_chain_once_and_names_the_provider() {
    let env = SnapshotEnv::from_pairs([
        ("AWS_ACCESS_KEY_ID", "AKIDENV"),
        ("AWS_SECRET_ACCESS_KEY", "secret"),
    ]);
    let chain = LazyChain::new(&env, &files(""), ambient(), Services::offline());
    assert_eq!(CredentialSource::method(&chain), None);
    assert_eq!(chain.load(), Ok(()));
    assert_eq!(CredentialSource::method(&chain), Some("env"));
    let partial = SnapshotEnv::from_pairs([("AWS_ACCESS_KEY_ID", "AKIDENV")]);
    let chain = LazyChain::new(&partial, &files(""), ambient(), Services::offline());
    let error = chain.load().err().map(|error| error.0);
    assert_eq!(
        error.as_deref(),
        Some("Partial credentials found in env, missing: AWS_SECRET_ACCESS_KEY")
    );
    assert_eq!(chain.credentials().err().map(|error| error.0), error);
}
