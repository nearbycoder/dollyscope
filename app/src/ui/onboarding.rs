//! First-run onboarding: welcome, permissions, ready.

use rune::{Color, El, col, el, icon, row};
use rune_kit::Kit;

use crate::state::{Screen, Ui};
use crate::theme::{Brand, icons};
use crate::ui::widgets::*;

const STEPS: usize = 3;

pub fn view(s: &Ui, k: &Kit, b: &Brand) -> El {
    let step = s.onboarding_step.min(STEPS - 1);
    let body = match step {
        0 => welcome(b),
        1 => permissions(s, b),
        _ => ready(s, b),
    };
    let mut dots = row().gap(6.0).items_center();
    for i in 0..STEPS {
        let mut dot = el().h(6.0).w(if i == step { 24.0 } else { 6.0 }).radius(3.0).fill(if i == step { b.amber } else { b.ink.alpha(0.18) });
        if !s.settings.reduce_motion {
            dot = dot.motion(rune::tok::motion::SNAPPY);
        }
        dots = dots.child(dot);
    }
    let next_label = match step {
        0 => "Get started",
        1 => "Continue",
        _ => "Start recording",
    };
    let footer = row()
        .w_full()
        .pt(8.0)
        .items_center()
        .justify_between()
        .child(dots.key("onboarding-dots").role("progressbar").label(format!("Step {} of {STEPS}", step + 1)).range_value(step as f64 + 1.0, 1.0, STEPS as f64))
        .child(
            row()
                .gap(8.0)
                .child(if step > 0 {
                    button(b, "onboarding-back", "Back", None, false, |s, _| s.onboarding_step = s.onboarding_step.saturating_sub(1))
                } else {
                    el()
                })
                .child(
                    button(b, "onboarding-next", next_label, None, true, |s, _| {
                        if s.onboarding_step + 1 >= STEPS {
                            s.settings.onboarding_done = true;
                            s.save_settings();
                            s.screen = Screen::Home;
                            s.refresh_sources();
                        } else {
                            s.onboarding_step += 1;
                            s.perms = capture::permissions();
                        }
                    })
                    .default_button(),
                ),
        );
    let _ = k;
    let body = if s.settings.reduce_motion { body } else { body.transition(rune::Transition::blur_replace()) };
    let stage_card = col()
        .w(620.0)
        .max_w(680.0)
        .gap(24.0)
        .padding(36.0)
        .radius(18.0)
        .fill(b.panel)
        .border(1.0, b.line_strong)
        .shadow(18.0, 54.0, Color::BLACK.alpha(if b.dark { 0.45 } else { 0.08 }))
        .child(body)
        .child(el().h(1.0).w_full().fill(b.line))
        .child(footer);

    col()
        .key("onboarding")
        .w_full()
        .h_full()
        .window_drag()
        .fill(b.stage)
        .radial_gradient([0.5, 0.25], 460.0, [(0.0, b.amber.alpha(if b.dark { 0.1 } else { 0.09 })), (1.0, Color::TRANSPARENT)])
        .center()
        .padding(24.0)
        .child(stage_card)
}

fn welcome(b: &Brand) -> El {
    col()
        .key("onboarding-welcome")
        .gap(18.0)
        .child(row().gap(10.0).items_center().child(icon(&icons::MARK, 30.0).color(b.amber)).child(txt("Dollyscope", 19.0, 750.0, b.ink)))
        .child(txt("Hit record.\nWe'll direct.", 44.0, 800.0, b.ink).key("onboarding-headline"))
        .child(txt("Dollyscope records your screen and turns it into a polished demo: smooth zooms that follow your clicks and typing, a gliding cursor, and a cinematic backdrop. Every effect stays editable.", 14.5, 400.0, b.muted).wrap())
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(chip("Windows · macOS · Linux", b.ink, b.ink.alpha(0.08)))
                .child(chip("Free & open source (MIT)", b.amber_text, b.amber.alpha(0.14)))
                .child(chip("Nothing leaves your computer", b.good, b.good.alpha(0.14))),
        )
}

fn permissions(s: &Ui, b: &Brand) -> El {
    col()
        .key("onboarding-permissions")
        .gap(16.0)
        .child(txt("A few permissions", 28.0, 750.0, b.ink))
        .child(
            txt(
                if cfg!(target_os = "macos") {
                    "macOS asks you to allow screen recording once. The microphone, camera and keyboard are optional — skip any you don't need."
                } else if cfg!(target_os = "linux") {
                    "On Wayland your desktop asks which screen or window to share each time you record. Nothing to set up here."
                } else {
                    "Windows doesn't need special permission to record your screen. Make sure apps may use your microphone if you want voiceover."
                },
                13.5,
                400.0,
                b.muted,
            )
            .wrap(),
        )
        .child(crate::ui::settings::permissions_list(s, b))
}

fn ready(s: &Ui, b: &Brand) -> El {
    let shortcut = s.record_shortcut_label();
    col()
        .key("onboarding-ready")
        .gap(16.0)
        .child(txt("You're ready", 28.0, 750.0, b.ink))
        .child(
            txt(
                "Record from the main window, the menu bar, or anywhere with your shortcut. When you stop, the editor opens with auto-zooms already in place.",
                14.0,
                400.0,
                b.muted,
            )
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .padding(14.0)
                .radius(10.0)
                .fill(b.raised)
                .border(1.0, b.line)
                .items_center()
                .justify_between()
                .child(txt("Start or stop recording from anywhere", 13.0, 500.0, b.ink))
                .child(keycap(b, shortcut)),
        )
}
