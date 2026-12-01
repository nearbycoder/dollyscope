//! The update check: reads releases of the public site repo from GitHub, downloads that release's
//! `latest.json` and `latest.json.sig`, verifies the signature against the key compiled in, and
//! offers the newer version. It runs at most once a day and can be turned off.

use licensing::UpdateManifest;

use crate::state::{Ui, UpdateInfo, UpdateState};

const RELEASES: &str = "https://api.github.com/repos/nearbycoder/dollyscope-site/releases?per_page=10";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(15))).build().into()
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    let mut res = agent()
        .get(url)
        .header("User-Agent", concat!("Dollyscope/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json, application/octet-stream")
        .call()
        .map_err(|e| e.to_string())?;
    res.body_mut().with_config().limit(8 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())
}

/// Finds the newest signed manifest among recent releases (pre-releases included while the app
/// itself is a pre-release).
pub fn fetch_latest() -> Result<Option<UpdateManifest>, String> {
    let key = licensing::update_public_key().ok_or("this build has no update key")?;
    let body = get(RELEASES)?;
    let releases: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let current = env!("CARGO_PKG_VERSION");
    let include_pre = licensing::Version::parse(current).is_some_and(|v| v.is_prerelease());
    let mut best: Option<UpdateManifest> = None;
    for r in releases.as_array().into_iter().flatten() {
        if r["draft"].as_bool() == Some(true) || (r["prerelease"].as_bool() == Some(true) && !include_pre) {
            continue;
        }
        let assets = r["assets"].as_array().cloned().unwrap_or_default();
        let url_of = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name)).and_then(|a| a["browser_download_url"].as_str()).map(str::to_string);
        let (Some(json_url), Some(sig_url)) = (url_of("latest.json"), url_of("latest.json.sig")) else { continue };
        let json = get(&json_url)?;
        let sig = String::from_utf8(get(&sig_url)?).map_err(|e| e.to_string())?;
        let m = licensing::verify_manifest(&json, &sig, &key).map_err(|e| e.to_string())?;
        if best.as_ref().is_none_or(|b| m.is_newer_than(&b.version)) {
            best = Some(m);
        }
    }
    Ok(best.filter(|m| m.is_newer_than(current)))
}

/// Checks in the background (`manual` skips the once-a-day limit).
pub fn check(s: &mut Ui, manual: bool) {
    if s.headless || (!manual && !s.settings.check_updates) {
        return;
    }
    if !manual
        && let Ok(last) = time::OffsetDateTime::parse(&s.settings.last_update_check, &time::format_description::well_known::Rfc3339)
        && (time::OffsetDateTime::now_utc() - last).whole_hours() < 24
    {
        return;
    }
    s.update = UpdateState::Checking;
    s.settings.last_update_check = model::RecordingMeta::now_rfc3339();
    s.save_settings();
    s.spawn(fetch_latest, move |s, r, _| match r {
        Ok(Some(m)) => {
            let url = m.asset_for_this_platform().map(|a| a.url.clone()).unwrap_or_else(|| format!("{}download/", crate::ui::SITE_URL));
            s.update = UpdateState::Available(m.version.clone());
            s.update_info = Some(UpdateInfo { version: m.version, notes: m.notes, url });
            if manual || !s.headless {
                s.toast(crate::state::ToastKind::Info, "An update is available", "See Settings → Updates.");
            }
        }
        Ok(None) => s.update = UpdateState::UpToDate,
        Err(e) => s.update = UpdateState::Failed(e),
    });
}
