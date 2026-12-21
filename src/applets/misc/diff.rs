//! diff - compare files line by line
//!
//! This utility compares two files line by line using the LCS (Longest Common
//! Subsequence) algorithm. Output is in normal diff format with lines starting
//! with `<` for deletions, `>` for additions, and `---` as separator between
//! deletion and addition blocks.
//!
//! # Exit Status
//! - 0: Files are identical
//! - 1: Files differ
//! - 2: Error (missing arguments, file not found, etc.)

#[cfg(feature = "alloc")]
use alloc::vec::Vec;

use super::get_arg;
use crate::io;
use crate::sys;

/// Compare two files line by line using LCS algorithm
///
/// `diff [-u | -U N] FILE1 FILE2`: normal format by default (POSIX), unified
/// with N lines of context (3 for `-u`). Unified headers are `--- FILE` and
/// `+++ FILE` without dates, as BusyBox prints them.
///
/// # Returns
/// - `0` if files are identical
/// - `1` if files differ
/// - `2` on error
#[cfg(feature = "alloc")]
pub fn diff(argc: i32, argv: *const *const u8) -> i32 {
    let mut ctx: Option<usize> = None;
    let mut paths: Vec<&[u8]> = Vec::new();
    let mut i = 1;
    let mut opts = true;
    while i < argc {
        let a = unsafe { get_arg(argv, i) }.unwrap_or(b"");
        i += 1;
        if !opts || a.len() < 2 || a[0] != b'-' {
            paths.push(a);
        } else if a == b"--" {
            opts = false;
        } else if a == b"-u" {
            ctx = Some(3);
        } else if a.starts_with(b"-U") {
            let n = if a.len() > 2 {
                &a[2..]
            } else {
                i += 1;
                unsafe { get_arg(argv, i - 1) }.unwrap_or(b"")
            };
            match sys::parse_u64(n) {
                Some(n) => ctx = Some(n as usize),
                None => {
                    io::write_str(2, b"diff: invalid context length\n");
                    return 2;
                }
            }
        } else {
            io::write_str(2, b"diff: unrecognized option: ");
            io::write_all(2, a);
            io::write_str(2, b"\n");
            return 2;
        }
    }
    if paths.len() != 2 {
        io::write_str(2, b"Usage: diff [-u | -U N] FILE1 FILE2\n");
        return 2;
    }
    let (path1, path2) = (paths[0], paths[1]);

    // Read first file
    let fd1 = io::open(path1, libc::O_RDONLY, 0);
    if fd1 < 0 {
        io::write_str(2, b"diff: ");
        io::write_all(2, path1);
        io::write_str(2, b": No such file or directory\n");
        return 2;
    }
    let content1 = io::read_all(fd1);
    io::close(fd1);

    // Read second file
    let fd2 = io::open(path2, libc::O_RDONLY, 0);
    if fd2 < 0 {
        io::write_str(2, b"diff: ");
        io::write_all(2, path2);
        io::write_str(2, b": No such file or directory\n");
        return 2;
    }
    let content2 = io::read_all(fd2);
    io::close(fd2);

    // Split into lines; each keeps its '\n', so a last line without one
    // differs from the same line with one.
    let lines1: Vec<&[u8]> = content1.split_inclusive(|&c| c == b'\n').collect();
    let lines2: Vec<&[u8]> = content2.split_inclusive(|&c| c == b'\n').collect();

    // Simple LCS-based diff using dynamic programming
    let m = lines1.len();
    let n = lines2.len();

    // Build LCS table
    let mut lcs = Vec::new();
    lcs.resize((m + 1) * (n + 1), 0usize);

    for i in 1..=m {
        for j in 1..=n {
            if lines1[i - 1] == lines2[j - 1] {
                lcs[i * (n + 1) + j] = lcs[(i - 1) * (n + 1) + (j - 1)] + 1;
            } else {
                lcs[i * (n + 1) + j] =
                    core::cmp::max(lcs[(i - 1) * (n + 1) + j], lcs[i * (n + 1) + (j - 1)]);
            }
        }
    }

    // Trace back to find differences
    // type: -1=del, +1=add, 0=same, line1_idx, line2_idx
    let mut changes: Vec<(i32, usize, usize)> = Vec::new();
    let mut i = m;
    let mut j = n;

    while i > 0 || j > 0 {
        if i > 0 && j > 0 && lines1[i - 1] == lines2[j - 1] {
            changes.push((0, i - 1, j - 1));
            i -= 1;
            j -= 1;
        } else if j > 0 && (i == 0 || lcs[i * (n + 1) + (j - 1)] >= lcs[(i - 1) * (n + 1) + j]) {
            changes.push((1, 0, j - 1)); // addition
            j -= 1;
        } else if i > 0 {
            changes.push((-1, i - 1, 0)); // deletion
            i -= 1;
        }
    }

    changes.reverse();

    let len = changes.len();
    // End of the run of changes (or of equal lines) that starts at `k`.
    let run_end = |mut k: usize, same: bool| {
        while k < len && (changes[k].0 == 0) == same {
            k += 1;
        }
        k
    };
    // Lines of file1 and file2 in changes[from..to].
    let count = |from: usize, to: usize| {
        let d = changes[from..to].iter().filter(|c| c.0 == -1).count();
        let a = changes[from..to].iter().filter(|c| c.0 == 1).count();
        let s = to - from - d - a;
        (s + d, s + a)
    };

    let mut has_diff = false;
    let (mut k, mut l1, mut l2) = (0, 0, 0); // position, file1/file2 lines before it
    loop {
        let s = run_end(k, true);
        if s == len {
            break;
        }
        if !has_diff && ctx.is_some() {
            for (sign, path) in [(b"--- ", path1), (b"+++ ", path2)] {
                io::write_str(1, sign);
                io::write_all(1, path);
                io::write_str(1, b"\n");
            }
        }
        has_diff = true;
        let (c1, c2) = count(k, s);
        let (b1, b2) = (l1 + c1, l2 + c2); // lines before the change block
        let Some(ctx) = ctx else {
            // Normal format: one block per change run.
            let e = run_end(s, false);
            let (d, a) = count(s, e);
            range(b1, d);
            io::write_str(
                1,
                if a == 0 {
                    b"d"
                } else if d == 0 {
                    b"a"
                } else {
                    b"c"
                },
            );
            range(b2, a);
            io::write_str(1, b"\n");
            print_lines(&changes[s..e], &lines1, &lines2, -1, b"< ");
            if d > 0 && a > 0 {
                io::write_str(1, b"---\n");
            }
            print_lines(&changes[s..e], &lines1, &lines2, 1, b"> ");
            (k, l1, l2) = (e, b1 + d, b2 + a);
            continue;
        };
        // Unified format: change runs closer than 2*ctx lines share a hunk.
        let h = s - ctx.min(s - k);
        let mut e = s;
        loop {
            e = run_end(e, false);
            let r = run_end(e, true);
            if r == len || r - e > 2 * ctx {
                e += ctx.min(r - e);
                break;
            }
            e = r;
        }
        let (h1, h2) = (l1 + count(k, h).0, l2 + count(k, h).1);
        let (n1, n2) = count(h, e);
        io::write_str(1, b"@@ -");
        hunk_range(h1, n1);
        io::write_str(1, b" +");
        hunk_range(h2, n2);
        io::write_str(1, b" @@\n");
        let mut p = h;
        while p < e {
            let q = run_end(p, true).min(e);
            print_lines(&changes[p..q], &lines1, &lines2, 0, b" ");
            let r = run_end(q, false).min(e);
            print_lines(&changes[q..r], &lines1, &lines2, -1, b"-");
            print_lines(&changes[q..r], &lines1, &lines2, 1, b"+");
            p = r;
        }
        (k, l1, l2) = (e, h1 + n1, h2 + n2);
    }

    if has_diff { 1 } else { 0 }
}

