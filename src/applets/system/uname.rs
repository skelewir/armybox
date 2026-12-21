//! uname - print system information
//!
//! POSIX.1-2017 compliant implementation.
//! Reference: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/uname.html

use crate::applets::{get_arg, has_opt};
use crate::io;

/// uname - print system information
///
/// # Synopsis
/// ```text
/// uname [-amnrsv]
/// ```
///
/// # Description
/// Print system information.
///
/// # Options
/// - `-a`: Print all information
/// - `-m`: Print machine hardware name
/// - `-n`: Print network node hostname
/// - `-r`: Print operating system release
/// - `-s`: Print operating system name (default)
/// - `-v`: Print operating system version
///
/// # Exit Status
/// - 0: Success
/// - &gt;0: An error occurred
pub fn uname(argc: i32, argv: *const *const u8) -> i32 {
    // Fields in POSIX output order: s n r v m.
    let letters = *b"snrvm";
    let mut show = [false; 5];
    for i in 1..argc {
        if let Some(arg) = unsafe { get_arg(argv, i) } {
            for (k, &c) in letters.iter().enumerate() {
                show[k] |= has_opt(arg, c) || has_opt(arg, b'a');
            }
        }
    }
    if !show.contains(&true) {
        show[0] = true;
    }

    let mut uts: libc::utsname = unsafe { core::mem::zeroed() };
    if io::uname(&mut uts) != 0 {
        return 1;
    }

    let fields = [
        uts.sysname.as_ptr(),
        uts.nodename.as_ptr(),
        uts.release.as_ptr(),
        uts.version.as_ptr(),
        uts.machine.as_ptr(),
    ];
    let mut sep = false;
    for (k, f) in fields.iter().enumerate() {
        if show[k] {
            if sep {
                io::write_str(1, b" ");
            }
            io::write_all(1, unsafe { io::cstr_to_slice(*f as *const u8) });
            sep = true;
        }
    }
    io::write_str(1, b"\n");
    0
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::process::Command;

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_uname_default() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox).args(["uname"]).output().unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains(if cfg!(windows) { "Windows_NT" } else { "Linux" }));
    }

    #[test]
    fn test_uname_all() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["uname", "-a"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        // Should contain kernel name, hostname, release, machine
        assert!(stdout.contains(if cfg!(windows) { "Windows_NT" } else { "Linux" }));
    }

    #[test]
    fn test_uname_machine() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox)
            .args(["uname", "-m"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        // Should contain architecture like x86_64 or aarch64
        assert!(!stdout.trim().is_empty());
    }
}
