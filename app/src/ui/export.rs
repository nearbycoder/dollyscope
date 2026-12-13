//! The export dialog: presets, codec, frame rate, quality, then a save dialog and a progress bar.
//! On a computer with no H.264 encoder, MP4 presets show the one-time OpenH264 download instead
//! (`crate::codecs`); GIF needs no encoder.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use media::encode::Codec;
use media::openh264;
use model::Aspect;
use pipeline::{ExportFormat, ExportJob, ExportProgress};
use rune::{Color, El, Tx, col, el, icon, row};
use rune_kit::Kit;

use crate::codecs::{self, OpenH264State};
use crate::state::{ExportPreset, ToastKind, Ui};
use crate::theme::{Brand, icons};
use crate::ui::widgets::*;

/// Output size, frame rate and format for the dialog's current choices.
pub fn plan(s: &Ui) -> Option<(u32, u32, f64, ExportFormat, Option<Aspect>)> {
    let ed = s.editor.as_ref()?;
    let e = &s.export;
    let mut canvas = ed.comp.canvas;
    let aspect_override = (e.preset == ExportPreset::Social).then_some(Aspect::Vertical);
    if let Some(a) = aspect_override {
        let mut layout = ed.op.project.layout.clone();
        layout.aspect = a;
        canvas = effects::Canvas::new(ed.op.meta.screen.width, ed.op.meta.screen.height, &layout);
    }
    let codec = if e.hevc { Codec::Hevc } else { Codec::H264 };
    Some(match e.preset {
        ExportPreset::Original => {
            let (w, h) = canvas.output_size(1080);
            (w, h, e.fps as f64, ExportFormat::Mp4(codec), aspect_override)
        }
        ExportPreset::Uhd => {
            let (w, h) = canvas.output_size(2160);
            (w, h, e.fps as f64, ExportFormat::Mp4(codec), aspect_override)
        }
        ExportPreset::Web => {
            let (w, h) = canvas.output_size(720);
            (w, h, 30.0, ExportFormat::Mp4(codec), aspect_override)
        }
        ExportPreset::Social => {
            let (w, h) = canvas.output_size(1080);
            (w, h, 30.0, ExportFormat::Mp4(codec), aspect_override)
        }
        ExportPreset::Gif => {
            let (w, h) = canvas.output_size_for_width(ed.op.project.export.gif_width.min(1280));
            (w, h, ed.op.project.export.gif_fps as f64, ExportFormat::Gif, aspect_override)
        }
    })
}

const PRESET_LABELS: [&str; 5] = ["1080p", "4K", "720p", "9:16", "GIF"];

fn estimate_mb(s: &Ui, w: u32, h: u32, fps: f64, fmt: ExportFormat) -> Option<f64> {
    let d = s.editor.as_ref()?.duration();
    Some(match fmt {
        ExportFormat::Mp4(_) => media::encode::VideoConfig::bitrate_for(w, h, fps, s.export.quality, false) as f64 * d / 8.0 / 1e6 + d * 0.024,
        ExportFormat::Gif => w as f64 * h as f64 * fps * d * 0.05 / 1e6,
    })
}

