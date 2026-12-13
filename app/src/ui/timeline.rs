//! The timeline, drawn in source time so cut spans stay visible (and restorable): a ruler you
//! scrub, the clip track with trim handles, cut and speed spans and click ticks, and the zoom
//! track whose segments you can drag and resize.

use model::{Range, ZoomOrigin};
use rune::{Color, El, Phase, col, el, row};

use crate::state::{Editor, Sel, Ui};
use crate::theme::{Brand, icons};
use crate::ui::editor::{add_cut, add_speed, add_zoom, delete_selected};
use crate::ui::widgets::*;

const RULER_H: f32 = 24.0;
const CLIP_H: f32 = 44.0;
const ZOOM_H: f32 = 30.0;

fn tick_step(duration: f64, width: f32) -> f64 {
    for step in [0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0] {
        if (width as f64) / (duration / step) >= 72.0 {
            return step;
        }
    }
    900.0
}

fn label(t: f64) -> String {
    let whole = t.floor() as u64;
    let frac = t - whole as f64;
    if frac > 0.05 { format!("{}:{:02}.{}", whole / 60, whole % 60, (frac * 10.0).round() as u64) } else { format!("{}:{:02}", whole / 60, whole % 60) }
}

pub fn view(s: &Ui, ed: &Editor, b: &Brand) -> El {
    let d = ed.op.meta.duration.max(0.01);
    let w = ed.timeline_w.max(100.0);
    let x_of = |t: f64| (t / d * w as f64) as f32;

    let delete_btn = if ed.selected.is_some() {
        icon_button(b, "tool-delete", &icons::TRASH, "Delete selected (⌫)", false, |s, _| delete_selected(s))
    } else {
        icon_button_disabled(b, "tool-delete", &icons::TRASH, "Delete selected (⌫)")
    };
    let toolbar = row()
        .key("timeline-tools")
        .w_full()
        .h(44.0)
        .px(14.0)
        .gap(6.0)
        .items_center()
        .child(button(b, "tool-zoom", "Zoom", Some(&icons::ZOOM), false, |s, _| add_zoom(s)))
        .child(button(b, "tool-cut", "Cut", Some(&icons::SCISSORS), false, |s, _| add_cut(s)))
        .child(button(b, "tool-speed", "Speed up", Some(&icons::SPEED), false, |s, _| add_speed(s)))
        .child(delete_btn)
        .child(el().grow(1.0))
        .child(txt(selection_label(ed), 12.0, 500.0, b.muted).key("selection-label"));

    // Ruler — keep tick labels cleanly inside [0, w] so the final timestamp never clips.
    let step = tick_step(d, w);
    let mut ruler = el()
        .key("ruler")
        .w_full()
        .h(RULER_H)
        .cursor(rune::Cursor::Pointer)
        .role("slider")
        .label("Playhead")
        .range_value(ed.playhead, 0.0, ed.duration().max(0.01))
        .on_drag(move |s: &mut Ui, drag, _tx| scrub(s, drag, w, d));
    let mut t = 0.0;
    while t <= d + 1e-6 {
        let x = x_of(t).min(w - 1.0);
        ruler = ruler.child(el().absolute(x, RULER_H - 6.0).w(1.0).h(6.0).fill(b.faint.alpha(0.7)));
        if x + 40.0 <= w {
            ruler = ruler.child(txt(label(t), 10.5, 500.0, b.faint).absolute(x + 4.0, 2.0));
        }
        t += step;
    }

    // Clip track.
    let p = &ed.op.project;
    let trim_s = p.timeline.trim_start;
    let trim_e = p.timeline.trim_end.unwrap_or(d);
    let mut clip = el()
        .key("clip-track")
        .w_full()
        .h(CLIP_H)
        .radius(8.0)
        .fill(b.raised)
        .border(1.0, b.line)
        .clip_rounded(8.0)
        .on_drag(move |s: &mut Ui, drag, _tx| scrub(s, drag, w, d))
        .child(
            el().absolute(x_of(trim_s), 0.0)
                .w((x_of(trim_e) - x_of(trim_s)).max(0.0))
                .h(CLIP_H)
                .linear_gradient(std::f32::consts::PI, [(0.0, b.ink.alpha(0.09)), (1.0, b.ink.alpha(0.03))]),
        );
    if trim_s > 0.0 {
        clip = clip.child(el().absolute(0.0, 0.0).w(x_of(trim_s)).h(CLIP_H).fill(Color::BLACK.alpha(0.38)));
    }
    if trim_e < d {
        clip = clip.child(el().absolute(x_of(trim_e), 0.0).w((w - x_of(trim_e)).max(0.0)).h(CLIP_H).fill(Color::BLACK.alpha(0.38)));
    }
    // Draw click markers across the whole timeline, culling overlapping ticks within 3 px.
    let mut last_click_x = f32::NEG_INFINITY;
    for c in &ed.op.input.clicks {
        let x = x_of(c.t);
        if x - last_click_x < 3.0 {
            continue;
        }
        last_click_x = x;
        clip = clip.child(el().absolute(x, CLIP_H - 10.0).w(2.0).h(7.0).radius(1.0).fill(b.amber.alpha(0.8)));
    }
    for (i, c) in p.timeline.cuts.iter().enumerate() {
        let sel = ed.selected == Some(Sel::Cut(i));
        clip = clip.child(span_block(b, &format!("cut-{i}"), x_of(c.start), x_of(c.end), CLIP_H, b.cut, "✂ Cut", sel, i, SpanKind::Cut, w, d));
    }
    for (i, sp) in p.timeline.speed.iter().enumerate() {
        let sel = ed.selected == Some(Sel::Speed(i));
        let text = format!("{}×", if sp.factor.fract() == 0.0 { format!("{}", sp.factor as u32) } else { format!("{:.1}", sp.factor) });
        clip = clip.child(span_block(b, &format!("speed-{i}"), x_of(sp.start), x_of(sp.end), CLIP_H, b.speed, &text, sel, i, SpanKind::Speed, w, d));
    }
    clip = clip.child(trim_handle(b, "trim-start", x_of(trim_s), trim_s, true, w, d)).child(trim_handle(
        b,
        "trim-end",
        (x_of(trim_e) - 8.0).max(0.0),
        trim_e,
        false,
        w,
        d,
    ));

    // Zoom track.
    let mut zoom = el().key("zoom-track").w_full().h(ZOOM_H).radius(8.0).fill(b.raised.alpha(0.65)).border(1.0, b.line);
    for z in &p.zoom.segments {
        let active = z.enabled && (p.zoom.auto || z.origin == ZoomOrigin::Manual);
        let sel = ed.selected == Some(Sel::Zoom(z.id));
        let (x0, x1) = (x_of(z.start), x_of(z.end));
        let id = z.id;
        let color = if active { b.zoom } else { b.faint };
        let bw = (x1 - x0).max(12.0);
        let mut block = el()
            .key(format!("zoom-{id}"))
            .role("button")
            .label(format!("Zoom {:.1}× at {}", z.level, label(z.start)))
            .focusable(true)
            .focus_ring(2.0, 1.0, b.amber)
            .press_on_return()
            .absolute(x0, 3.0)
            .w(bw)
            .h(ZOOM_H - 6.0)
            .radius(6.0)
            .clip_rounded(6.0)
            .fill(color.alpha(if z.origin == ZoomOrigin::Auto { 0.28 } else { 0.45 }))
            .border(if sel { 2.0 } else { 1.0 }, if sel { b.ink } else { color })
            .cursor(rune::Cursor::Grab)
            .on_press(move |s: &mut Ui| {
                if let Some(ed) = s.editor.as_mut() {
                    ed.selected = Some(Sel::Zoom(id));
                    ed.tab = crate::state::Tab::Zoom;
                }
            })
            .on_drag(move |s: &mut Ui, drag, _tx| drag_zoom(s, id, drag, w, d, ZoomEdge::Body));
        if bw >= 28.0 {
            block = block.child(txt(format!("{:.1}×", z.level), 11.0, 650.0, b.ink).absolute(7.0, 4.0));
        }
        block = block
            .child(edge_handle(&format!("zoom-{id}-l"), 0.0, ZOOM_H - 6.0).on_drag(move |s: &mut Ui, drag, _tx| drag_zoom(s, id, drag, w, d, ZoomEdge::Start)))
            .child(
                edge_handle(&format!("zoom-{id}-r"), (bw - 7.0).max(0.0), ZOOM_H - 6.0)
                    .on_drag(move |s: &mut Ui, drag, _tx| drag_zoom(s, id, drag, w, d, ZoomEdge::End)),
            );
        zoom = zoom.child(block);
    }

    // Playhead: sits below the ruler numbers so its head never obscures timestamps.
    let ph_src = ed.comp.edit.out_to_src(ed.playhead);
    let px = x_of(ph_src).clamp(1.0, (w - 1.0).max(1.0));
    let tracks_h = RULER_H + 6.0 + CLIP_H + 6.0 + ZOOM_H;
    let needle_top = RULER_H - 6.0;
    let playhead = el()
        .key("playhead")
        .absolute(px - 1.0, needle_top)
        .w(2.0)
        .h(tracks_h - needle_top + 2.0)
        .fill(b.tally)
        .child(el().absolute(-4.5, -2.0).size(11.0, 11.0).radius(5.5).fill(b.tally));

    let tracks = col()
        .key("tracks")
        .w_full()
        .gap(6.0)
        .on_layout(|s: &mut Ui, r: [f32; 4]| {
            if let Some(ed) = s.editor.as_mut()
                && (ed.timeline_w - r[2]).abs() > 0.5
            {
                ed.timeline_w = r[2];
            }
        })
        .child(ruler)
        .child(clip)
        .child(zoom)
        .child(playhead);

    let _ = s;
    col()
        .key("timeline")
        .w_full()
        .h(44.0 + tracks_h + 22.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], b.line)
        .fill(b.panel)
        .child(toolbar)
        .child(el().w_full().px(16.0).pb(14.0).child(tracks))
}

