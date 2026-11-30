//! What a call takes from the process, injected so that tests and the
//! byte comparison against botocore can pin it: the clock, uuids, sleep and
//! the random draw for retry jitter. The process's own runtime is the CLI's
//! (`service_command::runtime::SystemRuntime`).
use std::time::Duration;
use timestamp::Timestamp;

/// A sleep the user interrupted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interrupted;

pub trait Runtime: Send + Sync + std::fmt::Debug {
    /// The current instant (`datetime.datetime.utcnow()`), which signing
    /// and idempotency read.
    fn now(&self) -> Timestamp;
    /// `str(uuid.uuid4())`: `amz-sdk-invocation-id` and idempotency tokens.
    fn uuid4(&self) -> String;
    /// Waits `duration` (a retry's backoff, `time.sleep`), or ends early
    /// when the user interrupts.
    ///
    /// # Errors
    /// [`Interrupted`], at once, for an interrupt requested before or
    /// during the wait.
    fn sleep(&self, duration: Duration) -> Result<(), Interrupted>;
    /// `random.random()`: a float in [0, 1), the backoff's jitter.
    fn random(&self) -> f64;
}

#[cfg(test)]
mod tests;