pub fn dialog(s: &Ui, k: &Kit, b: &Brand) -> El {
    let e = &s.export;
    let running = e.progress.as_ref().filter(|_| e.result.is_none());
    let mut body = col()
        .key("export-dialog-body")
        .w(480.0)
        .gap(16.0)
        .padding(22.0)
        .radius(14.0)
        .fill(b.panel)
        .border(1.0, b.line)
        .shadow(20.0, 60.0, Color::BLACK.alpha(0.45))
        .child(row().gap(10.0).items_center().child(icon(&icons::EXPORT, 20.0).color(b.amber)).child(txt("Export", 17.0, 700.0, b.ink)));

    if let Some(progress) = running {
        let f = progress.fraction() as f32;
        let done = progress.done.load(Ordering::Relaxed);
        let total = progress.total.load(Ordering::Relaxed);
        body = body
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(txt("Rendering video…", 13.5, 600.0, b.ink))
                    .child(txt(format!("{:.0}%", f * 100.0), 13.5, 700.0, b.amber_text).key("export-percent")),
            )
            .child(
                el().key("export-bar")
                    .role("progressbar")
                    .label("Export progress")
                    .range_value(f as f64, 0.0, 1.0)
                    .w_full()
                    .h(8.0)
                    .radius(4.0)
                    .fill(b.raised)
                    .border(1.0, b.line)
                    .child(el().h_full().w_frac(f.clamp(0.0, 1.0)).radius(4.0).fill(b.amber)),
            )
            .child(txt(format!("{done} of {total} frames rendered"), 12.0, 400.0, b.muted))
            .child(row().w_full().justify_end().child(button(b, "export-cancel", "Cancel", None, false, |s, _| {
                if let Some(p) = &s.export.progress {
                    p.cancel.store(true, Ordering::Relaxed);
                }
            })));
    } else if let Some(result) = &e.result {
        match result {
            Ok(r) => {
                let path = r.path.clone();
                let path2 = r.path.clone();
                body = body
                    .child(
                        row()
                            .gap(8.0)
                            .items_center()
                            .child(icon(&icons::CHECK, 18.0).color(b.good))
                            .child(txt("Exported", 14.0, 650.0, b.ink).key("export-done")),
                    )
                    .child(
                        txt(
                            format!(
                                "{} · {:.1} MB · {} frames in {:.1}s · {}",
                                r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                                r.bytes as f64 / 1e6,
                                r.frames,
                                r.seconds,
                                r.encoder
                            ),
                            12.0,
                            400.0,
                            b.muted,
                        )
                        .wrap(),
                    )
                    .child(
                        row()
                            .gap(8.0)
                            .justify_end()
                            .child(button(b, "export-reveal", "Show in Folder", Some(&icons::FOLDER), false, move |_, tx| {
                                let _ = tx.reveal_path(&path);
                            }))
                            .child(button(b, "export-open", "Open", None, false, move |_, tx| {
                                let _ = tx.open_path(&path2);
                            }))
                            .child(button(b, "export-close", "Done", None, true, |s, _| {
                                s.export.open = false;
                                s.export.result = None;
                                s.export.progress = None;
                            })),
                    );
            }
            Err(err) => {
                body = body.child(txt(format!("Export failed: {err}"), 12.5, 500.0, b.tally).key("export-error").wrap()).child(row().justify_end().child(
                    button(b, "export-close", "Close", None, false, |s, _| {
                        s.export.result = None;
                        s.export.progress = None;
                    }),
                ));
            }
        }
    } else {
        let pi = ExportPreset::ALL.iter().position(|p| *p == e.preset).unwrap_or(0);
        body = body.child(segmented_row(k, b, "export-preset", "Preset", &PRESET_LABELS, pi, |s, i| s.export.preset = ExportPreset::ALL[i]));
        let blocked = mp4_blocked(s);
        if blocked {
            body = body.child(codec_card(s, b));
        } else if e.preset != ExportPreset::Gif {
            if s.hevc_available {
                body = body.child(segmented_row(
                    k,
                    b,
                    "export-codec",
                    "Codec",
                    &["H.264 (plays everywhere)", "HEVC (smaller)"],
                    if e.hevc { 1 } else { 0 },
                    |s, i| s.export.hevc = i == 1,
                ));
            }
            if matches!(e.preset, ExportPreset::Original | ExportPreset::Uhd) {
                body = body.child(segmented_row(k, b, "export-fps", "Frame rate", &["30 fps", "60 fps"], if e.fps >= 60 { 1 } else { 0 }, |s, i| {
                    s.export.fps = if i == 1 { 60 } else { 30 }
                }));
            }
            body =
                body.child(slider_row_w(k, b, "export-quality", "Quality", e.quality, 0.0..=1.0, 0.05, format!("{:.0}%", e.quality * 100.0), 436.0, |s, v| {
                    s.export.quality = v
                }));
            if s.codecs.exports_with_openh264() {
                body = body.child(
                    row()
                        .key("export-openh264-note")
                        .gap(8.0)
                        .items_center()
                        .child(icon(&icons::CHECK, 14.0).color(b.good))
                        .child(txt(format!("H.264 by OpenH264 · {}", openh264::ATTRIBUTION), 11.5, 500.0, b.muted).wrap().grow(1.0).shrink()),
                );
            }
        }
        if let Some((w, h, fps, fmt, _)) = plan(s).filter(|_| !blocked) {
            let fmt_label = match fmt {
                ExportFormat::Mp4(Codec::Hevc) => "MP4 · HEVC",
                ExportFormat::Mp4(_) => "MP4 · H.264",
                ExportFormat::Gif => "Animated GIF",
            };
            body = body.child(
                row()
                    .w_full()
                    .padding(11.0)
                    .radius(9.0)
                    .fill(b.raised)
                    .border(1.0, b.line)
                    .items_center()
                    .justify_between()
                    .child(
                        txt(format!("{w} × {h} · {fps:.0} fps · about {:.0} MB", estimate_mb(s, w, h, fps, fmt).unwrap_or(0.0).max(1.0)), 12.0, 500.0, b.ink)
                            .key("export-summary"),
                    )
                    .child(chip(fmt_label, b.muted, b.ink.alpha(0.07))),
            );
        }
        let go = if blocked {
            button_disabled(b, "export-go", "Export…", Some(&icons::EXPORT), true)
        } else {
            button(b, "export-go", "Export…", Some(&icons::EXPORT), true, choose_destination)
        };
        body = body.child(row().gap(8.0).justify_end().child(button(b, "export-cancel-dialog", "Cancel", None, false, |s, _| s.export.open = false)).child(go));
    }
    el().key("export-dialog")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(Color::BLACK.alpha(0.5))
        .modal(true, |s: &mut Ui| {
            if s.export.progress.is_none() || s.export.result.is_some() {
                s.export.open = false;
            }
        })
        .role("dialog")
        .label("Export")
        .child(body)
}

