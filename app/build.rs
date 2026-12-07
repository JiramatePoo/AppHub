//! Embeds `AppHub.manifest` (per-monitor DPI v2, asInvoker) into the exe with the MSVC linker; the bin target only
//! (test binaries keep the default).
fn main() {
    println!("cargo:rerun-if-changed=AppHub.manifest");
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.ends_with("windows-msvc") {
        let manifest =
            std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("AppHub.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    }
}
