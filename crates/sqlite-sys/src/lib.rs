//! FFI declarations for the vendored SQLite library: only what armybox uses.
//! See https://sqlite.org/c3ref/intro.html

#![no_std]
#![allow(non_camel_case_types)]

use core::ffi::{c_char, c_int, c_uchar, c_void};

#[cfg(feature = "turso")]
extern crate turso_sqlite3;

// Functions that turso_sqlite3 does not export
#[cfg(feature = "turso")]
pub unsafe fn sqlite3_sourceid() -> *const c_char {
    c"turso".as_ptr()
}
#[cfg(feature = "turso")]
pub unsafe fn sqlite3_error_offset(_db: *mut sqlite3) -> c_int {
    -1
}
#[cfg(feature = "turso")]
pub unsafe fn sqlite3_keyword_check(_name: *const c_char, _n: c_int) -> c_int {
    0
}

/// Database connection handle.
#[repr(C)]
pub struct sqlite3 {
    _private: [u8; 0],
}

/// Prepared statement handle.
#[repr(C)]
pub struct sqlite3_stmt {
    _private: [u8; 0],
}

pub const SQLITE_OK: c_int = 0;
pub const SQLITE_ROW: c_int = 100;
pub const SQLITE_DONE: c_int = 101;

pub const SQLITE_INTEGER: c_int = 1;
pub const SQLITE_FLOAT: c_int = 2;
pub const SQLITE_TEXT: c_int = 3;
pub const SQLITE_BLOB: c_int = 4;
pub const SQLITE_NULL: c_int = 5;

pub const SQLITE_OPEN_READONLY: c_int = 0x01;
pub const SQLITE_OPEN_READWRITE: c_int = 0x02;
pub const SQLITE_OPEN_CREATE: c_int = 0x04;
pub const SQLITE_OPEN_URI: c_int = 0x40;

/// Destructor argument that makes SQLite copy bound data.
pub const SQLITE_TRANSIENT: isize = -1;

unsafe extern "C" {
    pub fn sqlite3_libversion() -> *const c_char;
    #[cfg(not(feature = "turso"))]
    pub fn sqlite3_sourceid() -> *const c_char;
    pub fn sqlite3_open_v2(
        filename: *const c_char,
        db: *mut *mut sqlite3,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    pub fn sqlite3_close_v2(db: *mut sqlite3) -> c_int;
    pub fn sqlite3_errmsg(db: *mut sqlite3) -> *const c_char;
    #[cfg(not(feature = "turso"))]
    pub fn sqlite3_error_offset(db: *mut sqlite3) -> c_int;
    pub fn sqlite3_prepare_v2(
        db: *mut sqlite3,
        sql: *const c_char,
        n: c_int,
        stmt: *mut *mut sqlite3_stmt,
        tail: *mut *const c_char,
    ) -> c_int;
    pub fn sqlite3_step(stmt: *mut sqlite3_stmt) -> c_int;
    pub fn sqlite3_reset(stmt: *mut sqlite3_stmt) -> c_int;
    pub fn sqlite3_finalize(stmt: *mut sqlite3_stmt) -> c_int;
    pub fn sqlite3_column_count(stmt: *mut sqlite3_stmt) -> c_int;
    pub fn sqlite3_column_name(stmt: *mut sqlite3_stmt, i: c_int) -> *const c_char;
    pub fn sqlite3_column_type(stmt: *mut sqlite3_stmt, i: c_int) -> c_int;
    pub fn sqlite3_column_text(stmt: *mut sqlite3_stmt, i: c_int) -> *const c_uchar;
    pub fn sqlite3_column_blob(stmt: *mut sqlite3_stmt, i: c_int) -> *const c_void;
    pub fn sqlite3_column_bytes(stmt: *mut sqlite3_stmt, i: c_int) -> c_int;
    pub fn sqlite3_column_int64(stmt: *mut sqlite3_stmt, i: c_int) -> i64;
    pub fn sqlite3_bind_text(
        stmt: *mut sqlite3_stmt,
        i: c_int,
        text: *const c_char,
        n: c_int,
        destructor: isize,
    ) -> c_int;
    pub fn sqlite3_bind_null(stmt: *mut sqlite3_stmt, i: c_int) -> c_int;
    pub fn sqlite3_complete(sql: *const c_char) -> c_int;
    pub fn sqlite3_changes64(db: *mut sqlite3) -> i64;
    pub fn sqlite3_total_changes64(db: *mut sqlite3) -> i64;
    pub fn sqlite3_get_autocommit(db: *mut sqlite3) -> c_int;
    pub fn sqlite3_busy_timeout(db: *mut sqlite3, ms: c_int) -> c_int;
    pub fn sqlite3_db_filename(db: *mut sqlite3, schema: *const c_char) -> *const c_char;
    pub fn sqlite3_db_readonly(db: *mut sqlite3, schema: *const c_char) -> c_int;
    #[cfg(not(feature = "turso"))]
    pub fn sqlite3_keyword_check(name: *const c_char, n: c_int) -> c_int;
    pub fn sqlite3_mprintf(fmt: *const c_char, ...) -> *mut c_char;
    pub fn sqlite3_free(p: *mut c_void);
}
