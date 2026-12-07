//! Embeds `AppHub.manifest` (per-monitor DPI v2, asInvoker) with the MSVC linker and the app icon (`AppHub.rc`,
//! resource 1) into the `AppHub` binary only (test binaries keep the defaults).
fn main() {
    println!("cargo:rerun-if-changed=AppHub.manifest");
    println!("cargo:rerun-if-changed=AppHub.rc");
    println!("cargo:rerun-if-changed=AppHub.ico");
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.ends_with("windows-msvc") {
        let manifest =
            std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("AppHub.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
        // Required: a build without the icon must fail, not ship the generic exe icon.
        if let Err(e) = embed_resource::compile_for("AppHub.rc", ["AppHub"], embed_resource::NONE).manifest_required() {
            panic!("app icon resource: {e}");
        }
    }
}
