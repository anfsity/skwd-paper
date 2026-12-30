#![cfg(test)]

use super::*;
use std::io::Read;
use std::os::fd::AsFd;

fn layout() -> Layout {
    Layout {
        width: 2560,
        height: 1440,
        fourcc: u32::from_le_bytes(*b"XR24"),
        modifier: 0x0300_0000_0000_0014,
        memory: Memory::Dmabuf,
        planes: [Plane { stride: 10240, offset: 0 }, Plane { stride: 10240, offset: 3_686_400 }],
        plane_count: 2,
    }
}

#[test]
fn messages_round_trip() {
    for message in [
        Message::Buffer { id: 7, layout: layout() },
        Message::Buffer {
            id: 255,
            layout: Layout { memory: Memory::Shm, plane_count: 1, ..layout() },
        },
        Message::Show { id: 7, source: [0, 1440, 2560, 1440] },
        Message::Forget { id: 3 },
        Message::Release { id: 9 },
        Message::Fail,
    ] {
        assert_eq!(Message::decode(&message.encode()), Some(message));
    }
}

#[test]
fn wire_layout_stable() {
    let bytes = Message::Buffer { id: 2, layout: layout() }.encode();
    assert_eq!(&bytes[..8], b"SKDM\x01\x02\x02\x00");
    assert_eq!(&bytes[8..12], &2560u32.to_le_bytes());
    assert_eq!(&bytes[16..20], b"XR24");
    assert_eq!(&bytes[36..40], &10240u32.to_le_bytes());
    assert_eq!(&bytes[40..44], &3_686_400u32.to_le_bytes());
    let show = Message::Show { id: 2, source: [1, 2, 3, 4] }.encode();
    assert_eq!(&show[4..6], &[2, 2]);
    assert_eq!(&show[20..24], &4u32.to_le_bytes());
}

#[test]
fn rejects_malformed_packets() {
    let mut bytes = Message::Forget { id: 1 }.encode();
    assert!(Message::decode(&bytes[..32]).is_none());
    bytes[0] = b'X';
    assert!(Message::decode(&bytes).is_none());
    let mut buffer = Message::Buffer { id: 1, layout: layout() }.encode();
    buffer[6] = 3;
    assert!(Message::decode(&buffer).is_none());
    buffer[6] = 0;
    assert!(Message::decode(&buffer).is_none());
}

#[test]
fn passes_descriptors_and_releases() {
    let directory = crate::testing::socket_tempdir();
    let path = directory.path().join("mirror.sock");
    let listener = crate::testing::listen_seqpacket(&path);
    let listener_fd = listener.as_raw_fd();
    assert!(Link::peer_exists(&path));
    let mut events = libc::pollfd { fd: listener_fd, events: libc::POLLIN, revents: 0 };
    assert_eq!(unsafe { libc::poll(&raw mut events, 1, 0) }, 0);
    let mut link = Link::connect(&path).unwrap();
    let peer = unsafe {
        libc::accept4(listener_fd, std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_CLOEXEC)
    };
    assert!(peer >= 0);
    let file = std::fs::File::open("/dev/null").unwrap();
    let id = link.next_id();
    link.send(&Message::Buffer { id, layout: layout() }, &[file.as_fd()]).unwrap();
    let (message, received) = crate::testing::receive_packet(peer);
    assert!(received.is_some());
    assert_eq!(message, Message::Buffer { id, layout: layout() });
    let release = Message::Release { id }.encode();
    assert_eq!(unsafe { libc::send(peer, release.as_ptr().cast(), PACKET, 0) }, PACKET as isize);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut released = Vec::new();
    while released.is_empty() && std::time::Instant::now() < deadline {
        released = link.drain().unwrap();
    }
    assert_eq!(released, vec![id]);
    drop(received);
    unsafe { libc::close(peer) };
    while link.drain().is_ok() && std::time::Instant::now() < deadline {}
    assert!(link.drain().is_err());
    drop(listener);
    assert!(path.exists());
    while Link::peer_exists(&path) && std::time::Instant::now() < deadline {}
    assert!(!Link::peer_exists(&path));
}

fn pair() -> (OwnedFd, OwnedFd) {
    let mut fds = [0; 2];
    let made = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    assert_eq!(made, 0);
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}

#[test]
fn refuse_sends_fail() {
    let (ours, theirs) = pair();
    Link::from_socket(ours).refuse().unwrap();
    let (message, fd) = crate::testing::receive_packet(theirs.as_raw_fd());
    assert_eq!(message, Message::Fail);
    assert!(fd.is_none());
}

#[test]
fn still_carries_pixels() {
    let (ours, theirs) = pair();
    let pixels = [1, 2, 3, 4, 5, 6, 7, 8];
    let layout = Layout::shm(2, 1, XB24, Plane { stride: 8, offset: 0 });
    Link::from_socket(ours).send_still(layout, [1, 0, 1, 1], &pixels).unwrap();
    let (buffer, memory) = crate::testing::receive_packet(theirs.as_raw_fd());
    assert_eq!(buffer, Message::Buffer { id: 1, layout });
    assert_eq!(
        crate::testing::receive_packet(theirs.as_raw_fd()).0,
        Message::Show { id: 1, source: [1, 0, 1, 1] }
    );
    let mut shared = Vec::new();
    std::fs::File::from(memory.expect("memfd")).read_to_end(&mut shared).unwrap();
    assert_eq!(shared, pixels);
}
