use super::*;
use client::testing::is_uuid4;
use std::time::Instant;

/// uuids come from the operating system's random source, as Python's
/// `uuid.uuid4` reads `os.urandom`.
#[test]
fn the_system_runtime_makes_random_version_4_uuids() {
    static STATE: State = State::new();
    let runtime = SystemRuntime::new(&STATE);
    let ids: Vec<String> = (0..64).map(|_| runtime.uuid4()).collect();
    assert!(ids.iter().all(|id| is_uuid4(id)), "{ids:?}");
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
}

/// `random.random()`: a float in [0, 1), not stuck on one value.
#[test]
fn the_system_runtime_draws_floats_in_the_unit_interval() {
    static STATE: State = State::new();
    let runtime = SystemRuntime::new(&STATE);
    let draws: Vec<f64> = (0..1000).map(|_| runtime.random()).collect();
    assert!(draws.iter().all(|draw| (0.0..1.0).contains(draw)));
    assert!(draws.iter().any(|draw| *draw < 0.5) && draws.iter().any(|draw| *draw >= 0.5));
}

/// A sleep waits out its time, unless an interrupt was requested, which
/// ends it at once as interrupted.
#[test]
fn the_system_runtime_sleeps_until_interrupted() {
    static QUIET: State = State::new();
    static INTERRUPTED: State = State::new();
    let started = Instant::now();
    assert_eq!(
        SystemRuntime::new(&QUIET).sleep(Duration::from_millis(20)),
        Ok(())
    );
    assert!(started.elapsed() >= Duration::from_millis(20));
    INTERRUPTED.request();
    let started = Instant::now();
    assert_eq!(
        SystemRuntime::new(&INTERRUPTED).sleep(Duration::from_secs(30)),
        Err(Interrupted)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn the_system_runtime_reads_the_clock() {
    static STATE: State = State::new();
    let before = timestamp::Timestamp::now();
    let now = SystemRuntime::new(&STATE).now();
    assert!(now >= before && now <= timestamp::Timestamp::now());
}
