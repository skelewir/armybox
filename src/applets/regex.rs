//! Shared BRE/ERE regex engine for `grep` and `sed`.
//!
//! A self-contained, `#[no_std]` (alloc) regex engine supporting POSIX Basic
//! Regular Expressions (BRE, default) and Extended Regular Expressions (ERE).
//! It is a capture-capable bytecode VM: the same compiled program serves both
//! grep's boolean search (with `-w` word and `-x` whole-line match modes) and
//! sed's leftmost search with capture-group spans (for `\1`..`\9` and `&` in
//! the replacement).
//!
//! The matcher is an **iterative priority-thread Pike VM** (a Thompson NFA
//! simulation with capture tracking). It runs in `O(program × text)` time and
//! `O(program)` space with no recursion whose depth is tied to the input
//! length, so it cannot overflow the stack on a very long line and has no
//! exponential-backtracking blow-up. Threads are kept in strict backtracking
//! priority order — the higher-priority alternative / greedy-repeat branch is
//! explored first, and the first thread to reach `Match` wins — which
//! reproduces the exact leftmost-greedy submatch results of a classic
//! backtracker (as opposed to POSIX leftmost-longest, which would differ on
//! e.g. `a|ab` against "ab"). Empty-loop safety (`\(a*\)*`) comes from a
//! per-input-position dedup set: each program counter is added to the thread
//! list at most once per position, so nullable stars terminate.
//!
//! Patterns are UTF-8: `.` and bracket expressions match whole characters
//! (compiled to UTF-8 byte sequences), and `-i` folds the case of ASCII,
//! Latin, Greek, Cyrillic and Armenian letters. grep's yes/no match runs on
//! a lazy DFA built from the same program (see `dfa_match`, `find_line`);
//! sed's captures and grep `-w` use the Pike VM.
//!
//! Hardening (all covered by the grep/sed test suites):
//!   * `{n,m}` counts are capped at [`RE_DUP_MAX`] with a compile *error* (never
//!     a panic) on overflow or inverted bounds, and a [`MAX_PROG_LEN`] backstop
//!     on total interval-expanded program size.
//!   * A parser nesting cap ([`MAX_NEST`]) bounds group depth.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

// ---------------------------------------------------------------------------
// Resource limits
// ---------------------------------------------------------------------------

/// POSIX RE_DUP_MAX: maximum permitted count in a `{n,m}` interval.
const RE_DUP_MAX: usize = 32767;
/// Backstop cap on the total number of compiled VM instructions. Interval
/// expansion multiplies instruction counts, so nested bounds are capped here
/// even when each individual bound is within `RE_DUP_MAX`.
const MAX_PROG_LEN: usize = 1 << 20;
/// Maximum parser nesting depth for groups (parse-error backstop).
const MAX_NEST: usize = 1000;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Regex dialect / flags selected at compile time.
#[derive(Clone, Copy)]
pub(crate) struct Syntax {
    /// Extended Regular Expressions (`-E`/`-r`) when true; Basic otherwise.
    pub ere: bool,
    /// Case-insensitive matching.
    pub icase: bool,
    /// Translate `\n`/`\t`/`\r` in the pattern to the control byte (sed) rather
    /// than to the literal following character (grep). This is the one behavior
    /// that genuinely differs between the two callers.
    pub translate_escapes: bool,
}

/// A successful match: the overall span (slots 0/1) plus capture-group spans.
pub(crate) struct Captures {
    slots: Vec<Option<usize>>,
}

