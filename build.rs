//! Windows (MSVC) only: embed the manifest and match the Linux stack size.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rerun-if-changed=win/armybox.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}/win/armybox.manifest");
        // Applets keep large buffers on the stack; Linux gives 8 MiB.
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
}
