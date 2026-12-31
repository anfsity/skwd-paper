use std::io::{BufRead, Write};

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

pub fn spawn_stdin_line_reader(
    tag: &'static str,
    on_close: impl FnOnce() + Send + 'static,
    on_line: impl FnMut(&str) + Send + 'static,
) {
    std::thread::spawn(move || {
        read_stdin_lines(tag, on_line);
        on_close();
        exit_immediately(0);
    });
}

pub fn read_stdin_lines(tag: &'static str, mut on_line: impl FnMut(&str)) {
    let stdin = std::io::stdin();
    let mut handle = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        match handle.read_line(&mut line) {
            Ok(0) => {
                let _ = writeln!(std::io::stderr(), "{tag}: stdin closed");
                return;
            }
            Ok(_) => {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    on_line(trimmed);
                }
            }
            Err(error) => {
                let _ = writeln!(std::io::stderr(), "{tag}: stdin read error: {error}");
                return;
            }
        }
    }
}
