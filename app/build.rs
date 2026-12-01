//! Run-time library search paths: FFmpeg's shared libraries ship beside the app (macOS bundle
//! `Contents/Frameworks`, Linux `lib/` next to the binary, Windows next to the .exe) and, in
//! development, in `third_party/ffmpeg/current/lib`.

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    match target_os.as_str() {
        "macos" => {
            println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
            println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
        }
        "linux" => {
            println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/lib");
            println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/dollyscope");
        }
        _ => {}
    }
    if let Ok(dir) = std::env::var("FFMPEG_DIR")
        && (target_os == "macos" || target_os == "linux")
    {
        let lib = std::path::Path::new(&dir).join("lib");
        let lib = lib.canonicalize().unwrap_or(lib);
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
}
