use super::*;

fn entry(output: &str, video: &str, mute: bool, transition_from: Option<&str>) -> MultiVideoEntry {
    MultiVideoEntry {
        output: output.to_string(),
        video: video.to_string(),
        mute,
        volume: 42,
        transition_from: transition_from.map(String::from),
        start_ms: None,
        anchor_ms: None,
    }
}

fn start_groups(groups: &[Group]) -> Vec<(std::sync::mpsc::Sender<PaperCommand>, ctl::Ctl)> {
    let audio = audio_groups(groups);
    groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let (send, receive) = std::sync::mpsc::channel();
            (send, group_ctl(group, receive, None, &audio, index))
        })
        .collect()
}

#[test]
fn manifest_keeps_start() {
    let mut started = entry("DP-1", "/v/a.mp4", true, None);
    started.start_ms = Some(4250);
    let wire = serde_json::to_string(&[started.clone()]).unwrap();
    assert!(wire.contains("\"start_ms\":4250"));
    assert_eq!(parse_manifest(&wire), vec![started]);
}

#[test]
fn manifest_accepts_paths_with_shell_delimiters() {
    let entries = vec![entry("DP-1", "/v/a=b;c.mp4", false, None)];
    let wire = serde_json::to_string(&entries).unwrap();
    assert_eq!(parse_manifest(&wire), entries);
}

#[test]
fn same_source_decodes_once_unless_transition_sources_differ() {
    let entries = vec![
        entry("DP-2", "/v/new.mp4", true, Some("/v/old-b.mp4")),
        entry("DP-1", "/v/new.mp4", false, Some("/v/old-a.mp4")),
        entry("DP-3", "/v/other.mp4", true, None),
    ];
    let groups = group_entries(&entries, FillMode::Fill);
    assert_eq!(groups.len(), 3);
    assert!(groups[0].with_audio);
    assert!(!groups[1].with_audio);
    assert_eq!((groups[0].mute, groups[0].volume), (false, 42));
}

#[test]
fn split_audio_owner() {
    let entries = vec![
        entry("DP-2", "/v/new.mp4", false, Some("/v/old-b.mp4")),
        entry("DP-1", "/v/new.mp4", false, Some("/v/old-a.mp4")),
        entry("DP-3", "/v/other.mp4", false, None),
    ];
    let groups = group_entries(&entries, FillMode::Fill);
    let mut ctls = start_groups(&groups);
    let sinks = groups
        .iter()
        .zip(&mut ctls)
        .map(|(group, (_, ctl))| {
            ctl.swap_audio(&group.video, true);
            (group.video.as_str(), ctl.audio.is_some())
        })
        .collect::<Vec<_>>();
    assert_eq!(sinks, [("/v/new.mp4", true), ("/v/new.mp4", false), ("/v/other.mp4", true)]);
}

#[test]
fn retained_group_promotes_audio() {
    let entries = vec![
        entry("DP-1", "/v/shared.mp4", false, Some("/v/old-a.mp4")),
        entry("DP-2", "/v/shared.mp4", false, Some("/v/old-b.mp4")),
    ];
    let groups = group_entries(&entries, FillMode::Fill);
    let mut ctls = start_groups(&groups);
    let retained = PaperCommand::retain_outputs(&["DP-2".into()]);
    for (send, _) in &ctls {
        send.send(retained.clone()).unwrap();
    }
    ctls[1].1.poll();
    assert!(ctls[1].1.audio.is_none());
    ctls[0].1.poll();
    ctls[1].1.poll();
    assert!(ctls[1].1.audio.is_some());
}

#[test]
fn transfer_keeps_playhead() {
    let entries = vec![
        entry("DP-1", "/v/shared.mp4", false, Some("/v/old-a.mp4")),
        entry("DP-2", "/v/shared.mp4", false, Some("/v/old-b.mp4")),
    ];
    let mut ctls = start_groups(&group_entries(&entries, FillMode::Fill));
    let Some(ctl::AudioSink::Media(owner)) = &mut ctls[0].1.audio else {
        panic!("missing owner audio");
    };
    owner.set_start(paper_audio::Start { seconds: 4.0, anchor: None });
    for paused in [true, false] {
        for (send, ctl) in &mut ctls {
            send.send(PaperCommand::pause(paused)).unwrap();
            ctl.poll();
        }
    }
    for (send, ctl) in &mut ctls {
        send.send(PaperCommand::freeze("/nonexistent/frame.ppm")).unwrap();
        ctl.poll();
        ctl.cancel_freeze();
    }
    let Some(ctl::AudioSink::Media(owner)) = &mut ctls[0].1.audio else {
        panic!("missing owner audio");
    };
    owner.set_pause(true);
    owner.set_pause(false);
    let expected = owner.start();
    let retained = PaperCommand::retain_outputs(&["DP-2".into()]);
    for (send, ctl) in &mut ctls {
        send.send(retained.clone()).unwrap();
        ctl.poll();
    }
    let Some(ctl::AudioSink::Media(promoted)) = &ctls[1].1.audio else {
        panic!("missing promoted audio");
    };
    assert_eq!(promoted.start(), expected);
}