impl Captures {
    /// Start offset of the overall match.
    pub fn start(&self) -> usize {
        self.slots[0].unwrap()
    }
    /// End offset (exclusive) of the overall match.
    pub fn end(&self) -> usize {
        self.slots[1].unwrap()
    }
    /// The overall matched slice (`&` in a sed replacement).
    pub fn whole<'t>(&self, text: &'t [u8]) -> &'t [u8] {
        &text[self.start()..self.end()]
    }
    /// The slice captured by group `n` (`\n` in a sed replacement), if any.
    /// Group `0` is the whole match.
    pub fn group<'t>(&self, n: usize, text: &'t [u8]) -> Option<&'t [u8]> {
        let i = 2 * n;
        if i + 1 < self.slots.len() {
            if let (Some(s), Some(e)) = (self.slots[i], self.slots[i + 1]) {
                return Some(&text[s..e]);
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum Ast {
    Empty,
    /// One Unicode character (code point).
    Lit(u32),
    /// A byte that is not valid UTF-8 in the pattern.
    Byte(u8),
    /// Any character except newline.
    Any,
    /// Code point ranges, raw (invalid UTF-8) bytes, negate flag.
    Class(Vec<(u32, u32)>, Vec<u8>, bool),
    Start,
    End,
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Group(usize, Box<Ast>),
    Star(Box<Ast>),
    Plus(Box<Ast>),
    Quest(Box<Ast>),
    Repeat(Box<Ast>, usize, Option<usize>),
}

// ---------------------------------------------------------------------------
// Token helpers (BRE/ERE dialect differences)
// ---------------------------------------------------------------------------

fn is_alt_op(b: &[u8], p: usize, ere: bool) -> bool {
    p < b.len()
        && ((ere && b[p] == b'|') || (!ere && b[p] == b'\\' && p + 1 < b.len() && b[p + 1] == b'|'))
}

fn is_group_close(b: &[u8], p: usize, ere: bool) -> bool {
    p < b.len()
        && ((ere && b[p] == b')') || (!ere && b[p] == b'\\' && p + 1 < b.len() && b[p + 1] == b')'))
}

fn is_group_open(b: &[u8], p: usize, ere: bool) -> bool {
    p < b.len()
        && ((ere && b[p] == b'(') || (!ere && b[p] == b'\\' && p + 1 < b.len() && b[p + 1] == b'('))
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser<'a> {
    b: &'a [u8],
    pos: usize,
    ere: bool,
    translate: bool,
    gc: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn alt(&mut self) -> Result<Ast, ()> {
        let mut br: Vec<Ast> = Vec::new();
        br.push(self.concat()?);
        while is_alt_op(self.b, self.pos, self.ere) {
            self.pos += if self.ere { 1 } else { 2 };
            br.push(self.concat()?);
        }
        Ok(if br.len() == 1 {
            br.pop().unwrap()
        } else {
            Ast::Alt(br)
        })
    }

    /// End-of-branch context for a `$` anchor in BRE: end of pattern, or
    /// immediately before `\)` / `\|`.
    fn bre_dollar_is_anchor(&self) -> bool {
        let nx = self.pos + 1;
        nx >= self.b.len() || is_alt_op(self.b, nx, false) || is_group_close(self.b, nx, false)
    }

    fn concat(&mut self) -> Result<Ast, ()> {
        let mut items: Vec<Ast> = Vec::new();
        let mut first = true;
        while self.pos < self.b.len()
            && !is_alt_op(self.b, self.pos, self.ere)
            && !is_group_close(self.b, self.pos, self.ere)
        {
            let c = self.b[self.pos];
            // '^' anchor: always in ERE; only at branch start in BRE.
            if c == b'^' && (self.ere || first) {
                self.pos += 1;
                items.push(Ast::Start);
                first = false;
                continue;
            }
            // '$' anchor: always in ERE; only at branch end in BRE.
            if c == b'$' && (self.ere || self.bre_dollar_is_anchor()) {
                self.pos += 1;
                items.push(Ast::End);
                first = false;
                continue;
            }
            let a = self.atom()?;
            let a = self.quant(a)?;
            items.push(a);
            first = false;
        }
        Ok(if items.is_empty() {
            Ast::Empty
        } else if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Ast::Concat(items)
        })
    }

    fn atom(&mut self) -> Result<Ast, ()> {
        let b = self.b;
        if is_group_open(b, self.pos, self.ere) {
            self.pos += if self.ere { 1 } else { 2 };
            self.depth += 1;
            if self.depth > MAX_NEST {
                return Err(());
            }
            self.gc += 1;
            let idx = self.gc;
            let inner = self.alt()?;
            if is_group_close(b, self.pos, self.ere) {
                self.pos += if self.ere { 1 } else { 2 };
            } else {
                // Unterminated group: `\(` (BRE) or `(` (ERE) with no close.
                return Err(());
            }
            self.depth -= 1;
            return Ok(Ast::Group(idx, Box::new(inner)));
        }
        let c = b[self.pos];
        if c == b'.' {
            self.pos += 1;
            return Ok(Ast::Any);
        }
        if c == b'[' {
            return self.class();
        }
        if c == b'\\' {
            if self.pos + 1 < b.len() {
                self.pos += 1;
                if self.translate {
                    let ch = match b[self.pos] {
                        b'n' => Some(b'\n'),
                        b't' => Some(b'\t'),
                        b'r' => Some(b'\r'),
                        _ => None,
                    };
                    if let Some(ch) = ch {
                        self.pos += 1;
                        return Ok(Ast::Lit(ch as u32));
                    }
                }
                return Ok(self.char_atom());
            }
            // Trailing backslash: literal backslash.
            self.pos += 1;
            return Ok(Ast::Lit(b'\\' as u32));
        }
        Ok(self.char_atom())
    }

    /// The character at the cursor: a code point, or a raw byte when the
    /// pattern is not valid UTF-8 there.
    fn char_atom(&mut self) -> Ast {
        match decode(self.b, self.pos) {
            Some((cp, n)) => {
                self.pos += n;
                Ast::Lit(cp)
            }
            None => {
                self.pos += 1;
                Ast::Byte(self.b[self.pos - 1])
            }
        }
    }

    fn quant(&mut self, mut a: Ast) -> Result<Ast, ()> {
        loop {
            if self.pos >= self.b.len() {
                break;
            }
            let c = self.b[self.pos];
            if c == b'*' {
                self.pos += 1;
                a = Ast::Star(Box::new(a));
                continue;
            }
            if self.ere {
                if c == b'+' {
                    self.pos += 1;
                    a = Ast::Plus(Box::new(a));
                    continue;
                }
                if c == b'?' {
                    self.pos += 1;
                    a = Ast::Quest(Box::new(a));
                    continue;
                }
                if c == b'{' {
                    if let Some((mn, mx)) = self.interval(self.pos + 1, false)? {
                        a = Ast::Repeat(Box::new(a), mn, mx);
                        continue;
                    }
                }
            } else if c == b'\\' && self.pos + 1 < self.b.len() {
                let nx = self.b[self.pos + 1];
                if nx == b'+' {
                    self.pos += 2;
                    a = Ast::Plus(Box::new(a));
                    continue;
                }
                if nx == b'?' {
                    self.pos += 2;
                    a = Ast::Quest(Box::new(a));
                    continue;
                }
                if nx == b'{' {
                    if let Some((mn, mx)) = self.interval(self.pos + 2, true)? {
                        a = Ast::Repeat(Box::new(a), mn, mx);
                        continue;
                    }
                }
            }
            break;
        }
        Ok(a)
    }

    /// Parse a `{n}` / `{n,}` / `{n,m}` interval starting at `start`.
    /// `Ok(None)` means "not a well-formed interval here" (treat `{` literally);
    /// `Err(())` means a syntactically-present interval with an illegal bound
    /// (overflow / count > RE_DUP_MAX / n > m).
    fn interval(&mut self, start: usize, bre: bool) -> Result<Option<(usize, Option<usize>)>, ()> {
        let b = self.b;
        let mut p = start;
        let mut mn: usize = 0;
        let mut mn_overflow = false;
        let mut got = false;
        while p < b.len() && b[p].is_ascii_digit() {
            mn = mn.saturating_mul(10).saturating_add((b[p] - b'0') as usize);
            if mn > RE_DUP_MAX {
                mn_overflow = true;
            }
            p += 1;
            got = true;
        }
        if !got {
            return Ok(None);
        }
        let mut mx_overflow = false;
        let mx;
        if p < b.len() && b[p] == b',' {
            p += 1;
            if p < b.len() && b[p].is_ascii_digit() {
                let mut m: usize = 0;
                while p < b.len() && b[p].is_ascii_digit() {
                    m = m.saturating_mul(10).saturating_add((b[p] - b'0') as usize);
                    if m > RE_DUP_MAX {
                        mx_overflow = true;
                    }
                    p += 1;
                }
                mx = Some(m);
            } else {
                mx = None;
            }
        } else {
            mx = Some(mn);
        }
        // Require the closing brace before deciding this is an interval at all.
        if bre {
            if p + 1 < b.len() && b[p] == b'\\' && b[p + 1] == b'}' {
                p += 2;
            } else {
                return Ok(None);
            }
        } else if p < b.len() && b[p] == b'}' {
            p += 1;
        } else {
            return Ok(None);
        }
        // Syntactically an interval: now validate the bounds.
        if mn_overflow || mx_overflow {
            return Err(());
        }
        if let Some(m) = mx {
            if mn > m {
                return Err(());
            }
        }
        self.pos = p;
        Ok(Some((mn, mx)))
    }

    fn class(&mut self) -> Result<Ast, ()> {
        // Consume '['.
        self.pos += 1;
        let mut negate = false;
        if self.b.get(self.pos).copied() == Some(b'^') {
            negate = true;
            self.pos += 1;
        }
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        let mut raw: Vec<u8> = Vec::new();

        let mut first = true;
        loop {
            let c = match self.b.get(self.pos).copied() {
                Some(c) => c,
                None => return Err(()), // unterminated
            };
            if c == b']' && !first {
                self.pos += 1;
                break;
            }
            first = false;

            // [:class:], [.x.] and [=x=].
            if c == b'[' && matches!(self.b.get(self.pos + 1), Some(b':' | b'.' | b'=')) {
                let delim = self.b[self.pos + 1];
                let start = self.pos + 2;
                let mut k = start;
                while k + 1 < self.b.len() && !(self.b[k] == delim && self.b[k + 1] == b']') {
                    k += 1;
                }
                if k + 1 >= self.b.len() {
                    return Err(());
                }
                let inner = &self.b[start..k];
                if delim == b':' {
                    named_class(&mut ranges, inner)?;
                } else {
                    // Collating / equivalence: take the enclosed characters.
                    let mut p = 0;
                    while p < inner.len() {
                        match decode(inner, p) {
                            Some((cp, n)) => {
                                ranges.push((cp, cp));
                                p += n;
                            }
                            None => {
                                raw.push(inner[p]);
                                p += 1;
                            }
                        }
                    }
                }
                self.pos = k + 2;
                continue;
            }

            let lo = self.class_char();
            // Range a-z (only when '-' is not the last char before ']').
            if self.b.get(self.pos) == Some(&b'-')
                && !matches!(self.b.get(self.pos + 1), Some(b']') | None)
            {
                self.pos += 1;
                let hi = self.class_char();
                match (lo, hi) {
                    (Ok(l), Ok(h)) if l <= h => ranges.push((l, h)),
                    // Invalid range: take the three characters literally.
                    _ => {
                        for e in [lo, Ok(b'-' as u32), hi] {
                            match e {
                                Ok(cp) => ranges.push((cp, cp)),
                                Err(b) => raw.push(b),
                            }
                        }
                    }
                }
                continue;
            }
            match lo {
                Ok(cp) => ranges.push((cp, cp)),
                Err(b) => raw.push(b),
            }
        }
        Ok(Ast::Class(ranges, raw, negate))
    }

    /// One bracket-expression character: Ok(code point) or Err(raw byte).
    fn class_char(&mut self) -> Result<u32, u8> {
        match decode(self.b, self.pos) {
            Some((cp, n)) => {
                self.pos += n;
                Ok(cp)
            }
            None => {
                self.pos += 1;
                Err(self.b[self.pos - 1])
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Unicode: UTF-8, case folding, named classes
// ---------------------------------------------------------------------------

/// The UTF-8 character at `b[p..]`: (code point, length), or None when the
/// bytes there are not valid UTF-8.
fn decode(b: &[u8], p: usize) -> Option<(u32, usize)> {
    let c0 = *b.get(p)? as u32;
    let (n, min, mut cp) = match c0 {
        0..=0x7F => return Some((c0, 1)),
        0xC2..=0xDF => (2, 0x80, c0 & 0x1F),
        0xE0..=0xEF => (3, 0x800, c0 & 0x0F),
        0xF0..=0xF4 => (4, 0x10000, c0 & 0x07),
        _ => return None,
    };
    for i in 1..n {
        let c = *b.get(p + i)?;
        if c & 0xC0 != 0x80 {
            return None;
        }
        cp = (cp << 6) | (c & 0x3F) as u32;
    }
    if cp < min || cp > 0x10FFFF || (0xD800..=0xDFFF).contains(&cp) {
        return None;
    }
    Some((cp, n))
}

fn encode(cp: u32, out: &mut [u8; 4]) -> usize {
    match cp {
        0..=0x7F => {
            out[0] = cp as u8;
            1
        }
        0x80..=0x7FF => {
            out[0] = 0xC0 | (cp >> 6) as u8;
            out[1] = 0x80 | (cp & 0x3F) as u8;
            2
        }
        0x800..=0xFFFF => {
            out[0] = 0xE0 | (cp >> 12) as u8;
            out[1] = 0x80 | ((cp >> 6) & 0x3F) as u8;
            out[2] = 0x80 | (cp & 0x3F) as u8;
            3
        }
        _ => {
            out[0] = 0xF0 | (cp >> 18) as u8;
            out[1] = 0x80 | ((cp >> 12) & 0x3F) as u8;
            out[2] = 0x80 | ((cp >> 6) & 0x3F) as u8;
            out[3] = 0x80 | (cp & 0x3F) as u8;
            4
        }
    }
}

/// The other case of a character (simple case folding), or the character
/// itself. Covers ASCII, Latin-1, Latin Extended-A and Additional, Greek,
/// Cyrillic and Armenian.
fn fold(c: u32) -> u32 {
    let pair = |c: u32, upper_odd: bool| {
        if (c & 1 == 1) == upper_odd {
            c + 1
        } else {
            c - 1
        }
    };
    match c {
        0x41..=0x5A | 0xC0..=0xD6 | 0xD8..=0xDE => c + 32,
        0x61..=0x7A | 0xE0..=0xF6 | 0xF8..=0xFE => c - 32,
        0xFF => 0x178,
        0x178 => 0xFF,
        0x100..=0x12F | 0x132..=0x137 | 0x14A..=0x177 => pair(c, false),
        0x139..=0x148 | 0x179..=0x17E => pair(c, true),
        0x386 => 0x3AC,
        0x3AC => 0x386,
        0x388..=0x38A => c + 37,
        0x3AD..=0x3AF => c - 37,
        0x38C => 0x3CC,
        0x3CC => 0x38C,
        0x38E | 0x38F => c + 63,
        0x3CD | 0x3CE => c - 63,
        0x391..=0x3A1 | 0x3A3..=0x3AB => c + 32,
        0x3B1..=0x3C1 | 0x3C3..=0x3CB => c - 32,
        0x400..=0x40F => c + 80,
        0x450..=0x45F => c - 80,
        0x410..=0x42F => c + 32,
        0x430..=0x44F => c - 32,
        0x460..=0x481 | 0x48A..=0x4BF | 0x4D0..=0x52F => pair(c, false),
        0x4C0 => 0x4CF,
        0x4CF => 0x4C0,
        0x4C1..=0x4CE => pair(c, true),
        0x531..=0x556 => c + 48,
        0x561..=0x586 => c - 48,
        0x1E00..=0x1E95 | 0x1EA0..=0x1EFF => pair(c, false),
        _ => c,
    }
}

/// All characters that have another case lie below this.
const FOLD_END: u32 = 0x1F00;

fn is_upper(c: u32) -> bool {
    let f = fold(c);
    // The upper case has the lower code point, except for Ÿ and ÿ.
    f != c && ((c < f) != (c == 0x178 || c == 0xFF))
}

fn is_lower(c: u32) -> bool {
    fold(c) != c && !is_upper(c)
}

/// Push the ranges of character class `name` (ASCII exactly; common
/// non-ASCII characters approximately).
fn named_class(out: &mut Vec<(u32, u32)>, name: &[u8]) -> Result<(), ()> {
    let ascii: fn(u8) -> bool = match name {
        b"alpha" => |c| c.is_ascii_alphabetic(),
        b"digit" => |c| c.is_ascii_digit(),
        b"alnum" => |c| c.is_ascii_alphanumeric(),
        b"upper" => |c| c.is_ascii_uppercase(),
        b"lower" => |c| c.is_ascii_lowercase(),
        b"space" => |c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c),
        b"blank" => |c| c == b' ' || c == b'\t',
        b"punct" => |c| c.is_ascii_punctuation(),
        b"cntrl" => |c| c.is_ascii_control(),
        b"graph" => |c| c.is_ascii_graphic(),
        b"print" => |c| c.is_ascii_graphic() || c == b' ',
        b"xdigit" => |c| c.is_ascii_hexdigit(),
        _ => return Err(()),
    };
    for c in 0..128u8 {
        if ascii(c) {
            out.push((c as u32, c as u32));
        }
    }
    const SPACE: &[(u32, u32)] = &[
        (0x85, 0x85),
        (0xA0, 0xA0),
        (0x1680, 0x1680),
        (0x2000, 0x200A),
        (0x2028, 0x2029),
        (0x202F, 0x202F),
        (0x205F, 0x205F),
        (0x3000, 0x3000),
    ];
    const PUNCT: &[(u32, u32)] = &[
        (0xA1, 0xA9),
        (0xAB, 0xB4),
        (0xB6, 0xB9),
        (0xBB, 0xBF),
        (0xD7, 0xD7),
        (0xF7, 0xF7),
        (0x2010, 0x2027),
        (0x2030, 0x205E),
        (0x3001, 0x3003),
        (0x3008, 0x3011),
    ];
    const LETTER: &[(u32, u32)] = &[
        (0xAA, 0xAA),
        (0xB5, 0xB5),
        (0xBA, 0xBA),
        (0xC0, 0xD6),
        (0xD8, 0xF6),
        (0xF8, 0x2BF),
        (0x370, 0x3FF),
        (0x400, 0x52F),
        (0x531, 0x587),
        (0x5D0, 0x5EA),
        (0x620, 0x64A),
        (0x1E00, 0x1FFF),
        (0x3040, 0x30FF),
        (0x4E00, 0x9FFF),
        (0xAC00, 0xD7A3),
    ];
    let mut cased = |pred: fn(u32) -> bool| {
        for c in 0x80..FOLD_END {
            if pred(c) {
                out.push((c, c));
            }
        }
    };
    match name {
        b"alpha" | b"alnum" => out.extend_from_slice(LETTER),
        b"upper" => cased(is_upper),
        b"lower" => cased(is_lower),
        b"space" => out.extend_from_slice(SPACE),
        b"blank" => out.extend_from_slice(&SPACE[2..]),
        b"punct" => out.extend_from_slice(PUNCT),
        b"cntrl" => out.push((0x80, 0x9F)),
        b"graph" | b"print" => {
            // Everything from U+00A1 except the space characters.
            let mut lo = 0xA1;
            for &(a, b) in &SPACE[2..] {
                out.push((lo, a - 1));
                lo = b + 1;
            }
            out.push((lo, 0x10FFFF));
        }
        _ => {}
    }
    Ok(())
}

/// Sort and merge ranges.
fn normalize(r: &mut Vec<(u32, u32)>) {
    r.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(r.len());
    for &(a, b) in r.iter() {
        match out.last_mut() {
            Some(l) if a <= l.1.saturating_add(1) => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    *r = out;
}

/// The byte sequences (one byte range per position) that encode exactly
/// the code points in `lo..=hi` in UTF-8. Same method as RE2 and Rust's
/// regex: split the range until each part has one encoded length and
/// each byte position covers a full range of continuation bytes.
fn utf8_seqs(lo: u32, hi: u32, out: &mut Vec<Vec<(u8, u8)>>) {
    if lo > hi {
        return;
    }
    // Surrogates are not characters.
    if lo <= 0xDFFF && hi >= 0xD800 {
        if lo < 0xD800 {
            utf8_seqs(lo, 0xD7FF, out);
        }
        if hi > 0xDFFF {
            utf8_seqs(0xE000, hi, out);
        }
        return;
    }
    for max in [0x7F, 0x7FF, 0xFFFF] {
        if lo <= max && max < hi {
            utf8_seqs(lo, max, out);
            utf8_seqs(max + 1, hi, out);
            return;
        }
    }
    for i in 1..4 {
        let m = (1u32 << (6 * i)) - 1;
        if lo & !m != hi & !m {
            if lo & m != 0 {
                utf8_seqs(lo, lo | m, out);
                utf8_seqs((lo | m) + 1, hi, out);
                return;
            }
            if hi & m != m {
                utf8_seqs(lo, (hi & !m) - 1, out);
                utf8_seqs(hi & !m, hi, out);
                return;
            }
        }
    }
    let (mut a, mut b) = ([0u8; 4], [0u8; 4]);
    let n = encode(lo, &mut a);
    encode(hi, &mut b);
    out.push((0..n).map(|i| (a[i], b[i])).collect());
}

/// The byte sequences of a class, after case folding and negation.
fn class_seqs(ranges: &[(u32, u32)], raw: &[u8], neg: bool, icase: bool) -> Vec<Vec<(u8, u8)>> {
    let mut r = ranges.to_vec();
    if icase {
        for c in 0..FOLD_END {
            let f = fold(c);
            if f != c && ranges.iter().any(|&(a, b)| a <= c && c <= b) {
                r.push((f, f));
            }
        }
    }
    normalize(&mut r);
    if neg {
        // Everything else except newline; invalid bytes never match.
        let mut lo = 0;
        let mut inv = Vec::new();
        for &(a, b) in r.iter().chain(&[(b'\n' as u32, b'\n' as u32)]) {
            if a > lo {
                inv.push((lo, a - 1));
            }
            lo = lo.max(b + 1);
        }
        inv.push((lo, 0x10FFFF));
        r = inv;
        normalize(&mut r);
    }
    let mut seqs = Vec::new();
    for &(a, b) in &r {
        utf8_seqs(a, b, &mut seqs);
    }
    if !neg {
        seqs.extend(raw.iter().map(|&b| vec![(b, b)]));
    }
    seqs
}

// ---------------------------------------------------------------------------
// Compiled program (Pike VM instructions)
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum Inst {
    /// Consume one byte in lo..=hi.
    Range(u8, u8),
    Save(usize),
    Jmp(usize),
    Split(usize, usize),
    Start,
    End,
    Match,
}

/// Emit alternatives of byte sequences.
fn emit_seqs(seqs: &[Vec<(u8, u8)>], prog: &mut Vec<Inst>) {
    if seqs.is_empty() {
        prog.push(Inst::Range(1, 0)); // matches nothing
        return;
    }
    let mut jmps: Vec<usize> = Vec::new();
    for (i, s) in seqs.iter().enumerate() {
        let last = i + 1 == seqs.len();
        let sp = prog.len();
        if !last {
            prog.push(Inst::Split(0, 0));
        }
        for &(lo, hi) in s {
            prog.push(Inst::Range(lo, hi));
        }
        if !last {
            jmps.push(prog.len());
            prog.push(Inst::Jmp(0));
            prog[sp] = Inst::Split(sp + 1, prog.len());
        }
    }
    let end = prog.len();
    for jp in jmps {
        prog[jp] = Inst::Jmp(end);
    }
}

fn emit(ast: &Ast, prog: &mut Vec<Inst>, icase: bool) {
    // Stop growing the program once the cap is exceeded; `compile` turns the
    // oversize program into a compile error.
    if prog.len() > MAX_PROG_LEN {
        return;
    }
    match ast {
        Ast::Empty => {}
        Ast::Lit(c) => {
            let f = if icase { fold(*c) } else { *c };
            let mut b = [0u8; 4];
            let mut seq = |c: u32| {
                let n = encode(c, &mut b);
                b[..n].iter().map(|&x| (x, x)).collect::<Vec<_>>()
            };
            if f == *c {
                let s = seq(*c);
                emit_seqs(&[s], prog);
            } else {
                let s = [seq(*c), seq(f)];
                emit_seqs(&s, prog);
            }
        }
        Ast::Byte(b) => prog.push(Inst::Range(*b, *b)),
        Ast::Any => emit_seqs(&class_seqs(&[], &[], true, false), prog),
        Ast::Class(r, raw, neg) => emit_seqs(&class_seqs(r, raw, *neg, icase), prog),
        Ast::Start => prog.push(Inst::Start),
        Ast::End => prog.push(Inst::End),
        Ast::Concat(v) => {
            for a in v {
                emit(a, prog, icase);
            }
        }
        Ast::Group(n, inner) => {
            prog.push(Inst::Save(2 * n));
            emit(inner, prog, icase);
            prog.push(Inst::Save(2 * n + 1));
        }
        Ast::Alt(v) => {
            let mut jmps: Vec<usize> = Vec::new();
            for (i, a) in v.iter().enumerate() {
                if i + 1 < v.len() {
                    let sp = prog.len();
                    prog.push(Inst::Split(0, 0));
                    let astart = prog.len();
                    emit(a, prog, icase);
                    let jp = prog.len();
                    prog.push(Inst::Jmp(0));
                    jmps.push(jp);
                    let next = prog.len();
                    prog[sp] = Inst::Split(astart, next);
                } else {
                    emit(a, prog, icase);
                }
            }
            let end = prog.len();
            for jp in jmps {
                prog[jp] = Inst::Jmp(end);
            }
        }
        Ast::Star(inner) => {
            let sp = prog.len();
            prog.push(Inst::Split(0, 0));
            let body = prog.len();
            emit(inner, prog, icase);
            prog.push(Inst::Jmp(sp));
            let out = prog.len();
            prog[sp] = Inst::Split(body, out);
        }
        Ast::Plus(inner) => {
            let body = prog.len();
            emit(inner, prog, icase);
            let sp = prog.len();
            prog.push(Inst::Split(0, 0));
            prog[sp] = Inst::Split(body, prog.len());
        }
        Ast::Quest(inner) => {
            let sp = prog.len();
            prog.push(Inst::Split(0, 0));
            let body = prog.len();
            emit(inner, prog, icase);
            let out = prog.len();
            prog[sp] = Inst::Split(body, out);
        }
        Ast::Repeat(inner, mn, mx) => {
            for _ in 0..*mn {
                emit(inner, prog, icase);
            }
            match mx {
                None => emit(&Ast::Star(inner.clone()), prog, icase),
                Some(m) => {
                    for _ in *mn..*m {
                        emit(&Ast::Quest(inner.clone()), prog, icase);
                    }
                }
            }
        }
    }
}

/// A word character for -w: ASCII letters, digits, '_', and any byte of a
/// non-ASCII character (most of those are letters).
#[inline]
fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

// ---------------------------------------------------------------------------
// Pike VM matcher
// ---------------------------------------------------------------------------

/// A single NFA thread: a program counter plus its capture slots.
///
/// The slots array carries this thread's tentative submatch offsets; slot 0 is
/// always the thread's start position (set by `Save(0)` at seed time), which
/// grep's `-w`/`-x` acceptance consults.
#[derive(Clone)]
struct Thread {
    pc: usize,
    saves: Vec<Option<usize>>,
}

/// An ordered, priority-preserving list of threads for one input position.
///
/// Threads are kept in strict backtracking priority order (index 0 is highest
/// priority). The allocation is reused across positions via [`ThreadList::clear`].
struct ThreadList {
    threads: Vec<Thread>,
}

impl ThreadList {
    fn new() -> ThreadList {
        ThreadList {
            threads: Vec::new(),
        }
    }
    #[inline]
    fn clear(&mut self) {
        self.threads.clear();
    }
    #[inline]
    fn len(&self) -> usize {
        self.threads.len()
    }
    #[inline]
    fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }
}

/// Per-position "already added" set over program counters, with O(1) clear.
///
/// A program counter is added to a given [`ThreadList`] at most once per input
/// position. This is what makes the Pike VM terminate on nullable stars such as
/// `\(a*\)*` (an empty loop revisits its own `Split` at the same position and is
/// dropped) and keeps the priority ordering deterministic (the first, i.e.
/// highest-priority, path to reach a pc wins its captures). Clearing walks only
/// the marked entries, so the cost is O(threads added), never O(program).
struct SeenSet {
    mark: Vec<bool>,
    marked: Vec<usize>,
}

impl SeenSet {
    fn new(n: usize) -> SeenSet {
        SeenSet {
            mark: vec![false; n],
            marked: Vec::new(),
        }
    }
    fn clear(&mut self) {
        for &p in &self.marked {
            self.mark[p] = false;
        }
        self.marked.clear();
    }
    /// Returns true if `pc` was already present; otherwise records it.
    #[inline]
    fn test_and_set(&mut self, pc: usize) -> bool {
        if self.mark[pc] {
            true
        } else {
            self.mark[pc] = true;
            self.marked.push(pc);
            false
        }
    }
}

impl Regex {
    /// Follow the epsilon-closure from `(pc0, saves0)` at input position `pos`,
    /// appending the reached consuming/`Match` instructions to `list` as new
    /// threads, in priority (backtracking) order.
    ///
    /// Iterative (explicit stack), so its depth is bounded by the program size
    /// and never by the input length. `Split(a, b)` explores `a` before `b`
    /// (the greedy / first-alternative branch first); `seen` deduplicates on the
    /// program counter so each pc is added at most once per position.
    fn add_thread(
        &self,
        list: &mut ThreadList,
        seen: &mut SeenSet,
        pc0: usize,
        saves0: Vec<Option<usize>>,
        pos: usize,
        len: usize,
    ) {
        // DFS with an explicit stack. To visit `a` before `b` under LIFO order,
        // push `b` first and `a` second so `a` pops (and closes) first.
        let mut stack: Vec<(usize, Vec<Option<usize>>)> = vec![(pc0, saves0)];
        while let Some((pc, saves)) = stack.pop() {
            if seen.test_and_set(pc) {
                continue;
            }
            match &self.prog[pc] {
                Inst::Jmp(x) => stack.push((*x, saves)),
                Inst::Split(a, b) => {
                    stack.push((*b, saves.clone()));
                    stack.push((*a, saves));
                }
                Inst::Save(k) => {
                    let mut s2 = saves;
                    if *k < s2.len() {
                        s2[*k] = Some(pos);
                    }
                    stack.push((pc + 1, s2));
                }
                Inst::Start => {
                    if pos == 0 {
                        stack.push((pc + 1, saves));
                    }
                }
                Inst::End => {
                    if pos == len {
                        stack.push((pc + 1, saves));
                    }
                }
                // Consuming instructions and Match become live threads.
                Inst::Range(_, _) | Inst::Match => {
                    list.threads.push(Thread { pc, saves });
                }
            }
        }
    }

    /// grep `-x` (whole-line) and `-w` (word-boundary) acceptance for a match
    /// spanning `start..end`. Evaluated per thread when it reaches `Match`, so a
    /// rejected thread simply dies and lower-priority threads keep running (as a
    /// backtracker would keep searching) — never a post-hoc filter that would
    /// clobber the priority-thread ordering.
    #[inline]
    fn accept(&self, text: &[u8], start: usize, end: usize, whole_line: bool, word: bool) -> bool {
        let len = text.len();
        if whole_line && !(start == 0 && end == len) {
            return false;
        }
        if word {
            let before = start == 0 || !is_word(text[start - 1]);
            let after = end == len || !is_word(text[end]);
            if !(before && after) {
                return false;
            }
        }
        true
    }

    /// The core Pike VM. Returns the winning thread's capture slots, or `None`.
    ///
    /// Seeds a start thread at every input position from `from` onward (lowest
    /// priority at each position, so an earlier start out-ranks a later one and
    /// the result is leftmost), stopping once a match is recorded. When
    /// `anchored`, only a single start thread is seeded at `from` (used by grep
    /// `-x`). When a thread reaches `Match`, its captures are recorded and the
    /// remaining lower-priority threads at that position are cut; higher-priority
    /// threads already carried forward keep running and may overwrite the record
    /// with a more-preferred (greedier / earlier-starting) match.
    fn exec(
        &self,
        text: &[u8],
        from: usize,
        anchored: bool,
        whole_line: bool,
        word: bool,
    ) -> Option<Vec<Option<usize>>> {
        let len = text.len();
        if from > len {
            return None;
        }
        let mut clist = ThreadList::new();
        let mut nlist = ThreadList::new();
        let mut seen_c = SeenSet::new(self.prog.len());
        let mut seen_n = SeenSet::new(self.prog.len());
        let mut matched: Option<Vec<Option<usize>>> = None;

        let mut pos = from;
        loop {
            // Seed a fresh start thread at this position, at lowest priority
            // (appended after any threads carried forward from the previous
            // step, which share `seen_c`). Stop seeding once matched, or after
            // the first position when anchored.
            if matched.is_none() && (!anchored || pos == from) {
                let saves = vec![None; self.nslots];
                self.add_thread(&mut clist, &mut seen_c, 0, saves, pos, len);
            }

            // Nothing left to advance and no more seeds to add: done.
            if clist.is_empty() && (matched.is_some() || anchored || pos >= len) {
                break;
            }

            // Build the next position's thread list.
            seen_n.clear();
            nlist.clear();
            let mut i = 0;
            while i < clist.len() {
                let pc = clist.threads[i].pc;
                match &self.prog[pc] {
                    Inst::Range(lo, hi) if pos < len && (*lo..=*hi).contains(&text[pos]) => {
                        let saves = clist.threads[i].saves.clone();
                        self.add_thread(&mut nlist, &mut seen_n, pc + 1, saves, pos + 1, len);
                    }
                    Inst::Match => {
                        let start = clist.threads[i].saves[0].unwrap_or(pos);
                        if self.accept(text, start, pos, whole_line, word) {
                            matched = Some(clist.threads[i].saves.clone());
                            // Cut all lower-priority threads at this position.
                            break;
                        }
                    }
                    // Epsilon instructions never appear as live threads: they are
                    // resolved during `add_thread`.
                    _ => {}
                }
                i += 1;
            }

            if pos >= len {
                break;
            }
            core::mem::swap(&mut clist, &mut nlist);
            core::mem::swap(&mut seen_c, &mut seen_n);
            pos += 1;
        }

        matched
    }
}

// ---------------------------------------------------------------------------
// Lazy DFA (grep's yes/no match)
// ---------------------------------------------------------------------------

const UNKNOWN: u32 = u32::MAX;
/// State id flags: a match was found, or no match is possible any more.
const MATCH: u32 = 1 << 31;
const DEAD: u32 = 1 << 30;
const ID: u32 = DEAD - 1;
/// Transition on '\n' when the line just ended matches.
const EOL_MATCH: u32 = u32::MAX - 1;
/// Cache limit; a full cache starts again empty.
const MAX_STATES: usize = 2048;

/// States are sets of NFA program counters, made when the input first
/// needs them. Transitions are per byte class. A state id is the offset of
/// its row in `trans` (index * ncls) with the MATCH and DEAD flags, so the
/// inner loop needs one add and one table lookup.
struct Dfa {
    start: u32,
    sets: Vec<Vec<u32>>,
    trans: Vec<u32>,
    ids: BTreeMap<Vec<u32>, u32>,
}

impl Dfa {
    fn new() -> Dfa {
        Dfa {
            start: UNKNOWN,
            sets: Vec::new(),
            trans: Vec::new(),
            ids: BTreeMap::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Regex
// ---------------------------------------------------------------------------

pub(crate) struct Regex {
    prog: Vec<Inst>,
    nslots: usize,
    /// Byte -> byte class: bytes that no instruction tells apart share one.
    classes: Box<[u8; 256]>,
    ncls: usize,
    /// Unanchored and anchored (-x) DFA caches.
    dfa: Box<[RefCell<Dfa>; 2]>,
}

impl Regex {
    pub fn compile(pat: &[u8], syntax: Syntax) -> Result<Regex, ()> {
        let mut p = Parser {
            b: pat,
            pos: 0,
            ere: syntax.ere,
            translate: syntax.translate_escapes,
            gc: 0,
            depth: 0,
        };
        let ast = p.alt()?;
        // Leftover input means an unmatched group close (e.g. a stray `\)`/`)`).
        if p.pos != pat.len() {
            return Err(());
        }
        let ngroups = p.gc;
        let mut prog: Vec<Inst> = Vec::new();
        prog.push(Inst::Save(0));
        emit(&ast, &mut prog, syntax.icase);
        prog.push(Inst::Save(1));
        // Backstop: interval expansion can multiply the instruction count.
        if prog.len() > MAX_PROG_LEN {
            return Err(());
        }
        prog.push(Inst::Match);

        let mut edge = [false; 257];
        // '\n' gets its own class: find_line() treats it as a line end.
        edge[b'\n' as usize] = true;
        edge[b'\n' as usize + 1] = true;
        for i in &prog {
            if let Inst::Range(lo, hi) = i {
                if lo <= hi {
                    edge[*lo as usize] = true;
                    edge[*hi as usize + 1] = true;
                }
            }
        }
        let mut classes = [0u8; 256];
        let mut c = 0usize;
        for b in 1..256 {
            if edge[b] {
                c += 1;
            }
            classes[b] = c as u8;
        }
        Ok(Regex {
            prog,
            nslots: 2 * (ngroups + 1),
            classes: Box::new(classes),
            ncls: c + 1,
            dfa: Box::new([RefCell::new(Dfa::new()), RefCell::new(Dfa::new())]),
        })
    }

    /// Leftmost match at or after `from`, with overall + capture-group spans.
    /// Used by sed for `s///` and address matching.
    pub fn search(&self, text: &[u8], from: usize) -> Option<Captures> {
        self.exec(text, from, false, false, false)
            .map(|slots| Captures { slots })
    }

    /// Boolean search used by grep. `whole_line` implements `-x` and `word`
    /// implements `-w`.
    pub fn is_match(&self, text: &[u8], whole_line: bool, word: bool) -> bool {
        if !word {
            if let Some(m) = self.dfa_match(text, whole_line) {
                return m;
            }
        }
        // For -x the match must begin at column 0, so seed a single anchored
        // start thread; `accept` additionally requires it to end at the line end.
        self.exec(text, 0, whole_line, whole_line, word).is_some()
    }

    /// The program counters reached from `pcs` without consuming input.
    /// `End` stays in the set unless `at_end`, to be resolved at the end.
    fn closure(&self, pcs: &[u32], at_start: bool, at_end: bool) -> Vec<u32> {
        let mut seen = vec![false; self.prog.len()];
        let mut stack: Vec<u32> = pcs.to_vec();
        let mut out = Vec::new();
        while let Some(pc) = stack.pop() {
            let p = pc as usize;
            if seen[p] {
                continue;
            }
            seen[p] = true;
            match &self.prog[p] {
                Inst::Jmp(x) => stack.push(*x as u32),
                Inst::Split(a, b) => {
                    stack.push(*a as u32);
                    stack.push(*b as u32);
                }
                Inst::Save(_) => stack.push(pc + 1),
                Inst::Start if at_start => stack.push(pc + 1),
                Inst::Start => {}
                Inst::End if at_end => stack.push(pc + 1),
                Inst::End | Inst::Range(_, _) | Inst::Match => out.push(pc),
            }
        }
        out.sort_unstable();
        out
    }

    /// The id of the state for `set`, with its flags.
    fn intern(&self, d: &mut Dfa, set: Vec<u32>, anchored: bool) -> u32 {
        if let Some(&id) = d.ids.get(&set) {
            return id;
        }
        let m = self.prog.len() as u32 - 1;
        let mut id = d.trans.len() as u32;
        // Anchored (-x): only the end of the line counts, not a match inside.
        if !anchored && set.contains(&m) {
            id |= MATCH;
        }
        if set.is_empty() {
            id |= DEAD;
        }
        d.trans.extend(core::iter::repeat_n(UNKNOWN, self.ncls));
        d.ids.insert(set.clone(), id);
        d.sets.push(set);
        id
    }

    /// The next state after byte `b`, computed and stored on first use.
    fn step(&self, d: &mut Dfa, s: u32, b: u8, anchored: bool) -> u32 {
        let slot = (s & ID) as usize + self.classes[b as usize] as usize;
        let row = (s & ID) as usize / self.ncls;
        if b == b'\n' {
            // Line end: a match, or the start of the next line.
            let t = if self.eol_match(&d.sets[row]) {
                EOL_MATCH
            } else {
                d.start
            };
            d.trans[slot] = t;
            return t;
        }
        let mut next: Vec<u32> = d.sets[row]
            .iter()
            .filter(
                |&&pc| matches!(self.prog[pc as usize], Inst::Range(lo, hi) if lo <= b && b <= hi),
            )
            .map(|&pc| pc + 1)
            .collect();
        if !anchored {
            next.push(0); // a match may also start at the next byte
        }
        let set = self.closure(&next, false, false);
        let t = self.intern(d, set, anchored);
        d.trans[slot] = t;
        t
    }

    /// Whether a line that ends in a state with this set matches.
    fn eol_match(&self, set: &[u32]) -> bool {
        let m = self.prog.len() as u32 - 1;
        set.contains(&m) || self.closure(set, false, true).contains(&m)
    }

    /// Run the DFA from state `s` over `text[*i..]` until a transition
    /// gives a flagged value (unknown, match, dead) or the text ends.
    /// Returns the last plain state; `*i` is at the byte that stopped it.
    #[inline(always)]
    fn run(&self, tr: &[u32], mut s: u32, text: &[u8], i: &mut usize) -> u32 {
        let cls = &self.classes;
        let mut j = *i;
        // SAFETY: `s` is always a plain state id (below DEAD), which is the
        // offset of a full row of `tr`, and a byte class is below ncls.
        let next =
            |s: u32, b: u8| unsafe { *tr.get_unchecked(s as usize + cls[b as usize] as usize) };
        while j + 4 <= text.len() {
            let t = next(s, text[j]);
            if t >= DEAD {
                break;
            }
            let u = next(t, text[j + 1]);
            if u >= DEAD {
                j += 1;
                s = t;
                break;
            }
            let t = next(u, text[j + 2]);
            if t >= DEAD {
                j += 2;
                s = u;
                break;
            }
            let u = next(t, text[j + 3]);
            if u >= DEAD {
                j += 3;
                s = t;
                break;
            }
            s = u;
            j += 4;
        }
        while j < text.len() {
            let t = next(s, text[j]);
            if t >= DEAD {
                break;
            }
            s = t;
            j += 1;
        }
        *i = j;
        s
    }

    /// The first matching line in `data[from..]` (lines end at '\n'):
    /// (an index in that line, true). (Its start, false) when the DFA
    /// gave up on the line: the caller checks it with is_match().
    pub fn find_line(&self, data: &[u8], from: usize) -> Option<(usize, bool)> {
        let mut d = self.dfa[0].borrow_mut();
        if d.sets.len() >= MAX_STATES {
            *d = Dfa::new();
        }
        if d.start == UNKNOWN {
            let set = self.closure(&[0], true, false);
            d.start = self.intern(&mut d, set, false);
        }
        let line_of = |i: usize| {
            data[from..i]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(from, |k| from + k + 1)
        };
        let (mut s, mut i) = (d.start, from);
        loop {
            if s & DEAD != 0 {
                // No match is possible in the rest of this line.
                i += data[i..].iter().position(|&b| b == b'\n')? + 1;
                s = d.start;
                continue;
            }
            if s & MATCH != 0 {
                // The byte before i made the match, so it is in the line;
                // after a '\n' (or at `from`) the match is empty at i.
                let k = if i > from && data[i - 1] != b'\n' {
                    i - 1
                } else {
                    i
                };
                return Some((line_of(k), true));
            }
            s = self.run(&d.trans, s, data, &mut i);
            if i == data.len() {
                // A last line without '\n'.
                let line = line_of(i);
                let set = &d.sets[(s & ID) as usize / self.ncls];
                return (line < data.len() && self.eol_match(set)).then_some((line, true));
            }
            let b = data[i];
            let mut t = d.trans[(s & ID) as usize + self.classes[b as usize] as usize];
            if t == UNKNOWN {
                if d.sets.len() >= MAX_STATES {
                    return Some((line_of(i), false));
                }
                t = self.step(&mut d, s, b, false);
            }
            if t == EOL_MATCH {
                return Some((line_of(i), true));
            }
            s = t;
            i += 1;
        }
    }

    /// Run the DFA over one line. None when the cache fills up.
    fn dfa_match(&self, text: &[u8], anchored: bool) -> Option<bool> {
        let mut d = self.dfa[anchored as usize].borrow_mut();
        if d.sets.len() >= MAX_STATES {
            *d = Dfa::new();
        }
        if d.start == UNKNOWN {
            let set = self.closure(&[0], true, false);
            d.start = self.intern(&mut d, set, anchored);
        }
        let mut s = d.start;
        let mut i = 0;
        loop {
            if s & DEAD != 0 {
                return Some(false);
            }
            if s & MATCH != 0 {
                return Some(true);
            }
            s = self.run(&d.trans, s, text, &mut i);
            if i == text.len() {
                break;
            }
            let b = text[i];
            let t = d.trans[s as usize + self.classes[b as usize] as usize];
            s = if t != UNKNOWN {
                t
            } else if d.sets.len() >= MAX_STATES {
                return None;
            } else {
                self.step(&mut d, s, b, anchored)
            };
            i += 1;
        }
        // At the end of the line: resolve pending `$` anchors.
        let set = &d.sets[(s & ID) as usize / self.ncls];
        let m = self.prog.len() as u32 - 1;
        Some(set.contains(&m) || self.closure(set, text.is_empty(), true).contains(&m))
    }
}
