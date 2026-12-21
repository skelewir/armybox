//! cat - concatenate and print files
//!
//! POSIX.1-2017 compliant implementation.
//! Reference: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/cat.html

use crate::applets::get_arg;
use crate::io;
use crate::sys;

/// cat - concatenate and print files
///
/// # Synopsis
/// ```text
/// cat [-unbsvteAET] [file...]
/// ```
///
/// # Description
/// Reads files sequentially, writing them to standard output.
/// If no file is specified, or if file is `-`, reads standard input.
///
/// # Options
/// - `-u`: Write bytes unbuffered (no-op, always unbuffered in this implementation)
/// - `-n`: Number all output lines
/// - `-b`: Number non-empty output lines (overrides `-n`)
/// - `-s`: Squeeze repeated empty lines into one
/// - `-v`: Show non-printing characters as `^X` and `M-X`
/// - `-E`: Show `$` at the end of each line
/// - `-T`: Show tabs as `^I`
/// - `-e`: Same as `-vE`; `-t`: same as `-vT`; `-A`: same as `-vET`
///
/// # Exit Status
/// - 0: All files read successfully
/// - 1: A file could not be read
/// - 2: Invalid option
pub fn cat(argc: i32, argv: *const *const u8) -> i32 {
    let mut f = Flags::default();
    let mut opts_done = false;
    let mut nfiles = 0;
    for i in 1..argc {
        let arg = unsafe { get_arg(argv, i) }.unwrap_or(b"");
        if opts_done || arg.len() < 2 || arg[0] != b'-' {
            nfiles += 1;
            continue;
        }
        if arg == b"--" {
            opts_done = true;
            continue;
        }
        for &c in &arg[1..] {
            match c {
                b'u' => {}
                b'n' => f.number = true,
                b'b' => f.nonblank = true,
                b's' => f.squeeze = true,
                b'v' => f.nonprint = true,
                b'E' => f.ends = true,
                b'T' => f.tabs = true,
                b'e' => (f.nonprint, f.ends) = (true, true),
                b't' => (f.nonprint, f.tabs) = (true, true),
                b'A' => (f.nonprint, f.ends, f.tabs) = (true, true, true),
                _ => {
                    io::write_str(2, b"cat: invalid option -- '");
                    io::write_all(2, &[c]);
                    io::write_str(2, b"'\n");
                    return 2;
                }
            }
        }
    }
    let plain = !(f.number || f.nonblank || f.squeeze || f.nonprint || f.ends || f.tabs);

    let mut st = State {
        line: 0,
        bol: true,
        blank: false,
    };
    let mut exit_code = 0;
    let mut opts_done = false;
    for i in 1..argc.max(2) {
        let path = if nfiles == 0 {
            b"-" as &[u8]
        } else {
            let arg = unsafe { get_arg(argv, i) }.unwrap_or(b"");
            if !opts_done && arg.len() > 1 && arg[0] == b'-' {
                opts_done = arg == b"--";
                continue;
            }
            arg
        };

        let fd = if path == b"-" {
            0
        } else {
            io::open(path, libc::O_RDONLY, 0)
        };
        if fd < 0 {
            sys::perror(path);
            exit_code = 1;
            continue;
        }

        let mut buf = [0u8; 4096];
        loop {
            let n = io::read(fd, &mut buf);
            if n <= 0 {
                break;
            }
            if plain {
                io::write_all(1, &buf[..n as usize]);
            } else {
                format(&buf[..n as usize], &f, &mut st);
            }
        }
        if fd != 0 {
            io::close(fd);
        }
        if nfiles == 0 {
            break;
        }
    }
    exit_code
}

#[derive(Default)]
struct Flags {
    number: bool,
    nonblank: bool,
    squeeze: bool,
    nonprint: bool,
    ends: bool,
    tabs: bool,
}

/// Line state, kept across files like GNU and BusyBox cat.
struct State {
    line: u64,
    bol: bool,
    blank: bool,
}

