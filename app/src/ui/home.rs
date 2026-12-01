//! Home: the recording panel and the library of recordings.

use model::CaptureTarget;
use rune::{Color, El, SurfaceFit, col, el, icon, row};
use rune_kit::{Kit, Select};

use crate::recording;
use crate::state::{ToastKind, Ui, format_duration};
use crate::theme::{Brand, icons};
use crate::ui::widgets::*;

pub fn view(s: &Ui, k: &Kit, b: &Brand, layer: &mut Vec<El>) -> El {
    row().key("home").w_full().h_full().gap(18.0).padding(18.0).child(record_panel(s, k, b, layer)).child(library(s, b).grow(1.0).min_w(0.0))
}

fn record_panel(s: &Ui, k: &Kit, b: &Brand, layer: &mut Vec<El>) -> El {
    let r = &s.settings.recording;
    let target_idx = match r.target {
        CaptureTarget::Display => 0,
        CaptureTarget::Window => 1,
        CaptureTarget::Area => 2,
    };
    let mut panel = card(b)
        .key("record-panel")
        .w(320.0)
        .h_full()
        .padding(18.0)
        .gap(16.0)
        .child(
            col()
                .gap(4.0)
                .child(txt("New recording", 17.0, 700.0, b.ink))
                .child(txt("Record now — every effect stays editable afterwards.", 12.0, 400.0, b.muted).wrap()),
        )
        .child(segmented_row(k, b, "target", "Capture", &["Display", "Window", "Area"], target_idx, |s, i| {
            s.settings.recording.target = [CaptureTarget::Display, CaptureTarget::Window, CaptureTarget::Area][i];
            s.save_settings();
            s.refresh_sources();
        }));

    // What exactly to capture.
    match r.target {
        CaptureTarget::Display | CaptureTarget::Area => {
            if s.displays.len() > 1 {
                let names: Vec<String> = s.displays.iter().map(|d| d.name.clone()).collect();
                let current = s.displays.first().map(|d| d.name.clone());
                panel = panel.child(
                    Select::new("display-select", &names)
                        .label("Display")
                        .current(current.as_deref())
                        .open(s.open_select == Some("display"))
                        .fill()
                        .on_toggle(|s: &mut Ui| s.open_select = if s.open_select == Some("display") { None } else { Some("display") })
                        .on_close(|s: &mut Ui| s.open_select = None)
                        .on_choose(|s: &mut Ui, v: &str, _| {
                            if let Some(i) = s.displays.iter().position(|d| d.name == v) {
                                let d = s.displays.remove(i);
                                s.displays.insert(0, d);
                            }
                            s.open_select = None;
                        })
                        .build(k, layer),
                );
            }
            if r.target == CaptureTarget::Area {
                panel = panel.child(txt("Press Record, then drag the area to capture.", 12.0, 400.0, b.muted).wrap());
            }
        }
        CaptureTarget::Window => {
            let names: Vec<String> = s.windows.iter().map(|w| if w.title.is_empty() { w.app.clone() } else { format!("{} — {}", w.app, w.title) }).collect();
            if names.is_empty() {
                panel = panel.child(
                    txt(
                        if cfg!(target_os = "linux") {
                            "You'll choose the window when recording starts."
                        } else {
                            "No windows to record. Open the app you want to show."
                        },
                        12.0,
                        400.0,
                        b.muted,
                    )
                    .wrap(),
                );
            } else {
                let current = names.first().cloned();
                panel = panel.child(
                    Select::new("window-select", &names)
                        .label("Window")
                        .current(current.as_deref())
                        .open(s.open_select == Some("window"))
                        .fill()
                        .on_toggle(|s: &mut Ui| s.open_select = if s.open_select == Some("window") { None } else { Some("window") })
                        .on_close(|s: &mut Ui| s.open_select = None)
                        .on_choose(|s: &mut Ui, v: &str, _| {
                            if let Some(i) =
                                s.windows.iter().position(|w| (if w.title.is_empty() { w.app.clone() } else { format!("{} — {}", w.app, w.title) }) == v)
                            {
                                let w = s.windows.remove(i);
                                s.windows.insert(0, w);
                            }
                            s.open_select = None;
                        })
                        .build(k, layer),
                );
            }
        }
    }

    panel = panel
        .child(el().h(1.0).w_full().fill(b.line))
        .child(section(b, "Audio & camera"))
        .child(switch_row(k, b, "mic-toggle", "Microphone", Some(mic_detail(s).as_str()), r.record_mic, |s| {
            s.settings.recording.record_mic = !s.settings.recording.record_mic;
            s.save_settings();
        }))
        .child(switch_row(k, b, "system-audio-toggle", "System audio", Some("Sound from apps, like a video you're demoing."), r.record_system_audio, |s| {
            s.settings.recording.record_system_audio = !s.settings.recording.record_system_audio;
            s.save_settings();
        }))
        .child(switch_row(k, b, "camera-toggle", "Camera", Some("A webcam bubble you can move and resize later."), r.record_camera, |s| {
            s.settings.recording.record_camera = !s.settings.recording.record_camera;
            s.save_settings();
        }))
        .child(switch_row(k, b, "keys-toggle", "Show all typing", Some("Off: only shortcuts are recorded, so passwords never are."), r.record_all_keys, |s| {
            s.settings.recording.record_all_keys = !s.settings.recording.record_all_keys;
            s.save_settings();
        }))
        .child(el().h(1.0).w_full().fill(b.line))
        .child(segmented_row(k, b, "fps", "Frame rate", &["30 fps", "60 fps"], if r.fps >= 60 { 1 } else { 0 }, |s, i| {
            s.settings.recording.fps = if i == 1 { 60 } else { 30 };
            s.save_settings();
        }))
        .child(segmented_row(
            k,
            b,
            "resolution",
            "Max resolution",
            &["1080p", "1440p", "4K"],
            match r.max_long_side {
                0..=1920 => 0,
                1921..=2560 => 1,
                _ => 2,
            },
            |s, i| {
                s.settings.recording.max_long_side = [1920, 2560, 3840][i];
                s.save_settings();
            },
        ))
        .child(el().grow(1.0).min_h(8.0));

    let shortcut = rune::Chord::parse(&s.settings.record_shortcut).map(|c| c.label()).unwrap_or_default();
    if s.recording.is_some() || s.countdown.is_some() {
        panel = panel.child(chip("Recording…", Color::WHITE, b.tally).key("recording-chip"));
    } else {
        panel = panel.child(record_button(b, "record", "Record", &shortcut, recording::begin));
    }
    if s.perms.screen == capture::Permission::Unknown && cfg!(target_os = "macos") && !s.headless {
        panel = panel.child(
            row()
                .key("screen-permission-hint")
                .gap(8.0)
                .items_center()
                .child(icon(&icons::SHIELD, 16.0).color(b.amber))
                .child(txt("Screen recording needs permission the first time.", 11.5, 400.0, b.muted).wrap().grow(1.0).shrink()),
        );
    }
    panel
}

