//! The editor: preview, transport, inspector and timeline.

use model::{Range, SpeedRange, ZoomFocus, ZoomOrigin, ZoomSegment};
use rune::{El, Key, KeyEvent, SurfaceFit, Tx, col, el, icon, row};
use rune_kit::Kit;

use crate::state::{Editor, Sel, Ui, format_time};
use crate::theme::{Brand, icons};
use crate::ui::widgets::*;
use crate::ui::{inspector, timeline};

pub fn view(s: &Ui, k: &Kit, b: &Brand, chrome: rune::ChromeInsets, layer: &mut Vec<El>) -> El {
    let Some(ed) = &s.editor else { return el() };
    col()
        .key("editor")
        .w_full()
        .h_full()
        .child(header(s, ed, b, chrome))
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(col().grow(1.0).min_w(0.0).h_full().child(preview(ed, b).grow(1.0).min_h(0.0)).child(transport(ed, b)))
                .child(inspector::view(s, ed, k, b, layer)),
        )
        .child(timeline::view(s, ed, b))
}

fn header(s: &Ui, ed: &Editor, b: &Brand, chrome: rune::ChromeInsets) -> El {
    let title = rune::text_input(&ed.title, style(14.0, 650.0))
        .key("title-input")
        .label("Recording title")
        .color(b.ink)
        .on_edit(|s: &mut Ui| &mut s.editor.as_mut().expect("editor").title)
        .on_input_change(|s: &mut Ui, _tx| {
            if let Some(ed) = s.editor.as_mut() {
                ed.op.project.title = ed.title.text.to_string();
                ed.dirty_since.get_or_insert_with(std::time::Instant::now);
            }
        });
    let left = row()
        .gap(8.0)
        .items_center()
        .grow(1.0)
        .min_w(0.0)
        .child(icon_button(b, "editor-back", &icons::BACK, "Back to recordings", false, |s, _| s.close_editor()))
        .child(
            el().w(300.0)
                .h(32.0)
                .px(10.0)
                .center_y()
                .radius(8.0)
                .border(1.0, rune::Color::TRANSPARENT)
                .hover_fill(b.ink.alpha(0.05))
                .focus_within_ring(2.0, 1.0, b.amber)
                .child(title.truncate()),
        )
        .child(txt(if ed.dirty_since.is_some() { "Saving…" } else { "Saved" }, 11.5, 500.0, b.faint));
    let _ = s;
    let undo_label = if cfg!(target_os = "macos") { "Undo (⌘Z)" } else { "Undo (Ctrl+Z)" };
    let redo_label = if cfg!(target_os = "macos") { "Redo (⇧⌘Z)" } else { "Redo (Ctrl+Shift+Z)" };
    let undo_btn = if ed.undo.is_empty() {
        icon_button_disabled(b, "undo", &icons::UNDO, undo_label)
    } else {
        icon_button(b, "undo", &icons::UNDO, undo_label, false, |s, _| {
            if let Some(ed) = s.editor.as_mut() {
                ed.undo();
            }
        })
    };
    let redo_btn = if ed.redo.is_empty() {
        icon_button_disabled(b, "redo", &icons::REDO, redo_label)
    } else {
        icon_button(b, "redo", &icons::REDO, redo_label, false, |s, _| {
            if let Some(ed) = s.editor.as_mut() {
                ed.redo();
            }
        })
    };
    let right = row().gap(6.0).items_center().child(undo_btn).child(redo_btn).child(el().w(1.0).h(20.0).mx(4.0).fill(b.line)).child(button(
        b,
        "export",
        "Export",
        Some(&icons::EXPORT),
        true,
        |s, _| s.export.open = true,
    ));
    row()
        .key("editor-header")
        .w_full()
        .h(52.0)
        .pl(14.0 + chrome.leading)
        .pr(14.0 + chrome.trailing)
        .gap(12.0)
        .items_center()
        .window_drag()
        .fill(b.panel)
        .border_sides([0.0, 0.0, 1.0, 0.0], b.line)
        .child(left)
        .child(right)
}

