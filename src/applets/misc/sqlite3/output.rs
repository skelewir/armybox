//! Output modes: how query results are written.

use super::db::{self, SQLITE_BLOB, SQLITE_FLOAT, SQLITE_INTEGER, SQLITE_NULL, SQLITE_ROW, Stmt};
use crate::io;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    List,
    Csv,
    Tabs,
    Line,
    Column,
    Json,
    Insert,
    Quote,
}

const MODES: &[(&[u8], Mode)] = &[
    (b"list", Mode::List),
    (b"csv", Mode::Csv),
    (b"tabs", Mode::Tabs),
    (b"line", Mode::Line),
    (b"column", Mode::Column),
    (b"json", Mode::Json),
    (b"insert", Mode::Insert),
    (b"quote", Mode::Quote),
];

impl Mode {
    pub fn parse(name: &[u8]) -> Option<Mode> {
        MODES.iter().find(|(n, _)| *n == name).map(|&(_, m)| m)
    }

    pub fn name(self) -> &'static [u8] {
        MODES
            .iter()
            .find(|(_, m)| *m == self)
            .map(|&(n, _)| n)
            .unwrap_or(b"list")
    }

    pub fn names() -> impl Iterator<Item = &'static [u8]> {
        MODES.iter().map(|&(n, _)| n)
    }
}

/// Output settings (`.mode`, `.headers`, `.separator`, `.nullvalue`).
pub struct Format {
    pub mode: Mode,
    /// None: the mode's default (on for column, off for the others)
    pub headers: Option<bool>,
    pub colsep: Vec<u8>,
    pub rowsep: Vec<u8>,
    pub nullvalue: Vec<u8>,
    /// Table name for insert mode
    pub table: Vec<u8>,
}

impl Format {
    pub fn new() -> Format {
        let mut f = Format {
            mode: Mode::List,
            headers: None,
            colsep: Vec::new(),
            rowsep: Vec::new(),
            nullvalue: Vec::new(),
            table: Vec::new(),
        };
        f.set_mode(Mode::List);
        f
    }

    /// Change mode; list, csv and tabs also reset the separators (csv rows end
    /// with CRLF, as in upstream sqlite3).
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        let sep: &[u8] = match mode {
            Mode::Csv => b",",
            Mode::Tabs => b"\t",
            Mode::List => b"|",
            _ => return,
        };
        self.colsep = sep.to_vec();
        self.rowsep = if mode == Mode::Csv {
            b"\r\n".to_vec()
        } else {
            b"\n".to_vec()
        };
    }

    fn show_headers(&self) -> bool {
        self.headers.unwrap_or(self.mode == Mode::Column)
    }
}

/// Buffered output to stdout or a file.
pub struct Out {
    pub fd: i32,
    buf: Vec<u8>,
}

impl Out {
    pub fn new(fd: i32) -> Out {
        Out {
            fd,
            buf: Vec::new(),
        }
    }

    pub fn put(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
        if self.buf.len() >= 8192 {
            self.flush();
        }
    }

    pub fn flush(&mut self) {
        if !self.buf.is_empty() {
            io::write_all(self.fd, &self.buf);
            self.buf.clear();
        }
    }
}

/// Append a decimal number.
pub fn push_num(out: &mut Vec<u8>, n: i64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut v = n.unsigned_abs();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    if n < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&buf[i..]);
}

/// Append `s` with control characters shown as ^X (tab, newline and CRLF stay).
fn push_escaped(out: &mut Vec<u8>, s: &[u8]) {
    for (i, &c) in s.iter().enumerate() {
        if c <= 0x1f && c != b'\t' && c != b'\n' && !(c == b'\r' && s.get(i + 1) == Some(&b'\n')) {
            out.push(b'^');
            out.push(0x40 + c);
        } else {
            out.push(c);
        }
    }
}

