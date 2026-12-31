use super::{Signal, StartupReadiness};
use paper_control::StillCommand;
use std::collections::VecDeque;
use std::sync::Mutex;

fn mapped(readiness: &mut StartupReadiness) {
    readiness.finish_enumeration([(3, false)].into_iter());
    readiness.committed(3);
    assert!(readiness.begin_sync().unwrap());
    assert!(!readiness.complete_sync());
}

#[test]
fn waits_for_every_initial_output_before_requesting_sync() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, false), (7, false), (11, false)].into_iter());
    readiness.committed(3);
    assert!(!readiness.begin_sync().unwrap());
    readiness.committed(11);
    assert!(!readiness.begin_sync().unwrap());
    readiness.committed(7);
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
}

#[test]
fn enumeration_must_finish_before_early_commits_can_signal_ready() {
    let mut readiness = StartupReadiness::default();
    readiness.committed(3);
    assert!(!readiness.begin_sync().unwrap());
    assert!(!readiness.complete_sync());
    readiness.finish_enumeration([(3, true), (7, false)].into_iter());
    assert!(!readiness.begin_sync().unwrap());
    readiness.committed(7);
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
}

#[test]
fn fully_committed_enumeration_snapshot_still_waits_for_sync_acknowledgement() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true), (7, true)].into_iter());
    assert!(!readiness.complete_sync());
    assert!(readiness.begin_sync().unwrap());
    assert!(!readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
}

#[test]
fn batched_commits_can_request_only_one_sync() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, false), (7, false)].into_iter());
    for output in [3, 7, 3, 7] {
        readiness.committed(output);
    }
    assert!(readiness.begin_sync().unwrap());
    for _ in 0..3 {
        assert!(!readiness.begin_sync().unwrap());
    }
    assert!(readiness.complete_sync());
    assert!(!readiness.complete_sync());
}

#[test]
fn removing_unconfigured_output_unblocks_remaining_committed_output() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true), (7, false)].into_iter());
    assert!(!readiness.begin_sync().unwrap());
    readiness.removed(7);
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
}

#[test]
fn removing_committed_output_does_not_skip_remaining_unconfigured_output() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true), (7, false)].into_iter());
    readiness.removed(3);
    assert!(!readiness.begin_sync().unwrap());
    readiness.committed(7);
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
}

#[test]
fn initially_empty_selection_fails_instead_of_reporting_ready_or_waiting_forever() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration(std::iter::empty());
    assert!(readiness.begin_sync().is_err());
    assert!(!readiness.complete_sync());
}

#[test]
fn losing_all_initial_outputs_before_sync_fails() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, false), (7, true)].into_iter());
    readiness.removed(3);
    readiness.removed(7);
    assert!(readiness.begin_sync().is_err());
    assert!(!readiness.complete_sync());
}

#[test]
fn losing_last_output_while_sync_is_pending_never_reports_ready() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true)].into_iter());
    assert!(readiness.begin_sync().unwrap());
    readiness.removed(3);
    assert!(!readiness.complete_sync());
    assert!(readiness.begin_sync().is_err());
}

#[test]
fn removing_one_output_while_sync_is_pending_keeps_remaining_ready_output() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true), (7, true)].into_iter());
    assert!(readiness.begin_sync().unwrap());
    readiness.removed(7);
    assert!(readiness.complete_sync());
    assert!(!readiness.begin_sync().unwrap());
}

#[test]
fn later_output_events_do_not_change_the_initial_cohort() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, false)].into_iter());
    readiness.committed(7);
    readiness.removed(11);
    assert!(!readiness.begin_sync().unwrap());
    readiness.committed(3);
    assert!(readiness.begin_sync().unwrap());
    readiness.committed(11);
    readiness.removed(7);
    assert!(readiness.complete_sync());
}

