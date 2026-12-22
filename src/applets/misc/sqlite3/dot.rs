//! Dot-commands: ".tables", ".mode", ".dump", ...

use super::db::{self, SQLITE_DONE, SQLITE_ROW};
use super::output::{self, Mode, Out, push_ident, push_num};
use super::{Shell, open_flags, unescape};
use crate::io;
use alloc::vec::Vec;

const HELP: &[(&[u8], &[u8])] = &[
    (
        b".bail on|off",
        b"Stop after hitting an error.  Default OFF",
    ),
    (b".changes on|off", b"Show number of rows changed by SQL"),
    (b".databases", b"List names and files of attached databases"),
    (
        b".dump ?OPTIONS? ?OBJECTS?",
        b"Render database content as SQL (--data-only, --nosys)",
    ),
    (b".echo on|off", b"Turn command echo on or off"),
    (b".exit ?CODE?", b"Exit this program with return-code CODE"),
    (b".headers on|off", b"Turn display of headers on or off"),
    (b".help", b"Show this message"),
    (
        b".import ?--csv? ?--skip N? FILE TABLE",
        b"Import data from FILE into TABLE",
    ),
    (
        b".indexes ?PATTERN?",
        b"Show names of indexes matching PATTERN",
    ),
    (
        b".mode ?MODE? ?TABLE?",
        b"Set output mode: list csv tabs line column json insert quote",
    ),
    (b".nullvalue STRING", b"Use STRING in place of NULL values"),
    (
        b".open ?--new? ?--readonly? ?FILE?",
        b"Close existing database and reopen FILE",
    ),
    (
        b".output ?FILE?",
        b"Send output to FILE or stdout if FILE is omitted",
    ),
    (b".print STRING...", b"Print literal STRING"),
    (b".quit", b"Stop interpreting input stream, exit if primary"),
    (b".read FILE", b"Read input from FILE"),
    (
        b".schema ?PATTERN?",
        b"Show the CREATE statements matching PATTERN",
    ),
    (
        b".separator COL ?ROW?",
        b"Change the column and row separators",
    ),
    (b".show", b"Show the current values for various settings"),
    (
        b".tables ?PATTERN?",
        b"List names of tables matching LIKE pattern PATTERN",
    ),
    (
        b".timeout MS",
        b"Try opening locked tables for MS milliseconds",
    ),
];

/// Command name from its help line: ".mode ?MODE?" -> "mode"
fn command_name(help: &[u8]) -> &[u8] {
    let h = &help[1..];
    &h[..h.iter().position(|&c| c == b' ').unwrap_or(h.len())]
}

/// Full command name for an exact name or a prefix.
fn resolve(name: &[u8]) -> Option<&'static [u8]> {
    if name == b"indices" {
        return Some(b"indexes");
    }
    // An exact name, else the first (alphabetical) command it is a prefix of
    let names = || HELP.iter().map(|(h, _)| command_name(h));
    names()
        .find(|c| *c == name)
        .or_else(|| names().find(|c| c.starts_with(name)))
}

