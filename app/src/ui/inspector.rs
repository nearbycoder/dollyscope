//! The editor's inspector: an icon rail and one panel per tab.

use std::sync::OnceLock;

use model::{Aspect, Background, CameraShape, KeyDetail, KeystrokeMode, OverlayPosition, Rgba, ZoomFocus, ZoomSpeed};
use render::backgrounds::{GRADIENTS, PRESETS};
use rune::{Color, El, col, el, icon, row};
use rune_kit::Kit;

use crate::state::{Editor, Sel, Tab, Ui};
use crate::theme::{Brand, icons};
use crate::ui::widgets::*;

fn tab_icon(t: Tab) -> &'static rune::Icon {
    match t {
        Tab::Background => &icons::BACKDROP,
        Tab::Frame => &icons::LAYOUT,
        Tab::Cursor => &icons::CURSOR,
        Tab::Zoom => &icons::ZOOM,
        Tab::Camera => &icons::CAMERA,
        Tab::Overlays => &icons::CAPTIONS,
        Tab::Audio => &icons::SPEAKER,
    }
}

pub fn view(s: &Ui, ed: &Editor, k: &Kit, b: &Brand, layer: &mut Vec<El>) -> El {
    let mut rail = col()
        .key("inspector-rail")
        .w(52.0)
        .h_full()
        .py(10.0)
        .gap(4.0)
        .items_center()
        .border_sides([0.0, 1.0, 0.0, 0.0], b.line)
        .role("tablist")
        .label("Inspector");
    for t in Tab::ALL {
        rail = rail.child(tab_icon_button(b, t.key(), tab_icon(t), t.label(), ed.tab == t, move |s, _| {
            if let Some(ed) = s.editor.as_mut() {
                ed.tab = t;
            }
        }));
    }
    let panel = match ed.tab {
        Tab::Background => background(ed, k, b),
        Tab::Frame => frame(ed, k, b),
        Tab::Cursor => cursor(ed, k, b),
        Tab::Zoom => zoom(ed, k, b),
        Tab::Camera => camera(ed, k, b),
        Tab::Overlays => overlays(s, ed, k, b),
        Tab::Audio => audio(ed, k, b),
    };
    let _ = layer;
    row().key("inspector").w(340.0).h_full().fill(b.panel).border_sides([0.0, 0.0, 0.0, 1.0], b.line).child(rail).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(row().h(46.0).px(16.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], b.line).child(txt(ed.tab.label(), 14.0, 700.0, b.ink)))
            .child(
                k.scroll_bar(el().w_full().grow(1.0).min_h(0.0).scroll(rune::ScrollSpec::default()).child(panel.w_full().px(16.0).pt(14.0).pb(20.0).gap(16.0))),
            ),
    )
}

fn edit(s: &mut Ui, key: &'static str, f: impl FnOnce(&mut model::Project)) {
    if let Some(ed) = s.editor.as_mut() {
        ed.edit(key, f);
    }
}

// ---- Background ----

struct PresetSwatch {
    id: &'static str,
    name: &'static str,
    key: String,
    base: Color,
    blobs: Vec<([f32; 2], f32, [(f32, Color); 2])>,
}

struct GradientSwatch {
    name: &'static str,
    key: String,
    angle: f32,
    angle_rad: f32,
    stops_c: Vec<(f32, Color)>,
    model_stops: Vec<(f32, Rgba)>,
}

struct SolidSwatch {
    key: String,
    label: String,
    rgba: Rgba,
    color: Color,
}

fn preset_swatches() -> &'static [PresetSwatch] {
    static CACHE: OnceLock<Vec<PresetSwatch>> = OnceLock::new();
    CACHE.get_or_init(|| {
        PRESETS
            .iter()
            .map(|p| PresetSwatch {
                id: p.id,
                name: p.name,
                key: format!("bg-{}", p.id),
                base: crate::theme::hex(p.base).unwrap_or(Color::BLACK),
                blobs: p
                    .blobs
                    .iter()
                    .map(|blob| {
                        let c = crate::theme::hex(blob.color).unwrap_or(Color::BLACK);
                        ([blob.x, blob.y], blob.r * 90.0, [(0.0, c.alpha(blob.strength)), (1.0, c.alpha(0.0))])
                    })
                    .collect(),
            })
            .collect()
    })
}

