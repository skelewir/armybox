//! grep - search for patterns in files
//!
//! POSIX.1-2017 compliant implementation. Basic Regular Expressions (BRE,
//! default) and Extended Regular Expressions (ERE, `-E`) are handled by the
//! shared engine in `super::regex`; a fast fixed-string path (`-F`) lives here.
//!
//! Reference: https://pubs.opengroup.org/onlinepubs/9699919799/utilities/grep.html

extern crate alloc;

use alloc::vec::Vec;

use crate::applets::get_arg;
use crate::applets::regex::{Regex, Syntax};
use crate::io;

// ===========================================================================
// Options
// ===========================================================================

#[derive(Clone, Copy)]
struct Opts {
    ere: bool,
    fixed: bool,
    ignore_case: bool,
    invert: bool,
    count_only: bool,
    list_files: bool,
    line_numbers: bool,
    quiet: bool,
    suppress_errors: bool,
    whole_line: bool,
    word: bool,
    list_nonmatch: bool,    // -L
    only_matching: bool,    // -o
    recursive: bool,        // -r, -R
    max_count: Option<u64>, // -m
    before: u64,            // -B
    after: u64,             // -A
}

impl Opts {
    fn new(ere: bool, fixed: bool) -> Self {
        Opts {
            ere,
            fixed,
            ignore_case: false,
            invert: false,
            count_only: false,
            list_files: false,
            line_numbers: false,
            quiet: false,
            suppress_errors: false,
            whole_line: false,
            word: false,
            list_nonmatch: false,
            only_matching: false,
            recursive: false,
            max_count: None,
            before: 0,
            after: 0,
        }
    }
}

// ===========================================================================
// Fast literal search
// ===========================================================================
//
// As in ripgrep: search the whole buffer for a literal, starting with its
// rarest byte, and look at a line only where that literal occurs.

#[inline]
fn to_lower(c: u8) -> u8 {
    if c.is_ascii_uppercase() { c + 32 } else { c }
}

#[inline]
fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

fn slice_eq_ci(a: &[u8], b: &[u8], ic: bool) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for i in 0..a.len() {
        if ic {
            if to_lower(a[i]) != to_lower(b[i]) {
                return false;
            }
        } else if a[i] != b[i] {
            return false;
        }
    }
    true
}

/// Index of the first byte at or after `from` with `(b | mask) == val`.
/// 32 bytes are tested at a time without branches, which the compiler
/// turns into vector instructions.
#[inline]
fn scan(h: &[u8], from: usize, mask: u8, val: u8) -> Option<usize> {
    let mut i = from;
    while i + 32 <= h.len() {
        let c: &[u8; 32] = h[i..i + 32].try_into().unwrap();
        if c.iter().fold(false, |a, &b| a | ((b | mask) == val)) {
            break;
        }
        i += 32;
    }
    h.get(i..)?
        .iter()
        .position(|&b| (b | mask) == val)
        .map(|p| i + p)
}

/// How common a byte is in usual text: lower is rarer.
fn rank(b: u8) -> u8 {
    match b {
        b' ' | b'e' | b't' | b'a' | b'o' | b'i' | b'n' | b's' | b'r' | b'h' => 4,
        b'a'..=b'z' => 3,
        b'0'..=b'9' | b'.' | b',' | b'-' | b'_' | b'/' => 2,
        b'A'..=b'Z' => 1,
        _ => 0,
    }
}

/// Bit i is set when a[i] and b[i] (i < 16) both match their probe.
#[cfg(target_arch = "x86_64")]
#[inline]
fn pair_bits(a: &[u8], b: &[u8], p: [(usize, u8, u8); 2]) -> u32 {
    use core::arch::x86_64::*;
    assert!(a.len() >= 16 && b.len() >= 16);
    // SAFETY: SSE2 is part of x86_64; both reads are 16 bytes in bounds.
    unsafe {
        let hit = |s: &[u8], m: u8, v: u8| {
            let x = _mm_loadu_si128(s.as_ptr() as *const __m128i);
            _mm_cmpeq_epi8(
                _mm_or_si128(x, _mm_set1_epi8(m as i8)),
                _mm_set1_epi8(v as i8),
            )
        };
        let both = _mm_and_si128(hit(a, p[0].1, p[0].2), hit(b, p[1].1, p[1].2));
        _mm_movemask_epi8(both) as u32
    }
}

