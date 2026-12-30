pub fn stream_epoch() -> u16 {
    static EPOCH: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(|| {
        std::env::var("SKWD_PAPER_STREAM_EPOCH")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    })
}

pub fn packet(kind: u8, slot: u8, epoch: u16) -> [u8; 32] {
    let mut packet = [0u8; 32];
    packet[..4].copy_from_slice(b"SKDG");
    packet[4] = kind;
    packet[5] = slot;
    packet[6..8].copy_from_slice(&epoch.to_le_bytes());
    packet
}

pub const PACKET_LEN: usize = 32;
pub const FRAME: u8 = 2;
pub const SHOWN: u8 = 10;
pub const UNTRACKED: u64 = 0;
const SLOT_AT: usize = 5;
const HEADER: std::ops::Range<usize> = 0..8;
const SERIAL: std::ops::Range<usize> = 8..16;
const PRESENTED: std::ops::Range<usize> = 16..24;
const REFRESH: std::ops::Range<usize> = 24..28;

pub fn frame_packet(slot: u8, epoch: u16, serial: u64) -> [u8; PACKET_LEN] {
    let mut packet = packet(FRAME, slot, epoch);
    packet[SERIAL].copy_from_slice(&serial.to_le_bytes());
    packet
}

fn word(bytes: &[u8], range: std::ops::Range<usize>) -> u64 {
    let mut word = [0; size_of::<u64>()];
    word.copy_from_slice(&bytes[range]);
    u64::from_le_bytes(word)
}

fn refresh(bytes: &[u8]) -> u32 {
    let mut refresh = [0; size_of::<u32>()];
    refresh.copy_from_slice(&bytes[REFRESH]);
    u32::from_le_bytes(refresh)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub slot: u8,
    pub serial: u64,
    pub presented_ns: u64,
    pub refresh_ns: u32,
}

impl Shown {
    pub fn packet(&self, epoch: u16) -> [u8; PACKET_LEN] {
        let mut packet = packet(SHOWN, self.slot, epoch);
        packet[SERIAL].copy_from_slice(&self.serial.to_le_bytes());
        packet[PRESENTED].copy_from_slice(&self.presented_ns.to_le_bytes());
        packet[REFRESH].copy_from_slice(&self.refresh_ns.to_le_bytes());
        packet
    }

    pub fn parse(bytes: &[u8], epoch: u16) -> Option<Self> {
        let slot = *bytes.get(SLOT_AT)?;
        (bytes.len() == PACKET_LEN && bytes[HEADER] == packet(SHOWN, slot, epoch)[HEADER]).then(
            || Self {
                slot,
                serial: word(bytes, SERIAL),
                presented_ns: word(bytes, PRESENTED),
                refresh_ns: refresh(bytes),
            },
        )
    }
}

pub fn acknowledged_slot(bytes: &[u8], epoch: u16) -> Option<usize> {
    (bytes.len() == 32
        && bytes[..4] == *b"SKDG"
        && bytes[4] == 3
        && bytes[5] < 3
        && bytes[6..8] == epoch.to_le_bytes())
    .then(|| bytes[5] as usize)
}

fn send(fd: i32, mut packet: [u8; 32]) -> std::io::Result<()> {
    let mut iov = libc::iovec { iov_base: packet.as_mut_ptr().cast(), iov_len: packet.len() };
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut iov;
    message.msg_iovlen = 1;
    loop {
        let sent = unsafe { libc::sendmsg(fd, &raw const message, libc::MSG_NOSIGNAL) };
        if sent == packet.len() as isize {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if sent < 0 && error.kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return Err(if sent < 0 { error } else { std::io::ErrorKind::WriteZero.into() });
    }
}

pub fn begin_stream(fd: i32, epoch: u16) -> std::io::Result<()> {
    send(fd, packet(7, 0, epoch))?;
    let started = std::time::Instant::now();
    loop {
        if started.elapsed() >= std::time::Duration::from_secs(10) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Plasma stream handoff was not acknowledged",
            ));
        }
        let mut event = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        let ready = unsafe { libc::poll(&raw mut event, 1, 100) };
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if ready == 0 {
            continue;
        }
        let mut response = [0u8; 32];
        let len = unsafe { libc::recv(fd, response.as_mut_ptr().cast(), response.len(), 0) };
        if len <= 0 {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        if len == 32 && response == packet(8, 0, epoch) {
            return Ok(());
        }
    }
}

pub const PRELUDES_ENV: &str = "SKWD_PAPER_PRELUDES";
pub const LIST_SEPARATOR: &str = ",";

pub fn take_over(preludes: Option<&str>, fds: &[i32]) -> std::io::Result<()> {
    let Some(preludes) = preludes else { return Ok(()) };
    for pid in
        preludes.split(LIST_SEPARATOR).filter_map(|pid| pid.trim().parse::<libc::pid_t>().ok())
    {
        let mut status = 0;
        while unsafe { libc::waitpid(pid, &raw mut status, 0) } < 0 {
            let error = std::io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINTR) => {}
                Some(libc::ECHILD) => {
                    tracing::warn!(pid, "Plasma transition prelude already gone");
                    break;
                }
                _ => return Err(error),
            }
        }
        if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
            tracing::warn!(pid, status, "Plasma transition prelude exited early");
        }
    }
    for fd in fds {
        begin_stream(*fd, stream_epoch())?;
    }
    Ok(())
}

pub fn await_exits(pids: &[u32], timeout: std::time::Duration) -> std::io::Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    let deadline = std::time::Instant::now() + timeout;
    let mut pidfds = Vec::with_capacity(pids.len());
    for pid in pids {
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, *pid, 0) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        pidfds.push(unsafe { OwnedFd::from_raw_fd(fd as i32) });
    }
    let mut events: Vec<libc::pollfd> = pidfds
        .iter()
        .map(|fd| libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 })
        .collect();
    while !events.is_empty() {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        let wait = i32::try_from(left.as_millis()).unwrap_or(i32::MAX);
        if unsafe { libc::poll(events.as_mut_ptr(), events.len() as libc::nfds_t, wait) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        events.retain(|event| event.revents == 0);
    }
    Ok(())
}

pub fn frame_ready(flags: u8) -> std::io::Result<()> {
    for fd in ready_fds(std::env::var("SKWD_PAPER_PLASMA_FD").ok().as_deref()) {
        frame_ready_on(fd, flags)?;
    }
    Ok(())
}

pub const LATE_ACKS: u8 = 1;
pub const SHOWN_REPORTS: u8 = 2;
const READY_FLAGS: usize = 8;

pub fn ready_packet(epoch: u16, flags: u8) -> [u8; PACKET_LEN] {
    let mut ready = packet(6, 0, epoch);
    ready[READY_FLAGS] = flags;
    ready
}

pub fn frame_ready_on(fd: i32, flags: u8) -> std::io::Result<()> {
    send(fd, ready_packet(stream_epoch(), flags))
}

pub fn ready_fds(value: Option<&str>) -> Vec<i32> {
    value
        .unwrap_or_default()
        .split(LIST_SEPARATOR)
        .filter_map(|item| item.trim().parse::<i32>().ok())
        .filter(|fd| *fd >= 0)
        .collect()
}

pub fn frame_pipe(fd: i32) -> std::io::Result<std::fs::File> {
    use std::os::fd::FromRawFd;

    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if duplicate < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { std::fs::File::from_raw_fd(duplicate) })
}

mod tests;
