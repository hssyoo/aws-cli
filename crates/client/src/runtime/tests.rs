use super::*;
use crate::testing::FixedRuntime;
use crate::testing::is_uuid4;
use std::time::{Duration, Instant};

/// The test runtime is deterministic: a fixed clock, numbered uuids, a
/// fixed draw, and sleeps that are recorded instead of waited.
#[test]
fn the_fixed_runtime_is_deterministic() {
    let at = timestamp::Timestamp::from_unix_seconds(1_440_938_160);
    let runtime = FixedRuntime::new(at.unwrap_or_else(timestamp::Timestamp::now), 0.25);
    assert_eq!(Some(runtime.now()), at);
    assert_eq!(runtime.uuid4(), "00000000-0000-4000-8000-000000000001");
    assert_eq!(runtime.uuid4(), "00000000-0000-4000-8000-000000000002");
    assert!(is_uuid4(&runtime.uuid4()));
    assert_eq!(runtime.random(), 0.25);
    let started = Instant::now();
    assert_eq!(runtime.sleep(Duration::from_secs(20)), Ok(()));
    assert_eq!(runtime.sleep(Duration::from_millis(50)), Ok(()));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(
        runtime.slept(),
        [Duration::from_secs(20), Duration::from_millis(50)]
    );
}