fn gradient_swatches() -> &'static [GradientSwatch] {
    static CACHE: OnceLock<Vec<GradientSwatch>> = OnceLock::new();
    CACHE.get_or_init(|| {
        GRADIENTS
            .iter()
            .map(|(name, angle, stops)| GradientSwatch {
                name,
                key: format!("gradient-{}", name.to_lowercase()),
                angle: *angle,
                angle_rad: angle.to_radians(),
                stops_c: stops.iter().map(|(t, h)| (*t, crate::theme::hex(h).unwrap_or(Color::BLACK))).collect(),
                model_stops: stops.iter().map(|(t, h)| (*t, Rgba::parse(h).unwrap_or(Rgba::rgb(0, 0, 0)))).collect(),
            })
            .collect()
    })
}

fn solid_swatches() -> &'static [SolidSwatch] {
    static CACHE: OnceLock<Vec<SolidSwatch>> = OnceLock::new();
    CACHE.get_or_init(|| {
        const SOLIDS: [&str; 8] = ["#0b0b0e", "#1f2937", "#f5f3ee", "#ffffff", "#ffb13b", "#ff453a", "#2f6fd6", "#16a34a"];
        SOLIDS
            .iter()
            .map(|&hex| SolidSwatch {
                key: format!("solid-{}", &hex[1..]),
                label: format!("Solid {hex}"),
                rgba: Rgba::parse(hex).unwrap(),
                color: crate::theme::hex(hex).unwrap(),
            })
            .collect()
    })
}

fn swatch_preset(b: &Brand, p: &'static PresetSwatch, selected: bool) -> El {
    let mut tile = el()
        .key(p.key.as_str())
        .role("radio")
        .label(p.name)
        .help(p.name)
        .checked(selected)
        .focusable(true)
        .focus_ring(2.0, 2.0, b.amber)
        .press_on_return()
        .w_full()
        .aspect_ratio(16.0 / 10.0)
        .radius(8.0)
        .fill(p.base)
        .clip_rounded(8.0)
        .border(if selected { 2.0 } else { 1.0 }, if selected { b.amber } else { b.line })
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut Ui| edit(s, "bg", |pr| pr.background = Background::Preset { id: p.id.into() }));
    for &(center, radius, stops) in &p.blobs {
        tile = tile.radial_gradient(center, radius, stops);
    }
    tile
}

fn background(ed: &Editor, k: &Kit, b: &Brand) -> El {
    let bg = &ed.op.project.background;
    let mut grid = el().w_full().equal_columns(3).gap(8.0);
    for p in preset_swatches() {
        let sel = matches!(bg, Background::Preset { id } if id == p.id);
        grid = grid.child(swatch_preset(b, p, sel));
    }
    let mut gradients = el().w_full().equal_columns(3).gap(8.0);
    for g in gradient_swatches() {
        let sel = matches!(bg, Background::Gradient { stops, .. } if *stops == g.model_stops);
        let angle = g.angle;
        gradients = gradients.child(
            el().key(g.key.as_str())
                .role("radio")
                .label(g.name)
                .help(g.name)
                .checked(sel)
                .focusable(true)
                .focus_ring(2.0, 2.0, b.amber)
                .press_on_return()
                .w_full()
                .aspect_ratio(16.0 / 10.0)
                .radius(8.0)
                .linear_gradient(g.angle_rad, g.stops_c.clone())
                .border(if sel { 2.0 } else { 1.0 }, if sel { b.amber } else { b.line })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut Ui| edit(s, "bg", |pr| pr.background = Background::Gradient { angle, stops: g.model_stops.clone() })),
        );
    }
    let mut solid_row = row().w_full().gap(6.0).flex_wrap();
    for sw in solid_swatches() {
        let sel = matches!(bg, Background::Solid { color } if *color == sw.rgba);
        let c = sw.rgba;
        solid_row = solid_row.child(
            el().key(sw.key.as_str())
                .role("radio")
                .label(sw.label.as_str())
                .checked(sel)
                .focusable(true)
                .focus_ring(2.0, 2.0, b.amber)
                .press_on_return()
                .size(26.0, 26.0)
                .radius(13.0)
                .fill(sw.color)
                .border(if sel { 2.0 } else { 1.0 }, if sel { b.amber } else { b.line })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut Ui| edit(s, "bg", |pr| pr.background = Background::Solid { color: c })),
        );
    }
    let blur_amount = if let Background::Blur { amount } = bg { Some(*amount) } else { None };
    let mut c = col()
        .key("panel-background")
        .child(section(b, "Backdrops"))
        .child(grid)
        .child(section(b, "Gradients"))
        .child(gradients)
        .child(section(b, "Solid"))
        .child(solid_row)
        .child(section(b, "From your recording"))
        .child(switch_row(k, b, "bg-blur", "Blurred recording", Some("The screen itself, softly blurred behind the frame."), blur_amount.is_some(), |s| {
            edit(s, "bg", |p| {
                p.background = if matches!(p.background, Background::Blur { .. }) { Background::default() } else { Background::Blur { amount: 0.6 } }
            })
        }));
    if let Some(a) = blur_amount {
        c = c.child(slider_row(k, b, "blur-amount", "Blur", a, 0.0..=1.0, 0.05, format!("{:.0}%", a * 100.0), |s, v| {
            edit(s, "blur", |p| p.background = Background::Blur { amount: v })
        }));
    }
    c.child(section(b, "Image")).child(button(
        b,
        "bg-image",
        if matches!(bg, Background::Image { .. }) { "Change image…" } else { "Choose image…" },
        Some(&icons::FOLDER),
        false,
        |_s, tx| {
            let opts =
                rune::FileDialogOptions { title: "Choose a background image".into(), ..Default::default() }.filter("Images", &["png", "jpg", "jpeg", "webp"]);
            tx.open_file(opts, |s: &mut Ui, result, _| {
                if let Ok(Some(path)) = result {
                    edit(s, "bg", |p| p.background = Background::Image { path: path.display().to_string() });
                }
            });
        },
    ))
}

