//! cal - display a calendar
//!
//! POSIX.1-2017 compliant implementation, with the BusyBox layout.
//! Reference: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/cal.html

use crate::applets::get_arg;
use crate::io;
use crate::sys;
use alloc::vec::Vec;

const MONTHS: [&[u8]; 12] = [
    b"January",
    b"February",
    b"March",
    b"April",
    b"May",
    b"June",
    b"July",
    b"August",
    b"September",
    b"October",
    b"November",
    b"December",
];
const HEAD: &[u8] = b"Su Mo Tu We Th Fr Sa";

/// cal - display a calendar
///
/// # Synopsis
/// ```text
/// cal [[month] year]
/// ```
///
/// # Description
/// Display a calendar: of the current month with no operand, of a whole
/// year with one, of one month with two. The Julian calendar is used up to
/// 2 September 1752, the Gregorian calendar after it.
///
/// # Exit Status
/// - 0: Success
/// - 2: Invalid operand
pub fn cal(argc: i32, argv: *const *const u8) -> i32 {
    let arg = |i| unsafe { get_arg(argv, i) }.and_then(sys::parse_u64);
    let (month, year) = match argc {
        1 => {
            let now = unsafe { libc::time(core::ptr::null_mut()) };
            let tm = unsafe { libc::localtime(&now) };
            if tm.is_null() {
                return 1;
            }
            let tm = unsafe { &*tm };
            (Some(tm.tm_mon as u64 + 1), Some(tm.tm_year as u64 + 1900))
        }
        2 => (Some(0), arg(1)),
        3 => (arg(1).filter(|&m| m > 0), arg(2)),
        _ => (None, None),
    };
    let (month, year) = match (month, year) {
        (Some(m @ 0..=12), Some(y @ 1..=9999)) => (m as usize, y as u32),
        _ => {
            io::write_str(2, b"usage: cal [[month] year] (month 1-12, year 1-9999)\n");
            return 2;
        }
    };

    let mut out = Vec::new();
    let mut year_s = Vec::new();
    push_num(&mut year_s, year);
    if month > 0 {
        let mut title = Vec::from(MONTHS[month - 1]);
        title.push(b' ');
        title.extend_from_slice(&year_s);
        pad(&mut out, (20 - title.len()) / 2);
        out.extend_from_slice(&title);
        out.push(b'\n');
        out.extend_from_slice(HEAD);
        out.push(b'\n');
        let g = grid(month, year);
        for r in 0..6 {
            let mut line = [b' '; 21];
            row(&g[r * 7..], &mut line);
            put_line(&mut out, &line);
        }
    } else {
        center(&mut out, &year_s, 64, 0);
        out.extend_from_slice(b"\n\n");
        for q in 0..4 {
            for k in 0..3 {
                center(&mut out, MONTHS[q * 3 + k], 20, if k < 2 { 2 } else { 0 });
            }
            out.push(b'\n');
            for k in 0..3 {
                out.extend_from_slice(HEAD);
                out.extend_from_slice(if k < 2 { b"  " } else { b"\n" });
            }
            let g = [
                grid(q * 3 + 1, year),
                grid(q * 3 + 2, year),
                grid(q * 3 + 3, year),
            ];
            for r in 0..6 {
                // BusyBox prints a blank row of a year as 79 spaces.
                let mut line = [b' '; 79];
                for k in 0..3 {
                    row(&g[k][r * 7..], &mut line[k * 22..]);
                }
                put_line(&mut out, &line);
            }
        }
    }
    io::write_all(1, &out);
    0
}

/// The days of a month in a 6 x 7 grid (0 = no day), Sunday first.
fn grid(m: usize, y: u32) -> [u8; 42] {
    let julian = y < 1752 || (y == 1752 && m <= 9);
    // Julian day number of the 1st of the month.
    let a = (14 - m as u32) / 12;
    let (yy, mm) = (y + 4800 - a, m as u32 + 12 * a - 3);
    let mut jdn = 1 + (153 * mm + 2) / 5 + 365 * yy + yy / 4 - 32083;
    if !julian {
        jdn = jdn - yy / 100 + yy / 400 + 38;
    }
    let leap = y.is_multiple_of(4) && (julian || !y.is_multiple_of(100) || y.is_multiple_of(400));
    let len = [31, 28 + leap as u8, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m - 1];
    let mut g = [0u8; 42];
    let mut k = ((jdn + 1) % 7) as usize;
    for d in 1..=len {
        // 3 to 13 September 1752 do not exist.
        if y == 1752 && m == 9 && (3..=13).contains(&d) {
            continue;
        }
        g[k] = d;
        k += 1;
    }
    g
}

/// Write one week of `g` as 7 cells of "%2d ".
fn row(g: &[u8], line: &mut [u8]) {
    for (i, &d) in g[..7].iter().enumerate() {
        if d > 0 {
            if d >= 10 {
                line[i * 3] = b'0' + d / 10;
            }
            line[i * 3 + 1] = b'0' + d % 10;
        }
    }
}

/// Push `line` without trailing blanks; like BusyBox, a blank line stays.
fn put_line(out: &mut Vec<u8>, line: &[u8]) {
    let n = line
        .iter()
        .rposition(|&c| c != b' ')
        .map_or(line.len(), |p| p + 1);
    out.extend_from_slice(&line[..n]);
    out.push(b'\n');
}

fn pad(out: &mut Vec<u8>, n: usize) {
    out.resize(out.len() + n, b' ');
}

/// Center `s` in `width` columns, then add `sep` blanks.
fn center(out: &mut Vec<u8>, s: &[u8], width: usize, sep: usize) {
    let left = (width - s.len()) / 2;
    pad(out, left);
    out.extend_from_slice(s);
    pad(out, width - s.len() - left + sep);
}

fn push_num(out: &mut Vec<u8>, n: u32) {
    if n >= 10 {
        push_num(out, n / 10);
    }
    out.push(b'0' + (n % 10) as u8);
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::process::Command;

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_cal_runs() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox).args(["cal"]).output().unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        // Should contain day headers
        assert!(stdout.contains("Su Mo Tu We Th Fr Sa"));
    }

    #[test]
    fn test_cal_has_month_header() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let output = Command::new(&armybox).args(["cal"]).output().unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        // Should contain a year
        assert!(stdout.contains("202") || stdout.contains("203"));
    }
}
