//! The CLI's own credential chain as a native S3 client's signing credentials.
//!
//! `command::copy_runtime_options` walks the chain once for a command that
//! signs, with [`Chain::walk`], and gives the runtime [`Chain::source`] as
//! its `RuntimeOptions::credentials`.
//!
//! # Refreshing without blocking the CRT
//!
//! botocore refreshes inside `get_frozen_credentials`, on the thread that
//! is about to sign, and that thread waits. The CRT asks for credentials on
//! an event-loop thread that must not wait, so a query that needs a refresh
//! or must wait for one is parked, and one refresh thread, started on
//! demand, runs botocore's blocking path for the parked queries.
//!
//! The refresh thread stands for botocore's refresh lock, held from the
//! query the thread is started for until no query is left waiting. Each
//! query then takes the branch botocore's caller takes
//! (`RefreshableCredentials._refresh`):
//!
//! * Credentials outside the advisory window are answered at once, on the
//!   CRT's thread.
//! * A query that finds no refresh thread took the lock. It starts the
//!   thread and refreshes through the provider that resolved.
//! * A query that finds the thread running lost the lock to it. With the
//!   mandatory window still ahead it is answered at once with the current
//!   credentials. Inside that window it waits, behind whichever queries
//!   the thread still has, and is then signed with what their refreshes
//!   left; it refreshes again itself only if that is still inside the
//!   mandatory window, and never tries an advisory refresh.
//!
//! The request a parked query belongs to waits, as botocore's caller does;
//! the CRT's threads do not. So a request is never signed with credentials
//! botocore would have replaced first, one refresh serves every request
//! that waited for it, and a refresh botocore raises fails the request it
//! would have failed. The signer reports every failure as one code, so the
//! reason stays here, in [`Resolved::refresh_error`], for the command to
//! print.
//!
//! A CRT thread takes two locks on the way: the one around the current
//! credentials, to copy them, and the one around the parked queries, to
//! see whether the refresh thread runs and to add a query. Neither is ever
//! held across a provider's refresh, a read of the clock or a query's
//! answer.
//!
//! # Container and instance metadata
//!
//! The chain's last two providers ask the container's endpoint and the
//! instance metadata service through sessions of their own
//! ([`crt::transport::metadata::MetadataConnector`]), on an HTTP-only
//! runtime built when the first request is sent. So the walk is botocore's
//! single walk as it creates the client, made before the client exists,
//! and an error a fetcher raises fails the command before any request, as
//! it fails botocore's client creation. A refresh asks through the same
//! sessions, on the refresh thread; the CRT's threads, which deliver the
//! answers, never wait for one. Each wait ends at the service's configured
//! timeout: see [`crt::http`].
use ::credentials::{
    Credentials, InstanceMetadataSettings, LoadError, Loaded, Profile, RefreshError, Resolver,
    Services, default_resolver,
};
use awscli_config::ParsedFiles;
use cli_core::EnvMap;
use crt::credentials::{Delegate, Query, Source, View};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The credentials a chain found, as botocore's session holds the result of
/// `get_credentials()` for a client: found once, then asked for by every
/// request. The chain itself is never asked again; credentials that expire
/// refresh through the provider that found them.
///
/// A chain that found none is not an error here. As in botocore, each
/// request then fails to sign, which the CLI reports as "Unable to locate
/// credentials".
///
/// Clones share the credentials, so a command keeps one to read
/// [`Resolved::refresh_error`] after it hands the runtime another.
#[derive(Clone, Debug)]
pub struct Resolved(Option<Arc<Live>>);

