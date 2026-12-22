# sqlite-sys

The SQLite library for the armybox `sqlite3` applet, with the FFI
declarations the applet uses. The command-line shell itself is armybox's own
Rust code (`src/applets/misc/sqlite3/`), not SQLite's `shell.c`.

## Vendored sources

`vendor/` holds unchanged files from the SQLite amalgamation:

| Item    | Value |
|---------|-------|
| Version | libSQL 0.2.3 (SQLite 3.47.0) — size experiment |
| Source  | https://github.com/tursodatabase/libsql `libsql-ffi/bundled/src/` at `ebdb7b6` |
| SHA3-256 of zip | (git checkout, no zip) |
| Files   | `sqlite3.c`, `sqlite3.h` |
| License | Public domain (https://sqlite.org/copyright.html) |

To update, download a new amalgamation zip, check its SHA3-256 against
https://sqlite.org/download.html, copy the two files into `vendor/`, and
update this table.

## Build

`build.rs` compiles `sqlite3.c` with the `cc` crate, so a C compiler for the
target is necessary. The library uses the amalgamation's default features,
with these changes:

- `SQLITE_THREADSAFE=0`: no pthread dependency.
- `SQLITE_OMIT_LOAD_EXTENSION`: no `dlopen()`.
- Links `libm` on non-musl targets (`ceil()`, `floor()`).
