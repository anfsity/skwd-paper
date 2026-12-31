#[cfg(unix)]
use std::io::Read;
use std::io;
#[cfg(unix)]
use std::os::fd::IntoRawFd;
#[cfg(unix)]
use std::sync::atomic::{AtomicI32, Ordering};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
const THREAD: &str = "log-signals";
#[cfg(unix)]
const FLUSH_LIMIT: Duration = Duration::from_millis(250);
#[cfg(unix)]
const STOPS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

#[cfg(unix)]
static WAKE: AtomicI32 = AtomicI32::new(-1);

#[cfg(unix)]
extern "C" fn wake(signum: libc::c_int) {
    unsafe { libc::write(WAKE.load(Ordering::Relaxed), [signum as u8].as_ptr().cast(), 1) };
}

#[cfg(unix)]
fn ignored(signum: libc::c_int) -> bool {
    let mut action = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    unsafe {
        libc::sigaction(signum, std::ptr::null(), action.as_mut_ptr()) == 0
            && action.assume_init().sa_sigaction == libc::SIG_IGN
    }
}

#[cfg(unix)]
pub fn flush_first() -> io::Result<()> {
    let (mut woken, waker) = io::pipe()?;
    WAKE.store(waker.into_raw_fd(), Ordering::Relaxed);
    std::thread::Builder::new().name(THREAD.to_owned()).spawn(move || {
        let mut caught = [0];
        if woken.read_exact(&mut caught).is_err() {
            return;
        }
        crate::background::flush_for(FLUSH_LIMIT);
        let signum = libc::c_int::from(caught[0]);
        unsafe {
            libc::signal(signum, libc::SIG_DFL);
            libc::raise(signum);
        }
    })?;
    let handler: extern "C" fn(libc::c_int) = wake;
    for signum in STOPS.into_iter().filter(|&signum| !ignored(signum)) {
        unsafe { libc::signal(signum, handler as libc::sighandler_t) };
    }
    Ok(())
}

#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "matches unix signature")]
pub fn flush_first() -> io::Result<()> {
    Ok(())
}