// ---- Frame ----

fn aspect_labels() -> &'static [&'static str] {
    static LABELS: OnceLock<Vec<&'static str>> = OnceLock::new();
    LABELS.get_or_init(|| Aspect::ALL.iter().map(|a| a.label()).collect())
}

fn frame(ed: &Editor, k: &Kit, b: &Brand) -> El {
    let l = &ed.op.project.layout;
    let aspect_idx = Aspect::ALL.iter().position(|a| *a == l.aspect).unwrap_or(0);
    col()
        .key("panel-frame")
        .child(segmented_row(k, b, "aspect", "Aspect ratio", aspect_labels(), aspect_idx, |s, i| edit(s, "aspect", |p| p.layout.aspect = Aspect::ALL[i])))
        .child(slider_row(k, b, "padding", "Padding", l.padding, 0.0..=0.3, 0.005, format!("{:.0}%", l.padding * 100.0), |s, v| {
            edit(s, "padding", |p| p.layout.padding = v)
        }))
        .child(slider_row(k, b, "radius", "Corner radius", l.radius, 0.0..=60.0, 1.0, format!("{:.0}", l.radius), |s, v| {
            edit(s, "radius", |p| p.layout.radius = v)
        }))
        .child(slider_row(k, b, "shadow", "Shadow", l.shadow, 0.0..=1.0, 0.05, format!("{:.0}%", l.shadow * 100.0), |s, v| {
            edit(s, "shadow", |p| p.layout.shadow = v)
        }))
        .child(slider_row(k, b, "inset", "Inset (trim edges)", l.inset, 0.0..=80.0, 1.0, format!("{:.0} px", l.inset), |s, v| {
            edit(s, "inset", |p| p.layout.inset = v)
        }))
}

// ---- Cursor ----

fn cursor(ed: &Editor, k: &Kit, b: &Brand) -> El {
    let c = &ed.op.project.cursor;
    let mut col_ = col()
        .key("panel-cursor")
        .child(switch_row(k, b, "cursor-show", "Show cursor", None, c.show, |s| edit(s, "cursor-show", |p| p.cursor.show = !p.cursor.show)));
    if c.show {
        col_ = col_
            .child(slider_row(k, b, "cursor-size", "Size", c.size, 0.5..=4.0, 0.1, format!("{:.1}×", c.size), |s, v| {
                edit(s, "cursor-size", |p| p.cursor.size = v)
            }))
            .child(slider_row(
                k,
                b,
                "cursor-smoothing",
                "Smoothing",
                c.smoothing,
                0.0..=1.0,
                0.05,
                if c.smoothing < 0.05 { "Off".into() } else { format!("{:.0}%", c.smoothing * 100.0) },
                |s, v| edit(s, "cursor-smoothing", |p| p.cursor.smoothing = v),
            ))
            .child(switch_row(k, b, "cursor-idle", "Hide when still", Some("Fades out after a couple of seconds without movement."), c.hide_when_idle, |s| {
                edit(s, "cursor-idle", |p| p.cursor.hide_when_idle = !p.cursor.hide_when_idle)
            }))
            .child(switch_row(k, b, "cursor-ripples", "Click ripples", None, c.click_ripples, |s| {
                edit(s, "cursor-ripples", |p| p.cursor.click_ripples = !p.cursor.click_ripples)
            }))
            .child(switch_row(k, b, "cursor-crisp", "Crisp cursors", Some("Redraw common cursors as sharp vectors when enlarged."), c.crisp, |s| {
                edit(s, "cursor-crisp", |p| p.cursor.crisp = !p.cursor.crisp)
            }));
    }
    col_
}

