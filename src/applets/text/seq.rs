//! seq - print sequence of numbers
//!
//! Non-POSIX utility (GNU coreutils).
//! Prints a sequence of numbers.

use crate::applets::get_arg;
use crate::io;
use crate::sys;

/// seq - print a sequence of numbers
///
/// # Synopsis
/// ```text
/// seq [-w] [-s SEP] [first [increment]] last
/// ```
///
/// # Description
/// Print numbers from FIRST to LAST, in steps of INCREMENT.
/// If FIRST or INCREMENT is omitted, it defaults to 1.
///
/// # Options
/// - `-s SEP`: Separate the numbers with SEP (default newline)
/// - `-w`: Pad the numbers with leading zeros to equal width
///
/// # Exit Status
/// - 0: Success
/// - &gt;0: An error occurred
pub fn seq(argc: i32, argv: *const *const u8) -> i32 {
    let (mut sep, mut equal) = (b"\n" as &[u8], false);
    let mut nums = [0i64; 3];
    let mut n_nums = 0;
    let mut i = 1;
    while i < argc {
        let arg = unsafe { get_arg(argv, i) }.unwrap_or(b"");
        i += 1;
        // An option starts with '-' and a letter; "-5" is a number.
        if arg.len() > 1 && arg[0] == b'-' && arg[1].is_ascii_alphabetic() {
            for (k, &c) in arg.iter().enumerate().skip(1) {
                match c {
                    b'w' => equal = true,
                    b's' => {
                        sep = if k + 1 < arg.len() {
                            &arg[k + 1..]
                        } else {
                            i += 1;
                            unsafe { get_arg(argv, i - 1) }.unwrap_or(b"")
                        };
                        break;
                    }
                    _ => {
                        io::write_str(2, b"usage: seq [-w] [-s SEP] [first [increment]] last\n");
                        return 2;
                    }
                }
            }
        } else if n_nums < 3 {
            nums[n_nums] = sys::parse_i64(arg).unwrap_or(1);
            n_nums += 1;
        }
    }
    let (first, last, incr) = match n_nums {
        1 => (1i64, nums[0], 1i64),
        2 => (nums[0], nums[1], 1),
        3 => (nums[0], nums[2], nums[1]),
        _ => (1, 10, 1),
    };

    // -w: the width of the wider of FIRST and LAST, sign included.
    let width = if equal {
        fmt(first, 0, &mut [0; 24])
            .len()
            .max(fmt(last, 0, &mut [0; 24]).len())
    } else {
        0
    };
    let mut buf = [0u8; 24];
    let mut n = first;
    let mut any = false;
    while (incr > 0 && n <= last) || (incr < 0 && n >= last) {
        if any {
            io::write_all(1, sep);
        }
        io::write_all(1, fmt(n, width, &mut buf));
        any = true;
        match n.checked_add(incr) {
            Some(v) => n = v,
            None => break,
        }
    }
    if any {
        io::write_str(1, b"\n");
    }
    0
}

/// Format `n` in `buf`, zero-padded after the sign to `width` bytes.
fn fmt(n: i64, width: usize, buf: &mut [u8; 24]) -> &[u8] {
    let mut k = buf.len();
    let mut m = n.unsigned_abs();
    loop {
        k -= 1;
        buf[k] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    let sign = (n < 0) as usize;
    while buf.len() - k + sign < width {
        k -= 1;
        buf[k] = b'0';
    }
    if n < 0 {
        k -= 1;
        buf[k] = b'-';
    }
    &buf[k..]
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::process::Command;

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_seq_single_arg() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox).args(["seq", "5"]).output().unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["1", "2", "3", "4", "5"]);
    }

    #[test]
    fn test_seq_two_args() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["seq", "3", "7"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["3", "4", "5", "6", "7"]);
    }

    #[test]
    fn test_seq_three_args() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["seq", "1", "2", "9"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["1", "3", "5", "7", "9"]);
    }

    #[test]
    fn test_seq_decreasing() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["seq", "5", "-1", "1"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["5", "4", "3", "2", "1"]);
    }

    #[test]
    fn test_seq_single_number() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox).args(["seq", "1"]).output().unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout.trim(), "1");
    }
}
