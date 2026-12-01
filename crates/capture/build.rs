//! Lets this crate's tests and examples find FFmpeg's shared libraries at run time: the libraries
//! use `@rpath` / `$ORIGIN` install names, so the test binaries get an rpath to the build in
//! `FFMPEG_DIR`. Apps add their own rpaths (bundle-relative) in their build scripts.

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let Ok(dir) = std::env::var("FFMPEG_DIR") else { return };
    let lib = std::path::Path::new(&dir).join("lib");
    let lib = lib.canonicalize().unwrap_or(lib);
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" || target_os == "linux" {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
    if target_os == "macos" {
        // ScreenCaptureKit's bridge is Swift; its runtime lives in the OS at /usr/lib/swift.
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
