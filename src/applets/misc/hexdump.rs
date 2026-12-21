//! hexdump, hd, xxd, od - dump files in hex, octal, decimal or characters
//!
//! Output layouts follow BusyBox (and GNU od).

extern crate alloc;

use super::get_arg;
use crate::io;
use crate::sys;
use alloc::vec::Vec;

/// Append `v` in `base`, right-aligned in `width` with `pad`.
fn put_num(out: &mut Vec<u8>, mut v: u64, base: u64, width: usize, pad: u8) {
    let mut d = [0u8; 24];
    let mut n = 0;
    loop {
        d[n] = b"0123456789abcdef"[(v % base) as usize];
        n += 1;
        v /= base;
        if v == 0 {
            break;
        }
    }
    for _ in n..width {
        out.push(pad);
    }
    while n > 0 {
        n -= 1;
        out.push(d[n]);
    }
}

/// Number of digits of `v` in `base`.
fn ndigits(mut v: u64, base: u64) -> usize {
    let mut n = 1;
    while v >= base {
        v /= base;
        n += 1;
    }
    n
}

/// Write `out` to stdout and clear it.
fn flush(out: &mut Vec<u8>) {
    io::write_all(1, out);
    out.clear();
}

/// Parse options: `f(letter, value)` handles each one (`value` is empty
/// unless the letter is in `with_arg`) and returns false if it is invalid.
/// Returns the operands, or None after a usage error.
fn parse_opts(
    name: &[u8],
    argc: i32,
    argv: *const *const u8,
    with_arg: &[u8],
    mut f: impl FnMut(u8, &'static [u8]) -> bool,
) -> Option<Vec<&'static [u8]>> {
    let mut files = Vec::new();
    let mut i = 1;
    let mut opts = true;
    while i < argc {
        let arg = unsafe { get_arg(argv, i) }.unwrap_or(b"");
        i += 1;
        if !opts || arg.len() < 2 || arg[0] != b'-' {
            files.push(arg);
            continue;
        }
        if arg == b"--" {
            opts = false;
            continue;
        }
        let mut j = 1;
        while j < arg.len() {
            let c = arg[j];
            j += 1;
            let mut val: &'static [u8] = b"";
            if with_arg.contains(&c) {
                val = &arg[j..];
                j = arg.len();
                if val.is_empty() && i < argc {
                    val = unsafe { get_arg(argv, i) }.unwrap_or(b"");
                    i += 1;
                }
            }
            if (val.is_empty() && with_arg.contains(&c)) || !f(c, val) {
                io::write_all(2, name);
                if with_arg.contains(&c) {
                    io::write_str(2, b": invalid argument '");
                    io::write_all(2, val);
                    io::write_str(2, b"' for -");
                } else {
                    io::write_str(2, b": invalid option -- ");
                }
                io::write_all(2, &[c]);
                io::write_str(2, b"\n");
                return None;
            }
        }
    }
    Some(files)
}

/// Parse a decimal count into `dst`; false if it is not a number.
fn set_num(dst: &mut usize, v: &[u8]) -> bool {
    sys::parse_u64(v).map(|n| *dst = n as usize).is_some()
}

/// Read and join FILES (stdin when none or "-"); None after an error.
fn read_input(name: &[u8], files: &[&[u8]]) -> Option<Vec<u8>> {
    if files.is_empty() {
        return Some(io::read_all(0));
    }
    let mut data = Vec::new();
    for &f in files {
        let fd = if f == b"-" {
            0
        } else {
            io::open(f, libc::O_RDONLY, 0)
        };
        if fd < 0 {
            io::write_all(2, name);
            io::write_str(2, b": ");
            sys::perror(f);
            return None;
        }
        data.extend_from_slice(&io::read_all(fd));
        if fd > 0 {
            io::close(fd);
        }
    }
    Some(data)
}

/// `data[skip..skip + count]`, clipped to the data.
fn window(data: &[u8], skip: usize, count: usize) -> &[u8] {
    let s = core::cmp::min(skip, data.len());
    &data[s..s + core::cmp::min(count, data.len() - s)]
}

