//! sqlite3 - SQLite command-line shell
//!
//! armybox's own shell around the vendored SQLite library (crates/sqlite-sys).
//! It follows the upstream sqlite3 CLI for the options, dot-commands and
//! output formats that it implements.

mod db;
mod dot;
mod output;

use crate::applets::get_arg;
use crate::io;
use alloc::vec::Vec;
use db::Db;
use output::{Format, Mode, Out, push_num};

/// Where a piece of input came from, for error messages.
#[derive(Clone, Copy)]
enum Origin {
    /// Index in argv
    Arg(usize),
    /// Line number in stdin or a file
    Line(usize),
}

struct Shell {
    db: Db,
    db_path: Vec<u8>,
    fmt: Format,
    out: Out,
    /// File name of `.output`, empty for stdout
    out_name: Vec<u8>,
    /// File being read (`.read`, `-init`), empty for stdin and arguments
    src: Vec<u8>,
    bail: bool,
    echo: bool,
    changes: bool,
    /// Exit code from `.quit` or `.exit`
    quit: Option<i32>,
}

/// Reads input one line at a time.
struct LineReader {
    fd: i32,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl LineReader {
    fn new(fd: i32) -> LineReader {
        LineReader {
            fd,
            buf: Vec::new(),
            pos: 0,
            eof: false,
        }
    }

    /// Next line without its newline; false at end of input.
    fn next_line(&mut self, line: &mut Vec<u8>) -> bool {
        line.clear();
        loop {
            if let Some(n) = self.buf[self.pos..].iter().position(|&c| c == b'\n') {
                line.extend_from_slice(&self.buf[self.pos..self.pos + n]);
                self.pos += n + 1;
                return true;
            }
            if self.eof {
                if self.pos < self.buf.len() {
                    line.extend_from_slice(&self.buf[self.pos..]);
                    self.pos = self.buf.len();
                    return true;
                }
                return false;
            }
            self.buf.drain(..self.pos);
            self.pos = 0;
            let mut chunk = [0u8; 4096];
            let n = io::read(self.fd, &mut chunk);
            if n <= 0 {
                self.eof = true;
            } else {
                self.buf.extend_from_slice(&chunk[..n as usize]);
            }
        }
    }
}

/// Resolve backslash escapes: n, t, r and any escaped character.
fn unescape(s: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'\\' && i + 1 < s.len() {
            i += 1;
            v.push(match s[i] {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                c => c,
            });
        } else {
            v.push(s[i]);
        }
        i += 1;
    }
    v
}

fn trim_start(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|c| c.is_ascii_whitespace()).count();
    &s[n..]
}

/// 1st, 2nd, 3rd, 4th, ..., 11th, 12th, 13th, ...
fn push_ordinal(out: &mut Vec<u8>, n: usize) {
    push_num(out, n as i64);
    let suffix: &[u8] = match (n % 10, n % 100) {
        (_, 11..=13) => b"th",
        (1, _) => b"st",
        (2, _) => b"nd",
        (3, _) => b"rd",
        _ => b"th",
    };
    out.extend_from_slice(suffix);
}

fn open_flags(readonly: bool) -> i32 {
    if readonly {
        db::SQLITE_OPEN_READONLY | db::SQLITE_OPEN_URI
    } else {
        db::SQLITE_OPEN_READWRITE | db::SQLITE_OPEN_CREATE | db::SQLITE_OPEN_URI
    }
}

/// Flush `out`, then write an error line to stderr.
fn error_to(out: &mut Out, parts: &[&[u8]]) {
    out.flush();
    let mut e = Vec::new();
    for p in parts {
        e.extend_from_slice(p);
    }
    e.push(b'\n');
    io::write_all(2, &e);
}