/// MP4 is picked but nothing here can encode the chosen video codec (yet).
fn mp4_blocked(s: &Ui) -> bool {
    if s.export.preset == ExportPreset::Gif {
        return false;
    }
    if s.export.hevc && s.hevc_available {
        return false;
    }
    !s.codecs.can_export_h264()
}

/// Shown in place of the MP4 settings on a computer with no H.264 encoder: the one-time,
/// opt-in OpenH264 download from Cisco, with its attribution.
fn codec_card(s: &Ui, b: &Brand) -> El {
    let size = codecs::download_size();
    let mut card = col()
        .key("codec-download-card")
        .role("group")
        .label("H.264 codec needed")
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(10.0)
        .fill(b.raised)
        .border(1.0, b.amber.alpha(0.35))
        .child(row().gap(8.0).items_center().child(icon(&icons::DOWNLOAD, 16.0).color(b.amber)).child(txt(
            "This computer has no H.264 encoder",
            13.0,
            650.0,
            b.ink,
        )));
    if s.codecs.openh264 == OpenH264State::Unsupported {
        return card.child(
            txt("MP4 export needs one, and Cisco publishes no OpenH264 codec for this kind of computer. GIF export works without it.", 12.0, 400.0, b.muted)
                .wrap()
                .key("codec-unsupported"),
        );
    }
    card = card
        .child(txt(format!("MP4 export needs one. Dollyscope can download Cisco's free OpenH264 codec ({size}) once, straight from Cisco, and use it from then on. You can remove it in Settings → Recording. GIF export works without it."), 12.0, 400.0, b.muted).wrap())
        .child(txt(openh264::ATTRIBUTION, 12.0, 600.0, b.ink).key("codec-attribution"));
    let license = link(b, "codec-license", "Cisco's license", openh264::LICENSE_URL);
    match &s.codecs.openh264 {
        OpenH264State::Downloading(p) => {
            let p = p.clamp(0.0, 1.0);
            card.child(
                el().key("codec-download-progress")
                    .role("progressbar")
                    .label("Downloading OpenH264")
                    .range_value(p as f64, 0.0, 1.0)
                    .w_full()
                    .h(6.0)
                    .radius(3.0)
                    .fill(b.line)
                    .child(el().h_full().w_frac(p).radius(3.0).fill(b.amber)),
            )
            .child(txt(format!("Downloading and verifying… {:.0}%", p * 100.0), 11.5, 500.0, b.muted).key("codec-download-status"))
        }
        OpenH264State::Failed(err) => card
            .child(
                txt(format!("Couldn't install OpenH264: {err}"), 12.0, 500.0, b.tally).wrap().key("codec-download-error").live_region(rune::LiveRegion::Polite),
            )
            .child(
                row()
                    .gap(12.0)
                    .items_center()
                    .child(
                        button(b, "codec-download-retry", "Try Again", Some(&icons::RESTART), true, |s, _| codecs::start_download(s))
                            .label("Try downloading OpenH264 again"),
                    )
                    .child(license),
            ),
        _ => card.child(
            row()
                .gap(12.0)
                .items_center()
                .child(button(b, "codec-download", &format!("Download OpenH264 ({size})"), Some(&icons::DOWNLOAD), true, |s, _| codecs::start_download(s)))
                .child(license),
        ),
    }
}

