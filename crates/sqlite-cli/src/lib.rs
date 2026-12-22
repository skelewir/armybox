//! SQLite command-line shell, built from the vendored upstream sources.

#![no_std]

use core::ffi::{c_char, c_int};

unsafe extern "C" {
    /// `main()` of SQLite's shell.c, renamed at build time.
    pub fn sqlite3_shell(argc: c_int, argv: *mut *mut c_char) -> c_int;
}
