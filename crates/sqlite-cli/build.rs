//! Compile the vendored SQLite amalgamation and its CLI (shell.c).
//!
//! shell.c supports a renamed entry point: `-Dmain=sqlite3_shell`.

fn main() {
    println!("cargo:rerun-if-changed=vendor");
    cc::Build::new()
        .files(["vendor/sqlite3.c", "vendor/shell.c"])
        .include("vendor")
        .define("main", "sqlite3_shell")
        // The CLI is single-threaded: no pthread dependency.
        .define("SQLITE_THREADSAFE", "0")
        // No dlopen(): static musl builds cannot load extensions.
        .define("SQLITE_OMIT_LOAD_EXTENSION", None)
        .warnings(false)
        .compile("sqlite3");
    // ceil()/floor() are in libm on glibc and Bionic; musl has them in libc.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("musl") {
        println!("cargo:rustc-link-lib=m");
    }
}
