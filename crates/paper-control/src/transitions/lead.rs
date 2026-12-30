use std::time::Duration;

pub const MAX_LEAD_MS: u64 = 5_000;

pub fn lead(not_before_ms: Option<u64>) -> Option<Duration> {
    lead_from(not_before_ms?, crate::monotonic_ms())
}

fn lead_from(at_ms: u64, now_ms: u64) -> Option<Duration> {
    at_ms
        .checked_sub(now_ms)
        .filter(|left| (1..=MAX_LEAD_MS).contains(left))
        .map(Duration::from_millis)
}

#[cfg(test)]
#[path = "lead_tests.rs"]
mod tests;
