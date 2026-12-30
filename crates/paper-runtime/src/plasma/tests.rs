#![cfg(test)]

use super::*;
#[test]
fn acknowledgements_cannot_cross_producer_handoffs() {
    let old = packet(3, 1, 1);
    assert_eq!(acknowledged_slot(&old, 1), Some(1));
    assert_eq!(acknowledged_slot(&old, 2), None);
    assert_eq!(acknowledged_slot(&packet(3, 2, 2), 2), Some(2));
    assert_eq!(acknowledged_slot(&packet(3, 3, 2), 2), None);
    assert_eq!(acknowledged_slot(&old[..7], 1), None);
    assert_eq!(acknowledged_slot(&packet(6, 1, 1), 1), None);
    assert_eq!(acknowledged_slot(&packet(3, 0, 0), 0), Some(0));
}

#[test]
fn ready_packets_advertise_late_acknowledgements() {
    let ready = ready_packet(2, LATE_ACKS);
    assert_eq!(&ready[..8], &packet(6, 0, 2)[..8]);
    assert_eq!(ready[8], 1);
    assert!(ready[9..].iter().all(|byte| *byte == 0));
    assert_eq!(acknowledged_slot(&ready, 2), None);
    assert_eq!(ready_packet(2, LATE_ACKS | SHOWN_REPORTS)[8], 3);
}

#[test]
fn shown_wire_layout() {
    let shown = Shown {
        slot: 2,
        serial: 0x0102_0304_0506_0708,
        presented_ns: 0x1112_1314_1516_1718,
        refresh_ns: 0x2122_2324,
    };
    let mut expected = [0u8; 32];
    expected[..8].copy_from_slice(&[b'S', b'K', b'D', b'G', 10, 2, 5, 0]);
    expected[8..16].copy_from_slice(&[8, 7, 6, 5, 4, 3, 2, 1]);
    expected[16..24].copy_from_slice(&[0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11]);
    expected[24..28].copy_from_slice(&[0x24, 0x23, 0x22, 0x21]);
    assert_eq!(shown.packet(5), expected);
    assert_eq!(Shown::parse(&expected, 5), Some(shown));
    assert_eq!(Shown::parse(&expected, 6), None);
    assert_eq!(Shown::parse(&expected[..31], 5), None);
    assert_eq!(Shown::parse(&packet(3, 2, 5), 5), None);
}

#[test]
fn frames_carry_serials() {
    let frame = frame_packet(1, 4, 9);
    assert_eq!(&frame[..8], &packet(2, 1, 4)[..8]);
    assert_eq!(&frame[8..16], &9u64.to_le_bytes());
    assert!(frame[16..].iter().all(|byte| *byte == 0));
}

#[test]
fn acks_skip_shown() {
    let shown = Shown { slot: 1, serial: 3, presented_ns: 7, refresh_ns: 9 }.packet(1);
    assert_eq!(acknowledged_slot(&shown, 1), None);
}

#[test]
fn ready_fds_accept_one_or_many_sockets() {
    assert_eq!(ready_fds(Some("3")), vec![3]);
    assert_eq!(ready_fds(Some("3,4, 5")), vec![3, 4, 5]);
    assert_eq!(ready_fds(Some("-1,x,7")), vec![7]);
    assert!(ready_fds(None).is_empty());
    assert!(ready_fds(Some("")).is_empty());
}

#[test]
fn frame_pipe_rejects_invalid_descriptors() {
    assert_eq!(frame_pipe(-1).unwrap_err().raw_os_error(), Some(libc::EBADF));
    assert_eq!(frame_pipe(i32::MAX).unwrap_err().raw_os_error(), Some(libc::EBADF));
}

#[test]
fn frame_pipe_does_not_take_ownership_of_the_source() {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;

    let (mut writer, mut reader) = std::os::unix::net::UnixStream::pair().unwrap();
    let fd = writer.as_raw_fd();
    let mut first = frame_pipe(fd).unwrap();
    let mut second = frame_pipe(fd).unwrap();
    first.write_all(b"one").unwrap();
    drop(first);
    second.write_all(b"two").unwrap();
    drop(second);
    writer.write_all(b"end").unwrap();
    let mut received = [0; 9];
    reader.read_exact(&mut received).unwrap();
    assert_eq!(&received, b"onetwoend");
}

#[test]
fn waits_for_preludes() {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;

    let (mut plugin, paper) = std::os::unix::net::UnixStream::pair().unwrap();
    let started = std::time::Instant::now();
    let mut prelude = std::process::Command::new("sleep").arg("0.2").spawn().unwrap();
    let peer = std::thread::spawn(move || {
        let mut handoff = [0u8; 32];
        plugin.read_exact(&mut handoff).unwrap();
        plugin.write_all(&packet(8, 0, stream_epoch())).unwrap();
        (handoff, started.elapsed())
    });
    take_over(Some(&prelude.id().to_string()), &[paper.as_raw_fd()]).unwrap();
    let (handoff, elapsed) = peer.join().unwrap();
    assert_eq!(handoff, packet(7, 0, stream_epoch()));
    assert!(elapsed >= std::time::Duration::from_millis(200), "{elapsed:?}");
    assert!(prelude.try_wait().is_err(), "prelude reaped");
}

#[test]
fn reaped_prelude_ok() {
    let mut prelude = std::process::Command::new("true").spawn().unwrap();
    let pid = prelude.id();
    prelude.wait().unwrap();
    take_over(Some(&pid.to_string()), &[]).unwrap();
}

#[test]
fn no_preludes_no_wait() {
    take_over(None, &[-1]).unwrap();
}

#[test]
fn exit_ends_wait() {
    let mut prelude = std::process::Command::new("true").spawn().unwrap();
    let started = std::time::Instant::now();
    await_exits(&[prelude.id()], std::time::Duration::from_secs(5)).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert!(prelude.wait().unwrap().success(), "left for presenter");
}

#[test]
fn wait_times_out() {
    let started = std::time::Instant::now();
    await_exits(&[std::process::id()], std::time::Duration::from_millis(100)).unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed >= std::time::Duration::from_millis(100), "{elapsed:?}");
    assert!(elapsed < std::time::Duration::from_secs(1), "{elapsed:?}");
}