/// Split a dot-command into words. '...' is literal; "..." resolves escapes.
fn split_args(line: &[u8]) -> Vec<Vec<u8>> {
    let mut args = Vec::new();
    let mut i = 0;
    while i < line.len() {
        while i < line.len() && line[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= line.len() {
            break;
        }
        let q = line[i];
        if q == b'\'' || q == b'"' {
            let start = i + 1;
            i = start;
            while i < line.len() && line[i] != q {
                if q == b'"' && line[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            let word = &line[start..i.min(line.len())];
            args.push(if q == b'"' {
                unescape(word)
            } else {
                word.to_vec()
            });
            i += 1;
        } else {
            let start = i;
            while i < line.len() && !line[i].is_ascii_whitespace() {
                i += 1;
            }
            args.push(line[start..i].to_vec());
        }
    }
    args
}

fn parse_bool(s: &[u8]) -> Option<bool> {
    let l = s.to_ascii_lowercase();
    match &l[..] {
        b"on" | b"yes" | b"true" | b"1" => Some(true),
        b"off" | b"no" | b"false" | b"0" => Some(false),
        _ => None,
    }
}

fn parse_int(s: &[u8]) -> Option<i32> {
    let (neg, d) = match s.strip_prefix(b"-") {
        Some(d) => (true, d),
        None => (false, s),
    };
    if d.is_empty() || !d.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut n: i32 = 0;
    for &c in d {
        n = n.checked_mul(10)?.checked_add((c - b'0') as i32)?;
    }
    Some(if neg { -n } else { n })
}

/// Append a value for `.show`: in double quotes, with C-style escapes.
fn push_shown(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'"');
    for &c in s {
        match c {
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            _ => out.push(c),
        }
    }
    out.push(b'"');
}

/// Parse delimited text. Fields may be in double quotes ("" for a quote).
/// Returns (line number, fields) for each record.
fn parse_csv(data: &[u8], sep: &[u8]) -> Vec<(usize, Vec<Vec<u8>>)> {
    let mut recs = Vec::new();
    let (mut i, mut line) = (0, 1);
    let at_sep = |i: usize| !sep.is_empty() && data[i..].starts_with(sep);
    let at_eol =
        |i: usize| data[i] == b'\n' || (data[i] == b'\r' && data.get(i + 1) == Some(&b'\n'));
    while i < data.len() {
        let start_line = line;
        let mut fields = Vec::new();
        loop {
            let mut f = Vec::new();
            if data.get(i) == Some(&b'"') {
                i += 1;
                while i < data.len() {
                    if data[i] == b'"' {
                        if data.get(i + 1) == Some(&b'"') {
                            f.push(b'"');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    if data[i] == b'\n' {
                        line += 1;
                    }
                    f.push(data[i]);
                    i += 1;
                }
            }
            while i < data.len() && !at_sep(i) && !at_eol(i) {
                f.push(data[i]);
                i += 1;
            }
            fields.push(f);
            if i < data.len() && at_sep(i) {
                i += sep.len();
                continue;
            }
            if i < data.len() && data[i] == b'\r' {
                i += 1;
            }
            if i < data.len() {
                i += 1;
                line += 1;
            }
            break;
        }
        // Skip blank lines
        if !(fields.len() == 1 && fields[0].is_empty()) {
            recs.push((start_line, fields));
        }
    }
    recs
}

impl Shell {
    /// Run a dot-command line (starting with '.'). Returns false on error.
    pub(super) fn dot(&mut self, line: &[u8]) -> bool {
        let args = split_args(&line[1..]);
        let Some(first) = args.first() else {
            return true;
        };
        let Some(cmd) = resolve(first) else {
            self.error(&[
                b"Error: unknown command or invalid arguments:  \"",
                first,
                b"\". Enter \".help\" for help",
            ]);
            return false;
        };
        let a: Vec<&[u8]> = args[1..].iter().map(|v| &v[..]).collect();
        let ok = match (cmd, &a[..]) {
            (b"bail", [v]) => self.set_bool(v, |s, b| s.bail = b),
            (b"changes", [v]) => self.set_bool(v, |s, b| s.changes = b),
            (b"echo", [v]) => self.set_bool(v, |s, b| s.echo = b),
            (b"headers", [v]) => self.set_bool(v, |s, b| s.fmt.headers = Some(b)),
            (b"databases", []) => self.databases(),
            (b"dump", _) => self.dump(&a),
            (b"exit", []) | (b"quit", []) => {
                self.quit = Some(0);
                true
            }
            (b"exit", [code]) => match parse_int(code) {
                Some(c) => {
                    self.quit = Some(c);
                    true
                }
                None => self.usage(cmd),
            },
            (b"help", _) => {
                for (h, d) in HELP {
                    let mut l = h.to_vec();
                    l.resize(l.len().max(38), b' ');
                    l.extend_from_slice(d);
                    l.push(b'\n');
                    self.out.put(&l);
                }
                true
            }
            (b"import", _) => self.import(&a),
            (b"indexes", [] | [_]) => {
                let names = self.names(
                    b"SELECT name FROM sqlite_schema WHERE type='index' \
                      AND name NOT LIKE 'sqlite__%' ESCAPE '_' AND name LIKE ?1 ORDER BY 1",
                    a.first().copied().unwrap_or(b"%"),
                );
                output::write_split(&mut self.out, &names);
                true
            }
            (b"mode", []) => {
                let mut l = b"current output mode: ".to_vec();
                l.extend_from_slice(self.fmt.mode.name());
                l.push(b'\n');
                self.out.put(&l);
                true
            }
            (b"mode", [m] | [m, _]) => match Mode::parse(m) {
                Some(mode) => {
                    self.fmt.set_mode(mode);
                    if let [_, t] = &a[..] {
                        self.fmt.table = t.to_vec();
                    }
                    true
                }
                None => {
                    let mut l = b"Error: mode should be one of:".to_vec();
                    for n in Mode::names() {
                        l.push(b' ');
                        l.extend_from_slice(n);
                    }
                    self.error(&[&l]);
                    false
                }
            },
            (b"nullvalue", [v]) => {
                self.fmt.nullvalue = v.to_vec();
                true
            }
            (b"open", _) => self.open(&a),
            (b"output", [] | [_]) => self.output(a.first().copied()),
            (b"print", _) => {
                let mut l = a.join(&b' ');
                l.push(b'\n');
                self.out.put(&l);
                true
            }
            (b"read", [f]) => match self.read_file(f) {
                Some(errors) => errors == 0,
                None => {
                    self.error(&[b"Error: cannot open \"", f, b"\""]);
                    false
                }
            },
            (b"schema", [] | [_]) => {
                let sqls = self.names(
                    b"SELECT sql FROM sqlite_schema WHERE sql NOT NULL \
                      AND name NOT LIKE 'sqlite__%' ESCAPE '_' \
                      AND (name LIKE ?1 OR tbl_name LIKE ?1) ORDER BY tbl_name, type DESC, name",
                    a.first().copied().unwrap_or(b"%"),
                );
                for s in sqls {
                    self.out.put(&s);
                    self.out.put(b";\n");
                }
                true
            }
            (b"separator", [c] | [c, _]) => {
                self.fmt.colsep = c.to_vec();
                if let [_, r] = &a[..] {
                    self.fmt.rowsep = r.to_vec();
                }
                true
            }
            (b"show", []) => self.show(),
            (b"tables", [] | [_]) => {
                let names = self.names(
                    b"SELECT name FROM sqlite_schema WHERE type IN ('table','view') \
                      AND name NOT LIKE 'sqlite__%' ESCAPE '_' AND name LIKE ?1 ORDER BY 1",
                    a.first().copied().unwrap_or(b"%"),
                );
                output::write_split(&mut self.out, &names);
                true
            }
            (b"timeout", [ms]) => match parse_int(ms) {
                Some(ms) => {
                    self.db.busy_timeout(ms);
                    true
                }
                None => self.usage(cmd),
            },
            _ => self.usage(cmd),
        };
        self.out.flush();
        ok
    }

    fn usage(&mut self, cmd: &[u8]) -> bool {
        let h = HELP
            .iter()
            .find(|(h, _)| command_name(h) == cmd)
            .map_or(cmd, |(h, _)| *h);
        self.error(&[b"Usage: ", h]);
        false
    }

    fn set_bool(&mut self, v: &[u8], set: fn(&mut Shell, bool)) -> bool {
        match parse_bool(v) {
            Some(b) => {
                set(self, b);
                true
            }
            None => {
                self.error(&[b"Error: not a boolean value: \"", v, b"\""]);
                false
            }
        }
    }

    /// First column of each row of `sql`, with `?1` bound to `param`.
    fn names(&self, sql: &[u8], param: &[u8]) -> Vec<Vec<u8>> {
        let mut v = Vec::new();
        if let Ok((Some(mut stmt), _)) = self.db.prepare(sql) {
            stmt.bind_text(1, param);
            while stmt.step() == SQLITE_ROW {
                v.push(stmt.text(0).to_vec());
            }
        }
        v
    }

    fn databases(&mut self) -> bool {
        let names = self.names(
            b"SELECT name FROM pragma_database_list WHERE ?1 NOT NULL",
            b"",
        );
        for n in names {
            let mut l = n.clone();
            l.extend_from_slice(b": ");
            let f = self.db.filename(&n);
            l.extend_from_slice(if f.is_empty() { b"\"\"" } else { f });
            l.extend_from_slice(if self.db.readonly(&n) {
                b" r/o\n"
            } else {
                b" r/w\n"
            });
            self.out.put(&l);
        }
        true
    }

    fn show(&mut self) -> bool {
        let onoff = |b: bool| -> &'static [u8] { if b { b"on" } else { b"off" } };
        let mut l = Vec::new();
        let mut row = |name: &[u8], val: &[u8], quoted: bool| {
            l.resize(l.len() + 12 - name.len(), b' ');
            l.extend_from_slice(name);
            l.extend_from_slice(b": ");
            if quoted {
                push_shown(&mut l, val);
            } else {
                l.extend_from_slice(val);
            }
            l.push(b'\n');
        };
        row(b"echo", onoff(self.echo), false);
        let headers: &[u8] = match self.fmt.headers {
            Some(b) => onoff(b),
            None => b"auto",
        };
        row(b"headers", headers, false);
        row(b"mode", self.fmt.mode.name(), false);
        row(b"nullvalue", &self.fmt.nullvalue, true);
        row(
            b"output",
            if self.out_name.is_empty() {
                b"stdout"
            } else {
                &self.out_name
            },
            false,
        );
        row(b"colseparator", &self.fmt.colsep, true);
        row(b"rowseparator", &self.fmt.rowsep, true);
        row(b"filename", &self.db_path, false);
        self.out.put(&l);
        true
    }

    fn open(&mut self, a: &[&[u8]]) -> bool {
        let (mut new, mut readonly, mut path): (bool, bool, &[u8]) = (false, false, b":memory:");
        for &x in a {
            match x {
                b"--new" | b"-new" => new = true,
                b"--readonly" | b"-readonly" => readonly = true,
                _ if x.first() == Some(&b'-') => return self.usage(b"open"),
                _ => path = x,
            }
        }
        if new {
            io::unlink(path);
        }
        match db::Db::open(path, open_flags(readonly)) {
            Ok(d) => {
                self.db = d;
                self.db_path = path.to_vec();
                true
            }
            Err(msg) => {
                self.error(&[b"Error: unable to open database \"", path, b"\": ", &msg]);
                false
            }
        }
    }

    fn output(&mut self, file: Option<&[u8]>) -> bool {
        self.out.flush();
        if self.out.fd != 1 {
            io::close(self.out.fd);
        }
        self.out = Out::new(1);
        self.out_name.clear();
        let Some(f) = file.filter(|f| *f != b"-" && *f != b"stdout") else {
            return true;
        };
        let fd = io::open(f, libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC, 0o644);
        if fd < 0 {
            self.error(&[b"Error: cannot open \"", f, b"\""]);
            return false;
        }
        self.out = Out::new(fd);
        self.out_name = f.to_vec();
        true
    }

    /// .dump: write the schema and content as SQL, like upstream sqlite3.
    fn dump(&mut self, a: &[&[u8]]) -> bool {
        let (mut data_only, mut nosys) = (false, false);
        let mut cond = Vec::new();
        for &x in a {
            match x {
                b"--data-only" | b"-data-only" => data_only = true,
                b"--nosys" | b"-nosys" => nosys = true,
                _ if x.first() == Some(&b'-') => return self.usage(b"dump"),
                _ => {
                    if !cond.is_empty() {
                        cond.extend_from_slice(b" OR ");
                    }
                    cond.extend_from_slice(b"name LIKE ");
                    db::push_sql_text(&mut cond, x);
                    cond.extend_from_slice(b" ESCAPE '\\'");
                }
            }
        }
        if cond.is_empty() {
            cond.extend_from_slice(b"true");
        }
        if !data_only {
            self.out
                .put(b"PRAGMA foreign_keys=OFF;\nBEGIN TRANSACTION;\n");
        }
        self.db.exec(b"SAVEPOINT dump; PRAGMA writable_schema=ON");
        let mut writable = false;

        // Tables: (name, type, sql)
        let mut sql = b"SELECT name, type, sql FROM sqlite_schema AS o WHERE (".to_vec();
        sql.extend_from_slice(&cond);
        sql.extend_from_slice(
            b") AND type=='table' AND sql NOT NULL ORDER BY tbl_name='sqlite_sequence', rowid",
        );
        let mut tables = Vec::new();
        if let Ok((Some(mut stmt), _)) = self.db.prepare(&sql) {
            while stmt.step() == SQLITE_ROW {
                tables.push((
                    stmt.text(0).to_vec(),
                    stmt.text(1).to_vec(),
                    stmt.text(2).to_vec(),
                ));
            }
        }
        let mut l = Vec::new();
        for (name, typ, sql) in tables {
            l.clear();
            if name == b"sqlite_sequence" {
                let n = self.db.query_text(b"SELECT count(*) FROM sqlite_sequence");
                if !nosys && n.as_deref() != Some(b"0") {
                    if !writable {
                        l.extend_from_slice(b"PRAGMA writable_schema=ON;\n");
                        writable = true;
                    }
                    l.extend_from_slice(b"CREATE TABLE IF NOT EXISTS sqlite_sequence(name,seq);\n");
                    l.extend_from_slice(b"DELETE FROM sqlite_sequence;\n");
                }
            } else if name.len() == 12 && name.starts_with(b"sqlite_stat") && !nosys {
                if !data_only {
                    l.extend_from_slice(b"ANALYZE sqlite_schema;\n");
                }
            } else if name.starts_with(b"sqlite_") {
                continue;
            } else if data_only {
            } else if sql.starts_with(b"CREATE VIRTUAL TABLE") {
                if !writable {
                    l.extend_from_slice(b"PRAGMA writable_schema=ON;\n");
                    writable = true;
                }
                l.extend_from_slice(
                    b"INSERT INTO sqlite_schema(type,name,tbl_name,rootpage,sql)VALUES('table',",
                );
                db::push_sql_text(&mut l, &name);
                l.push(b',');
                db::push_sql_text(&mut l, &name);
                l.extend_from_slice(b",0,");
                db::push_sql_text(&mut l, &sql);
                l.extend_from_slice(b");\n");
                self.out.put(&l);
                continue;
            } else {
                match sql.strip_prefix(b"CREATE TABLE ") {
                    Some(rest) if matches!(rest.first(), Some(b'\'' | b'"')) => {
                        l.extend_from_slice(b"CREATE TABLE IF NOT EXISTS ");
                        l.extend_from_slice(rest);
                    }
                    _ => l.extend_from_slice(&sql),
                }
                l.extend_from_slice(b";\n");
            }
            self.out.put(&l);
            if typ == b"table" {
                self.dump_rows(&name);
            }
        }

        if !data_only {
            let mut sql = b"SELECT sql FROM sqlite_schema AS o WHERE (".to_vec();
            sql.extend_from_slice(&cond);
            sql.extend_from_slice(
                b") AND sql NOT NULL AND type IN ('index','trigger','view') \
                  ORDER BY type COLLATE NOCASE DESC",
            );
            for s in self.names(&sql, b"") {
                self.out.put(&s);
                self.out.put(b";\n");
            }
        }
        if writable {
            self.out.put(b"PRAGMA writable_schema=OFF;\n");
        }
        self.db.exec(b"PRAGMA writable_schema=OFF; RELEASE dump;");
        if !data_only {
            self.out.put(b"COMMIT;\n");
        }
        true
    }

    /// INSERT statements for all rows of a table. Generated columns are left
    /// out; an INSERT without a column list skips them too.
    fn dump_rows(&mut self, table: &[u8]) {
        let cols = self.names(
            b"SELECT name FROM pragma_table_xinfo(?1) WHERE hidden=0",
            table,
        );
        if cols.is_empty() {
            return;
        }
        let mut sel = b"SELECT ".to_vec();
        for (i, c) in cols.iter().enumerate() {
            if i > 0 {
                sel.push(b',');
            }
            push_ident(&mut sel, c);
        }
        sel.extend_from_slice(b" FROM ");
        push_ident(&mut sel, table);
        if let Ok((Some(mut stmt), _)) = self.db.prepare(&sel) {
            let mut l = Vec::new();
            while stmt.step() == SQLITE_ROW {
                l.clear();
                output::push_insert(&mut l, &stmt, table, None);
                self.out.put(&l);
            }
        }
    }

    /// .import: load delimited text into a table, creating it from the
    /// first row (the header) if it does not exist.
    fn import(&mut self, a: &[&[u8]]) -> bool {
        let mut csv = self.fmt.mode == Mode::Csv;
        let mut skip = 0usize;
        let mut pos: Vec<&[u8]> = Vec::new();
        let mut i = 0;
        while i < a.len() {
            match a[i] {
                b"--csv" | b"-csv" => csv = true,
                b"--skip" | b"-skip" => {
                    i += 1;
                    match a.get(i).and_then(|n| parse_int(n)) {
                        Some(n) if n >= 0 => skip = n as usize,
                        _ => return self.usage(b"import"),
                    }
                }
                x if x.first() == Some(&b'-') && x.len() > 1 => return self.usage(b"import"),
                x => pos.push(x),
            }
            i += 1;
        }
        let [file, table] = pos[..] else {
            return self.usage(b"import");
        };
        let fd = io::open(file, libc::O_RDONLY, 0);
        if fd < 0 {
            self.error(&[b"Error: cannot open \"", file, b"\""]);
            return false;
        }
        let data = io::read_all(fd);
        io::close(fd);
        let sep: Vec<u8> = if csv {
            b",".to_vec()
        } else {
            self.fmt.colsep.clone()
        };
        let mut recs = parse_csv(&data, &sep).into_iter().skip(skip);

        let mut quoted = Vec::new();
        quoted.push(b'"');
        for &c in table {
            if c == b'"' {
                quoted.push(b'"');
            }
            quoted.push(c);
        }
        quoted.push(b'"');

        let mut sel = b"SELECT * FROM ".to_vec();
        sel.extend_from_slice(&quoted);
        let existing = match self.db.prepare(&sel) {
            Ok((Some(s), _)) => Some(s.column_count()),
            _ => None,
        };
        let ncol = match existing {
            Some(n) => n,
            None => {
                let Some((_, header)) = recs.next() else {
                    self.error(&[file, b": empty file"]);
                    return false;
                };
                let mut create = b"CREATE TABLE ".to_vec();
                create.extend_from_slice(&quoted);
                create.extend_from_slice(b"(\n");
                for (k, h) in header.iter().enumerate() {
                    if k > 0 {
                        create.extend_from_slice(b", ");
                    }
                    create.push(b'"');
                    for &c in h {
                        if c == b'"' {
                            create.push(b'"');
                        }
                        create.push(c);
                    }
                    create.push(b'"');
                }
                create.push(b')');
                if !self.db.exec(&create) {
                    let msg = self.db.errmsg().to_vec();
                    self.error(&[b"Error: CREATE TABLE failed: ", &msg]);
                    return false;
                }
                header.len()
            }
        };

        let mut ins = b"INSERT INTO ".to_vec();
        ins.extend_from_slice(&quoted);
        ins.extend_from_slice(b" VALUES(");
        for k in 0..ncol {
            ins.extend_from_slice(if k == 0 { b"?" } else { b",?" });
        }
        ins.push(b')');
        let began = self.db.autocommit() && self.db.exec(b"BEGIN");
        let mut ok = true;
        let mut msgs: Vec<Vec<u8>> = Vec::new();
        match self.db.prepare(&ins) {
            Ok((Some(mut stmt), _)) => {
                for (line, fields) in recs {
                    if fields.len() != ncol {
                        let mut m = file.to_vec();
                        m.push(b':');
                        push_num(&mut m, line as i64);
                        m.extend_from_slice(b": expected ");
                        push_num(&mut m, ncol as i64);
                        m.extend_from_slice(b" columns but found ");
                        push_num(&mut m, fields.len() as i64);
                        m.extend_from_slice(if fields.len() < ncol {
                            b" - filling the rest with NULL"
                        } else {
                            b" - extras ignored"
                        });
                        msgs.push(m);
                    }
                    for k in 0..ncol {
                        match fields.get(k) {
                            Some(f) => stmt.bind_text(k + 1, f),
                            None => stmt.bind_null(k + 1),
                        }
                    }
                    if stmt.step() != SQLITE_DONE {
                        let mut m = file.to_vec();
                        m.push(b':');
                        push_num(&mut m, line as i64);
                        m.extend_from_slice(b": INSERT failed: ");
                        m.extend_from_slice(self.db.errmsg());
                        msgs.push(m);
                        ok = false;
                    }
                    stmt.reset();
                }
            }
            _ => {
                let mut m = b"Error: ".to_vec();
                m.extend_from_slice(self.db.errmsg());
                msgs.push(m);
                ok = false;
            }
        }
        if began {
            self.db.exec(b"COMMIT");
        }
        for m in msgs {
            self.error(&[&m]);
        }
        ok
    }
}