fn preview(ed: &Editor, b: &Brand) -> El {
    let aspect = ed.comp.canvas.width as f32;
    el().key("preview-area")
        .w_full()
        .padding(20.0)
        .center()
        .on_layout_tx(|s: &mut Ui, r: [f32; 4], tx: &mut Tx| {
            let scale = tx.scale();
            if let Some(ed) = s.editor.as_mut() {
                let px = (((r[2] - 40.0).max(64.0) * scale) as u32, ((r[3] - 40.0).max(64.0) * scale) as u32);
                if px != ed.preview_px {
                    ed.preview_px = px;
                }
            }
        })
        .child(
            el().key("preview")
                .role("img")
                .label("Preview")
                .aspect_fit(aspect)
                .radius(8.0)
                .fill(b.raised)
                .border(1.0, b.line)
                .shadow(12.0, 42.0, rune::Color::BLACK.alpha(if b.dark { 0.48 } else { 0.16 }))
                .pixels_fit(&ed.pixels, SurfaceFit::Fit)
                .on_drag(|s: &mut Ui, d: &mut rune::Drag, _tx: &mut Tx| drag_camera(s, d)),
        )
}

/// Dragging the webcam bubble in the preview places it anywhere in the frame. The hit test uses
/// the compositor's placement: size from the frame height, kept inside a small margin.
fn drag_camera(s: &mut Ui, d: &mut rune::Drag) {
    let Some(ed) = s.editor.as_mut() else { return };
    let cam = &ed.op.project.camera;
    if ed.op.meta.camera.is_none() || !cam.show || d.w <= 0.0 || d.h <= 0.0 {
        return;
    }
    match d.phase {
        rune::Phase::Down => {
            let size = cam.size * d.h;
            let margin = 0.025 * d.h;
            let cx = (cam.position[0] * d.w).clamp(size * 0.5 + margin, (d.w - size * 0.5 - margin).max(size * 0.5 + margin));
            let cy = (cam.position[1] * d.h).clamp(size * 0.5 + margin, (d.h - size * 0.5 - margin).max(size * 0.5 + margin));
            let inside = (d.x - cx).abs() <= size * 0.5 && (d.y - cy).abs() <= size * 0.5;
            ed.drag_origin = inside.then_some(((cx / d.w) as f64, (cy / d.h) as f64));
            d.data = 0.0;
        }
        rune::Phase::Move | rune::Phase::Up => {
            let Some((x0, y0)) = ed.drag_origin else { return };
            if d.cancelled() {
                if d.data > 0.0 {
                    ed.undo();
                }
                ed.drag_origin = None;
                return;
            }
            if d.dx.abs() + d.dy.abs() > 0.5 {
                let x = (x0 + (d.dx / d.w) as f64).clamp(0.0, 1.0) as f32;
                let y = (y0 + (d.dy / d.h) as f64).clamp(0.0, 1.0) as f32;
                ed.edit("cam-pos", |p| p.camera.position = [x, y]);
                d.data = 1.0;
            }
            if d.phase == rune::Phase::Up {
                ed.drag_origin = None;
            }
        }
    }
}

fn transport(ed: &Editor, b: &Brand) -> El {
    let playing = ed.playback.is_some();
    let zoom_now = ed.comp.camera.at(ed.playhead).zoom;
    let mut r = row()
        .key("transport")
        .w_full()
        .h(52.0)
        .px(16.0)
        .gap(12.0)
        .items_center()
        .justify_center()
        .child(icon_button(b, "skip-start", &icons::SKIP_START, "Go to start (Home)", false, |s, _| {
            if let Some(ed) = s.editor.as_mut() {
                ed.seek(0.0);
            }
        }))
        .child(
            el().key("play")
                .role("button")
                .label(if playing { "Pause" } else { "Play" })
                .focusable(true)
                .focus_ring(2.0, 2.0, b.amber)
                .size(38.0, 38.0)
                .center()
                .radius(19.0)
                .fill(b.ink)
                .hover_fill(b.ink.alpha(0.88))
                .cursor(rune::Cursor::Pointer)
                .press_on_return()
                .on_press(|s: &mut Ui| {
                    if let Some(ed) = s.editor.as_mut() {
                        ed.toggle_play();
                    }
                })
                .child(icon(if playing { &icons::PAUSE } else { &icons::PLAY }, 16.0).color(b.stage)),
        )
        .child(
            row()
                .key("time-readout")
                .gap(4.0)
                .items_center()
                .child(txt(format_time(ed.playhead), 12.5, 650.0, b.ink))
                .child(txt("/", 12.0, 400.0, b.faint))
                .child(txt(format_time(ed.duration()), 12.5, 500.0, b.muted)),
        );
    if zoom_now > 1.03 {
        r = r.child(chip(&format!("{zoom_now:.1}× zoom"), b.amber_text, b.amber.alpha(0.14)));
    }
    r
}

// ---- edit actions shared by the timeline, inspector and keyboard ----