#[test]
fn swap_transfers_audio() {
    let entries = vec![
        entry("DP-1", "/v/shared.mp4", false, Some("/v/old-a.mp4")),
        entry("DP-2", "/v/shared.mp4", false, Some("/v/old-b.mp4")),
    ];
    let mut ctls = start_groups(&group_entries(&entries, FillMode::Fill));
    ctls[0].1.swap_audio("/v/other.mp4", true);
    ctls[1].1.poll();
    assert!(ctls.iter().all(|(_, ctl)| ctl.audio.is_some()));

    ctls[0].1.swap_audio("/v/shared.mp4", true);
    assert!(ctls[0].1.audio.is_none());
    assert!(ctls[1].1.audio.is_some());

    ctls[1].1.swap_audio("/v/third.mp4", true);
    ctls[0].1.poll();
    assert!(ctls.iter().all(|(_, ctl)| ctl.audio.is_some()));
}

#[test]
fn span_cuts_mixed_sources() {
    let entries = vec![
        entry("DP-2", "/v/new.mp4", true, Some("/v/old-b.mp4")),
        entry("DP-1", "/v/new.mp4", false, Some("/v/old-a.mp4")),
    ];
    let groups = group_entries(&entries, FillMode::Span);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].outputs, ["DP-1", "DP-2"]);
    assert_eq!(groups[0].transition_from, None);
    assert!(groups[0].with_audio);
}

#[test]
fn span_fades_common_source() {
    let entries = vec![
        entry("DP-2", "/v/new.mp4", true, Some("/v/old.mp4")),
        entry("DP-1", "/v/new.mp4", false, Some("/v/old.mp4")),
    ];
    let groups = group_entries(&entries, FillMode::Span);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].transition_from.as_deref(), Some("/v/old.mp4"));
}

#[test]
fn targeted_commands_only_reach_matching_outputs() {
    let outputs = vec!["DP-1".to_string(), "DP-2".to_string()];
    assert!(routed_to(&outputs, &PaperCommand::audio(None, Some(10))));
    assert!(routed_to(&outputs, &PaperCommand::audio_for(&["DP-2".to_string()], None, Some(10))));
    assert!(!routed_to(&outputs, &PaperCommand::audio_for(&["DP-3".to_string()], None, Some(10))));
}

#[test]
fn retain_reaches_excluded_groups() {
    let command = PaperCommand::retain_outputs(&["DP-2".into()]);
    assert!(routed_to(&["DP-1".into()], &command));
    assert!(routed_to(&["DP-2".into()], &command));
    assert!(routed_to(&["DP-1".into(), "DP-2".into()], &command));
}

#[test]
fn mirror_routes_owner() {
    let target = paper_control::MirrorTarget {
        output: "DP-2".into(),
        socket: "/run/pick.sock".into(),
        shm: true,
    };
    let command = PaperCommand::mirror(&target);
    assert!(routed_to(&["DP-1".into(), "DP-2".into()], &command));
    assert!(!routed_to(&["DP-1".into()], &command));
}

#[test]
fn snapshot_routes_one_group() {
    let command = PaperCommand::snapshot("/cache/current.ppm", "DP-1");
    assert!(routed_to(&["DP-1".into(), "DP-2".into()], &command));
    assert!(!routed_to(&["DP-3".into()], &command));
}

#[test]
fn blank_reaches_groups() {
    let blank: PaperCommand =
        serde_json::from_str(&paper_control::StillCommand::blank().line()).unwrap();
    assert!(routed_to(&["DP-1".into()], &blank));
    assert!(routed_to(&["DP-2".into(), "DP-3".into()], &blank));
}

#[test]
fn multi_blank_acks() {
    let blanks = Blanks::default();
    assert!(!blanks.answered());
    blanks.requested(2);
    assert!(!blanks.answered());
    assert!(blanks.answered());
    assert!(!blanks.answered());
}
