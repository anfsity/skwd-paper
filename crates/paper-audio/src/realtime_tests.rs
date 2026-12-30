use super::*;

#[test]
fn clamps_to_rtkit() {
    assert_eq!(priority(99), 20);
    assert_eq!(priority(5), 5);
    assert_eq!(priority(-1), 0);
    assert_eq!(nice(-20), -11);
    assert_eq!(nice(-5), -5);
}