/// The span actions apply to: up to two seconds from the playhead (clamped back at clip end so
/// it never produces a zero-length segment), or `None` for clips shorter than 0.1 s.
pub fn action_span(ed: &Editor) -> Option<(f64, f64)> {
    let dur = ed.op.meta.duration;
    if !dur.is_finite() || dur < 0.1 {
        return None;
    }
    let len = 2.0_f64.min(dur);
    let src = ed.comp.edit.out_to_src(ed.playhead).clamp(0.0, (dur - len).max(0.0));
    Some((src, (src + len).min(dur)))
}

pub fn add_zoom(s: &mut Ui) {
    let Some(ed) = s.editor.as_mut() else { return };
    let Some((a, b)) = action_span(ed) else { return };
    let level = ed.op.project.zoom.level.max(1.5);
    let dur = ed.op.meta.duration;
    let mut id = 0;
    ed.edit("add-zoom", |p| {
        id = p.zoom.add(ZoomSegment {
            id: 0,
            start: a,
            end: b.max((a + 0.5).min(dur)),
            level,
            focus: ZoomFocus::Follow,
            origin: ZoomOrigin::Manual,
            enabled: true,
        });
    });
    ed.selected = Some(Sel::Zoom(id));
    ed.tab = crate::state::Tab::Zoom;
}

pub fn add_cut(s: &mut Ui) {
    let Some(ed) = s.editor.as_mut() else { return };
    let Some((a, b)) = action_span(ed) else { return };
    ed.edit("add-cut", |p| p.timeline.cuts.push(Range::new(a, b)));
    let idx = ed.op.project.timeline.cuts.len().saturating_sub(1);
    ed.selected = Some(Sel::Cut(idx));
}

pub fn add_speed(s: &mut Ui) {
    let Some(ed) = s.editor.as_mut() else { return };
    let Some((a, b)) = action_span(ed) else { return };
    ed.edit("add-speed", |p| p.timeline.speed.push(SpeedRange { start: a, end: b, factor: 2.0 }));
    let idx = ed.op.project.timeline.speed.len().saturating_sub(1);
    ed.selected = Some(Sel::Speed(idx));
}

pub fn delete_selected(s: &mut Ui) {
    let Some(ed) = s.editor.as_mut() else { return };
    let Some(sel) = ed.selected.take() else { return };
    ed.edit("delete", |p| match sel {
        Sel::Zoom(id) => p.zoom.segments.retain(|z| z.id != id),
        Sel::Cut(i) => {
            if i < p.timeline.cuts.len() {
                p.timeline.cuts.remove(i);
            }
        }
        Sel::Speed(i) => {
            if i < p.timeline.speed.len() {
                p.timeline.speed.remove(i);
            }
        }
    });
}

/// Editor keyboard shortcuts. Returns true when handled.
pub fn on_key(s: &mut Ui, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.text_focused() {
        return false;
    }
    if s.export.open {
        // Swallow editor shortcuts while the export modal is open; only Escape closes when idle.
        if matches!(ev.key, Key::Escape) && (s.export.progress.is_none() || s.export.result.is_some()) {
            s.export.open = false;
        }
        return true;
    }
    let Some(ed) = s.editor.as_mut() else { return false };
    let fps = ed.op.meta.screen.fps.max(1.0);
    match &ev.key {
        Key::Text(t) if t == " " => ed.toggle_play(),
        Key::Left => {
            let step = if ev.mods.shift { 1.0 } else { 1.0 / fps };
            ed.seek(ed.playhead - step);
        }
        Key::Right => {
            let step = if ev.mods.shift { 1.0 } else { 1.0 / fps };
            ed.seek(ed.playhead + step);
        }
        Key::Home => ed.seek(0.0),
        Key::End => {
            let d = ed.duration();
            ed.seek(d);
        }
        Key::Backspace | Key::Delete => delete_selected(s),
        Key::Command('z') if ev.mods.shift => ed.redo(),
        Key::Command('z') => ed.undo(),
        Key::Command('e') => s.export.open = true,
        Key::Text(t) if t == "z" => add_zoom(s),
        Key::Text(t) if t == "c" => add_cut(s),
        Key::Text(t) if t == "s" => add_speed(s),
        Key::Escape => {
            if s.export.open && s.export.progress.is_none() {
                s.export.open = false;
            } else if let Some(ed) = s.editor.as_mut() {
                ed.selected = None;
            }
        }
        _ => return false,
    }
    true
}