/// Bit i is set when a[i] and b[i] (i < 16) both match their probe.
#[cfg(not(target_arch = "x86_64"))]
#[inline]
fn pair_bits(a: &[u8], b: &[u8], p: [(usize, u8, u8); 2]) -> u32 {
    (0..16).fold(0, |acc, i| {
        acc | ((((a[i] | p[0].1) == p[0].2 && (b[i] | p[1].1) == p[1].2) as u32) << i)
    })
}

/// A literal and two of its rarest bytes, as (offset, mask, value).
struct Finder {
    needle: Vec<u8>,
    icase: bool,
    probe: [(usize, u8, u8); 2],
}

impl Finder {
    fn new(needle: Vec<u8>, icase: bool) -> Self {
        let probe = |i: usize| {
            let b = needle.get(i).copied().unwrap_or(0);
            if icase && b.is_ascii_alphabetic() {
                (i, 0x20, b | 0x20)
            } else {
                (i, 0, b)
            }
        };
        let rank_at = |i: &usize| {
            rank(if icase {
                to_lower(needle[*i])
            } else {
                needle[*i]
            })
        };
        let r1 = (0..needle.len()).min_by_key(rank_at).unwrap_or(0);
        let r2 = (0..needle.len())
            .filter(|&i| i != r1)
            .min_by_key(rank_at)
            .unwrap_or(r1);
        Finder {
            probe: [probe(r1), probe(r2)],
            needle,
            icase,
        }
    }

    /// Start of the first occurrence at or after `from`. 32 start
    /// positions are tested at a time on both probe bytes without branches,
    /// which the compiler turns into vector instructions.
    fn find(&self, h: &[u8], from: usize) -> Option<usize> {
        let n = self.needle.len();
        if n == 0 {
            return Some(from);
        }
        let end = (h.len() + 1).checked_sub(n)?; // last start + 1
        let [(o1, m1, v1), (o2, m2, v2)] = self.probe;
        let at = |s: usize| {
            (h[s + o1] | m1) == v1
                && (h[s + o2] | m2) == v2
                && slice_eq_ci(&h[s..s + n], &self.needle, self.icase)
        };
        let mut s = from;
        while s + 16 <= end {
            let mut bits = pair_bits(&h[s + o1..], &h[s + o2..], self.probe);
            while bits != 0 {
                let k = s + bits.trailing_zeros() as usize;
                if slice_eq_ci(&h[k..k + n], &self.needle, self.icase) {
                    return Some(k);
                }
                bits &= bits - 1;
            }
            s += 16;
        }
        (s..end).find(|&k| at(k))
    }
}

fn fixed_match(line: &[u8], f: &Finder, opts: &Opts) -> bool {
    if opts.whole_line {
        return slice_eq_ci(line, &f.needle, opts.ignore_case);
    }
    let mut from = 0;
    while let Some(i) = f.find(line, from) {
        if !opts.word {
            return true;
        }
        let end = i + f.needle.len();
        if (i == 0 || !is_word(line[i - 1])) && (end == line.len() || !is_word(line[end])) {
            return true;
        }
        if i >= line.len() {
            break;
        }
        from = i + 1;
    }
    false
}

