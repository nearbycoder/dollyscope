//! Settings: general, recording, about & updates.

use std::sync::OnceLock;

use capture::Permission;
use model::settings::ThemePreference;
use rune::{El, col, el, icon, row};
use rune_kit::Kit;

use crate::codecs::{self, OpenH264State};
use crate::state::{SettingsTab, Ui, UpdateState};
use crate::theme::{Brand, icons};
use crate::ui::widgets::*;
use crate::ui::{REPO_URL, SITE_URL};

const TABS: [(SettingsTab, &str, &str); 3] = [
    (SettingsTab::General, "General", "settings-tab-general"),
    (SettingsTab::Recording, "Recording", "settings-tab-recording"),
    (SettingsTab::About, "About", "settings-tab-about"),
];

pub fn view(s: &Ui, k: &Kit, b: &Brand, _layer: &mut Vec<El>) -> El {
    let mut nav = col().key("settings-nav").w(196.0).gap(4.0).padding(14.0).role("tablist").label("Settings sections");
    for (tab, label, key) in TABS {
        let active = s.settings_tab == tab;
        nav = nav.child(
            row()
                .key(key)
                .role("tab")
                .label(label)
                .checked(active)
                .focusable(true)
                .focus_ring(2.0, 2.0, b.amber)
                .h(36.0)
                .px(12.0)
                .items_center()
                .radius(8.0)
                .fill(if active { b.amber.alpha(0.14) } else { rune::Color::TRANSPARENT })
                .hover_fill(b.ink.alpha(0.05))
                .cursor(rune::Cursor::Pointer)
                .press_on_return()
                .on_press(move |s: &mut Ui| s.settings_tab = tab)
                .child(txt(label, 13.0, if active { 650.0 } else { 500.0 }, if active { b.amber_text } else { b.ink })),
        );
    }
    let content = match s.settings_tab {
        SettingsTab::General => general(s, k, b),
        SettingsTab::Recording => recording(s, k, b),
        SettingsTab::About => about(s, k, b),
    };
    row().key("settings").w_full().h_full().child(nav.fill(b.panel).border_sides([0.0, 1.0, 0.0, 0.0], b.line).h_full()).child(
        k.scroll_bar(el().grow(1.0).h_full().min_w(0.0).scroll(rune::ScrollSpec::default()).child(content.max_w(660.0).w_full().padding(28.0).gap(18.0))),
    )
}

fn heading(b: &Brand, title: &str, sub: &str) -> El {
    col().gap(4.0).child(txt(title, 20.0, 700.0, b.ink)).child(txt(sub, 12.5, 400.0, b.muted).wrap())
}

fn general(s: &Ui, k: &Kit, b: &Brand) -> El {
    let theme_idx = match s.settings.theme {
        ThemePreference::System => 0,
        ThemePreference::Light => 1,
        ThemePreference::Dark => 2,
    };
    col()
        .key("settings-general")
        .child(heading(b, "General", "How Dollyscope looks and where it keeps your recordings."))
        .child(segmented_row(k, b, "theme", "Appearance", &["System", "Light", "Dark"], theme_idx, |s, i| {
            s.settings.theme = [ThemePreference::System, ThemePreference::Light, ThemePreference::Dark][i];
            s.save_settings();
        }))
        .child(
            col().gap(6.0).child(txt("Library folder", 12.5, 500.0, b.ink)).child(
                row()
                    .gap(10.0)
                    .items_center()
                    .padding(10.0)
                    .radius(10.0)
                    .fill(b.raised)
                    .border(1.0, b.line)
                    .child(txt(short_path(&s.library_dir()), 12.0, 500.0, b.muted).truncate_middle().grow(1.0).min_w(0.0).shrink())
                    .child(button(b, "library-change", "Change…", Some(&icons::FOLDER), false, |_s, tx| {
                        tx.open_folder(rune::FileDialogOptions { title: "Choose the library folder".into(), ..Default::default() }, |s: &mut Ui, r, _| {
                            if let Ok(Some(p)) = r {
                                s.settings.library = p.display().to_string();
                                s.save_settings();
                                s.refresh_library();
                            }
                        });
                    })),
            ),
        )
        .child(switch_row(k, b, "reduce-motion", "Reduce motion in the app", Some("Your exports are unaffected."), s.settings.reduce_motion, |s| {
            s.settings.reduce_motion = !s.settings.reduce_motion;
            s.save_settings();
        }))
}

