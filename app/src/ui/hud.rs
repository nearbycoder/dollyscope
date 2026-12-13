//! Overlays shown while recording: the HUD pill (timer, pause, stop, restart, discard), the
//! countdown, and the full-screen area pickers. All are excluded from capture.

use rune::{AppHandle, Color, Cx, El, KeyEvent, OverlayHandle, Phase, Tx, col, el, icon, row};

use crate::recording;
use crate::state::Ui;
use crate::theme::{brand, icons};
use crate::ui::widgets::txt;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HudMode {
    Hidden,
    Countdown(u32),
    Recording { elapsed: f64, paused: bool, level: f32 },
    Saving,
}

pub struct Hud {
    pub app: Option<AppHandle<Ui>>,
    pub mode: HudMode,
    pub shortcut: String,
}

impl Default for Hud {
    fn default() -> Self {
        Self { app: None, mode: HudMode::Hidden, shortcut: String::new() }
    }
}

/// Updates (and shows or hides) the HUD overlay.
pub fn set_hud(s: &mut Ui, mode: HudMode) {
    let Some(hud) = &s.hud else { return };
    let shortcut = s.record_shortcut_label().to_string();
    hud.update(move |h, _| {
        h.mode = mode;
        h.shortcut = shortcut;
    });
    let show = mode != HudMode::Hidden;
    if show != s.hud_visible {
        s.hud_visible = show;
        if show { hud.show() } else { hud.hide() }
    }
}

fn app_do(h: &Hud, f: impl FnOnce(&mut Ui, &mut Tx) + Send + 'static) {
    if let Some(app) = &h.app {
        app.update(f);
    }
}

fn hud_button(key: &'static str, i: &'static rune::Icon, label: &'static str, tint: Color, on: impl Fn(&mut Hud, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .focus_ring(2.0, 2.0, brand(true).amber)
        .size(30.0, 30.0)
        .center()
        .radius(15.0)
        .hover_fill(Color::WHITE.alpha(0.14))
        .press_fill(Color::WHITE.alpha(0.22))
        .cursor(rune::Cursor::Pointer)
        .press_on_return()
        .on_press(on)
        .child(icon(i, 15.0).color(tint))
}

