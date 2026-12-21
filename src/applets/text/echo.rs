//! echo - display a line of text
//!
//! POSIX.1-2017 compliant implementation.
//! Reference: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/echo.html

use crate::applets::get_arg;
use crate::io;
use alloc::vec::Vec;

/// echo - display a line of text
///
/// # Synopsis
/// ```text
/// echo [-neE] [string...]
/// ```
///
/// # Description
/// Write arguments to standard output, separated by spaces, followed by a newline.
///
/// # Options
/// - `-n`: Do not output the trailing newline
/// - `-e`: Interpret backslash escapes (`\\c` stops all output)
/// - `-E`: Do not interpret backslash escapes (default)
///
/// # Exit Status
/// - 0: Success (always)
pub fn echo(argc: i32, argv: *const *const u8) -> i32 {
    let mut newline = true;
    let mut escapes = false;
    let mut start = 1;

    // Like BusyBox and GNU: leading words made only of n, e and E letters.
    while start < argc {
        match unsafe { get_arg(argv, start) } {
            Some(arg)
                if arg.len() > 1
                    && arg[0] == b'-'
                    && arg[1..].iter().all(|c| b"neE".contains(c)) =>
            {
                for &c in &arg[1..] {
                    match c {
                        b'n' => newline = false,
                        b'e' => escapes = true,
                        _ => escapes = false,
                    }
                }
            }
            _ => break,
        }
        start += 1;
    }

    let mut out = Vec::new();
    for i in start..argc {
        if i > start {
            out.push(b' ');
        }
        if let Some(arg) = unsafe { get_arg(argv, i) } {
            if escapes {
                if super::printf::unescape_all(arg, &mut out) {
                    io::write_all(1, &out);
                    return 0;
                }
            } else {
                out.extend_from_slice(arg);
            }
        }
    }

    if newline {
        out.push(b'\n');
    }
    io::write_all(1, &out);
    0
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::process::Command;

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_echo_basic() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["echo", "hello", "world"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "hello world\n"
        );
    }

    #[test]
    fn test_echo_no_newline() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["echo", "-n", "hello"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            std::string::String::from_utf8_lossy(&output.stdout),
            "hello"
        );
    }

    #[test]
    fn test_echo_empty() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox).args(["echo"]).output().unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert_eq!(std::string::String::from_utf8_lossy(&output.stdout), "\n");
    }

    #[test]
    fn test_echo_special_chars() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["echo", "hello\tworld"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        assert!(output.stdout.len() > 0);
    }
}