/// Write a number to stdout.
#[cfg(feature = "alloc")]
fn num(n: usize) {
    let mut buf = [0u8; 20];
    io::write_all(1, sys::format_u64(n as u64, &mut buf));
}

/// Normal-format range of `count` lines after line `before`: "N", "N,M", or
/// `before` itself when empty.
#[cfg(feature = "alloc")]
fn range(before: usize, count: usize) {
    if count == 0 {
        num(before);
        return;
    }
    num(before + 1);
    if count > 1 {
        io::write_str(1, b",");
        num(before + count);
    }
}

/// Unified-format range: "N" for one line, else "N,COUNT" (N = `before` when empty).
#[cfg(feature = "alloc")]
fn hunk_range(before: usize, count: usize) {
    num(if count == 0 { before } else { before + 1 });
    if count != 1 {
        io::write_str(1, b",");
        num(count);
    }
}

/// Print the lines of the changes of type `kind`, each after `prefix`.
#[cfg(feature = "alloc")]
fn print_lines(ops: &[(i32, usize, usize)], l1: &[&[u8]], l2: &[&[u8]], kind: i32, prefix: &[u8]) {
    for &(ct, i1, i2) in ops {
        if ct != kind {
            continue;
        }
        let line = if ct == 1 { l2[i2] } else { l1[i1] };
        io::write_str(1, prefix);
        io::write_all(1, line);
        if line.last() != Some(&b'\n') {
            io::write_str(1, b"\n\\ No newline at end of file\n");
        }
    }
}