fn perm_row(b: &Brand, key: &str, title: &str, detail: &str, p: Permission, which: &'static str) -> El {
    // Linux has no ahead-of-time permissions: the portal (Wayland) or nothing (X11) decides when a
    // recording starts, so "unknown" there means "asked when used", with nothing to click.
    let linux = cfg!(target_os = "linux");
    let (label, fg, action) = match p {
        Permission::Granted => ("Allowed", b.good, None),
        Permission::NotNeeded => ("Not needed", b.faint, None),
        Permission::Unknown if linux => ("Asked when used", b.faint, None),
        Permission::Denied if linux => ("Not allowed", b.tally, None),
        Permission::Denied => ("Not allowed", b.tally, Some("Open Settings…")),
        Permission::Unknown => ("Not set", b.amber, Some("Allow…")),
    };
    let mut r = row()
        .key(key)
        .w_full()
        .gap(12.0)
        .padding(12.0)
        .radius(10.0)
        .fill(b.raised)
        .border(1.0, b.line)
        .items_center()
        .child(col().gap(2.0).grow(1.0).shrink().child(txt(title, 13.0, 600.0, b.ink)).child(txt(detail, 11.5, 400.0, b.muted).wrap()))
        .child(chip(label, fg, fg.alpha(0.14)));
    if let Some(action) = action {
        r = r.child(button(b, &format!("{key}-grant"), action, None, false, move |s, _| {
            match (which, p) {
                ("screen", Permission::Unknown) => capture::request_screen_permission(),
                ("microphone", Permission::Unknown) => capture::request_microphone_permission(),
                ("camera", Permission::Unknown) => capture::request_camera_permission(),
                ("input", Permission::Unknown) => capture::request_input_permission(),
                _ => capture::open_permission_settings(which),
            }
            s.perms = capture::permissions();
        }));
    }
    r
}

pub fn permissions_list(s: &Ui, b: &Brand) -> El {
    let p = s.perms;
    col()
        .key("permissions")
        .gap(8.0)
        .child(perm_row(b, "perm-screen", "Screen recording", "Required to capture your screen.", p.screen, "screen"))
        .child(perm_row(b, "perm-mic", "Microphone", "To record your voice. Optional.", p.microphone, "microphone"))
        .child(perm_row(b, "perm-camera", "Camera", "For the webcam bubble. Optional.", p.camera, "camera"))
        .child(perm_row(
            b,
            "perm-input",
            if cfg!(target_os = "macos") { "Keyboard (Input Monitoring)" } else { "Keyboard" },
            "To show shortcuts and zoom toward typing. Optional; typing is never stored unless you ask.",
            p.input,
            "input",
        ))
}

fn recording(s: &Ui, k: &Kit, b: &Brand) -> El {
    let r = &s.settings.recording;
    col()
        .key("settings-recording")
        .child(heading(b, "Recording", "Defaults for new recordings, and the permissions Dollyscope uses."))
        .child(segmented_row(
            k,
            b,
            "countdown",
            "Countdown",
            &["None", "3 s", "5 s"],
            match r.countdown {
                0 => 0,
                1..=3 => 1,
                _ => 2,
            },
            |s, i| {
                s.settings.recording.countdown = [0, 3, 5][i];
                s.save_settings();
            },
        ))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(col().gap(2.0).child(txt("Start / stop recording", 12.5, 500.0, b.ink)).child(txt("Works from any app.", 11.5, 400.0, b.muted)))
                .child(keycap(b, s.record_shortcut_label())),
        )
        .child(section(b, "Video encoder"))
        .child(encoder_settings(s, b))
        .child(section(b, "Permissions"))
        .child(permissions_list(s, b))
}

/// Which H.264 encoder recordings and exports use, and the optional OpenH264 codec (where people
/// turn it on or off, so it carries Cisco's attribution).
fn encoder_settings(s: &Ui, b: &Brand) -> El {
    let (title, detail, status, fg) = match &s.codecs.hardware {
        None => ("H.264 encoder".to_string(), "Checking this computer's encoders…", "Checking", b.faint),
        Some(hw) if !hw.is_empty() => {
            (format!("H.264 encoder: {}", codecs::encoder_label(hw[0])), "Recordings and exports use your computer's own hardware encoder.", "Hardware", b.good)
        }
        Some(_) => (
            "No hardware H.264 encoder".to_string(),
            "New recordings use Motion JPEG: the same picture, in larger files. MP4 export needs the OpenH264 codec; GIF export always works.",
            "Motion JPEG",
            b.amber,
        ),
    };
    let mut c = col().key("encoder-settings").gap(8.0).child(
        row()
            .key("encoder-status")
            .w_full()
            .gap(12.0)
            .padding(12.0)
            .radius(10.0)
            .fill(b.raised)
            .border(1.0, b.line)
            .items_center()
            .child(col().gap(2.0).grow(1.0).shrink().child(txt(title, 13.0, 600.0, b.ink)).child(txt(detail, 11.5, 400.0, b.muted).wrap()))
            .child(chip(status, fg, fg.alpha(0.14))),
    );
    if let Some(r) = openh264_row(s, b) {
        c = c.child(r);
    }
    c
}