/// Report an SQL error: "Parse error near line 3: ..." and, when the
/// error offset is known, the line with a caret under the error.
#[allow(clippy::too_many_arguments)]
fn sql_error(
    out: &mut Out,
    src: &[u8],
    kind: &[u8],
    origin: Origin,
    msg: &[u8],
    sql: &[u8],
    offset: i32,
) {
    let mut e = Vec::new();
    e.extend_from_slice(kind);
    match origin {
        Origin::Arg(n) => {
            e.extend_from_slice(b" in ");
            push_ordinal(&mut e, n);
            e.extend_from_slice(b" command line argument: ");
        }
        Origin::Line(n) => {
            e.extend_from_slice(b" near line ");
            push_num(&mut e, n as i64);
            if !src.is_empty() {
                e.extend_from_slice(b" of ");
                e.extend_from_slice(src);
            }
            e.extend_from_slice(b": ");
        }
    }
    e.extend_from_slice(msg);
    if offset >= 0 && offset as usize <= sql.len() {
        let off = offset as usize;
        let start = sql[..off]
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |p| p + 1);
        let end = sql[off..]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(sql.len(), |p| off + p);
        e.extend_from_slice(b"\n  ");
        e.extend_from_slice(&sql[start..end]);
        e.extend_from_slice(b"\n  ");
        e.resize(e.len() + (off - start), b' ');
        e.extend_from_slice(b"^--- error here");
    }
    error_to(out, &[&e]);
}

impl Shell {
    fn error(&mut self, parts: &[&[u8]]) {
        error_to(&mut self.out, parts);
    }

    /// Run all SQL statements in `sql`. Returns false on the first error.
    fn run_sql(&mut self, sql: &[u8], origin: Origin) -> bool {
        if self.echo {
            let t = sql.strip_suffix(b"\n").unwrap_or(sql);
            self.out.put(t);
            self.out.put(b"\n");
        }
        let mut rest = sql;
        while !rest.is_empty() {
            let (stmt, used) = match self.db.prepare(rest) {
                Ok(v) => v,
                Err(()) => {
                    let (msg, off) = (self.db.errmsg(), self.db.error_offset());
                    sql_error(
                        &mut self.out,
                        &self.src,
                        b"Parse error",
                        origin,
                        msg,
                        rest,
                        off,
                    );
                    return false;
                }
            };
            rest = &rest[used..];
            let Some(mut stmt) = stmt else {
                if used == 0 {
                    break;
                }
                continue;
            };
            let rc = output::write_rows(&mut stmt, &self.fmt, &mut self.out);
            drop(stmt);
            if rc != db::SQLITE_DONE {
                sql_error(
                    &mut self.out,
                    &self.src,
                    b"Error",
                    origin,
                    self.db.errmsg(),
                    b"",
                    -1,
                );
                return false;
            }
            if self.changes {
                let mut l = Vec::new();
                l.extend_from_slice(b"changes: ");
                push_num(&mut l, self.db.changes());
                l.extend_from_slice(b"   total_changes: ");
                push_num(&mut l, self.db.total_changes());
                l.push(b'\n');
                self.out.put(&l);
            }
        }
        true
    }

    /// Run one command-line argument: SQL or a dot-command.
    fn run_arg(&mut self, arg: &[u8], idx: usize) -> bool {
        if arg.first() == Some(&b'.') {
            self.dot(arg)
        } else {
            self.run_sql(arg, Origin::Arg(idx))
        }
    }

    /// Read SQL and dot-commands from `fd` until the end or `.quit`.
    /// Returns the number of errors.
    fn process(&mut self, fd: i32, interactive: bool) -> u32 {
        let mut rd = LineReader::new(fd);
        let mut line = Vec::new();
        let mut sql = Vec::new();
        let (mut lineno, mut start, mut errors) = (0, 0, 0);
        loop {
            if self.quit.is_some() || (errors > 0 && self.bail) {
                return errors;
            }
            if interactive {
                self.out.flush();
                io::write_all(
                    1,
                    if sql.is_empty() {
                        b"sqlite> "
                    } else {
                        b"   ...> "
                    },
                );
            }
            if !rd.next_line(&mut line) {
                break;
            }
            lineno += 1;
            if sql.is_empty() {
                let t = trim_start(&line);
                if t.is_empty() {
                    continue;
                }
                if t[0] == b'.' {
                    if self.echo {
                        self.out.put(t);
                        self.out.put(b"\n");
                    }
                    if !self.dot(t) {
                        errors += 1;
                    }
                    continue;
                }
                start = lineno;
            }
            sql.extend_from_slice(&line);
            sql.push(b'\n');
            if db::complete(&sql) {
                if !self.run_sql(&sql, Origin::Line(start)) {
                    errors += 1;
                }
                sql.clear();
            }
        }
        if interactive {
            self.out.put(b"\n");
        }
        // SQL without a final ';' still runs, as in upstream sqlite3
        if !trim_start(&sql).is_empty() && !self.run_sql(&sql, Origin::Line(start)) {
            errors += 1;
        }
        errors
    }

