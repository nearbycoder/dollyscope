//! Run-time library search paths: FFmpeg's shared libraries ship beside the app (macOS bundle
//! `Contents/Frameworks`, Linux `lib/dollyscope` next to `bin/`, Windows next to the .exe) and, in
//! development, in `third_party/ffmpeg/current/lib`. Packaging builds (`DOLLYSCOPE_PACKAGING=1`)
//! leave the development path out. On Windows it also embeds the icon and version info.

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo:rerun-if-env-changed=DOLLYSCOPE_PACKAGING");
    let packaging = std::env::var_os("DOLLYSCOPE_PACKAGING").is_some();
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
        && !packaging
        && (target_os == "macos" || target_os == "linux")
    {
        let lib = std::path::Path::new(&dir).join("lib");
        let lib = lib.canonicalize().unwrap_or(lib);
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }
    if target_os == "windows" {
        windows_resources();
    }
}

/// Icon, version info and manifest for the .exe.
fn windows_resources() {
    let icon = "../packaging/icons/windows/dollyscope.ico";
    println!("cargo:rerun-if-changed={icon}");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon)
        .set("ProductName", "Dollyscope")
        .set("FileDescription", "Dollyscope")
        .set("CompanyName", "Dollyscope")
        .set("LegalCopyright", "© Dollyscope")
        .set("OriginalFilename", "dollyscope.exe")
        .set("ProductVersion", &version)
        .set("FileVersion", &version);
    if let Err(e) = res.compile() {
        println!("cargo:warning=couldn't embed Windows resources: {e}");
    }
}