// ---- Zoom ----

fn zoom(ed: &Editor, k: &Kit, b: &Brand) -> El {
    let z = &ed.op.project.zoom;
    let speed_idx = match z.speed {
        ZoomSpeed::Slow => 0,
        ZoomSpeed::Medium => 1,
        ZoomSpeed::Fast => 2,
    };
    let autos = z.segments.iter().filter(|s| s.origin == model::ZoomOrigin::Auto).count();
    let mut c = col()
        .key("panel-zoom")
        .child(switch_row(k, b, "zoom-auto", "Auto zoom", Some(&format!("Push in toward clicks and typing. {autos} found in this recording.")), z.auto, |s| {
            edit(s, "zoom-auto", |p| p.zoom.auto = !p.zoom.auto)
        }))
        .child(slider_row(k, b, "zoom-level", "Default depth", z.level, 1.2..=4.0, 0.1, format!("{:.1}×", z.level), |s, v| {
            edit(s, "zoom-level", |p| {
                p.zoom.level = v;
                for seg in p.zoom.segments.iter_mut().filter(|z| z.origin == model::ZoomOrigin::Auto) {
                    seg.level = v;
                }
            })
        }))
        .child(segmented_row(k, b, "zoom-speed", "Camera speed", &["Slow", "Medium", "Fast"], speed_idx, |s, i| {
            edit(s, "zoom-speed", |p| p.zoom.speed = [ZoomSpeed::Slow, ZoomSpeed::Medium, ZoomSpeed::Fast][i])
        }))
        .child(
            el().w_full()
                .equal_columns(2)
                .gap(8.0)
                .child(button(b, "zoom-add", "Add zoom", Some(&icons::PLUS), false, |s, _| crate::ui::editor::add_zoom(s)))
                .child(button(b, "zoom-reset", "Re-detect", Some(&icons::SPARKLE), false, |s, _| {
                    if let Some(ed) = s.editor.as_mut() {
                        let (input, w, h, d) = (ed.op.input.clone(), ed.op.meta.screen.width, ed.op.meta.screen.height, ed.op.meta.duration);
                        ed.edit("zoom-reset", |p| effects::regenerate_auto(&mut p.zoom, &input, w, h, d));
                    }
                })),
        );
    if let Some(Sel::Zoom(id)) = ed.selected
        && let Some(seg) = z.segments.iter().find(|s| s.id == id)
    {
        let follow = matches!(seg.focus, ZoomFocus::Follow);
        c = c
            .child(el().h(1.0).w_full().fill(b.line))
            .child(section(b, "Selected zoom"))
            .child(slider_row(k, b, "seg-level", "Depth", seg.level, 1.0..=5.0, 0.1, format!("{:.1}×", seg.level), move |s, v| {
                edit(s, "seg-level", |p| {
                    if let Some(z) = p.zoom.segments.iter_mut().find(|z| z.id == id) {
                        z.level = v;
                        z.origin = model::ZoomOrigin::Manual;
                    }
                })
            }))
            .child(segmented_row(k, b, "seg-focus", "Focus", &["Follow action", "Center"], if follow { 0 } else { 1 }, move |s, i| {
                edit(s, "seg-focus", |p| {
                    if let Some(z) = p.zoom.segments.iter_mut().find(|z| z.id == id) {
                        z.focus = if i == 0 { ZoomFocus::Follow } else { ZoomFocus::Point { x: 0.5, y: 0.5 } };
                        z.origin = model::ZoomOrigin::Manual;
                    }
                })
            }))
            .child(button(b, "seg-delete", "Delete zoom", Some(&icons::TRASH), false, |s, _| crate::ui::editor::delete_selected(s)));
    }
    c
}