    /// Process a file of SQL and dot-commands. None if it cannot be opened.
    fn read_file(&mut self, path: &[u8]) -> Option<u32> {
        let fd = io::open(path, libc::O_RDONLY, 0);
        if fd < 0 {
            return None;
        }
        let outer = core::mem::replace(&mut self.src, path.to_vec());
        let errors = self.process(fd, false);
        self.src = outer;
        io::close(fd);
        Some(errors)
    }

    fn finish(&mut self) {
        self.out.flush();
        if self.out.fd != 1 {
            io::close(self.out.fd);
        }
    }
}

const USAGE: &[u8] = b"Usage: sqlite3 [OPTIONS] [FILENAME [SQL...]]
FILENAME is the name of an SQLite database. A new database is created
if the file does not previously exist. Defaults to :memory:.
SQL arguments and dot-commands run in order; without them, input comes
from stdin.
OPTIONS include:
   --                   treat no subsequent arguments as options
   -bail                stop after hitting an error
   -batch               force batch I/O
   -cmd COMMAND         run \"COMMAND\" before reading stdin
   -column              set '.mode column'
   -csv                 set '.mode csv'
   -echo                print inputs before execution
   -[no]header          turn headers on or off
   -help                show this message
   -init FILENAME       read/process named file
   -insert              set '.mode insert'
   -interactive         force interactive I/O
   -json                set '.mode json'
   -line                set '.mode line'
   -list                set '.mode list'
   -newline SEP         set output row separator. Default: '\\n'
   -noinit              do not read the ~/.sqliterc file at startup
   -nullvalue TEXT      set text string for NULL values. Default ''
   -quote               set '.mode quote'
   -readonly            open the database read-only
   -separator SEP       set output column separator. Default: '|'
   -tabs                set '.mode tabs'
   -version             show SQLite version
";

