//! First-run onboarding: welcome, permissions, the trial, ready.

use rune::{Color, El, col, el, icon, row};
use rune_kit::Kit;

use crate::state::{Screen, Ui};
use crate::theme::{Brand, icons};
use crate::ui::widgets::*;

const STEPS: usize = 4;

pub fn view(s: &Ui, k: &Kit, b: &Brand) -> El {
    let step = s.onboarding_step.min(STEPS - 1);
    let body = match step {
        0 => welcome(b),
        1 => permissions(s, b),
        2 => trial(b),
        _ => ready(s, b),
    };
    let mut dots = row().gap(6.0).items_center();
    for i in 0..STEPS {
        dots = dots.child(
            el().h(6.0)
                .w(if i == step { 22.0 } else { 6.0 })
                .radius(3.0)
                .fill(if i == step { b.amber } else { b.ink.alpha(0.18) })
                .motion(rune::tok::motion::SNAPPY),
        );
    }
    let next_label = match step {
        0 => "Get started",
        1 => "Continue",
        2 => "Sounds good",
        _ => "Start recording",
    };
    let footer = row()
        .w_full()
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
    col()
        .key("onboarding")
        .w_full()
        .h_full()
        .fill(b.stage)
        .linear_gradient(std::f32::consts::PI, [(0.0, b.amber.alpha(0.06)), (0.45, Color::TRANSPARENT)])
        .center()
        .child(col().w(620.0).max_w(720.0).gap(28.0).padding(36.0).child(body.transition(rune::Transition::blur_replace())).child(footer))
}

fn welcome(b: &Brand) -> El {
    col()
        .key("onboarding-welcome")
        .gap(18.0)
        .child(row().gap(12.0).items_center().child(icon(&icons::MARK, 34.0).color(b.amber)).child(txt("Dollyscope", 22.0, 750.0, b.ink)))
        .child(txt("Hit record.\nWe'll direct.", 46.0, 800.0, b.ink).key("onboarding-headline"))
        .child(txt("Dollyscope records your screen and turns it into a polished demo: smooth zooms that follow your clicks and typing, a gliding cursor, and a cinematic backdrop. Every effect stays editable.", 15.0, 400.0, b.muted).wrap())
        .child(
            row()
                .gap(8.0)
                .child(chip("Windows · macOS · Linux", b.ink, b.ink.alpha(0.08)))
                .child(chip("Pay once", b.amber, b.amber.alpha(0.14)))
                .child(chip("Nothing leaves your computer", b.good, b.good.alpha(0.12))),
        )
}

fn permissions(s: &Ui, b: &Brand) -> El {
    col()
        .key("onboarding-permissions")
        .gap(16.0)
        .child(txt("A few permissions", 30.0, 750.0, b.ink))
        .child(
            txt(
                if cfg!(target_os = "macos") {
                    "macOS asks you to allow screen recording once. The microphone, camera and keyboard are optional — skip any you don't need."
                } else if cfg!(target_os = "linux") {
                    "On Wayland your desktop asks which screen or window to share each time you record. Nothing to set up here."
                } else {
                    "Windows doesn't need special permission to record your screen. Make sure apps may use your microphone if you want voiceover."
                },
                14.0,
                400.0,
                b.muted,
            )
            .wrap(),
        )
        .child(crate::ui::settings::permissions_list(s, b))
}

fn trial(b: &Brand) -> El {
    col()
        .key("onboarding-trial")
        .gap(16.0)
        .child(txt("14 days, everything included", 30.0, 750.0, b.ink))
        .child(txt("Use every feature free for two weeks. After that, recording and editing keep working — your exports just carry a small watermark until you buy a license.", 14.0, 400.0, b.muted).wrap())
        .child(
            row()
                .key("trial-price")
                .gap(12.0)
                .padding(18.0)
                .radius(12.0)
                .fill(b.raised)
                .border(1.0, b.line)
                .items_center()
                .child(txt("$59", 34.0, 800.0, b.ink))
                .child(struck(b, "$89"))
                .child(col().gap(2.0).child(txt("Launch price · regular $89", 13.0, 600.0, b.ink)).child(txt("One-time. No subscription. Every 1.x update included.", 12.0, 400.0, b.muted))),
        )
}

fn ready(s: &Ui, b: &Brand) -> El {
    let shortcut = rune::Chord::parse(&s.settings.record_shortcut).map(|c| c.label()).unwrap_or_default();
    col()
        .key("onboarding-ready")
        .gap(16.0)
        .child(txt("You're ready", 30.0, 750.0, b.ink))
        .child(
            txt(
                "Record from the main window, the menu bar, or anywhere with your shortcut. When you stop, the editor opens with zooms already in place.",
                14.0,
                400.0,
                b.muted,
            )
            .wrap(),
        )
        .child(row().gap(8.0).items_center().child(txt("Start or stop recording:", 13.0, 500.0, b.ink)).child(keycap(b, &shortcut)))
}