// ---- Camera ----

fn camera(ed: &Editor, k: &Kit, b: &Brand) -> El {
    let cam = &ed.op.project.camera;
    if ed.op.meta.camera.is_none() {
        return col()
            .key("panel-camera")
            .child(txt("This recording has no camera track. Turn on the camera before recording to add a webcam bubble.", 12.5, 400.0, b.muted).wrap());
    }
    const CORNERS: [(&str, &str, [f32; 2]); 4] = [
        ("cam-top-left", "Top left", [0.14, 0.2]),
        ("cam-top-right", "Top right", [0.86, 0.2]),
        ("cam-bottom-left", "Bottom left", [0.14, 0.8]),
        ("cam-bottom-right", "Bottom right", [0.86, 0.8]),
    ];
    let mut corner_grid = el().w_full().equal_columns(2).gap(6.0);
    for (key, name, pos) in CORNERS {
        corner_grid = corner_grid.child(button(b, key, name, None, false, move |s, _| edit(s, "cam-pos", |p| p.camera.position = pos)));
    }
    col()
        .key("panel-camera")
        .child(switch_row(k, b, "cam-show", "Show camera", None, cam.show, |s| edit(s, "cam-show", |p| p.camera.show = !p.camera.show)))
        .child(segmented_row(k, b, "cam-shape", "Shape", &["Circle", "Rounded"], if cam.shape == CameraShape::Circle { 0 } else { 1 }, |s, i| {
            edit(s, "cam-shape", |p| p.camera.shape = if i == 0 { CameraShape::Circle } else { CameraShape::Rounded })
        }))
        .child(slider_row(k, b, "cam-size", "Size", cam.size, 0.08..=0.6, 0.01, format!("{:.0}%", cam.size * 100.0), |s, v| {
            edit(s, "cam-size", |p| p.camera.size = v)
        }))
        .child(section(b, "Position"))
        .child(txt("Drag the bubble in the preview, or snap it to a corner.", 12.0, 400.0, b.muted).wrap())
        .child(corner_grid)
        .child(switch_row(k, b, "cam-mirror", "Mirror", None, cam.mirror, |s| edit(s, "cam-mirror", |p| p.camera.mirror = !p.camera.mirror)))
}

// ---- Keys & captions ----