/// Write `data` with the -n/-b/-s/-v/-E/-T transformations.
fn format(data: &[u8], f: &Flags, st: &mut State) {
    let mut out = [0u8; 4096];
    let mut o = 0;
    for &c in data {
        // Worst case per byte: a line number (20 digits + tab) and "M-^?".
        if o + 32 > out.len() {
            io::write_all(1, &out[..o]);
            o = 0;
        }
        if st.bol {
            let empty = c == b'\n';
            if empty && f.squeeze && st.blank {
                continue;
            }
            st.blank = empty;
            if (f.nonblank && !empty) || (f.number && !f.nonblank) {
                st.line += 1;
                let mut d = [b' '; 20];
                let mut k = d.len();
                let mut n = st.line;
                loop {
                    k -= 1;
                    d[k] = b'0' + (n % 10) as u8;
                    n /= 10;
                    if n == 0 {
                        break;
                    }
                }
                let s = &d[k.min(d.len() - 6)..];
                out[o..o + s.len()].copy_from_slice(s);
                o += s.len();
                out[o] = b'\t';
                o += 1;
            }
        }
        st.bol = c == b'\n';
        let mut c = c;
        if c == b'\n' {
            if f.ends {
                out[o] = b'$';
                o += 1;
            }
        } else if c == b'\t' {
            if f.tabs {
                out[o] = b'^';
                o += 1;
                c = b'I';
            }
        } else if f.nonprint {
            if c >= 0x80 {
                out[o..o + 2].copy_from_slice(b"M-");
                o += 2;
                c -= 0x80;
            }
            if c < 0x20 || c == 0x7f {
                out[o] = b'^';
                o += 1;
                c ^= 0x40;
            }
        }
        out[o] = c;
        o += 1;
    }
    io::write_all(1, &out[..o]);
}

#[cfg(test)]
mod tests {
    //! Unit tests for cat utility
    //!
    //! These tests run the armybox binary as a subprocess.
    //! The binary must be built before running tests:
    //! `RUSTFLAGS="-C linker=gcc -C link-arg=-lc" cargo build --release`

    extern crate std;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use crate::test_utils::test_helpers::get_armybox_path;

    fn setup() -> PathBuf {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "armybox_cat_test_{}_{}",
            std::process::id(),
            counter
        ));
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("file1.txt"), "hello\n").unwrap();
        fs::write(dir.join("file2.txt"), "world\n").unwrap();
        dir
    }

    fn cleanup(dir: &std::path::Path) {
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_cat_single_file() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        let dir = setup();
        let output = Command::new(&armybox)
            .args(["cat", dir.join("file1.txt").to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "hello\n"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_cat_multiple_files() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        let dir = setup();
        let output = Command::new(&armybox)
            .args([
                "cat",
                dir.join("file1.txt").to_str().unwrap(),
                dir.join("file2.txt").to_str().unwrap(),
            ])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "hello\nworld\n"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_cat_nonexistent_file() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        let output = Command::new(&armybox)
            .args(["cat", "/nonexistent/file"])
            .output()
            .unwrap();

        assert_ne!(output.status.code(), Some(0));
        assert!(std::string::String::from_utf8_lossy(&output.stderr).contains("No such file"));
    }

    #[test]
    fn test_cat_unbuffered_option() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        let dir = setup();
        let output = Command::new(&armybox)
            .args(["cat", "-u", dir.join("file1.txt").to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "hello\n"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_cat_stdin_dash() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        // Test that "-" reads from stdin
        let mut child = Command::new(&armybox)
            .args(["cat", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"stdin test").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "stdin test"
        );
    }

    #[test]
    fn test_cat_empty_file() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        let dir = setup();
        fs::write(dir.join("empty.txt"), "").unwrap();

        let output = Command::new(&armybox)
            .args(["cat", dir.join("empty.txt").to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(output.stdout.len(), 0);
        cleanup(&dir);
    }

    #[test]
    fn test_cat_binary_data() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        let dir = setup();
        fs::write(dir.join("binary.bin"), [0u8, 1, 2, 255, 254, 253]).unwrap();

        let output = Command::new(&armybox)
            .args(["cat", dir.join("binary.bin").to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(output.stdout, vec![0u8, 1, 2, 255, 254, 253]);
        cleanup(&dir);
    }

    #[test]
    fn test_cat_mixed_stdin_and_file() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        let dir = setup();

        let mut child = Command::new(&armybox)
            .args(["cat", dir.join("file1.txt").to_str().unwrap(), "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"STDIN").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "hello\nSTDIN"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_cat_no_args_stdin() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            eprintln!("Skipping test: armybox binary not found at {:?}", armybox);
            return;
        }

        // Test that cat with no args reads from stdin
        let mut child = Command::new(&armybox)
            .args(["cat"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"from stdin").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "from stdin"
        );
    }
}
