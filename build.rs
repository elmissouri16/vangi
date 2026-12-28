//! Builds apksim's own `surfacewatch` client (native/, vendored unmodified). Mac only, like the feature.
fn main() {
    println!("cargo:rerun-if-changed=native");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") { return; }
    cc::Build::new().file("native/surfaceclient.m").flag("-fobjc-arc").opt_level(2).compile("surfaceclient");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=IOSurface");
    println!("cargo:rustc-link-lib=bsm");
}
