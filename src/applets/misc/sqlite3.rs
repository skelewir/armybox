//! sqlite3 - SQLite command-line shell
//!
//! Runs the upstream SQLite CLI (shell.c), vendored in crates/sqlite-cli.

use core::ffi::c_char;

/// sqlite3 - SQLite command-line shell
///
/// # Synopsis
/// ```text
/// sqlite3 [OPTIONS] [FILENAME [SQL...]]
/// ```
///
/// # Description
/// Upstream SQLite shell. Run `sqlite3 -help` for the options.
pub fn sqlite3(argc: i32, argv: *const *const u8) -> i32 {
    // SAFETY: argv is the NULL-terminated argv that main() received.
    unsafe { sqlite_cli::sqlite3_shell(argc, argv as *mut *mut c_char) }
}
