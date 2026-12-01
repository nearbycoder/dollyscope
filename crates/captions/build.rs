//! Lets this crate's tests and examples find FFmpeg's shared libraries at run time: the libraries
//! use `@rpath` / `$ORIGIN` install names, so the test binaries get an rpath to the build in
//! `FFMPEG_DIR`. Apps add their own rpaths (bundle-relative) in their build scripts.

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        link_clang_runtime();
    }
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

/// whisper.cpp's Metal code uses `@available`, which compiles to `__isPlatformVersionAtLeast`
/// calls when the deployment target is older than the SDK (release builds target macOS 13). That
/// function lives in clang's runtime library, which rustc's link line leaves out.
fn link_clang_runtime() {
    let out = std::process::Command::new("xcrun").args(["clang", "--print-resource-dir"]).output();
    let Ok(out) = out else { return };
    let dir = std::path::PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()).join("lib/darwin");
    if dir.join("libclang_rt.osx.a").exists() {
        println!("cargo:rustc-link-search=native={}", dir.display());
        println!("cargo:rustc-link-lib=static=clang_rt.osx");
    }
}
