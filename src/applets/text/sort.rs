//! sort - sort lines of text files
//!
//! POSIX.1-2017 compliant implementation.
//! Reference: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/sort.html

use crate::applets::get_arg;
use crate::io;
use crate::sys;
use core::cmp::Ordering;

#[inline]
fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

#[inline]
fn imin(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

// Ordering flags of a key (or global options).
const NUM: u8 = 1; // -n
const GEN: u8 = 2; // -g
const REV: u8 = 4; // -r
const FOLD: u8 = 8; // -f
const DICT: u8 = 16; // -d
const PRINT: u8 = 32; // -i
const BLANK_START: u8 = 64; // -b at the key start
const BLANK_END: u8 = 128; // -b at the key end

/// A `-k` key definition: start/end fields (1-based), optional character
/// offsets within those fields (1-based; 0 means unspecified) and modifiers.
struct KeyDef {
    start_field: usize,
    start_char: usize,
    end_field: usize,
    end_char: usize,
    flags: u8,
}

/// Flag bits of the option or modifier letter `c` (`b` as `blank`), 0 if unknown.
fn flag(c: u8, blank: u8) -> u8 {
    match c {
        b'n' => NUM,
        b'g' => GEN,
        b'r' => REV,
        b'f' => FOLD,
        b'd' => DICT,
        b'i' => PRINT,
        b'b' => blank,
        _ => 0,
    }
}

/// Parse `field[.char][modifiers]`; returns field, char and modifier flags.
fn parse_pos(s: &[u8], blank: u8) -> (usize, usize, u8) {
    let mut i = 0;
    let mut f: usize = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        f = f.saturating_mul(10).saturating_add((s[i] - b'0') as usize);
        i += 1;
    }
    let mut c: usize = 0;
    if i < s.len() && s[i] == b'.' {
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() {
            c = c.saturating_mul(10).saturating_add((s[i] - b'0') as usize);
            i += 1;
        }
    }
    let mut flags = 0;
    while i < s.len() {
        flags |= flag(s[i], blank);
        i += 1;
    }
    (f, c, flags)
}

fn parse_keydef(s: &[u8]) -> KeyDef {
    let mut comma = s.len();
    for (idx, &c) in s.iter().enumerate() {
        if c == b',' {
            comma = idx;
            break;
        }
    }
    let (sf, sc, sflags) = parse_pos(&s[..comma], BLANK_START);
    let (ef, ec, eflags) = if comma < s.len() {
        parse_pos(&s[comma + 1..], BLANK_END)
    } else {
        (0, 0, 0)
    };
    KeyDef {
        start_field: if sf == 0 { 1 } else { sf },
        start_char: sc,
        end_field: ef,
        end_char: ec,
        flags: sflags | eflags,
    }
}

/// Byte index of the start of the field reached after skipping `skip` fields.
fn field_start(line: &[u8], skip: usize, sep: Option<u8>) -> usize {
    let mut pos = 0;
    match sep {
        Some(s) => {
            let mut k = 0;
            while k < skip && pos < line.len() {
                while pos < line.len() && line[pos] != s {
                    pos += 1;
                }
                if pos < line.len() {
                    pos += 1;
                } // consume separator
                k += 1;
            }
        }
        None => {
            for _ in 0..skip {
                while pos < line.len() && is_blank(line[pos]) {
                    pos += 1;
                }
                while pos < line.len() && !is_blank(line[pos]) {
                    pos += 1;
                }
            }
        }
    }
    pos
}

/// Byte index (exclusive) of the end of field number `field` (1-based).
fn field_end(line: &[u8], field: usize, sep: Option<u8>) -> usize {
    match sep {
        Some(s) => {
            let start = field_start(line, field - 1, Some(s));
            let mut pos = start;
            while pos < line.len() && line[pos] != s {
                pos += 1;
            }
            pos
        }
        None => field_start(line, field, None),
    }
}