/// For a regex pattern: (the longest literal that every match must
/// contain, whether the pattern is only that literal). None when the
/// pattern has alternation.
fn literal(p: &[u8], ere: bool) -> (Option<Vec<u8>>, bool) {
    let esc_lit: &[u8] = if ere {
        b".[]\\*^$/+?(){}|"
    } else {
        b".[]\\*^$/"
    };
    let mut best: Vec<u8> = Vec::new();
    let mut run: Vec<u8> = Vec::new();
    let mut pure = true;
    let mut depth = 0usize;
    let mut i = 0;
    let end_run = |run: &mut Vec<u8>, best: &mut Vec<u8>| {
        if run.len() > best.len() {
            core::mem::swap(run, best);
        }
        run.clear();
    };
    // Drop the last character (a quantifier makes it optional).
    let pop_char = |run: &mut Vec<u8>| {
        while run.last().is_some_and(|&b| b & 0xC0 == 0x80) {
            run.pop();
        }
        run.pop();
    };
    while i < p.len() {
        let c = p[i];
        let lit = match c {
            b'\\' if i + 1 < p.len() => {
                i += 1;
                let e = p[i];
                if !ere && e == b'|' {
                    return (None, false);
                }
                if !ere && (e == b'(' || e == b')') {
                    depth = if e == b'(' {
                        depth + 1
                    } else {
                        depth.saturating_sub(1)
                    };
                }
                if !ere && e == b'{' {
                    pop_char(&mut run);
                    while i + 1 < p.len() && !(p[i] == b'\\' && p[i + 1] == b'}') {
                        i += 1;
                    }
                    i += 1;
                }
                if esc_lit.contains(&e) { Some(e) } else { None }
            }
            b'|' if ere => return (None, false),
            b'(' if ere => {
                depth += 1;
                None
            }
            b')' if ere => {
                depth = depth.saturating_sub(1);
                None
            }
            b'*' => {
                pop_char(&mut run);
                None
            }
            b'+' | b'?' if ere => {
                pop_char(&mut run);
                None
            }
            b'{' if ere => {
                pop_char(&mut run);
                while i < p.len() && p[i] != b'}' {
                    i += 1;
                }
                None
            }
            b'[' => {
                // Skip the bracket expression: "]" first is a member.
                i += 1;
                if p.get(i) == Some(&b'^') {
                    i += 1;
                }
                if p.get(i) == Some(&b']') {
                    i += 1;
                }
                while i < p.len() && p[i] != b']' {
                    if p[i] == b'[' && matches!(p.get(i + 1), Some(b':' | b'.' | b'=')) {
                        let t = p[i + 1];
                        i += 2;
                        while i + 1 < p.len() && !(p[i] == t && p[i + 1] == b']') {
                            i += 1;
                        }
                        i += 1;
                    }
                    i += 1;
                }
                None
            }
            b'.' | b'^' | b'$' | b'\\' => None,
            _ => Some(c),
        };
        match lit {
            Some(b) if depth == 0 => run.push(b),
            _ => {
                pure = false;
                end_run(&mut run, &mut best);
            }
        }
        i += 1;
    }
    end_run(&mut run, &mut best);
    (if best.is_empty() { None } else { Some(best) }, pure)
}

enum Compiled {
    Regex(Vec<Regex>),
    Fixed(Vec<Finder>),
}

struct Matcher {
    compiled: Compiled,
    /// A literal that every matching line contains (one pattern only).
    pre: Option<Finder>,
    /// A hit of `pre` is already a match (a lone fixed string).
    confirmed: bool,
    /// Without a literal: one regex that can search many lines at once.
    line_re: bool,
}

impl Matcher {
    /// For -o: the leftmost (then longest) match in `line` at or after
    /// `from`.
    fn find_at(&self, line: &[u8], from: usize, opts: &Opts) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        let mut keep = |s: usize, e: usize| {
            if best.is_none_or(|(bs, be)| s < bs || (s == bs && e > be)) {
                best = Some((s, e));
            }
        };
        match &self.compiled {
            Compiled::Regex(progs) => {
                for p in progs {
                    let mut f = from;
                    while let Some(c) = p.search(line, f) {
                        if bounds_ok(line, c.start(), c.end(), opts) {
                            keep(c.start(), c.end());
                            break;
                        }
                        f = c.start() + 1;
                        if f > line.len() {
                            break;
                        }
                    }
                }
            }
            Compiled::Fixed(pats) => {
                for p in pats {
                    let mut f = from;
                    while let Some(s) = p.find(line, f) {
                        let e = s + p.needle.len();
                        if e > line.len() {
                            break;
                        }
                        if bounds_ok(line, s, e, opts) {
                            keep(s, e);
                            break;
                        }
                        f = s + 1;
                    }
                }
            }
        }
        best
    }

    /// `has_literal`: the prefilter already found its literal in the line.
    fn matches(&self, line: &[u8], opts: &Opts, has_literal: bool) -> bool {
        match &self.compiled {
            Compiled::Regex(progs) => {
                if !has_literal && self.pre.as_ref().is_some_and(|f| f.find(line, 0).is_none()) {
                    return false;
                }
                progs
                    .iter()
                    .any(|p| p.is_match(line, opts.whole_line, opts.word))
            }
            Compiled::Fixed(pats) => pats.iter().any(|f| fixed_match(line, f, opts)),
        }
    }
}

