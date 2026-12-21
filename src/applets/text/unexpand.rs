//! unexpand - convert spaces to tabs
//!
//! POSIX.1-2017 compliant implementation.
//! Reference: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/unexpand.html

use crate::applets::get_arg;
use crate::io;
use crate::sys;

/// unexpand - convert spaces to tabs
///
/// # Synopsis
/// ```text
/// unexpand [-a | -t N] [file...]
/// ```
///
/// # Description
/// Convert leading blanks to tabs, writing to standard output.
///
/// # Options
/// - `-a`: Also convert two or more blanks before a tab stop after text
/// - `-t N`: Tab stops every N columns (default 8); implies `-a`
///
/// # Exit Status
/// - 0: Success
/// - 1: A file could not be read
/// - 2: Invalid usage
pub fn unexpand(argc: i32, argv: *const *const u8) -> i32 {
    let (mut all, mut ts) = (false, 8usize);
    let mut nfiles = 0;
    let mut i = 1;
    while i < argc {
        let arg = unsafe { get_arg(argv, i) }.unwrap_or(b"");
        if arg.len() > 1 && arg[0] == b'-' {
            match arg[1] {
                b'a' if arg.len() == 2 => all = true,
                b't' => {
                    let v = if arg.len() > 2 {
                        Some(&arg[2..])
                    } else {
                        i += 1;
                        unsafe { get_arg(argv, i) }
                    };
                    match v.and_then(sys::parse_u64) {
                        Some(n) if n > 0 => (all, ts) = (true, n as usize),
                        _ => {
                            io::write_str(2, b"unexpand: invalid tab size\n");
                            return 2;
                        }
                    }
                }
                _ => {
                    io::write_str(2, b"usage: unexpand [-a | -t N] [file...]\n");
                    return 2;
                }
            }
        } else {
            nfiles += 1;
        }
        i += 1;
    }

    let mut exit_code = 0;
    let mut i = 1;
    while i < argc.max(2) {
        let path = if nfiles == 0 {
            b"-" as &[u8]
        } else {
            let arg = unsafe { get_arg(argv, i) }.unwrap_or(b"");
            if arg.len() > 1 && arg[0] == b'-' {
                i += if arg == b"-t" { 2 } else { 1 };
                continue;
            }
            arg
        };
        i += 1;
        let fd = if path == b"-" {
            0
        } else {
            io::open(path, libc::O_RDONLY, 0)
        };
        if fd < 0 {
            io::write_str(2, b"unexpand: ");
            sys::perror(path);
            exit_code = 1;
            continue;
        }
        process(fd, ts, all);
        if fd != 0 {
            io::close(fd);
        }
        if nfiles == 0 {
            break;
        }
    }
    exit_code
}

struct Out {
    buf: [u8; 4096],
    n: usize,
}

impl Out {
    fn put(&mut self, c: u8) {
        if self.n == self.buf.len() {
            io::write_all(1, &self.buf);
            self.n = 0;
        }
        self.buf[self.n] = c;
        self.n += 1;
    }
}

/// Convert one input stream. Blanks are held back until a tab stop (where
/// two or more become a tab) or another character decides them. Like GNU, a
/// single blank before a tab stop becomes a tab only when more blanks follow.
fn process(fd: i32, ts: usize, all: bool) {
    let mut buf = [0u8; 4096];
    let mut out = Out {
        buf: [0; 4096],
        n: 0,
    };
    let (mut col, mut pend, mut lead, mut one) = (0usize, 0usize, true, false);
    loop {
        let n = io::read(fd, &mut buf);
        if n <= 0 {
            break;
        }
        for &c in &buf[..n as usize] {
            let conv = lead || all;
            if one {
                let blank = conv && (c == b' ' || c == b'\t');
                out.put(if blank { b'\t' } else { b' ' });
                one = false;
            }
            if c == b' ' && conv {
                pend += 1;
                col += 1;
                if col % ts == 0 {
                    if pend > 1 {
                        out.put(b'\t');
                    } else {
                        one = true;
                    }
                    pend = 0;
                }
                continue;
            }
            if c == b'\t' && conv {
                pend = 0; // the tab covers the held blanks
            }
            for _ in 0..pend {
                out.put(b' ');
            }
            pend = 0;
            match c {
                b'\n' => (col, lead) = (0, true),
                b'\t' => col += ts - col % ts,
                _ => (col, lead) = (col + 1, false),
            }
            out.put(c);
        }
    }
    for _ in 0..pend + one as usize {
        out.put(b' ');
    }
    io::write_all(1, &out.buf[..out.n]);
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::io::Write;

    use std::process::{Command, Stdio};

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_unexpand_basic() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["unexpand"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            // 8 spaces should become 1 tab
            stdin.write_all(b"        x\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout, "\tx\n");
    }

    #[test]
    fn test_unexpand_partial_spaces() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["unexpand"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            // 5 spaces should stay as 5 spaces
            stdin.write_all(b"     x\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout, "     x\n");
    }

    #[test]
    fn test_unexpand_multiple_tabs() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["unexpand"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            // 16 spaces should become 2 tabs
            stdin.write_all(b"                x\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout, "\t\tx\n");
    }
}
