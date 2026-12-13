//! Linux AppImage desktop integration. An AppImage is a single file the person runs from anywhere,
//! so nothing registers it with the desktop by default. On launch from an AppImage, Dollyscope
//! writes its own desktop entry and icon into the person's data folder (`~/.local/share`) pointing
//! at the AppImage so it appears in the application launcher. The .deb registers system-wide.

#[cfg(target_os = "linux")]
pub fn integrate() {
    let Some(appimage) = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from) else { return };
    let Some(data) = dirs::data_dir() else { return };
    if let Err(e) = write_entry(&data, &appimage) {
        log::warn!("desktop integration: {e}");
    }
}

#[cfg(not(target_os = "linux"))]
pub fn integrate() {}

#[cfg(target_os = "linux")]
fn write_entry(data: &std::path::Path, appimage: &std::path::Path) -> std::io::Result<()> {
    let apps = data.join("applications");
    let entry = apps.join("com.dollyscope.app.desktop");
    let text = desktop_entry(appimage);
    if std::fs::read_to_string(&entry).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::create_dir_all(&apps)?;
    let icon_dir = data.join("icons/hicolor/256x256/apps");
    std::fs::create_dir_all(&icon_dir)?;
    std::fs::write(icon_dir.join("com.dollyscope.app.png"), include_bytes!("../../packaging/icons/linux/hicolor/256x256/apps/com.dollyscope.app.png"))?;
    model::write_atomic(&entry, text.as_bytes()).map_err(std::io::Error::other)?;
    let _ = std::thread::Builder::new().name("dollyscope-desktop-db".into()).spawn(move || {
        let _ = std::process::Command::new("update-desktop-database").arg(&apps).status();
    });
    Ok(())
}

/// The desktop entry for an AppImage at `appimage` (quoted per the Desktop Entry spec).
#[cfg(any(target_os = "linux", test))]
pub fn desktop_entry(appimage: &std::path::Path) -> String {
    let path = appimage.display().to_string().replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
    format!(
        "[Desktop Entry]\nType=Application\nName=Dollyscope\nGenericName=Screen Recorder\nComment=Record your screen and get a polished demo\nExec=\"{path}\" %F\nIcon=com.dollyscope.app\nTerminal=false\nCategories=AudioVideo;Video;Recorder;\nStartupWMClass=dollyscope\nX-AppImage-Integrate=true\n"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn exec_line_quotes_the_path() {
        let e = super::desktop_entry(std::path::Path::new("/home/ada/Apps/Dolly $cope \"v1\".AppImage"));
        assert!(e.contains("Exec=\"/home/ada/Apps/Dolly \\$cope \\\"v1\\\".AppImage\" %F"), "{e}");
    }
}