fn mic_detail(s: &Ui) -> String {
    if s.settings.recording.mic_device.is_empty() {
        capture::mic::default_input_name().map(|n| format!("Default: {n}")).unwrap_or_else(|| "System default input".into())
    } else {
        s.settings.recording.mic_device.clone()
    }
}

fn library(s: &Ui, b: &Brand) -> El {
    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            col()
                .gap(2.0)
                .child(txt("Recordings", 17.0, 700.0, b.ink))
                .child(txt(format!("{} in {}", s.library.len(), s.library_dir().display()), 11.5, 400.0, b.faint).truncate()),
        )
        .child(button(b, "open-library-folder", "Show in Folder", Some(&icons::FOLDER), false, |s, tx| {
            let dir = s.library_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = tx.open_path(&dir);
        }));
    if s.library.is_empty() {
        return col().key("library").w_full().h_full().gap(16.0).child(header).child(empty_state(s, b).grow(1.0));
    }
    let mut grid = el().key("library-grid").w_full().auto_fill_columns(230.0).gap(16.0);
    for (i, entry) in s.library.iter().enumerate() {
        let dir = entry.dir.clone();
        let dir2 = entry.dir.clone();
        let thumb = s.thumbs.get(entry.dir.path());
        let mut pic = el().w_full().aspect_ratio(16.0 / 10.0).radius(9.0).fill(b.raised).clip_rounded(9.0);
        if let Some(img) = thumb {
            pic = pic.pixels_fit(img.pixels(), SurfaceFit::Fill);
        } else {
            pic = pic.center().child(icon(&icons::DISPLAY, 28.0).color(b.faint));
        }
        let card = col()
            .key(format!("rec-{i}"))
            .role("button")
            .label(format!("Open {}", entry.title))
            .focusable(true)
            .gap(8.0)
            .padding(10.0)
            .radius(12.0)
            .fill(b.panel)
            .border(1.0, b.line)
            .hover_fill(b.raised)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut Ui| s.open_editor(dir.clone()))
            .on_secondary_press(move |s: &mut Ui, _, _| s.confirm_delete = Some(dir2.clone()))
            .child(pic.child(row().pin(None, None, Some(8.0), Some(8.0)).h(20.0).px(7.0).items_center().radius(6.0).fill(Color::BLACK.alpha(0.65)).child(txt(
                format_duration(entry.duration),
                11.0,
                600.0,
                Color::WHITE,
            ))))
            .child(
                col()
                    .gap(2.0)
                    .child(txt(&entry.title, 13.0, 600.0, b.ink).truncate())
                    .child(txt(format!("{} · {}", short_date(&entry.created_at), entry.source), 11.5, 400.0, b.muted).truncate()),
            );
        grid = grid.child(card);
    }
    col().key("library").w_full().h_full().gap(16.0).child(header).child(el().w_full().grow(1.0).min_h(0.0).scroll(rune::ScrollSpec::default()).child(grid))
}