fn selection_label(ed: &Editor) -> String {
    let p = &ed.op.project;
    match ed.selected {
        Some(Sel::Zoom(id)) => {
            p.zoom.segments.iter().find(|z| z.id == id).map(|z| format!("Zoom {:.1}× · {} – {}", z.level, label(z.start), label(z.end))).unwrap_or_default()
        }
        Some(Sel::Cut(i)) => p.timeline.cuts.get(i).map(|c| format!("Cut · {:.1}s removed", c.len())).unwrap_or_default(),
        Some(Sel::Speed(i)) => p.timeline.speed.get(i).map(|sp| format!("{}× speed · {:.1}s", sp.factor, sp.end - sp.start)).unwrap_or_default(),
        None => "Z zoom · C cut · S speed up · Space play".into(),
    }
}

fn scrub(s: &mut Ui, drag: &mut rune::Drag, w: f32, d: f64) {
    let Some(ed) = s.editor.as_mut() else { return };
    let t_src = (drag.x as f64 / w as f64 * d).clamp(0.0, d);
    let t = ed.comp.edit.src_to_out_nearest(t_src).clamp(0.0, ed.comp.duration());
    match drag.phase {
        Phase::Down => {
            ed.was_playing_before_scrub = ed.playback.take().is_some();
            ed.playhead = t;
        }
        Phase::Move => {
            ed.playhead = t;
        }
        Phase::Up => {
            ed.playhead = t;
            if std::mem::take(&mut ed.was_playing_before_scrub) && !drag.cancelled() {
                ed.playback = Some(pipeline::Playback::start(&ed.op, ed.playhead, ed.comp.duration()));
            }
        }
    }
}