fn overlays(s: &Ui, ed: &Editor, k: &Kit, b: &Brand) -> El {
    let ks = &ed.op.project.keystrokes;
    let caps = &ed.op.project.captions;
    let full_keys = ed.op.input.key_detail == KeyDetail::Full;
    let no_keys = ed.op.input.key_detail == KeyDetail::None;
    let mut c = col().key("panel-overlays").child(section(b, "Keystrokes"));
    if no_keys {
        c = c.child(txt("Keystrokes weren't recorded (keyboard access was off). Allow it in Settings → Recording for next time.", 12.0, 400.0, b.muted).wrap());
    } else {
        c = c.child(switch_row(k, b, "keys-show", "Show keystrokes", Some("Shortcuts like ⌘C appear as keycaps."), ks.show, |s| {
            edit(s, "keys-show", |p| p.keystrokes.show = !p.keystrokes.show)
        }));
        if ks.show {
            c = c
                .child(segmented_row(
                    k,
                    b,
                    "keys-mode",
                    "Show",
                    if full_keys { &["Shortcuts", "Everything typed"] } else { &["Shortcuts only"] },
                    if ks.mode == KeystrokeMode::All && full_keys { 1 } else { 0 },
                    |s, i| edit(s, "keys-mode", |p| p.keystrokes.mode = if i == 1 { KeystrokeMode::All } else { KeystrokeMode::Shortcuts }),
                ))
                .child(segmented_row(k, b, "keys-pos", "Position", &["Bottom", "Top"], if ks.position == OverlayPosition::Top { 1 } else { 0 }, |s, i| {
                    edit(s, "keys-pos", |p| p.keystrokes.position = if i == 1 { OverlayPosition::Top } else { OverlayPosition::Bottom })
                }));
        }
    }
    c = c.child(el().h(1.0).w_full().fill(b.line)).child(section(b, "Captions"));
    if ed.op.meta.mic.is_none() {
        return c.child(txt("Captions need a microphone track. Record with the microphone on to transcribe your voice.", 12.0, 400.0, b.muted).wrap());
    }
    match ed.captioning {
        Some(p) => {
            let indicator = if s.settings.reduce_motion {
                icon(&icons::SPARKLE, 14.0).color(b.amber)
            } else {
                rune_kit::Spinner::new().size(14.0).build(k)
            };
            c = c.child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(indicator)
                    .child(txt(format!("Transcribing on this computer… {:.0}%", p * 100.0), 12.5, 500.0, b.muted).key("caption-progress")),
            );
        }
        None => {
            c = c.child(button(
                b,
                "captions-generate",
                if caps.segments.is_empty() { "Generate captions" } else { "Regenerate captions" },
                Some(&icons::SPARKLE),
                caps.segments.is_empty(),
                |s, _| crate::captioning::generate(s),
            ));
            c = c.child(txt(crate::captioning::model_note(s), 11.5, 400.0, b.faint).wrap());
        }
    }
    if !caps.segments.is_empty() {
        c = c
            .child(switch_row(k, b, "captions-show", "Show captions", None, caps.show, |s| edit(s, "captions-show", |p| p.captions.show = !p.captions.show)))
            .child(slider_row(k, b, "captions-size", "Text size", caps.size, 18.0..=72.0, 1.0, format!("{:.0}", caps.size), |s, v| {
                edit(s, "captions-size", |p| p.captions.size = v)
            }))
            .child(segmented_row(k, b, "captions-pos", "Position", &["Bottom", "Top"], if caps.position == OverlayPosition::Top { 1 } else { 0 }, |s, i| {
                edit(s, "captions-pos", |p| p.captions.position = if i == 1 { OverlayPosition::Top } else { OverlayPosition::Bottom })
            }));
        let mut list = col().key("caption-list").w_full().gap(6.0);
        for (i, seg) in caps.segments.iter().take(60).enumerate() {
            list = list.child(
                row()
                    .key(format!("caption-{i}"))
                    .w_full()
                    .gap(8.0)
                    .padding(8.0)
                    .radius(7.0)
                    .fill(b.raised)
                    .child(txt(crate::state::format_time(seg.start), 11.0, 600.0, b.faint))
                    .child(txt(&seg.text, 12.0, 400.0, b.ink).wrap().grow(1.0).shrink()),
            );
        }
        c = c.child(list);
    }
    c
}

// ---- Audio ----

fn audio(ed: &Editor, k: &Kit, b: &Brand) -> El {
    let a = &ed.op.project.audio;
    let mut c = col().key("panel-audio");
    if let Some(m) = &ed.op.meta.mic {
        c = c
            .child(section(b, &format!("Microphone · {}", m.device)))
            .child(switch_row(k, b, "mic-mute", "Mute microphone", None, a.mic_muted, |s| edit(s, "mic-mute", |p| p.audio.mic_muted = !p.audio.mic_muted)))
            .child(slider_row(k, b, "mic-volume", "Volume", a.mic_volume, 0.0..=2.0, 0.05, format!("{:.0}%", a.mic_volume * 100.0), |s, v| {
                edit(s, "mic-volume", |p| p.audio.mic_volume = v)
            }));
    }
    if ed.op.meta.system_audio.is_some() {
        c = c
            .child(section(b, "System audio"))
            .child(switch_row(k, b, "sys-mute", "Mute system audio", None, a.system_muted, |s| {
                edit(s, "sys-mute", |p| p.audio.system_muted = !p.audio.system_muted)
            }))
            .child(slider_row(k, b, "sys-volume", "Volume", a.system_volume, 0.0..=2.0, 0.05, format!("{:.0}%", a.system_volume * 100.0), |s, v| {
                edit(s, "sys-volume", |p| p.audio.system_volume = v)
            }));
    }
    if ed.op.meta.mic.is_none() && ed.op.meta.system_audio.is_none() {
        c = c.child(txt("This recording has no audio.", 12.5, 400.0, b.muted));
    }
    c.child(el().h(1.0).w_full().fill(b.line))
        .child(switch_row(k, b, "mute-speed", "Silence sped-up parts", Some("Off plays them fast (higher pitch)."), a.mute_sped_up, |s| {
            edit(s, "mute-speed", |p| p.audio.mute_sped_up = !p.audio.mute_sped_up)
        }))
        .child(row().gap(6.0).items_center().child(icon(&icons::SPEAKER, 14.0).color(b.faint)).child(txt(
            "Preview plays through your default output.",
            11.5,
            400.0,
            b.faint,
        )))
}