fn openh264_row(s: &Ui, b: &Brand) -> Option<El> {
    let state = &s.codecs.openh264;
    let relevant = s.codecs.needs_openh264() || matches!(state, OpenH264State::Installed | OpenH264State::Downloading(_) | OpenH264State::Failed(_));
    if !relevant {
        return None;
    }
    let (status, fg, note) = match state {
        OpenH264State::Unsupported => ("Not available".to_string(), b.faint, "Cisco publishes no OpenH264 codec for this kind of computer.".to_string()),
        OpenH264State::Missing => (
            "Not installed".to_string(),
            b.amber,
            format!("Downloaded from Cisco ({}) only if you ask, and checked against the copy Dollyscope expects.", codecs::download_size()),
        ),
        OpenH264State::Downloading(p) => (format!("Downloading {:.0}%", p * 100.0), b.amber, "Downloading from Cisco and verifying…".to_string()),
        OpenH264State::Installed => {
            ("Installed".to_string(), b.good, "Used for H.264 while this computer has no hardware encoder. Remove it to turn it off.".to_string())
        }
        OpenH264State::Failed(e) => ("Failed".to_string(), b.tally, e.clone()),
    };
    let text = col()
        .gap(2.0)
        .grow(1.0)
        .shrink()
        .child(txt(format!("OpenH264 {}", media::openh264::VERSION), 13.0, 600.0, b.ink))
        .child(txt(media::openh264::ATTRIBUTION, 11.5, 500.0, b.muted).key("openh264-attribution"))
        .child(txt(note, 11.5, 400.0, b.muted).wrap().key("openh264-note"))
        .child(link(b, "openh264-license", "Cisco's license", media::openh264::LICENSE_URL));
    let mut r =
        row().key("openh264-status").w_full().gap(12.0).padding(12.0).radius(10.0).fill(b.raised).border(1.0, b.line).items_center().child(text).child(chip(
            &status,
            fg,
            fg.alpha(0.14),
        ));
    r = match state {
        OpenH264State::Installed => {
            r.child(button(b, "openh264-remove", "Remove", Some(&icons::TRASH), false, |s, _| codecs::remove(s)).label("Remove OpenH264"))
        }
        OpenH264State::Missing => {
            r.child(button(b, "openh264-download", "Download", Some(&icons::DOWNLOAD), true, |s, _| codecs::start_download(s)).label("Download OpenH264"))
        }
        OpenH264State::Failed(_) => r.child(
            button(b, "openh264-retry", "Try Again", Some(&icons::RESTART), true, |s, _| codecs::start_download(s)).label("Try downloading OpenH264 again"),
        ),
        _ => r,
    };
    Some(r)
}