/// sqlite3 - SQLite command-line shell
///
/// # Synopsis
/// ```text
/// sqlite3 [OPTIONS] [FILENAME [SQL...]]
/// ```
///
/// # Exit Status
/// - 0: Success
/// - 1: An SQL error, a failed dot-command, or the database cannot be opened
/// - 2: Invalid option or missing option-argument
pub fn sqlite3(argc: i32, argv: *const *const u8) -> i32 {
    let argc = argc as usize;
    let arg = |i: usize| {
        if i < argc {
            unsafe { get_arg(argv, i as i32) }
        } else {
            None
        }
    };

    let mut fmt = Format::new();
    let (mut bail, mut echo, mut readonly) = (false, false, false);
    let (mut batch, mut interactive, mut noinit) = (false, false, false);
    let mut cmds: Vec<&[u8]> = Vec::new();
    let mut init: Option<&[u8]> = None;
    let mut file: Option<&[u8]> = None;
    let mut sqls: Vec<(usize, &[u8])> = Vec::new();
    let mut options_done = false;

    let mut i = 1;
    while let Some(a) = arg(i) {
        if !options_done && a == b"--" {
            options_done = true;
        } else if !options_done && a.len() > 1 && a[0] == b'-' {
            let o = a.strip_prefix(b"--").unwrap_or(&a[1..]);
            if matches!(
                o,
                b"separator" | b"newline" | b"nullvalue" | b"cmd" | b"init"
            ) {
                i += 1;
                let Some(v) = arg(i) else {
                    io::write_str(2, b"sqlite3: Error: missing argument to ");
                    io::write_all(2, a);
                    io::write_str(2, b"\n");
                    return 2;
                };
                match o {
                    b"separator" => fmt.colsep = v.to_vec(),
                    b"newline" => fmt.rowsep = v.to_vec(),
                    b"nullvalue" => fmt.nullvalue = v.to_vec(),
                    b"cmd" => cmds.push(v),
                    _ => init = Some(v),
                }
            } else {
                match o {
                    b"bail" => bail = true,
                    b"batch" => batch = true,
                    b"interactive" => interactive = true,
                    b"echo" => echo = true,
                    b"header" | b"headers" => fmt.headers = Some(true),
                    b"noheader" | b"noheaders" => fmt.headers = Some(false),
                    b"readonly" => readonly = true,
                    b"noinit" => noinit = true,
                    b"version" => {
                        let mut v = Vec::new();
                        db::version(&mut v);
                        v.extend_from_slice(if usize::BITS == 64 {
                            b" (64-bit)\n"
                        } else {
                            b" (32-bit)\n"
                        });
                        io::write_all(1, &v);
                        return 0;
                    }
                    b"help" => {
                        io::write_all(1, USAGE);
                        return 0;
                    }
                    _ => match Mode::parse(o) {
                        Some(m) => fmt.set_mode(m),
                        None => {
                            io::write_str(2, b"sqlite3: Error: unknown option: ");
                            io::write_all(2, a);
                            io::write_str(2, b"\nUse -help for a list of options.\n");
                            return 2;
                        }
                    },
                }
            }
        } else if file.is_none() {
            file = Some(a);
        } else {
            sqls.push((i, a));
        }
        i += 1;
    }

    let path: &[u8] = file.unwrap_or(b":memory:");
    let db = match Db::open(path, open_flags(readonly)) {
        Ok(db) => db,
        Err(msg) => {
            io::write_str(2, b"Error: unable to open database \"");
            io::write_all(2, path);
            io::write_str(2, b"\": ");
            io::write_all(2, &msg);
            io::write_str(2, b"\n");
            return 1;
        }
    };
    let mut sh = Shell {
        db,
        db_path: path.to_vec(),
        fmt,
        out: Out::new(1),
        out_name: Vec::new(),
        src: Vec::new(),
        bail,
        echo,
        changes: false,
        quit: None,
    };

    // Startup file: -init FILE, else ~/.sqliterc if it exists
    if let Some(f) = init {
        if sh.read_file(f).is_none() {
            sh.error(&[b"Error: cannot open \"", f, b"\""]);
        }
    } else if !noinit {
        if let Some(home) = io::getenv(b"HOME") {
            let mut rc = home.to_vec();
            rc.extend_from_slice(b"/.sqliterc");
            sh.read_file(&rc);
        }
    }

    let mut rc = 0;
    for c in cmds {
        if !sh.run_arg(c, 0) && sh.bail {
            rc = 1;
            break;
        }
    }
    if rc == 0 && sh.quit.is_none() {
        if !sqls.is_empty() {
            for (idx, s) in sqls {
                if !sh.run_arg(s, idx) {
                    rc = 1;
                    break;
                }
                if sh.quit.is_some() {
                    break;
                }
            }
        } else {
            let tty = interactive || (!batch && io::isatty(0));
            if tty {
                let mut b = Vec::new();
                b.extend_from_slice(b"SQLite version ");
                let v = b.len();
                db::version(&mut b);
                // Keep "3.55.0 2026-12-07 14:18:39", drop the hash
                if let Some(p) = b[v..]
                    .iter()
                    .enumerate()
                    .filter(|&(_, &c)| c == b' ')
                    .nth(2)
                {
                    b.truncate(v + p.0);
                }
                b.extend_from_slice(b"\nEnter \".help\" for usage hints.\n");
                if file.is_none() {
                    b.extend_from_slice(b"Connected to a transient in-memory database.\n");
                    b.extend_from_slice(
                        b"Use \".open FILENAME\" to reopen on a persistent database.\n",
                    );
                }
                io::write_all(1, &b);
            }
            if sh.process(0, tty) > 0 && !tty {
                rc = 1;
            }
        }
    }
    sh.finish();
    sh.quit.unwrap_or(rc)
}
