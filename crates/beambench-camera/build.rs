fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/capture.m");
        cc::Build::new()
            .file("src/capture.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("beambench_capture");
        for framework in ["AVFoundation", "CoreVideo", "CoreMedia", "Foundation"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