/// Parse a numeric prefix: leading blanks, optional sign, digits, an optional
/// decimal fraction and (with `exp`, for -g) an exponent. None if no digits.
fn parse_num(s: &[u8], exp: bool) -> Option<f64> {
    let mut i = 0;
    while i < s.len() && is_blank(s[i]) {
        i += 1;
    }
    let mut sign = 1.0f64;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        if s[i] == b'-' {
            sign = -1.0;
        }
        i += 1;
    }
    let mut val = 0.0f64;
    let mut any = false;
    while i < s.len() && s[i].is_ascii_digit() {
        val = val * 10.0 + (s[i] - b'0') as f64;
        i += 1;
        any = true;
    }
    if i < s.len() && s[i] == b'.' {
        i += 1;
        let mut frac = 0.1f64;
        while i < s.len() && s[i].is_ascii_digit() {
            val += (s[i] - b'0') as f64 * frac;
            frac *= 0.1;
            i += 1;
            any = true;
        }
    }
    if !any {
        return None;
    }
    if exp && i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        i += 1;
        let neg = i < s.len() && s[i] == b'-';
        if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
            i += 1;
        }
        let mut e = 0;
        while i < s.len() && s[i].is_ascii_digit() && e < 400 {
            e = e * 10 + (s[i] - b'0') as i32;
            i += 1;
        }
        for _ in 0..e {
            if neg { val /= 10.0 } else { val *= 10.0 }
        }
    }
    Some(sign * val)
}