/// True if `line` repeats the previous full line and is to be shown as "*"
/// (one "*" for a run). Updates `prev` and `star`.
fn squeeze<'a>(
    line: &'a [u8],
    prev: &mut Option<&'a [u8]>,
    star: &mut bool,
    out: &mut Vec<u8>,
) -> bool {
    if line.len() == 16 && *prev == Some(line) {
        if !*star {
            out.extend_from_slice(b"*\n");
            *star = true;
        }
        return true;
    }
    *star = false;
    *prev = Some(line);
    false
}

/// The byte as itself if printable ASCII, else '.'.
fn printable(b: u8) -> u8 {
    if (0x20..0x7f).contains(&b) { b } else { b'.' }
}

/// hexdump - display file contents in hexadecimal
///
/// # Synopsis
/// ```text
/// hexdump [-Cv] [-n LENGTH] [-s OFFSET] [FILE...]
/// ```
///
/// # Description
/// Default: 2-byte hex words. `-C`: canonical hex+ASCII (as `hd`).
/// `-v`: show repeated lines (else one "*").
///
/// # Exit Status
/// - 0: Success
/// - 1: A file could not be read
/// - 2: Invalid option
pub fn hexdump(argc: i32, argv: *const *const u8) -> i32 {
    dump(argc, argv, false)
}

/// hd - same as `hexdump -C`
pub fn hd(argc: i32, argv: *const *const u8) -> i32 {
    dump(argc, argv, true)
}

fn dump(argc: i32, argv: *const *const u8, mut canon: bool) -> i32 {
    let (mut skip, mut count, mut all) = (0, usize::MAX, false);
    let files = parse_opts(b"hexdump", argc, argv, b"ns", |c, v| match c {
        b'C' => {
            canon = true;
            true
        }
        b'v' => {
            all = true;
            true
        }
        b'n' => set_num(&mut count, v),
        b's' => set_num(&mut skip, v),
        _ => false,
    });
    let Some(files) = files else { return 2 };
    let Some(input) = read_input(b"hexdump", &files) else {
        return 1;
    };
    let data = window(&input, skip, count);
    let skip = core::cmp::min(skip, input.len());
    let width = if canon { 8 } else { 7 };
    let (mut out, mut prev, mut star) = (Vec::new(), None, false);
    for (k, line) in data.chunks(16).enumerate() {
        if !all && squeeze(line, &mut prev, &mut star, &mut out) {
            continue;
        }
        put_num(&mut out, (skip + k * 16) as u64, 16, width, b'0');
        if canon {
            out.push(b' ');
            for i in 0..16 {
                out.push(b' ');
                match line.get(i) {
                    Some(&b) => put_num(&mut out, b as u64, 16, 2, b'0'),
                    None => out.extend_from_slice(b"  "),
                }
                if i == 7 {
                    out.push(b' ');
                }
            }
            out.extend_from_slice(b"  |");
            out.extend(line.iter().map(|&b| printable(b)));
            out.push(b'|');
        } else {
            for w in 0..8 {
                out.push(b' ');
                match line.get(2 * w) {
                    Some(&b) => {
                        let hi = line.get(2 * w + 1).copied().unwrap_or(0);
                        put_num(&mut out, (hi as u64) << 8 | b as u64, 16, 4, b'0');
                    }
                    None => out.extend_from_slice(b"    "),
                }
            }
        }
        out.push(b'\n');
        if out.len() > 4096 {
            flush(&mut out);
        }
    }
    if !data.is_empty() {
        put_num(&mut out, (skip + data.len()) as u64, 16, width, b'0');
        out.push(b'\n');
    }
    flush(&mut out);
    0
}

