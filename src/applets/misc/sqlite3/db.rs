//! Thin wrappers over the SQLite C API.

use alloc::vec::Vec;
use core::ffi::{c_char, c_int};
use core::marker::PhantomData;
use core::ptr;
use sqlite_sys as ffi;

pub use ffi::{SQLITE_BLOB, SQLITE_DONE, SQLITE_FLOAT, SQLITE_INTEGER, SQLITE_NULL, SQLITE_ROW};
pub use ffi::{SQLITE_OPEN_CREATE, SQLITE_OPEN_READONLY, SQLITE_OPEN_READWRITE, SQLITE_OPEN_URI};

/// Copy bytes into a NUL-terminated buffer for C.
pub fn cstr(s: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len() + 1);
    v.extend_from_slice(s);
    v.push(0);
    v
}

/// Bytes of a C string (empty for NULL).
fn bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        &[]
    } else {
        // SAFETY: SQLite returns NUL-terminated strings
        unsafe { crate::io::cstr_to_slice(p as *const u8) }
    }
}

/// "3.55.0 2026-12-07 14:18:39 <hash>"
pub fn version(out: &mut Vec<u8>) {
    out.extend_from_slice(bytes(unsafe { ffi::sqlite3_libversion() }));
    out.push(b' ');
    out.extend_from_slice(bytes(unsafe { ffi::sqlite3_sourceid() }));
}

/// True if `sql` ends with a complete SQL statement.
pub fn complete(sql: &[u8]) -> bool {
    let c = cstr(sql);
    unsafe { ffi::sqlite3_complete(c.as_ptr() as *const c_char) != 0 }
}

/// True if `name` is an SQL keyword.
pub fn is_keyword(name: &[u8]) -> bool {
    unsafe { ffi::sqlite3_keyword_check(name.as_ptr() as *const c_char, name.len() as c_int) != 0 }
}

/// Append `text` as an SQL string literal, like sqlite3_mprintf("%#Q"):
/// 'it''s', or unistr('...') when it holds control characters.
pub fn push_sql_text(out: &mut Vec<u8>, text: &[u8]) {
    let c = cstr(text);
    unsafe {
        let p = ffi::sqlite3_mprintf(b"%#Q\0".as_ptr() as *const c_char, c.as_ptr());
        out.extend_from_slice(bytes(p));
        ffi::sqlite3_free(p as *mut core::ffi::c_void);
    }
}

/// An open database connection.
pub struct Db {
    raw: *mut ffi::sqlite3,
}

impl Db {
    pub fn open(path: &[u8], flags: c_int) -> Result<Db, Vec<u8>> {
        let p = cstr(path);
        let mut raw = ptr::null_mut();
        let rc = unsafe {
            ffi::sqlite3_open_v2(p.as_ptr() as *const c_char, &mut raw, flags, ptr::null())
        };
        let db = Db { raw };
        if rc != ffi::SQLITE_OK {
            return Err(db.errmsg().to_vec());
        }
        Ok(db)
    }

    pub fn errmsg(&self) -> &[u8] {
        bytes(unsafe { ffi::sqlite3_errmsg(self.raw) })
    }

    /// Byte offset of the last error in the SQL text, or -1.
    pub fn error_offset(&self) -> i32 {
        unsafe { ffi::sqlite3_error_offset(self.raw) }
    }

    pub fn changes(&self) -> i64 {
        unsafe { ffi::sqlite3_changes64(self.raw) }
    }

    pub fn total_changes(&self) -> i64 {
        unsafe { ffi::sqlite3_total_changes64(self.raw) }
    }

    pub fn autocommit(&self) -> bool {
        unsafe { ffi::sqlite3_get_autocommit(self.raw) != 0 }
    }

    pub fn busy_timeout(&self, ms: i32) {
        unsafe { ffi::sqlite3_busy_timeout(self.raw, ms) };
    }

    /// File name of an attached schema ("" for in-memory).
    pub fn filename(&self, schema: &[u8]) -> &[u8] {
        let s = cstr(schema);
        bytes(unsafe { ffi::sqlite3_db_filename(self.raw, s.as_ptr() as *const c_char) })
    }

    pub fn readonly(&self, schema: &[u8]) -> bool {
        let s = cstr(schema);
        unsafe { ffi::sqlite3_db_readonly(self.raw, s.as_ptr() as *const c_char) == 1 }
    }