fn empty_state(s: &Ui, b: &Brand) -> El {
    let shortcut = rune::Chord::parse(&s.settings.record_shortcut).map(|c| c.label()).unwrap_or_default();
    col()
        .key("library-empty")
        .w_full()
        .h_full()
        .center()
        .gap(14.0)
        .radius(16.0)
        .border(1.0, b.line)
        .fill(b.panel.alpha(0.6))
        .child(icon(&icons::SPARKLE, 34.0).color(b.amber))
        .child(txt("Your first take is one click away", 18.0, 700.0, b.ink))
        .child(
            txt("Hit Record, do your thing, stop. Dollyscope adds the zooms, the glide and the backdrop.", 13.0, 400.0, b.muted)
                .align(rune::Align::Center)
                .max_w(420.0)
                .wrap(),
        )
        .child(row().gap(6.0).items_center().child(txt("Start or stop from anywhere with", 12.0, 400.0, b.faint)).child(keycap(b, &shortcut)))
}

fn short_date(rfc3339: &str) -> String {
    // "2026-11-30T21:10:39Z" → "Nov 30, 21:10"
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (date, time) = rfc3339.split_once('T').unwrap_or((rfc3339, ""));
    let mut parts = date.split('-');
    let (_y, m, d) = (parts.next(), parts.next().and_then(|m| m.parse::<usize>().ok()), parts.next().and_then(|d| d.parse::<u32>().ok()));
    match (m, d) {
        (Some(m), Some(d)) if (1..=12).contains(&m) => format!("{} {d}, {}", months[m - 1], time.get(..5).unwrap_or("")),
        _ => rfc3339.to_string(),
    }
}

/// Loads library thumbnails into the image cache (once per recording).
pub fn load_thumbnails(s: &mut Ui) {
    let Some(cache) = &s.images else { return };
    for e in &s.library {
        if !e.has_thumbnail || s.thumbs.contains_key(e.dir.path()) {
            continue;
        }
        match std::fs::read(e.dir.thumbnail()) {
            Ok(bytes) => {
                let img = cache.load(bytes);
                s.thumbs.insert(e.dir.path().to_path_buf(), img);
            }
            Err(err) => log::debug!("thumbnail {}: {err}", e.dir.path().display()),
        }
    }
    let _ = ToastKind::Info;
}

#[cfg(test)]
mod tests {
    #[test]
    fn short_dates() {
        assert_eq!(super::short_date("2026-11-30T21:10:39Z"), "Nov 30, 21:10");
        assert_eq!(super::short_date("garbage"), "garbage");
    }
}