impl Resolved {
    /// Asks `resolver` once, before the client exists.
    ///
    /// # Errors
    /// A provider that is configured wrongly, which botocore raises as it
    /// creates the client, before any request.
    pub fn load(resolver: &Resolver<'_>) -> Result<Self, LoadError> {
        resolver.load_credentials().map(Self::new)
    }
    /// What a chain found: `None` for a chain that found nothing.
    pub fn new(loaded: Option<Loaded>) -> Self {
        Self(loaded.map(|loaded| {
            Arc::new(Live {
                loaded,
                waiting: Mutex::default(),
                refresh_error: Mutex::default(),
            })
        }))
    }
    /// The provider that found the credentials, botocore's `method`.
    pub fn method(&self) -> Option<&'static str> {
        self.0.as_ref().map(|live| live.loaded.method())
    }
    /// The runtime option that signs with these credentials.
    pub fn source(&self) -> Source {
        Source::Delegate(Arc::new(self.clone()))
    }
    /// Why the latest request that waited for a refresh failed to sign:
    /// the error botocore would have raised to that request.
    pub fn refresh_error(&self) -> Option<RefreshError> {
        lock(&self.0.as_ref()?.refresh_error).clone()
    }
}

impl Delegate for Resolved {
    /// Answers from memory, or parks the query for the refresh thread, so
    /// it never blocks the CRT's thread.
    fn credentials(&self, query: Query) {
        let Some(live) = &self.0 else {
            return query.fail();
        };
        // `_refresh`: no refresh is due.
        if let Some(credentials) = live.loaded.outside_advisory() {
            return answer(query, &credentials);
        }
        // Read here, before the lock on the parked queries is taken.
        let usable = live.loaded.outside_mandatory();
        live.park(query, usable);
    }
}

/// A command's signing credentials: its chain, walked once, for real,
/// before the client exists.
///
/// Clones share the walk. A command reads why a request failed to sign
/// from the runtime's own option ([`Source::failure`]).
#[derive(Clone, Debug)]
pub struct Chain(Resolved);

impl Chain {
    /// Walks botocore's chain for `profile` with `services`, as botocore
    /// does when it creates the client (`Session.create_client`).
    ///
    /// # Errors
    /// A provider that is configured wrongly or that failed, and settings
    /// of the instance metadata service that botocore refuses as it builds
    /// its chain, each of which botocore raises before any request.
    pub fn walk(
        env: &impl EnvMap,
        files: &ParsedFiles,
        profile: Profile<'_>,
        services: &Services,
    ) -> Result<Self, LoadError> {
        let env = ::credentials::environment(env);
        let resolver = default_resolver(&env, files, profile, services)?;
        Resolved::load(&resolver).map(Self)
    }
    /// The runtime option that signs with what the chain found.
    pub fn source(&self) -> Source {
        Source::Delegate(Arc::new(self.clone()))
    }
    /// The provider that found the credentials, botocore's `method`:
    /// `None` for a chain that found none.
    pub fn method(&self) -> Option<&'static str> {
        self.0.method()
    }
    /// Why the latest request that waited for a refresh failed to sign;
    /// see [`Resolved::refresh_error`].
    pub fn refresh_error(&self) -> Option<RefreshError> {
        self.0.refresh_error()
    }
}

/// The services a command's walk has: sessions to the metadata services
/// that verify TLS with `trust`, the trust the command's client has, take
/// their proxies from `env`, and record under `--debug` (`debug`).
pub fn services(trust: crt::runtime::Trust, env: &impl EnvMap, debug: bool) -> Services {
    let connector = crt::transport::metadata::MetadataConnector::new(trust, env, debug);
    // This crate's tests build clients for commands whose environment
    // names no service, and none of them may reach the instance's own
    // address: there the service is one that cannot be reached.
    #[cfg(test)]
    let connector = tests::LoopbackOnly {
        connector,
        proxies: cli_core::SnapshotEnv::from_pairs(
            cli_core::proxy::VARIABLES
                .iter()
                .filter_map(|name| Some((*name, env.var_os(name)?.to_owned()))),
        ),
    };
    Services::new(Arc::new(connector))
}

/// What botocore raises for the instance metadata settings as the CLI's
/// session starts ([`InstanceMetadataSettings::refusal`]), as the CLI
/// prints it: `str()` of the exception.
pub fn settings_refusal(env: &impl EnvMap, files: &ParsedFiles, profile: &str) -> Option<String> {
    InstanceMetadataSettings::refusal(env, files, profile).map(|error| error.to_string())
}

