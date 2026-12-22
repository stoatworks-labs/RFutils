fn main() {
    println!("cargo:rerun-if-changed=native");
    // The target, not the host: `cfg!` here would describe the build machine.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new()
        .file("native/StoatworksPermissions.m")
        .flag("-fobjc-arc")
        .compile("stoatworks_permissions");
    for framework in [
        "AVFoundation",
        "ApplicationServices",
        "CoreServices",
        "Foundation",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