#[test]
fn post_ready_removal_and_hotplug_do_not_restart_readiness_or_fail() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true)].into_iter());
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
    readiness.removed(3);
    assert!(!readiness.begin_sync().unwrap());
    readiness.committed(7);
    readiness.removed(7);
    assert!(!readiness.begin_sync().unwrap());
    assert!(!readiness.complete_sync());
}

#[test]
fn swap_signals_again() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true)].into_iter());
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
    readiness.arm([3, 7].into_iter());
    readiness.committed(3);
    assert!(!readiness.all_committed());
    assert!(!readiness.begin_sync().unwrap());
    readiness.committed(7);
    assert!(readiness.all_committed());
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
}

#[test]
fn cancelled_swap_stays_quiet() {
    let mut readiness = StartupReadiness::default();
    readiness.arm([3].into_iter());
    assert!(!readiness.begin_sync().unwrap());
    readiness.cancel();
    readiness.committed(3);
    assert!(!readiness.all_committed());
    assert!(!readiness.begin_sync().unwrap());
    assert!(!readiness.complete_sync());
}

#[test]
fn arm_drops_pending_sync() {
    let mut readiness = StartupReadiness::default();
    readiness.finish_enumeration([(3, true)].into_iter());
    assert!(readiness.begin_sync().unwrap());
    readiness.arm([3].into_iter());
    assert!(!readiness.complete_sync());
    assert!(!readiness.signaled);
}

#[test]
fn deferred_maps_before_ready() {
    let mut readiness = StartupReadiness::deferred();
    let mut signals = Vec::new();
    mapped(&mut readiness);
    let decoded = readiness.finish_mapping(|signal| signals.push(signal), || Ok(7)).unwrap();
    assert_eq!(decoded, Some(7));
    assert_eq!(signals, [Signal::Mapped]);
    let again = readiness.finish_mapping(|signal| signals.push(signal), || Ok(8)).unwrap();
    assert_eq!(again, None);
    assert_eq!(signals, [Signal::Mapped]);
    readiness.arm([3].into_iter());
    readiness.committed(3);
    assert!(readiness.begin_sync().unwrap());
    assert!(readiness.complete_sync());
}

#[test]
fn mapping_waits_for_sync() {
    let mut readiness = StartupReadiness::deferred();
    readiness.finish_enumeration([(3, true)].into_iter());
    let decoded = readiness
        .finish_mapping(
            |_| panic!("early signal"),
            || -> anyhow::Result<()> { panic!("early decode") },
        )
        .unwrap();
    assert_eq!(decoded, None);
    assert!(readiness.begin_sync().unwrap());
    assert!(!readiness.complete_sync());
    assert!(!readiness.begin_sync().unwrap());
}

#[test]
fn decode_failure_after_mapped() {
    let mut readiness = StartupReadiness::deferred();
    let mut signals = Vec::new();
    mapped(&mut readiness);
    let failed = readiness
        .finish_mapping(
            |signal| signals.push(signal),
            || -> anyhow::Result<()> { anyhow::bail!("bad png") },
        )
        .unwrap_err();
    assert_eq!(failed.to_string(), "bad png");
    assert_eq!(signals, [Signal::Mapped, Signal::Failed("bad png".into())]);
    assert_eq!(readiness.finish_mapping(|signal| signals.push(signal), || Ok(())).unwrap(), None);
    assert_eq!(signals.len(), 2);
    assert!(readiness.is_deferred());
}

#[test]
fn commands_wait_for_decode() {
    let mut readiness = StartupReadiness::deferred();
    let pending =
        Mutex::new(VecDeque::from([StillCommand::reveal(), StillCommand::new("/w/b.png")]));
    assert!(readiness.take_commands(&pending).is_empty());
    mapped(&mut readiness);
    assert!(readiness.take_commands(&pending).is_empty());
    readiness.finish_mapping(|_| {}, || Ok(())).unwrap();
    let commands = readiness.take_commands(&pending);
    assert_eq!(commands, [StillCommand::reveal(), StillCommand::new("/w/b.png")]);
    assert!(pending.lock().unwrap().is_empty());
}