fn sanitize(name: &str) -> String {
    let n: String = name.chars().map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '-' }).collect();
    let n = n.trim().to_string();
    if n.is_empty() { "Dollyscope export".into() } else { n }
}

fn choose_destination(s: &mut Ui, tx: &mut Tx) {
    if mp4_blocked(s) {
        return;
    }
    let Some((_, _, _, fmt, _)) = plan(s) else { return };
    let ext = if matches!(fmt, ExportFormat::Gif) { "gif" } else { "mp4" };
    let title = s.editor.as_ref().map(|e| e.title.text.to_string()).unwrap_or_default();
    let dir =
        if s.settings.export_dir.is_empty() { dirs::video_dir().or_else(dirs::desktop_dir) } else { Some(std::path::PathBuf::from(&s.settings.export_dir)) };
    let mut opts = rune::FileDialogOptions { title: "Export".into(), file_name: Some(format!("{}.{ext}", sanitize(&title))), ..Default::default() }
        .filter(if ext == "gif" { "GIF" } else { "MP4 video" }, &[ext]);
    opts.directory = dir;
    tx.save_file(opts, |s: &mut Ui, result, _| match result {
        Ok(Some(path)) => start(s, path),
        Ok(None) => {}
        Err(e) => s.toast(ToastKind::Error, "Couldn't open the save dialog", e.to_string()),
    });
}

/// Starts exporting to `path` on a worker thread.
pub fn start(s: &mut Ui, path: std::path::PathBuf) {
    if s.export.progress.is_some() && s.export.result.is_none() {
        return;
    }
    let Some((w, h, fps, format, aspect)) = plan(s) else { return };
    let Some(ed) = s.editor.as_ref() else { return };
    let mut op = ed.op.clone();
    op.project.title = ed.title.text.to_string();
    let base_comp = ed.comp.clone();
    let job = ExportJob { format, path: path.clone(), width: w, height: h, fps, quality: s.export.quality };
    let progress = Arc::new(ExportProgress::default());
    s.export.progress = Some(progress.clone());
    s.export.result = None;
    if let Some(parent) = path.parent() {
        s.settings.export_dir = parent.display().to_string();
        s.save_settings();
    }
    s.spawn(
        move || {
            let comp = if let Some(a) = aspect {
                op.project.layout.aspect = a;
                op.composition()
            } else {
                base_comp
            };
            match pipeline::export(&op, &comp, &job, &progress) {
                Ok(r) => Some(Ok(r)),
                Err(pipeline::PipelineError::Cancelled) => None,
                Err(e) => Some(Err(e.to_string())),
            }
        },
        |s, outcome, _| match outcome {
            None => {
                s.export.progress = None;
                s.export.result = None;
            }
            Some(result) => {
                match &result {
                    Ok(r) => crate::notify(
                        "Export finished",
                        &format!("{} is ready.", r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                    ),
                    Err(e) => s.toast(ToastKind::Error, "Export failed", e.clone()),
                }
                s.export.result = Some(result);
            }
        },
    );
}