// ===========================================================================
// Pattern collection
// ===========================================================================

/// Split a raw pattern blob on newlines into individual patterns.
/// A single trailing newline does not create an empty trailing pattern.
fn split_patterns(blob: &[u8], out: &mut Vec<Vec<u8>>) {
    let mut start = 0;
    let len = blob.len();
    let mut i = 0;
    while i < len {
        if blob[i] == b'\n' {
            out.push(blob[start..i].to_vec());
            start = i + 1;
        }
        i += 1;
    }
    if start < len {
        out.push(blob[start..len].to_vec());
    }
    // If blob is empty, treat as a single empty pattern (matches everything).
    if len == 0 {
        out.push(Vec::new());
    }
}

// ===========================================================================
// Entry points
// ===========================================================================

/// grep - search a file for a pattern (BRE by default).
pub fn grep(argc: i32, argv: *const *const u8) -> i32 {
    grep_main(argc, argv, false, false)
}

/// egrep - grep with Extended Regular Expressions (`-E`).
pub fn egrep(argc: i32, argv: *const *const u8) -> i32 {
    grep_main(argc, argv, true, false)
}

/// fgrep - grep with fixed strings (`-F`).
pub fn fgrep(argc: i32, argv: *const *const u8) -> i32 {
    grep_main(argc, argv, false, true)
}