fn edge_handle(key: &str, x: f32, h: f32) -> El {
    el().key(key).absolute(x, 0.0).w(7.0).h(h).cursor(rune::Cursor::ResizeEw)
}

#[derive(Clone, Copy)]
enum ZoomEdge {
    Body,
    Start,
    End,
}

fn drag_zoom(s: &mut Ui, id: u32, drag: &mut rune::Drag, w: f32, d: f64, edge: ZoomEdge) {
    let Some(ed) = s.editor.as_mut() else { return };
    if drag.phase == Phase::Down {
        ed.drag_origin = ed.op.project.zoom.segments.iter().find(|z| z.id == id).map(|z| (z.start, z.end));
        ed.selected = Some(Sel::Zoom(id));
        drag.data = 0.0;
        return;
    }
    if drag.cancelled() {
        if drag.data > 0.0 {
            ed.undo();
        }
        ed.drag_origin = None;
        return;
    }
    let Some((a, b)) = ed.drag_origin else { return };
    let delta = drag.dx as f64 / w as f64 * d;
    let dur = ed.op.meta.duration;
    if drag.dx.abs() > 0.5 || drag.data > 0.0 {
        ed.edit("drag-zoom", |p| {
            if let Some(z) = p.zoom.segments.iter_mut().find(|z| z.id == id) {
                match edge {
                    ZoomEdge::Body => {
                        let len = b - a;
                        z.start = (a + delta).clamp(0.0, (dur - len).max(0.0));
                        z.end = (z.start + len).min(dur);
                    }
                    ZoomEdge::Start => z.start = (a + delta).clamp(0.0, (b - 0.3).max(0.0)),
                    ZoomEdge::End => {
                        let lo = (a + 0.3).min(dur);
                        z.end = (b + delta).clamp(lo, dur);
                    }
                }
                z.origin = ZoomOrigin::Manual;
            }
        });
        drag.data = 1.0;
    }
    if drag.phase == Phase::Up {
        ed.drag_origin = None;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SpanKind {
    Cut,
    Speed,
}

#[allow(clippy::too_many_arguments)]
fn span_block(b: &Brand, key: &str, x0: f32, x1: f32, h: f32, color: Color, text_s: &str, selected: bool, idx: usize, kind: SpanKind, w: f32, d: f64) -> El {
    let width = (x1 - x0).max(8.0);
    let mut block = el()
        .key(key)
        .role("button")
        .label(text_s)
        .focusable(true)
        .focus_ring(2.0, 1.0, b.amber)
        .press_on_return()
        .absolute(x0, 0.0)
        .w(width)
        .h(h)
        .clip_rounded(4.0)
        .fill(color.alpha(0.28))
        .border(if selected { 2.0 } else { 1.0 }, if selected { b.ink } else { color })
        .on_press(move |s: &mut Ui| {
            if let Some(ed) = s.editor.as_mut() {
                ed.selected = Some(if kind == SpanKind::Cut { Sel::Cut(idx) } else { Sel::Speed(idx) });
            }
        });
    if width >= 28.0 {
        block = block.child(txt(text_s, 11.0, 650.0, b.ink).absolute(6.0, 5.0));
    }
    block
        .child(edge_handle(&format!("{key}-l"), 0.0, h).on_drag(move |s: &mut Ui, drag, _| drag_span(s, kind, idx, drag, w, d, true)))
        .child(edge_handle(&format!("{key}-r"), width - 7.0, h).on_drag(move |s: &mut Ui, drag, _| drag_span(s, kind, idx, drag, w, d, false)))
}

fn drag_span(s: &mut Ui, kind: SpanKind, idx: usize, drag: &mut rune::Drag, w: f32, d: f64, start: bool) {
    let Some(ed) = s.editor.as_mut() else { return };
    if drag.phase == Phase::Down {
        let p = &ed.op.project.timeline;
        ed.drag_origin = match kind {
            SpanKind::Cut => p.cuts.get(idx).map(|c| (c.start, c.end)),
            SpanKind::Speed => p.speed.get(idx).map(|c| (c.start, c.end)),
        };
        ed.selected = Some(if kind == SpanKind::Cut { Sel::Cut(idx) } else { Sel::Speed(idx) });
        drag.data = 0.0;
        return;
    }
    if drag.cancelled() {
        if drag.data > 0.0 {
            ed.undo();
        }
        ed.drag_origin = None;
        return;
    }
    let Some((a, b)) = ed.drag_origin else { return };
    let delta = drag.dx as f64 / w as f64 * d;
    let dur = ed.op.meta.duration;
    if drag.dx.abs() > 0.5 || drag.data > 0.0 {
        let (na, nb) = if start {
            ((a + delta).clamp(0.0, (b - 0.1).max(0.0)), b)
        } else {
            let lo = (a + 0.1).min(dur);
            (a, (b + delta).clamp(lo, dur))
        };
        ed.edit("drag-span", |p| match kind {
            SpanKind::Cut => {
                if let Some(c) = p.timeline.cuts.get_mut(idx) {
                    *c = Range::new(na, nb);
                }
            }
            SpanKind::Speed => {
                if let Some(c) = p.timeline.speed.get_mut(idx) {
                    c.start = na;
                    c.end = nb;
                }
            }
        });
        drag.data = 1.0;
    }
    if drag.phase == Phase::Up {
        ed.drag_origin = None;
    }
}

fn trim_handle(b: &Brand, key: &str, x: f32, value: f64, start: bool, w: f32, d: f64) -> El {
    el().key(key)
        .role("slider")
        .label(if start { "Trim start" } else { "Trim end" })
        .range_value(value, 0.0, d)
        .absolute(x, 0.0)
        .w(8.0)
        .h(CLIP_H)
        .radius(3.0)
        .fill(b.amber)
        .cursor(rune::Cursor::ResizeEw)
        .on_drag(move |s: &mut Ui, drag, _| {
            let Some(ed) = s.editor.as_mut() else { return };
            if drag.phase == Phase::Down {
                let tl = &ed.op.project.timeline;
                ed.drag_origin = Some((tl.trim_start, tl.trim_end.unwrap_or(d)));
                drag.data = 0.0;
                return;
            }
            if drag.cancelled() {
                if drag.data > 0.0 {
                    ed.undo();
                }
                ed.drag_origin = None;
                return;
            }
            let Some((a, bb)) = ed.drag_origin else { return };
            let delta = drag.dx as f64 / w as f64 * d;
            if drag.dx.abs() > 0.5 || drag.data > 0.0 {
                ed.edit("trim", |p| {
                    if start {
                        p.timeline.trim_start = (a + delta).clamp(0.0, (bb - 0.2).max(0.0));
                    } else {
                        let lo = (a + 0.2).min(d);
                        let e = (bb + delta).clamp(lo, d);
                        p.timeline.trim_end = if e >= d - 1e-3 { None } else { Some(e) };
                    }
                });
                drag.data = 1.0;
            }
            if drag.phase == Phase::Up {
                ed.drag_origin = None;
            }
        })
}