/// Append a CSV field, quoted when needed.
fn push_csv(out: &mut Vec<u8>, s: &[u8], sep: &[u8]) {
    let special = |c: u8| c <= 0x20 || c == b'"' || c == b'\'' || c >= 0x7f;
    let has_sep = !sep.is_empty() && s.windows(sep.len()).any(|w| w == sep);
    if s.is_empty() || has_sep || s.iter().any(|&c| special(c)) {
        out.push(b'"');
        for &c in s {
            if c == b'"' {
                out.push(b'"');
            }
            out.push(c);
        }
        out.push(b'"');
    } else {
        out.extend_from_slice(s);
    }
}

/// Append a JSON string.
pub fn push_json(out: &mut Vec<u8>, s: &[u8]) {
    const HEX: &[u8] = b"0123456789abcdef";
    out.push(b'"');
    for &c in s {
        match c {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0c => out.extend_from_slice(b"\\f"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0..=0x1f => {
                out.extend_from_slice(b"\\u00");
                out.push(HEX[(c >> 4) as usize]);
                out.push(HEX[(c & 15) as usize]);
            }
            _ => out.push(c),
        }
    }
    out.push(b'"');
}

/// True if an identifier must be quoted in SQL.
pub fn need_quote(name: &[u8]) -> bool {
    let alpha = |c: u8| c.is_ascii_alphabetic() || c == b'_';
    match name.first() {
        Some(&c) if alpha(c) => {}
        _ => return true,
    }
    name.iter().any(|&c| !alpha(c) && !c.is_ascii_digit()) || db::is_keyword(name)
}

/// Append an identifier, in double quotes when needed.
pub fn push_ident(out: &mut Vec<u8>, name: &[u8]) {
    if !need_quote(name) {
        out.extend_from_slice(name);
        return;
    }
    out.push(b'"');
    for &c in name {
        if c == b'"' {
            out.push(b'"');
        }
        out.push(c);
    }
    out.push(b'"');
}

/// Append column `i` as an SQL literal.
pub fn push_sql_value(out: &mut Vec<u8>, stmt: &Stmt, i: usize) {
    const HEX: &[u8] = b"0123456789abcdef";
    match stmt.column_type(i) {
        SQLITE_NULL => out.extend_from_slice(b"NULL"),
        SQLITE_INTEGER | SQLITE_FLOAT => out.extend_from_slice(stmt.text(i)),
        SQLITE_BLOB => {
            out.extend_from_slice(b"x'");
            for &c in stmt.blob(i) {
                out.push(HEX[(c >> 4) as usize]);
                out.push(HEX[(c & 15) as usize]);
            }
            out.push(b'\'');
        }
        _ => db::push_sql_text(out, stmt.text(i)),
    }
}

/// Append column `i` as display text (list, tabs, line, column).
fn push_plain(out: &mut Vec<u8>, stmt: &Stmt, i: usize, f: &Format) {
    if stmt.column_type(i) == SQLITE_NULL {
        out.extend_from_slice(&f.nullvalue);
    } else {
        push_escaped(out, stmt.text(i));
    }
}

/// Write one INSERT statement for the current row.
pub fn push_insert(out: &mut Vec<u8>, stmt: &Stmt, table: &[u8], names: Option<&[Vec<u8>]>) {
    out.extend_from_slice(b"INSERT INTO ");
    push_ident(out, table);
    if let Some(names) = names {
        for (i, n) in names.iter().enumerate() {
            out.push(if i == 0 { b'(' } else { b',' });
            push_ident(out, n);
        }
        out.push(b')');
    }
    out.extend_from_slice(b" VALUES(");
    for i in 0..stmt.column_count() {
        if i > 0 {
            out.push(b',');
        }
        push_sql_value(out, stmt, i);
    }
    out.extend_from_slice(b");\n");
}

/// Display width: count of UTF-8 characters.
fn width(s: &[u8]) -> usize {
    s.iter().filter(|&&c| c & 0xc0 != 0x80).count()
}

fn pad(out: &mut Vec<u8>, n: usize) {
    out.resize(out.len() + n, b' ');
}

/// Remove trailing spaces of the current line.
fn rtrim(out: &mut Vec<u8>) {
    while out.last() == Some(&b' ') {
        out.pop();
    }
}

/// Run `stmt` to the end and write its rows. Returns the step result:
/// SQLITE_DONE on success, else an error code.
pub fn write_rows(stmt: &mut Stmt, f: &Format, out: &mut Out) -> i32 {
    let ncol = stmt.column_count();
    if ncol == 0 {
        let mut rc = stmt.step();
        while rc == SQLITE_ROW {
            rc = stmt.step();
        }
        return rc;
    }
    let names: Vec<Vec<u8>> = (0..ncol).map(|i| stmt.column_name(i).to_vec()).collect();
    if f.mode == Mode::Column {
        return write_columns(stmt, f, out, &names);
    }
    let mut line = Vec::new();
    if f.show_headers() && matches!(f.mode, Mode::List | Mode::Csv | Mode::Tabs | Mode::Quote) {
        for (i, n) in names.iter().enumerate() {
            if i > 0 {
                line.extend_from_slice(if f.mode == Mode::Quote {
                    b","
                } else {
                    &f.colsep
                });
            }
            match f.mode {
                Mode::Csv => push_csv(&mut line, n, &f.colsep),
                Mode::Quote => db::push_sql_text(&mut line, n),
                _ => push_escaped(&mut line, n),
            }
        }
        line.extend_from_slice(if f.mode == Mode::Quote {
            b"\n"
        } else {
            &f.rowsep
        });
        out.put(&line);
    }
    let name_w = names.iter().map(|n| width(n)).max().unwrap_or(0);
    let mut nrow = 0usize;
    let mut rc = stmt.step();
    while rc == SQLITE_ROW {
        line.clear();
        match f.mode {
            Mode::List | Mode::Tabs | Mode::Csv => {
                for i in 0..ncol {
                    if i > 0 {
                        line.extend_from_slice(&f.colsep);
                    }
                    match stmt.column_type(i) {
                        SQLITE_NULL => line.extend_from_slice(&f.nullvalue),
                        SQLITE_INTEGER | SQLITE_FLOAT => line.extend_from_slice(stmt.text(i)),
                        _ if f.mode == Mode::Csv => push_csv(&mut line, stmt.text(i), &f.colsep),
                        _ => push_escaped(&mut line, stmt.text(i)),
                    }
                }
                line.extend_from_slice(&f.rowsep);
            }
            Mode::Line => {
                if nrow > 0 {
                    line.push(b'\n');
                }
                for (i, n) in names.iter().enumerate() {
                    pad(&mut line, name_w - width(n));
                    line.extend_from_slice(n);
                    line.extend_from_slice(b": ");
                    let mut v = Vec::new();
                    push_plain(&mut v, stmt, i, f);
                    for (k, part) in v.split(|&c| c == b'\n').enumerate() {
                        if k > 0 {
                            line.push(b'\n');
                            pad(&mut line, name_w + 2);
                        }
                        line.extend_from_slice(part);
                    }
                    line.push(b'\n');
                }
            }
            Mode::Json => {
                line.extend_from_slice(if nrow == 0 { b"[{" } else { b"},\n{" });
                for (i, n) in names.iter().enumerate() {
                    if i > 0 {
                        line.push(b',');
                    }
                    push_json(&mut line, n);
                    line.push(b':');
                    match stmt.column_type(i) {
                        SQLITE_NULL => line.extend_from_slice(b"null"),
                        SQLITE_INTEGER | SQLITE_FLOAT => line.extend_from_slice(stmt.text(i)),
                        _ => push_json(&mut line, stmt.text(i)),
                    }
                }
            }
            Mode::Insert => {
                let cols = if f.headers == Some(true) {
                    Some(&names[..])
                } else {
                    None
                };
                let table: &[u8] = if f.table.is_empty() { b"tab" } else { &f.table };
                push_insert(&mut line, stmt, table, cols);
            }
            Mode::Quote => {
                for i in 0..ncol {
                    if i > 0 {
                        line.push(b',');
                    }
                    push_sql_value(&mut line, stmt, i);
                }
                line.push(b'\n');
            }
            Mode::Column => {}
        }
        out.put(&line);
        nrow += 1;
        rc = stmt.step();
    }
    if f.mode == Mode::Json && nrow > 0 {
        out.put(b"}]\n");
    }
    rc
}

/// Column mode: collect all rows, then align them.
fn write_columns(stmt: &mut Stmt, f: &Format, out: &mut Out, names: &[Vec<u8>]) -> i32 {
    let ncol = names.len();
    // Cell text and "is a number" flag, row by row
    let mut cells: Vec<(Vec<u8>, bool)> = Vec::new();
    let mut rc = stmt.step();
    while rc == SQLITE_ROW {
        for i in 0..ncol {
            let mut v = Vec::new();
            push_plain(&mut v, stmt, i, f);
            let num = matches!(stmt.column_type(i), SQLITE_INTEGER | SQLITE_FLOAT);
            cells.push((v, num));
        }
        rc = stmt.step();
    }
    let headers = f.show_headers();
    let mut w: Vec<usize> = names
        .iter()
        .map(|n| if headers { width(n) } else { 0 })
        .collect();
    let mut multiline = false;
    for (k, (v, _)) in cells.iter().enumerate() {
        for part in v.split(|&c| c == b'\n') {
            w[k % ncol] = w[k % ncol].max(width(part));
        }
        multiline |= v.contains(&b'\n');
    }
    let mut line = Vec::new();
    if headers {
        for (i, n) in names.iter().enumerate() {
            if i > 0 {
                line.extend_from_slice(b"  ");
            }
            let left = (w[i] - width(n)) / 2;
            pad(&mut line, left);
            line.extend_from_slice(n);
            pad(&mut line, w[i] - width(n) - left);
        }
        rtrim(&mut line);
        line.push(b'\n');
        for i in 0..ncol {
            if i > 0 {
                line.extend_from_slice(b"  ");
            }
            line.resize(line.len() + w[i], b'-');
        }
        line.push(b'\n');
        out.put(&line);
    }
    for (r, row) in cells.chunks(ncol).enumerate() {
        line.clear();
        if multiline && r > 0 {
            line.push(b'\n');
        }
        let parts: Vec<Vec<&[u8]>> = row
            .iter()
            .map(|(v, _)| v.split(|&c| c == b'\n').collect())
            .collect();
        let height = parts.iter().map(|p| p.len()).max().unwrap_or(1);
        for k in 0..height {
            for (i, p) in parts.iter().enumerate() {
                if i > 0 {
                    line.extend_from_slice(b"  ");
                }
                let s: &[u8] = p.get(k).copied().unwrap_or(b"");
                if row[i].1 {
                    pad(&mut line, w[i] - width(s));
                    line.extend_from_slice(s);
                } else {
                    line.extend_from_slice(s);
                    pad(&mut line, w[i] - width(s));
                }
            }
            rtrim(&mut line);
            line.push(b'\n');
        }
        out.put(&line);
    }
    rc
}

/// Write names in as many columns as fit in 80 characters, down then across.
pub fn write_split(out: &mut Out, names: &[Vec<u8>]) {
    if names.is_empty() {
        return;
    }
    let n = names.len();
    let widths = |ncol: usize| -> Vec<usize> {
        let nrow = n.div_ceil(ncol);
        (0..ncol)
            .map(|c| {
                names
                    .iter()
                    .skip(c * nrow)
                    .take(nrow)
                    .map(|s| width(s))
                    .max()
                    .unwrap_or(0)
            })
            .collect()
    };
    let mut ncol = 1;
    for c in (2..=n).rev() {
        let w = widths(c);
        if w.iter().sum::<usize>() + 2 * (c - 1) <= 80 && n.div_ceil(c) * (c - 1) < n {
            ncol = c;
            break;
        }
    }
    let w = widths(ncol);
    let nrow = n.div_ceil(ncol);
    let gap = if ncol > 1 {
        ((80 - w.iter().sum::<usize>()) / (ncol - 1)).clamp(2, 5)
    } else {
        0
    };
    let mut line = Vec::new();
    for r in 0..nrow {
        line.clear();
        for c in 0..ncol {
            if let Some(s) = names.get(c * nrow + r) {
                if c > 0 {
                    pad(&mut line, gap);
                }
                line.extend_from_slice(s);
                pad(&mut line, w[c] - width(s));
            }
        }
        rtrim(&mut line);
        line.push(b'\n');
        out.put(&line);
    }
}