fn grep_main(argc: i32, argv: *const *const u8, default_ere: bool, default_fixed: bool) -> i32 {
    let mut opts = Opts::new(default_ere, default_fixed);
    let mut patterns: Vec<Vec<u8>> = Vec::new();
    let mut have_pattern_source = false;
    let mut operands: Vec<&[u8]> = Vec::new();
    // Filename display override: Some(true) for -H, Some(false) for -h.
    let mut with_filename: Option<bool> = None;
    let mut no_more_opts = false;
    let mut had_error = false;

    let mut i = 1;
    while i < argc {
        let arg = match unsafe { get_arg(argv, i) } {
            Some(a) => a,
            None => {
                i += 1;
                continue;
            }
        };

        if !no_more_opts && arg == b"--" {
            no_more_opts = true;
            i += 1;
            continue;
        }

        if !no_more_opts && arg.len() > 1 && arg[0] == b'-' {
            let mut j = 1;
            while j < arg.len() {
                let c = arg[j];
                match c {
                    b'E' => {
                        opts.ere = true;
                        opts.fixed = false;
                    }
                    b'F' => {
                        opts.fixed = true;
                        opts.ere = false;
                    }
                    b'i' => opts.ignore_case = true,
                    b'v' => opts.invert = true,
                    b'c' => opts.count_only = true,
                    b'l' => opts.list_files = true,
                    b'n' => opts.line_numbers = true,
                    b'q' => opts.quiet = true,
                    b's' => opts.suppress_errors = true,
                    b'x' => opts.whole_line = true,
                    b'w' => opts.word = true,
                    b'L' => opts.list_nonmatch = true,
                    b'o' => opts.only_matching = true,
                    b'r' | b'R' => opts.recursive = true,
                    b'H' => with_filename = Some(true),
                    b'h' => with_filename = Some(false),
                    b'e' | b'f' | b'm' | b'A' | b'B' | b'C' => {
                        // Option value: rest of this cluster, else next argument.
                        let val: Option<&[u8]> = if j + 1 < arg.len() {
                            let v = &arg[j + 1..];
                            j = arg.len(); // consume remainder
                            Some(v)
                        } else {
                            i += 1;
                            unsafe { get_arg(argv, i) }
                        };
                        let Some(v) = val else {
                            io::write_str(2, b"grep: option requires an argument\n");
                            return 2;
                        };
                        if c != b'e' && c != b'f' {
                            let Some(n) = crate::sys::parse_u64(v) else {
                                io::write_str(2, b"grep: invalid number\n");
                                return 2;
                            };
                            match c {
                                b'm' => opts.max_count = Some(n),
                                b'A' => opts.after = n,
                                b'B' => opts.before = n,
                                _ => (opts.before, opts.after) = (n, n),
                            }
                            break;
                        }
                        if c == b'e' {
                            split_patterns(v, &mut patterns);
                        } else {
                            let fd = io::open(v, libc::O_RDONLY, 0);
                            if fd < 0 {
                                if !opts.suppress_errors {
                                    io::write_str(2, b"grep: ");
                                    io::write_all(2, v);
                                    io::write_str(2, b": No such file or directory\n");
                                }
                                return 2;
                            }
                            let data = io::read_all(fd);
                            if fd != 0 {
                                io::close(fd);
                            }
                            split_patterns(&data, &mut patterns);
                        }
                        have_pattern_source = true;
                        break; // done with this cluster
                    }
                    _ => {
                        io::write_str(2, b"grep: invalid option -- '");
                        io::write_all(2, &[c]);
                        io::write_str(2, b"'\n");
                        return 2;
                    }
                }
                j += 1;
            }
        } else {
            operands.push(arg);
        }
        i += 1;
    }

    // Determine the pattern source if no -e/-f were given.
    if !have_pattern_source {
        if operands.is_empty() {
            io::write_str(2, b"grep: missing pattern\n");
            return 2;
        }
        let pat = operands.remove(0);
        split_patterns(pat, &mut patterns);
    }

    // Compile patterns. A pattern without special characters is a fixed
    // string. One pattern also gets a prefilter: a literal that every
    // matching line contains.
    let lits: Vec<_> = patterns.iter().map(|p| literal(p, opts.ere)).collect();
    let icase = opts.ignore_case;
    // The literal search folds ASCII only: -i with other characters goes
    // to the regex engine, which folds Unicode.
    let uni_icase = icase && patterns.iter().any(|p| !p.is_ascii());
    let compiled = if opts.fixed && !uni_icase {
        Compiled::Fixed(
            patterns
                .into_iter()
                .map(|p| Finder::new(p, icase))
                .collect(),
        )
    } else if !uni_icase && lits.iter().all(|l| l.1) {
        let pats = lits.iter().map(|l| l.0.clone().unwrap_or_default());
        Compiled::Fixed(pats.map(|p| Finder::new(p, icase)).collect())
    } else {
        let mut progs = Vec::with_capacity(patterns.len());
        let syntax = Syntax {
            ere: opts.ere && !opts.fixed,
            icase: opts.ignore_case,
            translate_escapes: false,
        };
        for p in &patterns {
            // -F: escape the BRE special characters.
            let esc: Vec<u8>;
            let p = if opts.fixed {
                esc = p
                    .iter()
                    .flat_map(|&c| [(b"\\.[*^$".contains(&c), b'\\'), (true, c)])
                    .filter(|e| e.0)
                    .map(|e| e.1)
                    .collect();
                &esc
            } else {
                p
            };
            match Regex::compile(p, syntax) {
                Ok(prog) => progs.push(prog),
                Err(_) => {
                    io::write_str(2, b"grep: invalid regular expression\n");
                    return 2;
                }
            }
        }
        Compiled::Regex(progs)
    };
    let pre = match (&compiled, lits.as_slice()) {
        _ if uni_icase => None,
        (Compiled::Fixed(f), _) if f.len() == 1 && !f[0].needle.is_empty() => {
            Some(Finder::new(f[0].needle.clone(), icase))
        }
        // A one-byte literal is in too many lines to help.
        (Compiled::Regex(_), [(Some(l), _)]) if l.len() > 1 => Some(Finder::new(l.clone(), icase)),
        _ => None,
    };
    let confirmed = matches!(&compiled, Compiled::Fixed(_)) && !opts.word && !opts.whole_line;
    let line_re = pre.is_none()
        && !opts.word
        && !opts.whole_line
        && matches!(&compiled, Compiled::Regex(p) if p.len() == 1);
    let compiled = Matcher {
        compiled,
        pre,
        confirmed,
        line_re,
    };

    let multiple_files = operands.len() > 1;
    let show_name = with_filename.unwrap_or(multiple_files || opts.recursive);
    let mut files: Vec<Vec<u8>> = Vec::new();
    if opts.recursive && operands.is_empty() {
        walk(b"", &mut files);
    }
    for &f in &operands {
        if opts.recursive && is_dir(f, true) {
            walk(f, &mut files);
        } else {
            files.push(f.to_vec());
        }
    }

    let mut found_any = false;

    if operands.is_empty() && !opts.recursive {
        // stdin
        let r = process_source(
            0,
            b"(standard input)",
            show_name,
            &compiled,
            &opts,
            &mut found_any,
        );
        if r {
            found_any = true;
        }
    } else {
        for f in &files {
            let f = &f[..];
            let is_stdin = f == b"-";
            let fd = if is_stdin {
                0
            } else {
                io::open(f, libc::O_RDONLY, 0)
            };
            if fd < 0 {
                if !opts.suppress_errors {
                    io::write_str(2, b"grep: ");
                    io::write_all(2, f);
                    io::write_str(2, b": No such file or directory\n");
                }
                had_error = true;
                continue;
            }
            let name: &[u8] = if is_stdin { b"(standard input)" } else { f };
            let r = process_source(fd, name, show_name, &compiled, &opts, &mut found_any);
            if fd != 0 {
                io::close(fd);
            }
            if r {
                found_any = true;
            }
        }
    }

    if had_error {
        2
    } else if found_any {
        0
    } else {
        1
    }
}

