//! Compile the vendored SQLite amalgamation.

fn main() {
    println!("cargo:rerun-if-changed=vendor");
    if std::env::var_os("CARGO_FEATURE_TURSO").is_some() {
        return; // turso_sqlite3 provides the C API
    }
    cc::Build::new()
        .file("vendor/sqlite3.c")
        .include("vendor")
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
