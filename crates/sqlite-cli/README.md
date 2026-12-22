# sqlite-cli

The SQLite command-line shell (`sqlite3`) as a C function for the armybox
`sqlite3` applet.

## Vendored sources

`vendor/` holds unchanged files from the SQLite amalgamation:

| Item    | Value |
|---------|-------|
| Version | 3.55.0 |
| Source  | https://sqlite.org/2026/sqlite-amalgamation-3550000.zip |
| SHA3-256 of zip | `d1ae05ff834bde94ce8d795034d3727ea12fae09711b96703539ba580b824214` |
| Files   | `sqlite3.c`, `sqlite3.h`, `shell.c` |
| License | Public domain (https://sqlite.org/copyright.html) |

To update, download a new amalgamation zip, check its SHA3-256 against
https://sqlite.org/download.html, copy the three files into `vendor/`, and
update this table.

## Build

`build.rs` compiles the sources with the `cc` crate, so a C compiler for the
target is necessary. Build options:

- `-Dmain=sqlite3_shell`: rename the CLI entry point.
- `SQLITE_THREADSAFE=0`: no pthread dependency.
- `SQLITE_OMIT_LOAD_EXTENSION`: no `dlopen()`; `.load` is not available.
- Links `libm` on non-musl targets (`ceil()`, `floor()`).

The shell has no readline/editline support: interactive input has no line
editing or history.