/// Buffered standard output.
struct Out(Vec<u8>);

impl Out {
    fn put(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
        if self.0.len() >= 1 << 16 {
            self.flush();
        }
    }

    fn num(&mut self, n: u64) {
        let mut buf = [0u8; 20];
        self.put(crate::sys::format_u64(n, &mut buf));
    }

    fn flush(&mut self) {
        io::write_all(1, &self.0);
        self.0.clear();
    }
}

fn count_nl(data: &[u8]) -> u64 {
    data.iter().filter(|&&b| b == b'\n').count() as u64
}

/// End of the line that holds `from` (the index of its newline, or the end).
fn line_end(data: &[u8], from: usize) -> usize {
    scan(data, from, 0, b'\n').unwrap_or(data.len())
}

/// Counters and output of one input source.
struct State {
    out: Out,
    count: u64,
    line_no: u64,
    any: bool,
    /// Context (-A/-B/-C): the number of the last line written (0: none),
    /// and the after-context lines still to write.
    last_out: u64,
    after_left: u64,
}

/// Write one output line. `sep` is ':' for a selected line, '-' for a
/// context line. With context, a gap in the line numbers writes "--".
#[allow(clippy::too_many_arguments)]
fn put_line(
    st: &mut State,
    name: &[u8],
    show_name: bool,
    opts: &Opts,
    sep: u8,
    no: u64,
    text: &[u8],
) {
    if opts.before + opts.after > 0 && !opts.only_matching {
        if st.last_out != 0 && no > st.last_out + 1 {
            st.out.put(b"--\n");
        }
        st.last_out = no;
    }
    if show_name {
        st.out.put(name);
        st.out.put(&[sep]);
    }
    if opts.line_numbers {
        st.out.num(no);
        st.out.put(&[sep]);
    }
    st.out.put(text);
    st.out.put(b"\n");
}

/// For -o and -w: whether the match at `s..e` obeys -x and -w.
fn bounds_ok(line: &[u8], s: usize, e: usize, opts: &Opts) -> bool {
    if opts.whole_line {
        return s == 0 && e == line.len();
    }
    !opts.word || ((s == 0 || !is_word(line[s - 1])) && (e == line.len() || !is_word(line[e])))
}