    /// Prepare the first statement of `sql`. Returns the statement (None for
    /// only whitespace or comments) and the number of bytes it used.
    pub fn prepare(&self, sql: &[u8]) -> Result<(Option<Stmt<'_>>, usize), ()> {
        let mut raw = ptr::null_mut();
        let mut tail: *const c_char = ptr::null();
        let rc = unsafe {
            ffi::sqlite3_prepare_v2(
                self.raw,
                sql.as_ptr() as *const c_char,
                sql.len() as c_int,
                &mut raw,
                &mut tail,
            )
        };
        if rc != ffi::SQLITE_OK {
            return Err(());
        }
        let used = if tail.is_null() {
            sql.len()
        } else {
            tail as usize - sql.as_ptr() as usize
        };
        let stmt = if raw.is_null() {
            None
        } else {
            Some(Stmt {
                raw,
                _db: PhantomData,
            })
        };
        Ok((stmt, used))
    }

    /// Run SQL that returns no rows. Returns false on error.
    pub fn exec(&self, sql: &[u8]) -> bool {
        let mut rest = sql;
        while !rest.is_empty() {
            let Ok((stmt, used)) = self.prepare(rest) else {
                return false;
            };
            if used == 0 {
                break;
            }
            rest = &rest[used..];
            if let Some(mut s) = stmt {
                while s.step() == ffi::SQLITE_ROW {}
                if !s.finish() {
                    return false;
                }
            }
        }
        true
    }

    /// First column of the first row of a query, as text.
    pub fn query_text(&self, sql: &[u8]) -> Option<Vec<u8>> {
        let (stmt, _) = self.prepare(sql).ok()?;
        let mut s = stmt?;
        if s.step() != ffi::SQLITE_ROW {
            return None;
        }
        Some(s.text(0).to_vec())
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe { ffi::sqlite3_close_v2(self.raw) };
    }
}

/// A prepared statement. Column values stay valid until the next `step()`.
pub struct Stmt<'a> {
    raw: *mut ffi::sqlite3_stmt,
    _db: PhantomData<&'a Db>,
}

impl Stmt<'_> {
    /// SQLITE_ROW, SQLITE_DONE or an error code.
    pub fn step(&mut self) -> c_int {
        unsafe { ffi::sqlite3_step(self.raw) }
    }

    /// Reset for another run; false if the last run failed.
    pub fn reset(&mut self) -> bool {
        unsafe { ffi::sqlite3_reset(self.raw) == ffi::SQLITE_OK }
    }

    /// Finalize; false if the last run failed.
    pub fn finish(self) -> bool {
        let raw = self.raw;
        core::mem::forget(self);
        unsafe { ffi::sqlite3_finalize(raw) == ffi::SQLITE_OK }
    }

    pub fn column_count(&self) -> usize {
        unsafe { ffi::sqlite3_column_count(self.raw) as usize }
    }

    pub fn column_name(&self, i: usize) -> &[u8] {
        bytes(unsafe { ffi::sqlite3_column_name(self.raw, i as c_int) })
    }

    pub fn column_type(&self, i: usize) -> c_int {
        unsafe { ffi::sqlite3_column_type(self.raw, i as c_int) }
    }

    /// Value as text (blobs as raw bytes).
    pub fn text(&self, i: usize) -> &[u8] {
        unsafe {
            let p = ffi::sqlite3_column_text(self.raw, i as c_int);
            let n = ffi::sqlite3_column_bytes(self.raw, i as c_int);
            if p.is_null() {
                &[]
            } else {
                core::slice::from_raw_parts(p, n as usize)
            }
        }
    }

    pub fn blob(&self, i: usize) -> &[u8] {
        unsafe {
            let p = ffi::sqlite3_column_blob(self.raw, i as c_int) as *const u8;
            let n = ffi::sqlite3_column_bytes(self.raw, i as c_int);
            if p.is_null() {
                &[]
            } else {
                core::slice::from_raw_parts(p, n as usize)
            }
        }
    }

    pub fn int64(&self, i: usize) -> i64 {
        unsafe { ffi::sqlite3_column_int64(self.raw, i as c_int) }
    }

    /// Bind NULL to parameter `i` (1-based).
    pub fn bind_null(&mut self, i: usize) {
        unsafe { ffi::sqlite3_bind_null(self.raw, i as c_int) };
    }

    /// Bind text to parameter `i` (1-based). SQLite copies the bytes.
    pub fn bind_text(&mut self, i: usize, v: &[u8]) {
        unsafe {
            ffi::sqlite3_bind_text(
                self.raw,
                i as c_int,
                v.as_ptr() as *const c_char,
                v.len() as c_int,
                ffi::SQLITE_TRANSIENT,
            )
        };
    }
}

impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        unsafe { ffi::sqlite3_finalize(self.raw) };
    }
}
