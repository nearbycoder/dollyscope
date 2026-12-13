//! The update check: reads releases of the public `nearbycoder/dollyscope` repo from GitHub,
//! downloads that release's `latest.json` and `latest.json.sig`, verifies the signature against
//! the key compiled in, and offers the newer version. It runs at most once a day and can be turned off.

use updates::UpdateManifest;

use crate::state::{Ui, UpdateInfo, UpdateState};

const RELEASES: &str = "https://api.github.com/repos/nearbycoder/dollyscope/releases?per_page=10";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(15))).build().into()
}

fn get(http: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut res = http
        .get(url)
        .header("User-Agent", concat!("Dollyscope/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json, application/octet-stream")
        .call()
        .map_err(|e| e.to_string())?;
    res.body_mut().with_config().limit(8 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())
}

/// Finds the newest signed manifest among recent releases (pre-releases included while the app
/// itself is a pre-release), if it's newer than this version.
pub fn fetch_latest() -> Result<Option<UpdateManifest>, String> {
    fetch_newest_filtered(env!("CARGO_PKG_VERSION"), true).map(|m| m.filter(|m| m.is_newer_than(env!("CARGO_PKG_VERSION"))))
}

/// The newest release with a valid signed manifest, as seen by version `current`.
pub fn fetch_newest(current: &str) -> Result<Option<UpdateManifest>, String> {
    fetch_newest_filtered(current, false)
}

fn fetch_newest_filtered(current: &str, only_newer: bool) -> Result<Option<UpdateManifest>, String> {
    let key = updates::update_public_key().ok_or("this build has no update key")?;
    let http = agent();
    let body = get(&http, RELEASES)?;
    let releases: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let current_ver = updates::Version::parse(current);
    let include_pre = current_ver.as_ref().is_some_and(|v| v.is_prerelease());
    let mut best: Option<(updates::Version, UpdateManifest)> = None;
    let mut last_err: Option<String> = None;
    for r in releases.as_array().into_iter().flatten() {
        if r["draft"].as_bool() == Some(true) || (r["prerelease"].as_bool() == Some(true) && !include_pre) {
            continue;
        }
        let tag_ver = r["tag_name"].as_str().and_then(updates::Version::parse);
        // Skip releases that are already <= current (for background checks) or <= best found.
        if only_newer
            && let (Some(tv), Some(cv)) = (&tag_ver, &current_ver)
            && tv <= cv
        {
            continue;
        }
        if let (Some((best_ver, _)), Some(tv)) = (&best, &tag_ver)
            && tv <= best_ver
        {
            continue;
        }
        let Some(assets) = r["assets"].as_array() else { continue };
        let url_of = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name)).and_then(|a| a["browser_download_url"].as_str());
        let (Some(json_url), Some(sig_url)) = (url_of("latest.json"), url_of("latest.json.sig")) else { continue };
        let fetch_one = || -> Result<UpdateManifest, String> {
            let json = get(&http, json_url)?;
            let sig = String::from_utf8(get(&http, sig_url)?).map_err(|e| e.to_string())?;
            updates::verify_manifest(&json, &sig, &key).map_err(|e| e.to_string())
        };
        let m = match fetch_one() {
            Ok(m) => m,
            Err(e) => {
                log::warn!("skipping release {:?}: {e}", r["tag_name"].as_str());
                last_err = Some(e);
                continue;
            }
        };
        let Some(ver) = updates::Version::parse(&m.version) else { continue };
        if best.as_ref().is_none_or(|(b, _)| ver > *b) {
            best = Some((ver, m));
        }
    }
    if best.is_none()
        && let Some(e) = last_err
    {
        return Err(e);
    }
    Ok(best.map(|(_, m)| m))
}

/// Strips any directory components from an update asset name so a malformed manifest can never
/// write outside the downloads folder.
fn safe_asset_name(name: &str) -> &str {
    std::path::Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty() && *n != "." && *n != "..").unwrap_or("Dollyscope-update")
}