/// xxd - hex dump with offsets, hex groups and ASCII
///
/// # Synopsis
/// ```text
/// xxd [-p] [-c COLS] [-g BYTES] [-l LEN] [-s OFFSET] [FILE]
/// ```
///
/// # Exit Status
/// - 0: Success
/// - 1: The file could not be read
/// - 2: Invalid option
pub fn xxd(argc: i32, argv: *const *const u8) -> i32 {
    let (mut cols, mut group, mut len, mut seek, mut plain) = (0, 2, usize::MAX, 0, false);
    let files = parse_opts(b"xxd", argc, argv, b"cgls", |c, v| match c {
        b'c' => set_num(&mut cols, v),
        b'g' => set_num(&mut group, v),
        b'l' => set_num(&mut len, v),
        b's' => set_num(&mut seek, v),
        b'p' => {
            plain = true;
            true
        }
        _ => false,
    });
    let Some(files) = files else { return 2 };
    let Some(input) = read_input(b"xxd", &files[..core::cmp::min(files.len(), 1)]) else {
        return 1;
    };
    let data = window(&input, seek, len);
    let seek = core::cmp::min(seek, input.len());
    if cols == 0 {
        cols = if plain { 30 } else { 16 };
    }
    if group == 0 || group > cols {
        group = cols;
    }
    let width = 2 * cols + cols.div_ceil(group);
    let mut out = Vec::new();
    for (k, line) in data.chunks(cols).enumerate() {
        if plain {
            for &b in line {
                put_num(&mut out, b as u64, 16, 2, b'0');
            }
        } else {
            put_num(&mut out, (seek + k * cols) as u64, 16, 8, b'0');
            out.extend_from_slice(b": ");
            let start = out.len();
            for (i, &b) in line.iter().enumerate() {
                put_num(&mut out, b as u64, 16, 2, b'0');
                if (i + 1) % group == 0 {
                    out.push(b' ');
                }
            }
            while out.len() - start <= width {
                out.push(b' ');
            }
            out.extend(line.iter().map(|&b| printable(b)));
        }
        out.push(b'\n');
        if out.len() > 4096 {
            flush(&mut out);
        }
    }
    flush(&mut out);
    0
}

/// od - dump files in octal and other formats (POSIX)
///
/// # Synopsis
/// ```text
/// od [-abcdosvx] [-A d|o|x|n] [-j skip] [-N count] [-t type]... [file...]
/// ```
///
/// # Description
/// Types: `a`, `c`, `d`, `o`, `u`, `x`; integer sizes 1, 2, 4, 8 or C, S,
/// I, L (default 4). `-a` = `-ta`, `-b` = `-to1`, `-c` = `-tc`, `-d` = `-tu2`,
/// `-o` = `-to2`, `-s` = `-td2`, `-x` = `-tx2`. Default: `-to2`.
/// Repeated lines show as one "*" unless `-v`.
///
/// # Exit Status
/// - 0: Success
/// - 1: A file could not be read
/// - 2: Invalid option or type
pub fn od(argc: i32, argv: *const *const u8) -> i32 {
    let mut radix = b'o';
    let mut specs: Vec<(u8, usize)> = Vec::new();
    let (mut skip, mut count, mut all) = (0, usize::MAX, false);
    let files = parse_opts(b"od", argc, argv, b"AjNt", |c, v| {
        let spec = match c {
            b'A' => {
                radix = if v.len() == 1 { v[0] } else { 0 };
                return b"dnox".contains(&radix);
            }
            b'j' => return set_num(&mut skip, v),
            b'N' => return set_num(&mut count, v),
            b't' => return add_types(&mut specs, v),
            b'v' => {
                all = true;
                return true;
            }
            b'a' => (b'a', 1),
            b'b' => (b'o', 1),
            b'c' => (b'c', 1),
            b'd' => (b'u', 2),
            b'o' => (b'o', 2),
            b's' => (b'd', 2),
            b'x' => (b'x', 2),
            _ => return false,
        };
        specs.push(spec);
        true
    });
    let Some(files) = files else { return 2 };
    if specs.is_empty() {
        specs.push((b'o', 2));
    }
    let Some(input) = read_input(b"od", &files) else {
        return 1;
    };
    let data = window(&input, skip, count);
    let skip = core::cmp::min(skip, input.len());
    let (base, width) = match radix {
        b'd' => (10, 7),
        b'x' => (16, 6),
        b'n' => (0, 0),
        _ => (8, 7),
    };
    let (mut out, mut prev, mut star) = (Vec::new(), None, false);
    for (k, line) in data.chunks(16).enumerate() {
        if !all && squeeze(line, &mut prev, &mut star, &mut out) {
            continue;
        }
        for (n, &(t, size)) in specs.iter().enumerate() {
            if n == 0 && base != 0 {
                put_num(&mut out, (skip + k * 16) as u64, base, width, b'0');
            } else {
                out.resize(out.len() + width, b' ');
            }
            for f in line.chunks(size) {
                out.push(b' ');
                od_field(&mut out, t, size, f);
            }
            out.push(b'\n');
        }
        if out.len() > 4096 {
            flush(&mut out);
        }
    }
    if base != 0 {
        put_num(&mut out, (skip + data.len()) as u64, base, width, b'0');
        out.push(b'\n');
    }
    flush(&mut out);
    0
}