/// Stub implementation for non-alloc builds
#[cfg(not(feature = "alloc"))]
pub fn diff(_argc: i32, _argv: *const *const u8) -> i32 {
    2
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper to create argv-style arguments for testing
    #[cfg(feature = "alloc")]
    fn make_argv(args: &[&[u8]]) -> (Vec<*const u8>, i32) {
        let ptrs: Vec<*const u8> = args.iter().map(|s| s.as_ptr()).collect();
        let argc = args.len() as i32;
        (ptrs, argc)
    }

    #[test]
    #[cfg(feature = "alloc")]
    fn test_diff_identical_files() {
        // Create two identical temporary files
        let dir = std::env::temp_dir();
        let path1 = dir.join("diff_test_identical1.txt");
        let path2 = dir.join("diff_test_identical2.txt");

        let content = b"line 1\nline 2\nline 3\n";
        std::fs::write(&path1, content).unwrap();
        std::fs::write(&path2, content).unwrap();

        // Convert paths to null-terminated byte strings
        let path1_bytes: Vec<u8> = path1
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(core::iter::once(0))
            .collect();
        let path2_bytes: Vec<u8> = path2
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(core::iter::once(0))
            .collect();

        let args: [&[u8]; 3] = [b"diff\0", &path1_bytes, &path2_bytes];
        let (argv, argc) = make_argv(&args);

        let result = diff(argc, argv.as_ptr());

        // Clean up
        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);

        assert_eq!(result, 0, "Identical files should return 0");
    }

    #[test]
    #[cfg(feature = "alloc")]
    fn test_diff_different_files() {
        // Create two different temporary files
        let dir = std::env::temp_dir();
        let path1 = dir.join("diff_test_different1.txt");
        let path2 = dir.join("diff_test_different2.txt");

        let content1 = b"line 1\nline 2\nline 3\n";
        let content2 = b"line 1\nmodified line\nline 3\n";
        std::fs::write(&path1, content1).unwrap();
        std::fs::write(&path2, content2).unwrap();

        // Convert paths to null-terminated byte strings
        let path1_bytes: Vec<u8> = path1
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(core::iter::once(0))
            .collect();
        let path2_bytes: Vec<u8> = path2
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(core::iter::once(0))
            .collect();

        let args: [&[u8]; 3] = [b"diff\0", &path1_bytes, &path2_bytes];
        let (argv, argc) = make_argv(&args);

        let result = diff(argc, argv.as_ptr());

        // Clean up
        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);

        assert_eq!(result, 1, "Different files should return 1");
    }

    #[test]
    #[cfg(feature = "alloc")]
    fn test_diff_nonexistent_file() {
        let dir = std::env::temp_dir();
        let path1 = dir.join("diff_test_nonexistent_abc123xyz.txt");
        let path2 = dir.join("diff_test_existing.txt");

        // Only create the second file
        std::fs::write(&path2, b"test content\n").unwrap();

        // Convert paths to null-terminated byte strings
        let path1_bytes: Vec<u8> = path1
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(core::iter::once(0))
            .collect();
        let path2_bytes: Vec<u8> = path2
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(core::iter::once(0))
            .collect();

        let args: [&[u8]; 3] = [b"diff\0", &path1_bytes, &path2_bytes];
        let (argv, argc) = make_argv(&args);

        let result = diff(argc, argv.as_ptr());

        // Clean up
        let _ = std::fs::remove_file(&path2);

        assert_eq!(result, 2, "Nonexistent file should return 2");
    }

    #[test]
    #[cfg(feature = "alloc")]
    fn test_diff_insufficient_args() {
        let args: [&[u8]; 2] = [b"diff\0", b"onlyonefile\0"];
        let (argv, argc) = make_argv(&args);

        let result = diff(argc, argv.as_ptr());

        assert_eq!(result, 2, "Insufficient arguments should return 2");
    }

    #[test]
    #[cfg(not(feature = "alloc"))]
    fn test_diff_no_alloc() {
        let result = diff(3, core::ptr::null());
        assert_eq!(result, 2, "Non-alloc build should return 2");
    }
}