fn about(s: &Ui, k: &Kit, b: &Brand) -> El {
    let openh264 = if s.codecs.openh264 == OpenH264State::Installed {
        "Installed at your request."
    } else {
        "Downloaded from Cisco only if you ask, on computers without a hardware H.264 encoder."
    };
    let status = match &s.update {
        UpdateState::Idle => format!("You're on version {}.", env!("CARGO_PKG_VERSION")),
        UpdateState::Checking => "Checking…".into(),
        UpdateState::UpToDate => format!("Version {} is the latest.", env!("CARGO_PKG_VERSION")),
        UpdateState::Available(v) => format!("Version {v} is available."),
        UpdateState::Failed(e) => format!("Couldn't check: {e}"),
    };
    let mut c = col()
        .key("settings-about")
        .child(
            row().gap(14.0).items_center().child(icon(&icons::MARK, 42.0).color(b.amber)).child(
                col()
                    .gap(4.0)
                    .child(
                        row()
                            .gap(10.0)
                            .items_center()
                            .child(txt("Dollyscope", 22.0, 750.0, b.ink))
                            .child(chip("Free and open source (MIT)", b.good, b.good.alpha(0.14)).key("about-foss-badge")),
                    )
                    .child(txt(format!("Version {}", env!("CARGO_PKG_VERSION")), 12.5, 500.0, b.muted).key("about-version")),
            ),
        )
        .child(txt("Screen recordings that look professionally edited. Free and open source (MIT) for Windows, macOS and Linux.", 13.0, 400.0, b.ink).wrap())
        .child(
            row()
                .gap(8.0)
                .child(button(b, "about-source", "View source on GitHub", Some(&icons::EXTERNAL), false, |_, tx| {
                    let _ = tx.open_url(REPO_URL);
                }))
                .child(button(b, "about-site", "Website", Some(&icons::EXTERNAL), false, |_, tx| {
                    let _ = tx.open_url(SITE_URL);
                })),
        )
        .child(el().h(1.0).w_full().fill(b.line))
        .child(section(b, "Updates"))
        .child(switch_row(
            k,
            b,
            "updates-auto",
            "Check for updates automatically",
            Some("Once a day from GitHub Releases. Every release manifest is Ed25519-signed; nothing about you is sent."),
            s.settings.check_updates,
            |s| {
                s.settings.check_updates = !s.settings.check_updates;
                s.save_settings();
            },
        ))
        .child(row().w_full().gap(12.0).items_center().justify_between().child(txt(status, 12.5, 500.0, b.muted).key("update-status")).child(
            if matches!(s.update, UpdateState::Checking) || s.update_info.as_ref().is_some_and(|i| i.progress.is_some()) {
                button_disabled(b, "updates-check", "Check for updates", None, false)
            } else {
                button(b, "updates-check", "Check for updates", None, false, |s, _| crate::updater::check(s, true))
            },
        ));

    if let Some(info) = &s.update_info {
        let url = info.url.clone();
        let mut card = col()
            .key("update-card")
            .gap(10.0)
            .padding(14.0)
            .radius(10.0)
            .fill(b.raised)
            .border(1.0, b.amber.alpha(0.35))
            .child(row().gap(8.0).items_center().child(txt(format!("Dollyscope {}", info.version), 14.0, 650.0, b.ink)).child(chip(
                "Update available",
                b.amber_text,
                b.amber.alpha(0.14),
            )))
            .child(txt(summary(&info.notes), 12.0, 400.0, b.muted).wrap());
        if let Some(p) = info.progress {
            let p = p.clamp(0.0, 1.0);
            card = card.child(el().w_full().h(6.0).radius(3.0).fill(b.line).child(el().h_full().w_frac(p).radius(3.0).fill(b.amber))).child(
                txt(format!("Downloading… {:.0}%", p * 100.0), 12.0, 500.0, b.muted).key("update-progress").role("progressbar").range_value(p as f64, 0.0, 1.0),
            );
        } else if let Some(file) = &info.file {
            let file = file.clone();
            card = card
                .child(
                    txt(format!("Downloaded and verified: {}", file.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()), 12.0, 500.0, b.good)
                        .key("update-verified"),
                )
                .child(row().child(button(
                    b,
                    "update-open",
                    if cfg!(target_os = "linux") { "Show in folder" } else { "Open installer" },
                    None,
                    true,
                    move |_, tx| crate::updater::open_installer(&file, tx),
                )));
        } else if let Some(asset) = &info.asset {
            card = card.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(button(
                        b,
                        "update-download",
                        &format!("Download ({:.0} MB)", asset.size as f64 / 1_048_576.0),
                        Some(&icons::DOWNLOAD),
                        true,
                        |s, _| crate::updater::download(s),
                    ))
                    .child(txt("Ed25519 signature & SHA-256 verified", 11.5, 400.0, b.faint)),
            );
        } else {
            card = card.child(row().child(button(b, "update-download", "Open the download page", None, true, move |_, tx| {
                let _ = tx.open_url(&url);
            })));
        }
        if let Some(e) = &info.error {
            card = card.child(txt(e, 12.0, 500.0, b.tally).wrap().key("update-error"));
        }
        c = c.child(card);
    }

    c.child(el().h(1.0).w_full().fill(b.line))
        .child(
            col()
                .gap(6.0)
                .padding(14.0)
                .radius(10.0)
                .fill(b.raised)
                .border(1.0, b.line)
                .child(row().gap(8.0).items_center().child(icon(&icons::SHIELD, 16.0).color(b.good)).child(txt("Private by design", 13.0, 650.0, b.ink)))
                .child(txt("No account. No telemetry. Recordings never leave your computer. Captions are transcribed on this computer.", 12.0, 400.0, b.muted).wrap()),
        )
        .child(txt(format!("Built with Rune, wgpu and FFmpeg ({}, LGPL-2.1+, dynamically linked). Third-party notices are listed in THIRD_PARTY_NOTICES.md inside the app.", cached_ffmpeg_version()), 11.5, 400.0, b.faint).wrap())
        .child(txt(format!("{} {openh264}", media::openh264::ATTRIBUTION), 11.5, 400.0, b.faint).wrap().key("about-openh264"))
}

fn cached_ffmpeg_version() -> &'static str {
    static VER: OnceLock<String> = OnceLock::new();
    VER.get_or_init(media::ffmpeg_version).as_str()
}

/// The release notes' first paragraph as plain text (the manifest carries Markdown).
fn summary(notes: &str) -> String {
    let first = notes.split("\n\n").map(str::trim).find(|p| !p.is_empty()).unwrap_or("");
    first.replace("**", "").replace('`', "")
}
