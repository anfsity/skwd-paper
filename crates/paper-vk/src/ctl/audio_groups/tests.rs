use super::AudioGroups;

#[test]
fn promotion_keeps_clock() {
    let path = "/nonexistent/shared.mp4";
    let groups = AudioGroups::new(vec![
        (vec!["DP-1".into()], path.into(), true),
        (vec!["DP-2".into()], path.into(), false),
    ]);
    let first = groups.owner_source(0).unwrap().1;
    let origin = first.anchor.unwrap();
    let mut paused = first;
    paused.hold(origin + std::time::Duration::from_secs(2));
    paused.run(origin + std::time::Duration::from_secs(12));
    groups.release(0, Some(paused));
    let second = groups.owner_source(1).unwrap().1;
    assert_eq!(second.at(origin + std::time::Duration::from_secs(13)), 3.0);
}