impl Delegate for Chain {
    fn credentials(&self, query: Query) {
        self.0.credentials(query);
    }
    /// botocore's error for the refresh the latest failed request waited
    /// for.
    fn failure(&self) -> Option<String> {
        self.refresh_error().map(|error| error.to_string())
    }
}

fn answer(query: Query, credentials: &Credentials) {
    query.complete(View {
        access_key_id: credentials.access_key_id(),
        secret_access_key: credentials.secret_access_key(),
        session_token: credentials.session_token(),
        account_id: credentials.account_id(),
        expiration: credentials.expiry(),
    });
}

/// Credentials a chain found, and the requests waiting on their refresh.
#[derive(Debug)]
struct Live {
    loaded: Loaded,
    waiting: Mutex<Waiting>,
    refresh_error: Mutex<Option<RefreshError>>,
}

/// Queries that need a refresh or must wait for one.
#[derive(Debug, Default)]
struct Waiting {
    /// The query the refresh thread was started for, until the thread
    /// takes it, and behind it the queries that wait.
    queries: VecDeque<Query>,
    /// Whether a refresh thread is taking queries, which stands for
    /// botocore's refresh lock being held. It is cleared under the lock
    /// that found the queue empty, so a query is never left behind.
    served: bool,
}

impl Live {
    /// botocore's attempt on the refresh lock, for a query whose
    /// credentials are inside the advisory window. `usable` is the current
    /// credentials while the mandatory window is still ahead.
    fn park(self: &Arc<Self>, query: Query, usable: Option<Credentials>) {
        let mut waiting = lock(&self.waiting);
        if waiting.served {
            // `_refresh`: a refresh is under way, whichever query's it is. Only
            // the mandatory window waits for it.
            let Some(credentials) = usable else {
                waiting.queries.push_back(query);
                return;
            };
            drop(waiting);
            return answer(query, &credentials);
        }
        // `_refresh`: no refresh is under way, so this query refreshes.
        waiting.served = true;
        waiting.queries.push_back(query);
        drop(waiting);
        let live = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("credential-refresh".into())
            .spawn(move || live.serve());
        if spawned.is_err() {
            // Nothing can refresh, so the waiting requests fail to sign.
            self.abandon();
        }
    }

    /// The refresh thread: botocore's blocking path for the parked queries.
    fn serve(&self) {
        let _abandon_on_panic = Serving(self);
        // `_refresh`: the query the thread was started for found no refresh
        // under way, so it refreshes.
        let Some(refresher) = self.next() else {
            return;
        };
        self.settle(refresher, self.loaded.frozen());
        // `_refresh`: every query parked since found a refresh under way, this
        // one or a waiter's own, and waited for it. Each rechecks the mandatory
        // window alone.
        while let Some(waiter) = self.next() {
            self.settle(waiter, self.loaded.frozen_after_waiting());
        }
    }

    fn settle(&self, query: Query, frozen: Result<Credentials, RefreshError>) {
        match frozen {
            Ok(credentials) => answer(query, &credentials),
            Err(error) => {
                *lock(&self.refresh_error) = Some(error);
                query.fail();
            }
        }
    }

    /// The next parked query, or `None` as the thread stops.
    fn next(&self) -> Option<Query> {
        let mut waiting = lock(&self.waiting);
        let query = waiting.queries.pop_front();
        waiting.served = query.is_some();
        query
    }

    /// Fails every parked query and lets a later one start a new thread.
    fn abandon(&self) {
        let abandoned = {
            let mut waiting = lock(&self.waiting);
            waiting.served = false;
            std::mem::take(&mut waiting.queries)
        };
        // Dropped outside the lock: a failed query runs the signer's
        // callback, which may ask for credentials again.
        drop(abandoned);
    }
}

/// Fails the parked queries if a provider's refresh panics, so no signer
/// waits on a thread that is gone.
struct Serving<'a>(&'a Live);

impl Drop for Serving<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.abandon();
        }
    }
}

/// A provider's panic happens outside these locks, so a poisoned one still
/// guards a consistent value.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
/// The test walks other modules' tests make.
#[cfg(test)]
pub(crate) use tests::walk;
