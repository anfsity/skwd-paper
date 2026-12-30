use std::io::{self, Read};
use std::os::fd::IntoRawFd;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

const THREAD: &str = "log-signals";
const FLUSH_LIMIT: Duration = Duration::from_millis(250);
const STOPS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

static WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn wake(signum: libc::c_int) {
    unsafe { libc::write(WAKE.load(Ordering::Relaxed), [signum as u8].as_ptr().cast(), 1) };
}

fn ignored(signum: libc::c_int) -> bool {
    let mut action = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    unsafe {
        libc::sigaction(signum, std::ptr::null(), action.as_mut_ptr()) == 0
            && action.assume_init().sa_sigaction == libc::SIG_IGN
    }
}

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