/// Search the lines in `data`. Returns true when -l can stop reading.
fn search(
    data: &[u8],
    m: &Matcher,
    opts: &Opts,
    name: &[u8],
    show_name: bool,
    st: &mut State,
) -> bool {
    let ctx = opts.before + opts.after > 0;
    let max_hit = |st: &State| opts.max_count.is_some_and(|m| st.count >= m);
    let mut pos = 0;
    while pos < data.len() {
        if max_hit(st) && st.after_left == 0 {
            return true;
        }
        // Without -v, go straight to the next line that holds the literal.
        // Without -v, go straight to the next line that may match: by its
        // literal, or by running the regex over many lines.
        let seek = match (&m.pre, &m.compiled) {
            _ if opts.invert || ctx => None,
            (Some(f), _) => Some(f.find(data, pos).map(|s| (s, m.confirmed))),
            (None, Compiled::Regex(p)) if m.line_re => Some(p[0].find_line(data, pos)),
            _ => None,
        };
        let (start, found, sure) = match seek {
            Some(Some((s, sure))) => {
                let skip = &data[pos..s];
                let ls = skip
                    .iter()
                    .rposition(|&b| b == b'\n')
                    .map_or(pos, |i| pos + i + 1);
                if opts.line_numbers {
                    st.line_no += count_nl(&data[pos..ls]);
                }
                (ls, true, sure)
            }
            Some(None) => {
                if opts.line_numbers {
                    st.line_no += count_nl(&data[pos..]);
                }
                break;
            }
            None => (pos, false, false),
        };
        let end = line_end(data, start);
        let line = &data[start..end];
        st.line_no += 1;
        pos = end + 1;

        let hit = sure || m.matches(line, opts, found && m.pre.is_some());
        if hit == opts.invert {
            if st.after_left > 0 {
                st.after_left -= 1;
                put_line(st, name, show_name, opts, b'-', st.line_no, line);
            }
            continue;
        }
        if max_hit(st) {
            return true;
        }
        st.any = true;
        st.count += 1;

        if opts.quiet {
            // Match found: exit immediately with success.
            io::exit(0);
        }
        if opts.list_files || opts.list_nonmatch {
            return true;
        }
        if opts.count_only {
            continue;
        }
        if opts.only_matching {
            let mut from = 0;
            while let Some((s, e)) = m.find_at(line, from, opts).filter(|_| !opts.invert) {
                if e > s {
                    put_line(st, name, show_name, opts, b':', st.line_no, &line[s..e]);
                }
                from = if e > s { e } else { s + 1 };
                if from > line.len() {
                    break;
                }
            }
            continue;
        }
        // Before-context: the lines just above, not yet written. With
        // context the block is the whole input (see process_source).
        let k = opts.before.min(st.line_no - 1 - st.last_out);
        let mut s = start;
        let mut above = Vec::new();
        for _ in 0..k {
            let e = s - 1;
            s = data[..e]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |i| i + 1);
            above.push((s, e));
        }
        for (n, &(s, e)) in above.iter().rev().enumerate() {
            put_line(
                st,
                name,
                show_name,
                opts,
                b'-',
                st.line_no - k + n as u64,
                &data[s..e],
            );
        }
        put_line(st, name, show_name, opts, b':', st.line_no, line);
        st.after_left = opts.after;
    }

    false
}

