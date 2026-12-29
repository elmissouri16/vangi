//! Builds apksim's own `surfacewatch` client (native/surfaceclient.*, vendored unmodified) the question for the
//! camera, and the map. Mac only, like all three.
fn main() {
    println!("cargo:rerun-if-changed=native");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") { return; }
    cc::Build::new().file("native/surfaceclient.m").flag("-fobjc-arc").opt_level(2).compile("surfaceclient");
    cc::Build::new().file("native/camera.m").flag("-fobjc-arc").opt_level(2).compile("camera");
    cc::Build::new().file("native/map.m").flag("-fobjc-arc").opt_level(2).compile("map");
    println!("cargo:rustc-link-lib=framework=AppKit"); // MapKit itself is loaded when it is needed
    println!("cargo:rustc-link-lib=framework=AVFoundation"); // Rune links it too
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=IOSurface");
    println!("cargo:rustc-link-lib=bsm");
}