/// Downloads this computer's installer next to the person's other downloads, checks it against the
/// signed manifest's SHA-256 (a mismatch deletes it), then opens it: the disk image on macOS, the
/// installer on Windows, the file manager on Linux.
pub fn download(s: &mut Ui) {
    let Some(info) = s.update_info.as_mut() else { return };
    let Some(asset) = info.asset.clone() else { return };
    if info.progress.is_some() {
        return;
    }
    info.progress = Some(0.0);
    info.error = None;
    info.file = None;
    let dest = dirs::download_dir().unwrap_or_else(std::env::temp_dir).join(safe_asset_name(&asset.name));
    let post = s.poster();
    s.spawn(
        move || {
            let report = |p: f32| {
                post(Box::new(move |s: &mut Ui, _| {
                    if let Some(i) = s.update_info.as_mut()
                        && i.progress.is_some()
                    {
                        i.progress = Some(p);
                    }
                }));
            };
            captions::download(&asset.url, &dest, &asset.sha256, asset.size, report).map(|_| dest).map_err(|e| match e {
                captions::CaptionError::Checksum => {
                    "The download didn't match the signed checksum, so it was deleted. Try again, or download from the website.".to_string()
                }
                e => format!("Couldn't download the update: {e}"),
            })
        },
        |s, result, tx| {
            let Some(info) = s.update_info.as_mut() else { return };
            info.progress = None;
            match result {
                Ok(path) => {
                    open_installer(&path, tx);
                    info.file = Some(path);
                }
                Err(e) => info.error = Some(e),
            }
        },
    );
}

pub fn open_installer(path: &std::path::Path, tx: &mut rune::Tx) {
    if cfg!(target_os = "linux") {
        let _ = tx.reveal_path(path);
    } else {
        let _ = tx.open_path(path);
    }
}

/// Checks in the background (`manual` skips the once-a-day limit).
pub fn check(s: &mut Ui, manual: bool) {
    if s.headless || (!manual && !s.settings.check_updates) {
        return;
    }
    if matches!(s.update, UpdateState::Checking) || s.update_info.as_ref().is_some_and(|i| i.progress.is_some()) {
        return;
    }
    if !manual
        && let Ok(last) = time::OffsetDateTime::parse(&s.settings.last_update_check, &time::format_description::well_known::Rfc3339)
        && (time::OffsetDateTime::now_utc() - last).whole_hours() < 24
    {
        return;
    }
    s.update = UpdateState::Checking;
    s.spawn(fetch_latest, move |s, r, _| match r {
        Ok(Some(m)) => {
            s.settings.last_update_check = model::RecordingMeta::now_rfc3339();
            s.save_settings();
            let asset = m.asset_for_this_platform().cloned();
            s.update = UpdateState::Available(m.version.clone());
            s.update_info =
                Some(UpdateInfo { version: m.version, notes: m.notes, url: format!("{}download/", crate::ui::SITE_URL), asset, ..Default::default() });
            if manual || !s.headless {
                s.toast(crate::state::ToastKind::Info, "An update is available", "See Settings → About.");
            }
        }
        Ok(None) => {
            s.settings.last_update_check = model::RecordingMeta::now_rfc3339();
            s.save_settings();
            s.update = UpdateState::UpToDate;
        }
        Err(e) => s.update = UpdateState::Failed(e),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_update_asset_names() {
        assert_eq!(safe_asset_name("Dollyscope-1.0.1.dmg"), "Dollyscope-1.0.1.dmg");
        assert_eq!(safe_asset_name("../../evil.dmg"), "evil.dmg");
        assert_eq!(safe_asset_name("/etc/passwd"), "passwd");
        assert_eq!(safe_asset_name(".."), "Dollyscope-update");
        assert_eq!(safe_asset_name(""), "Dollyscope-update");
    }
}