/// Process one input source. Returns true if any line was selected.
///
/// Reads in blocks (as ripgrep does): the complete lines of each block are
/// searched and the last partial line moves to the next block.
/// Handles -q (immediate exit), -l, -c and normal line output.
fn process_source(
    fd: i32,
    name: &[u8],
    show_name: bool,
    m: &Matcher,
    opts: &Opts,
    found_any: &mut bool,
) -> bool {
    const BLOCK: usize = 1 << 18;
    let mut st = State {
        out: Out(Vec::new()),
        count: 0,
        line_no: 0,
        any: false,
        last_out: 0,
        after_left: 0,
    };
    let mut buf: Vec<u8> = Vec::with_capacity(BLOCK);
    let mut eof = false;
    while !eof {
        // Grow the buffer only when one line does not fit.
        if buf.capacity() - buf.len() < BLOCK / 4 {
            buf.reserve(BLOCK);
        }
        let spare = buf.spare_capacity_mut();
        let n = unsafe { libc::read(fd, spare.as_mut_ptr() as *mut libc::c_void, spare.len()) };
        if n > 0 {
            unsafe { buf.set_len(buf.len() + n as usize) };
        } else {
            eof = true;
        }
        // Context lines may be far back: search the whole input at once.
        if !eof && opts.before > 0 {
            continue;
        }
        let done = if eof {
            buf.len()
        } else {
            match buf.iter().rposition(|&b| b == b'\n') {
                Some(i) => i + 1,
                None => continue,
            }
        };
        if search(&buf[..done], m, opts, name, show_name, &mut st) {
            break;
        }
        buf.drain(..done);
    }
    // -L selects the files without a match.
    let selected = st.any != opts.list_nonmatch;
    if selected {
        *found_any = true;
    }

    let out = &mut st.out;
    if !opts.quiet {
        if opts.list_files || opts.list_nonmatch {
            if selected {
                out.put(name);
                out.put(b"\n");
            }
        } else if opts.count_only {
            if show_name {
                out.put(name);
                out.put(b":");
            }
            out.num(st.count);
            out.put(b"\n");
        }
    }
    out.flush();

    selected
}

fn is_dir(p: &[u8], follow: bool) -> bool {
    let mut st = io::stat_zeroed();
    let r = if follow {
        io::stat(p, &mut st)
    } else {
        io::lstat(p, &mut st)
    };
    r == 0 && (st.st_mode as u32 & libc::S_IFMT as u32) == libc::S_IFDIR as u32
}

/// -r: add the files under `dir` to `out` ("" is the current directory,
/// whose files get no "./" prefix). Links to directories are not followed.
fn walk(dir: &[u8], out: &mut Vec<Vec<u8>>) {
    let d = io::opendir(if dir.is_empty() { b"." } else { dir });
    if d.is_null() {
        return;
    }
    loop {
        let e = io::readdir(d);
        if e.is_null() {
            break;
        }
        let name = unsafe { io::cstr_to_slice((*e).d_name.as_ptr() as *const u8) };
        if name == b"." || name == b".." {
            continue;
        }
        let mut p = dir.to_vec();
        if !p.is_empty() && !p.ends_with(b"/") {
            p.push(b'/');
        }
        p.extend_from_slice(name);
        if is_dir(&p, false) {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
    io::closedir(d);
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
            "armybox_grep_test_{}_{}",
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
    fn test_grep_basic() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let dir = setup();
        let file = dir.join("test.txt");
        fs::write(&file, "hello world\nfoo bar\nhello again\n").unwrap();

        let output = Command::new(&armybox)
            .args(["grep", "hello", file.to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("hello"));
        assert!(lines[1].contains("hello"));
        cleanup(&dir);
    }

    #[test]
    fn test_grep_line_numbers() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let dir = setup();
        let file = dir.join("test.txt");
        fs::write(&file, "one\ntwo\nthree\ntwo again\n").unwrap();

        let output = Command::new(&armybox)
            .args(["grep", "-n", "two", file.to_str().unwrap()])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("2:two"));
        assert!(stdout.contains("4:two again"));
        cleanup(&dir);
    }

    #[test]
    fn test_grep_count() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["grep", "-c", "test"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin
                .write_all(b"test one\nno match\ntest two\ntest three\n")
                .unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout.trim(), "3");
    }

    #[test]
    fn test_grep_invert() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["grep", "-v", "skip"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin
                .write_all(b"keep this\nskip this\nkeep that\n")
                .unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines, vec!["keep this", "keep that"]);
    }

    #[test]
    fn test_grep_ignore_case() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["grep", "-i", "hello"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"Hello World\nHELLO\nhello\nhi\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = std::string::String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn test_grep_no_match() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        let mut child = Command::new(&armybox)
            .args(["grep", "notfound"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"some text\nother text\n").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1)); // No match returns 1
    }
}