/// Add the types of an od `-t` string; false if it is invalid.
fn add_types(specs: &mut Vec<(u8, usize)>, mut t: &[u8]) -> bool {
    while let Some((&c, rest)) = t.split_first() {
        t = rest;
        let mut size = 1;
        if b"doux".contains(&c) {
            let n = t.iter().take_while(|d| d.is_ascii_digit()).count();
            let used;
            (size, used) = match t.first() {
                Some(b'C') => (1, 1),
                Some(b'S') => (2, 1),
                Some(b'I') => (4, 1),
                Some(b'L') => (core::mem::size_of::<core::ffi::c_long>(), 1),
                _ if n > 0 => (sys::parse_u64(&t[..n]).unwrap_or(0) as usize, n),
                _ => (4, 0),
            };
            t = &t[used..];
            if !matches!(size, 1 | 2 | 4 | 8) {
                return false;
            }
        } else if c != b'a' && c != b'c' {
            return false;
        }
        specs.push((c, size));
    }
    true
}

/// Append one od field of type `t` (no leading space): `f` is a
/// little-endian value of `size` bytes (zero-extended if short).
fn od_field(out: &mut Vec<u8>, t: u8, size: usize, f: &[u8]) {
    let b = f[0];
    match t {
        b'c' => {
            let esc: &[u8] = match b {
                0 => b"\\0",
                7 => b"\\a",
                8 => b"\\b",
                9 => b"\\t",
                10 => b"\\n",
                11 => b"\\v",
                12 => b"\\f",
                13 => b"\\r",
                0x20..=0x7e => &f[..1],
                _ => return put_num(out, b as u64, 8, 3, b'0'),
            };
            out.resize(out.len() + 3 - esc.len(), b' ');
            out.extend_from_slice(esc);
        }
        b'a' => {
            const NAMES: &[u8] = b"nulsohstxetxeotenqackbel bs ht nl vt ff cr so si\
                dledc1dc2dc3dc4naksynetbcan emsubesc fs gs rs us sp";
            let c = (b & 0x7f) as usize;
            match c {
                0..=0x20 => out.extend_from_slice(&NAMES[c * 3..c * 3 + 3]),
                0x7f => out.extend_from_slice(b"del"),
                _ => out.extend_from_slice(&[b' ', b' ', c as u8]),
            }
        }
        _ => {
            let mut v = 0u64;
            for (i, &x) in f.iter().enumerate() {
                v |= (x as u64) << (8 * i);
            }
            let bits = 8 * size as u32;
            let max = u64::MAX >> (64 - bits);
            match t {
                b'o' => put_num(out, v, 8, ndigits(max, 8), b'0'),
                b'x' => put_num(out, v, 16, 2 * size, b'0'),
                b'u' => put_num(out, v, 10, ndigits(max, 10), b' '),
                _ => {
                    // d: sign-extend; width fits "-" and the largest magnitude
                    let sv = ((v << (64 - bits)) as i64) >> (64 - bits);
                    let w = ndigits(max / 2 + 1, 10) + 1;
                    let mag = sv.unsigned_abs();
                    out.resize(out.len() + w - ndigits(mag, 10) - (sv < 0) as usize, b' ');
                    if sv < 0 {
                        out.push(b'-');
                    }
                    put_num(out, mag, 10, 0, b' ');
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::fs;
    use std::io::Write;

    use std::process::{Command, Stdio};

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_hexdump_file() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let dir = std::env::temp_dir().join("armybox_test_hexdump");
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("test.bin"), b"ABCD").unwrap();

        let output = Command::new(&armybox)
            .args(["hexdump", dir.join("test.bin").to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("41")); // 'A' = 0x41
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hexdump_stdin() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["hexdump"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        child.stdin.as_mut().unwrap().write_all(b"test").unwrap();
        drop(child.stdin.take());

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("74")); // 't' = 0x74
    }
}
