use super::*;

const NOW: u64 = 90_000;

#[test]
fn bounds_the_lead() {
    for (at, left) in [
        (NOW - 1, None),
        (NOW, None),
        (NOW + 460, Some(460)),
        (NOW + MAX_LEAD_MS, Some(MAX_LEAD_MS)),
        (NOW + MAX_LEAD_MS + 1, None),
        (u64::MAX, None),
    ] {
        assert_eq!(lead_from(at, NOW), left.map(Duration::from_millis), "{at}");
    }
}

#[test]
fn absent_never_waits() {
    assert_eq!(lead(None), None);
}
