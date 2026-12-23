fn exit_immediately(code: i32) -> ! {
    #[cfg(unix)]
    unsafe {
        libc::_exit(code)
    }
    #[cfg(not(unix))]
    {
        std::process::exit(code)
    }
}

pub fn spawn_stdin_line_reader<F>(tag: &'static str, mut on_line: F)
where
    F: FnMut(&str) + Send + 'static,
{
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};

        let stdin = std::io::stdin();
        let mut handle = stdin.lock();
        let mut line = String::new();
        loop {
            line.clear();
            match handle.read_line(&mut line) {
                Ok(0) => {
                    let _ = writeln!(std::io::stderr(), "{tag}: stdin closed, exiting");
                    exit_immediately(0);
                }
                Ok(_) => {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        on_line(trimmed);
                    }
                }
                Err(error) => {
                    let _ = writeln!(std::io::stderr(), "{tag}: stdin read error: {error}");
                    exit_immediately(0);
                }
            }
        }
    });
}
