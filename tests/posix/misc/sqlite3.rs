//! Tests for the sqlite3 applet (not a POSIX utility). Expected output is
//! what upstream sqlite3 3.55.0 prints for the same input.

use crate::posix::helpers::*;
use std::fs;

const SETUP: &str = "create table t(a integer, b text, c real); \
                     insert into t values(1,'x',1.5),(2,'y, z',NULL);";

fn sql(args: &[&str]) -> (i32, String, String) {
    let mut v = vec!["sqlite3", "-noinit"];
    v.extend_from_slice(args);
    run(&v)
}

#[test]
fn sqlite3_version() {
    let result = sql(&["-version"]);
    assert_success(&result);
    assert!(result.1.starts_with("3.55.0 "));
}

#[test]
fn sqlite3_list_mode() {
    let result = sql(&["-header", ":memory:", SETUP, "select * from t;"]);
    assert_success(&result);
    assert_stdout(&result, "a|b|c\n1|x|1.5\n2|y, z|\n");
}

#[test]
fn sqlite3_csv_mode() {
    let result = sql(&["-csv", ":memory:", SETUP, "select * from t;", "select '';"]);
    assert_success(&result);
    assert_stdout(&result, "1,x,1.5\r\n2,\"y, z\",\r\n\"\"\r\n");
}

#[test]
fn sqlite3_json_mode() {
    let result = sql(&["-json", ":memory:", SETUP, "select * from t;"]);
    assert_success(&result);
    assert_stdout(
        &result,
        "[{\"a\":1,\"b\":\"x\",\"c\":1.5},\n{\"a\":2,\"b\":\"y, z\",\"c\":null}]\n",
    );
}

#[test]
fn sqlite3_column_mode() {
    let result = sql(&[
        "-column",
        ":memory:",
        "select 1 as num, 'abc' as t union all select 12345, 'z';",
    ]);
    assert_success(&result);
    assert_stdout(&result, " num    t\n-----  ---\n    1  abc\n12345  z\n");
}

#[test]
fn sqlite3_line_mode() {
    let result = sql(&["-line", ":memory:", "select 1 as a, 'xy' as longname;"]);
    assert_success(&result);
    assert_stdout(&result, "       a: 1\nlongname: xy\n");
}

#[test]
fn sqlite3_insert_and_quote_modes() {
    let result = sql(&[
        ":memory:",
        ".mode insert foo",
        "select 1, 'it''s', x'0aff', null;",
        ".mode quote",
        "select 'a'||char(10)||'b';",
    ]);
    assert_success(&result);
    assert_stdout(
        &result,
        "INSERT INTO foo VALUES(1,'it''s',x'0aff',NULL);\nunistr('a\\u000ab')\n",
    );
}

#[test]
fn sqlite3_tables_and_schema() {
    let result = sql(&[
        ":memory:",
        "create table b(x); create table a(y); create index ia on a(y);",
        ".tables",
        ".schema a",
        ".indexes",
    ]);
    assert_success(&result);
    assert_stdout(
        &result,
        "a     b\nCREATE TABLE a(y);\nCREATE INDEX ia on a(y);\nia\n",
    );
}

#[test]
fn sqlite3_dump_round_trip() {
    let dir = setup_test_env();
    let a = dir.path().join("a.db");
    let b = dir.path().join("b.db");
    let a = a.to_str().unwrap();
    let b = b.to_str().unwrap();
    let schema = "create table t(id integer primary key autoincrement, v text, g as (id*2)); \
                  insert into t(v) values('x''y'), (char(10)), (null); \
                  create index ti on t(v); create view w as select v from t;";
    assert_success(&sql(&[a, schema]));
    let dump = sql(&[a, ".dump"]);
    assert_success(&dump);
    assert!(
        dump.1
            .starts_with("PRAGMA foreign_keys=OFF;\nBEGIN TRANSACTION;\n")
    );
    assert!(
        dump.1
            .contains("INSERT INTO t VALUES(2,unistr('\\u000a'));\n")
    );
    assert!(dump.1.ends_with("COMMIT;\n"));

    let restore = run_with_stdin(&["sqlite3", "-noinit", b], dump.1.as_bytes());
    assert_success(&restore);
    assert_eq!(sql(&[b, ".dump"]).1, dump.1);
}

