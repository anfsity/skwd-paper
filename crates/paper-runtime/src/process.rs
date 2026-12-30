use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

#[cfg(target_env = "gnu")]
const MALLOC_ARENA_MAX: libc::c_int = 2;
#[cfg(target_env = "gnu")]
const MALLOC_MMAP_THRESHOLD: libc::c_int = 1024 * 1024;

pub fn init_process() {
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, MALLOC_ARENA_MAX)
    };
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, MALLOC_MMAP_THRESHOLD)
    };
    paper_log::init_tracing("skwd-paper");
    if let Some(limit_mb) =
        std::env::var("SKWD_PAPER_RSS_LIMIT_MB").ok().and_then(|text| text.parse::<u64>().ok())
    {
        crate::watchdog::start(limit_mb, 30);
        tracing::info!(limit_mb, "rss watchdog enabled");
    }
}

pub fn die_with_parent(command: &mut Command) {
    let parent = std::process::id() as libc::pid_t;
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

pub fn thread_id() -> u64 {
    (unsafe { libc::gettid() }) as u64
}

pub fn limit_realtime(budget_us: u64) -> io::Result<()> {
    let limit = libc::rlimit { rlim_cur: budget_us, rlim_max: budget_us };
    if unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, &raw const limit) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