/// Static visual render of the HUD pill (used by headless scene inspection and docs alongside the
/// live overlay window).
pub fn preview_pill(mode: HudMode, shortcut: &str) -> El {
    let b = brand(true);
    let pill = row()
        .key("hud-pill")
        .h(46.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(23.0)
        .fill(Color::from_oklab([0.16, 0.0, 0.0, 0.95]))
        .border(1.0, Color::WHITE.alpha(0.14))
        .shadow(10.0, 32.0, Color::BLACK.alpha(0.45));
    let btn = |i: &'static rune::Icon, tint: Color, fill: Color| el().size(30.0, 30.0).center().radius(15.0).fill(fill).child(icon(i, 15.0).color(tint));
    match mode {
        HudMode::Hidden => el(),
        HudMode::Countdown(n) => pill
            .child(el().size(10.0, 10.0).radius(5.0).fill(b.amber))
            .child(txt(format!("Recording in {n}"), 14.0, 650.0, Color::WHITE))
            .child(btn(&icons::CLOSE, Color::WHITE.alpha(0.85), Color::TRANSPARENT)),
        HudMode::Recording { elapsed, paused, level } => {
            let m = (elapsed / 60.0).floor() as u64;
            let sec = elapsed as u64 % 60;
            let dot = el()
                .size(14.0, 14.0)
                .radius(7.0)
                .center()
                .fill(if paused { b.muted.alpha(0.2) } else { b.tally.alpha(0.26) })
                .child(el().size(8.0, 8.0).radius(4.0).fill(if paused { b.muted } else { b.tally }));
            let meter = el()
                .w(32.0)
                .h(4.0)
                .radius(2.0)
                .fill(Color::WHITE.alpha(0.16))
                .child(el().h_full().w((32.0 * level.clamp(0.0, 1.0)).max(2.0)).radius(2.0).fill(b.good));
            pill.child(dot)
                .child(txt(format!("{m}:{sec:02}"), 14.0, 650.0, Color::WHITE))
                .child(meter)
                .child(el().w(1.0).h(20.0).fill(Color::WHITE.alpha(0.14)))
                .child(btn(if paused { &icons::PLAY } else { &icons::PAUSE }, Color::WHITE, Color::TRANSPARENT))
                .child(btn(&icons::STOP, Color::WHITE, b.tally))
                .child(btn(&icons::RESTART, Color::WHITE.alpha(0.8), Color::TRANSPARENT))
                .child(btn(&icons::TRASH, Color::WHITE.alpha(0.8), Color::TRANSPARENT))
                .child(row().h(20.0).px(6.0).items_center().radius(5.0).fill(Color::WHITE.alpha(0.08)).child(txt(
                    shortcut,
                    11.0,
                    600.0,
                    Color::WHITE.alpha(0.65),
                )))
        }
        HudMode::Saving => pill.child(txt("Saving…", 14.0, 600.0, Color::WHITE)),
    }
}

pub fn view(h: &Hud, _cx: &mut Cx<Hud>) -> El {
    let b = brand(true);
    let pill = row()
        .key("hud-pill")
        .h(46.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(23.0)
        .fill(Color::from_oklab([0.16, 0.0, 0.0, 0.95]))
        .border(1.0, Color::WHITE.alpha(0.14))
        .shadow(10.0, 32.0, Color::BLACK.alpha(0.45));
    let content = match h.mode {
        HudMode::Hidden => return el(),
        HudMode::Countdown(n) => pill
            .child(el().size(10.0, 10.0).radius(5.0).fill(b.amber))
            .child(txt(format!("Recording in {n}"), 14.0, 650.0, Color::WHITE).key("hud-countdown"))
            .child(hud_button("hud-cancel", &icons::CLOSE, "Cancel", Color::WHITE.alpha(0.8), |h, _| app_do(h, |s, _| recording::cancel_countdown(s)))),
        HudMode::Recording { elapsed, paused, level } => {
            let m = (elapsed / 60.0).floor() as u64;
            let sec = elapsed as u64 % 60;
            let dot = el()
                .size(14.0, 14.0)
                .radius(7.0)
                .center()
                .fill(if paused { b.muted.alpha(0.2) } else { b.tally.alpha(0.26) })
                .child(el().size(8.0, 8.0).radius(4.0).fill(if paused { b.muted } else { b.tally }));
            let meter = el()
                .w(32.0)
                .h(4.0)
                .radius(2.0)
                .fill(Color::WHITE.alpha(0.16))
                .child(el().h_full().w((32.0 * level.clamp(0.0, 1.0)).max(2.0)).radius(2.0).fill(b.good));
            let stop_btn = hud_button("hud-stop", &icons::STOP, "Stop and edit", Color::WHITE, |h, _| app_do(h, recording::stop))
                .fill(b.tally)
                .hover_fill(b.tally.alpha(0.88));
            pill.child(dot)
                .child(txt(format!("{m}:{sec:02}"), 14.0, 650.0, Color::WHITE).key("hud-elapsed"))
                .child(meter)
                .child(el().w(1.0).h(20.0).fill(Color::WHITE.alpha(0.14)))
                .child(hud_button(
                    "hud-pause",
                    if paused { &icons::PLAY } else { &icons::PAUSE },
                    if paused { "Resume" } else { "Pause" },
                    Color::WHITE,
                    |h, _| app_do(h, |s, _| recording::pause_resume(s)),
                ))
                .child(stop_btn)
                .child(hud_button("hud-restart", &icons::RESTART, "Restart", Color::WHITE.alpha(0.8), |h, _| {
                    app_do(h, |s, tx| recording::discard(s, true, tx))
                }))
                .child(hud_button("hud-discard", &icons::TRASH, "Discard", Color::WHITE.alpha(0.8), |h, _| app_do(h, |s, tx| recording::discard(s, false, tx))))
                .child(row().h(20.0).px(6.0).items_center().radius(5.0).fill(Color::WHITE.alpha(0.08)).child(txt(
                    h.shortcut.clone(),
                    11.0,
                    600.0,
                    Color::WHITE.alpha(0.65),
                )))
        }
        HudMode::Saving => {
            pill.child(rune_kit::Spinner::new().size(14.0).color(Color::WHITE).build(crate::theme::kit(true))).child(txt("Saving…", 14.0, 600.0, Color::WHITE))
        }
    };
    row().w_full().h_full().center().child(content)
}

/// Full-screen area picker for one display.
pub struct Picker {
    pub app: Option<AppHandle<Ui>>,
    /// The display's bounds in the desktop's global coordinates (matched to a capture display
    /// when the area is chosen).
    pub bounds: [f64; 4],
    pub selection: Option<[f32; 4]>,
    pub at_press: Option<[f32; 4]>,
    pub handle: Option<OverlayHandle<Picker>>,
}

impl Picker {
    pub fn new(bounds: [f64; 4]) -> Self {
        Self { app: None, bounds, selection: None, at_press: None, handle: None }
    }
    pub fn reset(&mut self) {
        self.selection = None;
        self.at_press = None;
    }
}

fn confirm(p: &mut Picker) {
    let Some([x, y, w, h]) = p.selection else { return };
    if w < 40.0 || h < 40.0 {
        return;
    }
    let bounds = p.bounds;
    let rect = [x as f64, y as f64, w as f64, h as f64];
    if let Some(app) = &p.app {
        app.update(move |s, tx| {
            // The capture display whose origin matches this overlay's display.
            let display = s
                .displays
                .iter()
                .find(|d| (d.x - bounds[0]).abs() < 2.0 && (d.y - bounds[1]).abs() < 2.0)
                .or_else(|| s.displays.first())
                .map(|d| d.id.clone())
                .unwrap_or_default();
            recording::area_chosen(s, display, rect, tx)
        });
    }
}

pub fn picker_key(p: &mut Picker, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    match ev.key {
        rune::Key::Escape => {
            if let Some(app) = &p.app {
                app.update(|s, _| recording::picker_cancelled(s));
            }
            true
        }
        rune::Key::Enter => {
            confirm(p);
            true
        }
        _ => false,
    }
}

pub fn picker_view(p: &Picker, _cx: &mut Cx<Picker>) -> El {
    let b = brand(true);
    let amber = b.amber;
    let mut root = el()
        .key("picker")
        .w_full()
        .h_full()
        .hit()
        .fill(Color::BLACK.alpha(if p.selection.is_some() { 0.0 } else { 0.35 }))
        .cursor(rune::Cursor::Crosshair)
        .on_drag(|p: &mut Picker, drag, tx| {
            tx.instant();
            if drag.phase == Phase::Down {
                p.at_press = p.selection;
            }
            if drag.cancelled() {
                p.selection = p.at_press.take();
                return;
            }
            let (x, y) = (drag.x.min(drag.start_x), drag.y.min(drag.start_y));
            p.selection = Some([x, y, (drag.x - drag.start_x).abs(), (drag.y - drag.start_y).abs()]);
        });
    match p.selection {
        None => {
            root = root.child(
                col()
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .center()
                    .gap(10.0)
                    .child(icon(&icons::AREA, 36.0).color(amber))
                    .child(txt("Drag to choose the area to record", 22.0, 700.0, Color::WHITE))
                    .child(txt("Enter to start · Esc to cancel", 13.0, 500.0, Color::WHITE.alpha(0.7))),
            );
        }
        Some([x, y, w, h]) => {
            // Dim everything outside the selection with four panels.
            let dim = Color::BLACK.alpha(0.45);
            let (view_w, view_h) = (p.bounds[2] as f32, p.bounds[3] as f32);
            let bar_y = if view_h > 0.0 && y + h + 48.0 > view_h { (y - 40.0).max(8.0) } else { (y + h + 10.0).max(0.0) };
            let bar_x = if view_w > 0.0 { x.clamp(8.0, (view_w - 220.0).max(8.0)) } else { x.max(8.0) };
            root = root
                .child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(y).fill(dim))
                .child(el().pin(Some(0.0), None, Some(0.0), Some(0.0)).absolute(0.0, y + h).fill(dim))
                .child(el().absolute(0.0, y).w(x).h(h).fill(dim))
                .child(el().absolute(x + w, y).pin(None, None, Some(0.0), None).h(h).fill(dim))
                .child(el().key("picker-selection").absolute(x, y).size(w, h).border(2.0, amber))
                .child(
                    row()
                        .absolute(bar_x, bar_y)
                        .gap(8.0)
                        .items_center()
                        .child(row().h(28.0).px(10.0).items_center().radius(8.0).fill(Color::BLACK.alpha(0.7)).child(txt(
                            format!("{} × {}", w.round(), h.round()),
                            12.0,
                            600.0,
                            Color::WHITE,
                        )))
                        .child(
                            row()
                                .key("picker-record")
                                .role("button")
                                .label("Record this area")
                                .focusable(true)
                                .focus_ring(2.0, 2.0, amber)
                                .cursor(rune::Cursor::Pointer)
                                .press_on_return()
                                .h(30.0)
                                .px(12.0)
                                .gap(6.0)
                                .items_center()
                                .radius(8.0)
                                .fill(b.tally)
                                .hover_fill(b.tally.alpha(0.88))
                                .on_press(|p: &mut Picker| confirm(p))
                                .child(el().size(9.0, 9.0).radius(4.5).fill(Color::WHITE))
                                .child(txt("Record this area", 12.5, 650.0, Color::WHITE)),
                        ),
                );
        }
    }
    root
}
