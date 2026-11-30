mod proxy;
use super::*;
fn env(pairs: &[(&str, &str)]) -> SnapshotEnv {
    SnapshotEnv::from_pairs(pairs.iter().copied())
}
