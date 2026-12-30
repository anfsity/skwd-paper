use crate::mirror::{CONTROL, Message, PACKET};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const PACKET_WAIT_MS: i32 = 2000;
const INSTALL: &str = "install";
const INSTALL_MODE: [&str; 2] = ["-m", "755"];
const RUNTIME_ENV: &str = "XDG_RUNTIME_DIR";
const SOCKET_ROOT_LIMIT: usize = 64;
const SHORT_ROOT: &str = "/dev/shm";

pub fn socket_tempdir() -> tempfile::TempDir {
    let temp = std::env::temp_dir();
    let root = std::env::var_os(RUNTIME_ENV)
        .map(PathBuf::from)
        .filter(|runtime| runtime.as_os_str().len() < temp.as_os_str().len())
        .unwrap_or(temp);
    let root =
        if root.as_os_str().len() > SOCKET_ROOT_LIMIT { PathBuf::from(SHORT_ROOT) } else { root };
    tempfile::tempdir_in(root).unwrap()
}

pub fn write_executable(path: &Path, body: &str) {
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), body).unwrap();
    let mut install = std::process::Command::new(INSTALL);
    install.args(INSTALL_MODE).arg(source.path()).arg(path);
    assert!(install.status().unwrap().success(), "install executable");
}

pub fn remove_scratch_at_exit() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        unsafe { libc::atexit(remove_scratch) };
    });
}

extern "C" fn remove_scratch() {
    if let Some(dir) = crate::scratch::claimed() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

pub fn listen_seqpacket(path: &Path) -> OwnedFd {
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0) };
    assert!(raw >= 0);
    let listener = unsafe { OwnedFd::from_raw_fd(raw) };
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (target, byte) in address.sun_path.iter_mut().zip(path.as_os_str().as_bytes()) {
        *target = *byte as libc::c_char;
    }
    let size = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
    assert_eq!(unsafe { libc::bind(raw, std::ptr::from_ref(&address).cast(), size) }, 0);
    assert_eq!(unsafe { libc::listen(raw, 1) }, 0);
    listener
}

pub fn accept_packet(listener: &OwnedFd) -> Message {
    let mut ready = libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    assert_eq!(unsafe { libc::poll(&raw mut ready, 1, PACKET_WAIT_MS) }, 1, "no peer");
    let raw = unsafe {
        libc::accept4(
            listener.as_raw_fd(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            libc::SOCK_CLOEXEC,
        )
    };
    assert!(raw >= 0);
    let peer = unsafe { OwnedFd::from_raw_fd(raw) };
    receive_packet(peer.as_raw_fd()).0
}

pub fn receive_packet(peer: RawFd) -> (Message, Option<OwnedFd>) {
    let mut bytes = [0u8; PACKET];
    let mut control = [0u8; CONTROL];
    let mut iov = libc::iovec { iov_base: bytes.as_mut_ptr().cast(), iov_len: PACKET };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &raw mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = control.len();
    assert_eq!(unsafe { libc::recvmsg(peer, &raw mut msg, 0) }, PACKET as isize);
    let header = unsafe { libc::CMSG_FIRSTHDR(&raw const msg) };
    let fd = (!header.is_null()).then(|| {
        let mut fd_bytes = [0u8; std::mem::size_of::<RawFd>()];
        unsafe {
            std::ptr::copy_nonoverlapping(
                libc::CMSG_DATA(header),
                fd_bytes.as_mut_ptr(),
                fd_bytes.len(),
            );
            OwnedFd::from_raw_fd(RawFd::from_ne_bytes(fd_bytes))
        }
    });
    (Message::decode(&bytes).expect("packet"), fd)
}