/// -n: non-numbers are 0; -g: non-numbers sort before numbers.
fn num_cmp(a: &[u8], b: &[u8], general: bool) -> Ordering {
    match (parse_num(a, general), parse_num(b, general)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (x, y) if general => x.is_some().cmp(&y.is_some()),
        (x, y) => {
            let (x, y) = (x.unwrap_or(0.0), y.unwrap_or(0.0));
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
    }
}

/// Text comparison with the -d, -i and -f flags.
fn text_cmp(a: &[u8], b: &[u8], flags: u8) -> Ordering {
    if flags & (DICT | PRINT | FOLD) == 0 {
        return a.cmp(b);
    }
    let keep = |c: &u8| {
        (flags & DICT == 0 || c.is_ascii_alphanumeric() || is_blank(*c))
            && (flags & PRINT == 0 || (0x20..0x7f).contains(c))
    };
    let fold = |c: u8| {
        if flags & FOLD != 0 {
            c.to_ascii_uppercase()
        } else {
            c
        }
    };
    let ka = a.iter().copied().filter(keep).map(fold);
    ka.cmp(b.iter().copied().filter(keep).map(fold))
}

fn print_usage() {
    io::write_str(
        1,
        b"Usage: sort [-bcdfgimnrsu] [-o output] [-t char] [-k keydef]... [file...]\n",
    );
    io::write_str(1, b"Sort, merge, or sequence check text files.\n\n");
    io::write_str(
        1,
        b"  -n            compare according to string numerical value\n",
    );
    io::write_str(
        1,
        b"  -g            compare according to general numerical value\n",
    );
    io::write_str(1, b"  -r            reverse the result of comparisons\n");
    io::write_str(
        1,
        b"  -u            output only the first of an equal run\n",
    );
    io::write_str(1, b"  -b            ignore leading blanks\n");
    io::write_str(1, b"  -f            fold lowercase to uppercase\n");
    io::write_str(
        1,
        b"  -d            consider only blanks and alphanumerics\n",
    );
    io::write_str(1, b"  -i            consider only printable characters\n");
    io::write_str(1, b"  -s            stable: no last-resort comparison\n");
    io::write_str(
        1,
        b"  -c            check whether input is already sorted\n",
    );
    io::write_str(1, b"  -k KEYDEF     sort key definition\n");
    io::write_str(1, b"  -t CHAR       field separator character\n");
    io::write_str(1, b"  -o FILE       write output to FILE\n");
    io::write_str(1, b"  --help        display this help and exit\n");
}

/// sort - sort lines of text files
///
/// # Synopsis
/// ```text
/// sort [-bcdfgimnrsu] [-o output] [-t char] [-k keydef]... [file...]
/// ```
///
/// # Description
/// Sort, merge, or sequence check text files.
///
/// # Options
/// - `-n`: Compare according to string numerical value
/// - `-g`: Compare according to general numerical value (exponents)
/// - `-d`, `-i`: Consider only blanks and alphanumerics / printable characters
/// - `-s`: Stable sort: no last-resort whole-line comparison
/// - `-r`: Reverse the result of comparisons
/// - `-u`: Output only the first of an equal run
/// - `-b`: Ignore leading blanks
/// - `-f`: Fold lowercase to uppercase (case-insensitive)
/// - `-c`: Check whether the input is already sorted
/// - `-k`: Sort key definition (repeatable; modifiers `bdfgnir`)
/// - `-t`: Field separator character
/// - `-o`: Write output to the given file
///
/// # Exit Status
/// - 0: Success
/// - >0: An error occurred
pub fn sort(argc: i32, argv: *const *const u8) -> i32 {
    #[cfg(feature = "alloc")]
    {
        use alloc::vec::Vec;

        let mut gflags: u8 = 0;
        let mut unique = false;
        let mut stable = false;
        let mut check = false;
        let mut sep: Option<u8> = None;
        let mut keys: Vec<KeyDef> = Vec::new();
        let mut output: Option<&[u8]> = None;
        let mut files: Vec<&[u8]> = Vec::new();

        let mut i = 1;
        while i < argc {
            let arg = match unsafe { get_arg(argv, i) } {
                Some(a) => a,
                None => {
                    i += 1;
                    continue;
                }
            };
            if arg == b"--help" {
                print_usage();
                return 0;
            }
            if arg.len() > 2 && arg[0] == b'-' && arg[1] == b'-' {
                io::write_str(2, b"sort: unrecognized option '");
                io::write_all(2, arg);
                io::write_str(2, b"'\n");
                return 2;
            }
            if arg.len() >= 2 && arg[0] == b'-' {
                let mut j = 1;
                while j < arg.len() {
                    match arg[j] {
                        b'u' => unique = true,
                        b'c' | b'C' => check = true,
                        b's' => stable = true,
                        b'm' => {} // merge: sorting merges too
                        b'o' => {
                            let rest = &arg[j + 1..];
                            if !rest.is_empty() {
                                output = Some(rest);
                            } else {
                                i += 1;
                                output = unsafe { get_arg(argv, i) };
                            }
                            break;
                        }
                        b'k' => {
                            let rest = &arg[j + 1..];
                            let kd = if !rest.is_empty() {
                                rest
                            } else {
                                i += 1;
                                unsafe { get_arg(argv, i) }.unwrap_or(b"")
                            };
                            keys.push(parse_keydef(kd));
                            break;
                        }
                        b't' => {
                            let rest = &arg[j + 1..];
                            let val = if !rest.is_empty() {
                                rest
                            } else {
                                i += 1;
                                unsafe { get_arg(argv, i) }.unwrap_or(b"")
                            };
                            if !val.is_empty() {
                                sep = Some(val[0]);
                            }
                            break;
                        }
                        c => gflags |= flag(c, BLANK_START | BLANK_END),
                    }
                    j += 1;
                }
            } else {
                files.push(arg);
            }
            i += 1;
        }

        // Read each input source into its own buffer, splitting into lines so
        // that files without trailing newlines don't merge across boundaries.
        let mut buffers: Vec<Vec<u8>> = Vec::new();
        if files.is_empty() {
            buffers.push(io::read_all(0));
        } else {
            for &path in &files {
                if path == b"-" {
                    buffers.push(io::read_all(0));
                } else {
                    let fd = io::open(path, libc::O_RDONLY, 0);
                    if fd < 0 {
                        io::write_str(2, b"sort: ");
                        sys::perror(path);
                        return 1;
                    }
                    buffers.push(io::read_all(fd));
                    io::close(fd);
                }
            }
        }

        let mut lines: Vec<&[u8]> = Vec::new();
        for buf in &buffers {
            let mut parts: Vec<&[u8]> = buf.split(|&c| c == b'\n').collect();
            // Drop only the single trailing empty element from a trailing newline.
            if let Some(last) = parts.last() {
                if last.is_empty() {
                    parts.pop();
                }
            }
            lines.extend_from_slice(&parts);
        }

        // A key without modifiers takes the global options; no -k: whole line.
        if keys.is_empty() {
            keys.push(parse_keydef(b""));
        }
        for k in keys.iter_mut() {
            if k.flags == 0 {
                k.flags = gflags;
            }
        }

        // Extract the comparison key range [start, end) for a line.
        let keyrange = |k: &KeyDef, line: &[u8]| -> (usize, usize) {
            let mut s = field_start(line, k.start_field - 1, sep);
            if k.flags & BLANK_START != 0 {
                while s < line.len() && is_blank(line[s]) {
                    s += 1;
                }
            }
            if k.start_char > 1 {
                s = imin(line.len(), s + (k.start_char - 1));
            }
            let e = if k.end_field == 0 {
                line.len()
            } else if k.end_char == 0 {
                field_end(line, k.end_field, sep)
            } else {
                let mut base = field_start(line, k.end_field - 1, sep);
                if k.flags & BLANK_END != 0 {
                    while base < line.len() && is_blank(line[base]) {
                        base += 1;
                    }
                }
                imin(line.len(), base + k.end_char)
            };
            (s, if e < s { s } else { e })
        };

        // Compare by each key; on a tie, compare whole lines (POSIX) unless
        // -s or -u. Only the global -r reverses that last resort.
        let cmp = |a: &[u8], b: &[u8]| -> Ordering {
            for k in &keys {
                let (as_, ae) = keyrange(k, a);
                let (bs, be) = keyrange(k, b);
                let (ka, kb) = (&a[as_..ae], &b[bs..be]);
                let ord = if k.flags & (NUM | GEN) != 0 {
                    num_cmp(ka, kb, k.flags & GEN != 0)
                } else {
                    text_cmp(ka, kb, k.flags)
                };
                if ord != Ordering::Equal {
                    return if k.flags & REV != 0 {
                        ord.reverse()
                    } else {
                        ord
                    };
                }
            }
            if stable || unique {
                Ordering::Equal
            } else if gflags & REV != 0 {
                b.cmp(a)
            } else {
                a.cmp(b)
            }
        };

        // Check-sorted mode: report disorder without producing output.
        if check {
            for w in 1..lines.len() {
                let ord = cmp(lines[w - 1], lines[w]);
                if ord == Ordering::Greater || (unique && ord == Ordering::Equal) {
                    io::write_str(2, b"sort: input not sorted\n");
                    return 1;
                }
            }
            return 0;
        }

        // A stable sort: with -s, lines with equal keys keep their input order.
        lines.sort_by(|a, b| cmp(a, b));

        if unique {
            lines.dedup_by(|a, b| cmp(*a, *b) == Ordering::Equal);
        }

        // Determine output file descriptor.
        let out_fd = if let Some(path) = output {
            let fd = io::open(path, libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC, 0o644);
            if fd < 0 {
                io::write_str(2, b"sort: ");
                sys::perror(path);
                return 1;
            }
            fd
        } else {
            1
        };

        let mut exit_code = 0;
        for line in &lines {
            if io::write_all(out_fd, line) < 0 || io::write_str(out_fd, b"\n") < 0 {
                sys::perror(b"sort: write error");
                exit_code = 1;
                break;
            }
        }

        if out_fd != 1 {
            io::close(out_fd);
        }

        return exit_code;
    }

    #[cfg(not(feature = "alloc"))]
    {
        io::write_str(2, b"sort: requires alloc feature\n");
        return 1;
    }
}

#[cfg(test)]
mod tests {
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
            "armybox_sort_test_{}_{}",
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
    fn test_sort_alphabetic() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let dir = setup();
        let file = dir.join("test.txt");
        fs::write(&file, "cherry\napple\nbanana\n").unwrap();

        let output = Command::new(&armybox)
            .args(["sort", file.to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["apple", "banana", "cherry"]);
        cleanup(&dir);
    }

    #[test]
    fn test_sort_numeric() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["sort", "-n"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"10\n2\n1\n20\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["1", "2", "10", "20"]);
    }

    #[test]
    fn test_sort_reverse() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["sort", "-r"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"a\nb\nc\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["c", "b", "a"]);
    }

    #[test]
    fn test_sort_unique() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["sort", "-u"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"a\nb\na\nb\nc\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["a", "b", "c"]);
    }
}
