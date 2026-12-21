//! tac - concatenate and print files in reverse
//!
//! Non-POSIX utility (GNU coreutils).
//! Prints files with lines in reverse order.

use crate::applets::get_arg;
use crate::io;
use crate::sys;

/// tac - concatenate and print files in reverse
///
/// # Synopsis
/// ```text
/// tac [file...]
/// ```
///
/// # Description
/// Write each FILE to standard output, last line first.
/// With no FILE, or when FILE is -, read standard input.
///
/// # Exit Status
/// - 0: Success
/// - &gt;0: An error occurred
pub fn tac(argc: i32, argv: *const *const u8) -> i32 {
    #[cfg(feature = "alloc")]
    {
        use alloc::vec::Vec;

        let mut exit_code = 0;
        for i in 1..argc.max(2) {
            let path = if argc < 2 {
                b"-" as &[u8]
            } else {
                unsafe { get_arg(argv, i) }.unwrap_or(b"")
            };
            let fd = if path == b"-" {
                0
            } else {
                io::open(path, libc::O_RDONLY, 0)
            };
            if fd < 0 {
                io::write_str(2, b"tac: ");
                sys::perror(path);
                exit_code = 1;
                continue;
            }
            let data = io::read_all(fd);
            if fd != 0 {
                io::close(fd);
            }

            // A line ends after its newline; the last one may have none.
            let mut out = Vec::with_capacity(data.len());
            let mut end = data.len();
            while end > 0 {
                let start = data[..end - 1]
                    .iter()
                    .rposition(|&c| c == b'\n')
                    .map_or(0, |p| p + 1);
                out.extend_from_slice(&data[start..end]);
                end = start;
            }
            io::write_all(1, &out);
        }
        exit_code
    }

    #[cfg(not(feature = "alloc"))]
    {
        io::write_str(2, b"tac: requires alloc feature\n");
        return 1;
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;

    use crate::test_utils::test_helpers::get_armybox_path;

    fn setup() -> PathBuf {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "armybox_tac_test_{}_{}",
            std::process::id(),
            counter
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &std::path::Path) {
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_tac_basic() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let dir = setup();
        let file = dir.join("test.txt");
        fs::write(&file, "line 1\nline 2\nline 3\n").unwrap();

        let output = Command::new(&armybox)
            .args(["tac", file.to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "line 3");
        assert_eq!(lines[1], "line 2");
        assert_eq!(lines[2], "line 1");
        cleanup(&dir);
    }

    #[test]
    fn test_tac_single_line() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let dir = setup();
        let file = dir.join("test.txt");
        fs::write(&file, "only one line\n").unwrap();

        let output = Command::new(&armybox)
            .args(["tac", file.to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("only one line"));
        cleanup(&dir);
    }

    #[test]
    fn test_tac_numbers() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let dir = setup();
        let file = dir.join("test.txt");
        fs::write(&file, "1\n2\n3\n4\n5\n").unwrap();

        let output = Command::new(&armybox)
            .args(["tac", file.to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["5", "4", "3", "2", "1"]);
        cleanup(&dir);
    }
}