#[test]
fn sqlite3_import_csv() {
    let dir = setup_test_env();
    let csv = dir.path().join("p.csv");
    fs::write(&csv, "name,age\nann,30\n\"bo, b\",4\n").unwrap();
    let result = sql(&[
        ":memory:",
        &format!(".import --csv {} p", csv.display()),
        "select * from p;",
    ]);
    assert_success(&result);
    assert_stdout(&result, "ann|30\nbo, b|4\n");
}

#[test]
fn sqlite3_output_and_read() {
    let dir = setup_test_env();
    let out = dir.path().join("out.txt");
    let script = dir.path().join("s.sql");
    fs::write(&script, "select 42;\n").unwrap();
    let result = sql(&[
        ":memory:",
        &format!(".output {}", out.display()),
        "select 7;",
        ".output",
        &format!(".read {}", script.display()),
    ]);
    assert_success(&result);
    assert_stdout(&result, "42\n");
    assert_eq!(fs::read_to_string(&out).unwrap(), "7\n");
}

#[test]
fn sqlite3_parse_error_in_argument() {
    let result = sql(&[":memory:", "selec 1", "select 2;"]);
    assert_eq!(result.0, 1);
    assert_stdout_empty(&result);
    assert_eq!(
        result.2,
        "Parse error in 3rd command line argument: near \"selec\": syntax error\n  \
         selec 1\n  ^--- error here\n"
    );
}

#[test]
fn sqlite3_stdin_errors_continue_unless_bail() {
    let input = b"select 1;\nselect * from nope;\nselect 2;\n";
    let result = run_with_stdin(&["sqlite3", "-noinit", ":memory:"], input);
    assert_eq!(result.0, 1);
    assert_stdout(&result, "1\n2\n");
    assert_eq!(result.2, "Parse error near line 2: no such table: nope\n");

    let result = run_with_stdin(&["sqlite3", "-noinit", "-bail", ":memory:"], input);
    assert_eq!(result.0, 1);
    assert_stdout(&result, "1\n");
}

#[test]
fn sqlite3_runtime_error() {
    let result = sql(&[
        ":memory:",
        "create table u(a unique);",
        "insert into u values(1),(1);",
    ]);
    assert_eq!(result.0, 1);
    assert_eq!(
        result.2,
        "Error in 4th command line argument: UNIQUE constraint failed: u.a\n"
    );
}

#[test]
fn sqlite3_usage_errors() {
    let result = sql(&["-nosuchoption"]);
    assert_eq!(result.0, 2);
    assert_stderr_contains(&result, "unknown option: -nosuchoption");

    let result = sql(&["-separator"]);
    assert_eq!(result.0, 2);

    let result = sql(&[":memory:", ".nosuchcommand"]);
    assert_eq!(result.0, 1);
}

#[test]
fn sqlite3_exit_code() {
    let input = b"select 1;\n.exit 3\nselect 2;\n";
    let result = run_with_stdin(&["sqlite3", "-noinit", ":memory:"], input);
    assert_eq!(result.0, 3);
    assert_stdout(&result, "1\n");
}

#[test]
fn sqlite3_readonly() {
    let dir = setup_test_env();
    let db = dir.path().join("ro.db");
    let db = db.to_str().unwrap();
    assert_success(&sql(&[db, "create table t(x);"]));
    let result = sql(&["-readonly", db, "insert into t values(1);"]);
    assert_eq!(result.0, 1);
    assert_stderr_contains(&result, "readonly database");
}
