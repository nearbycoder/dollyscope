//! Views. `view` picks the screen; each screen lives in its own module.

pub mod editor;
pub mod export;
pub mod home;
pub mod hud;
pub mod inspector;
pub mod onboarding;
pub mod settings;
pub mod timeline;
pub mod widgets;

use rune::{Color, Cx, El, col, el, icon, row};

use crate::state::{Screen, SettingsTab, ToastKind, Ui};
use crate::theme::{self, Brand, icons};
use widgets::*;

pub const SITE_URL: &str = "https://nearbycoder.github.io/dollyscope-site/";
pub const REPO_URL: &str = "https://github.com/nearbycoder/dollyscope";

pub fn is_dark(s: &Ui, cx: &Cx<Ui>) -> bool {
    match s.settings.theme {
        model::settings::ThemePreference::System => cx.system_dark(),
        model::settings::ThemePreference::Dark => true,
        model::settings::ThemePreference::Light => false,
    }
}

pub fn view(s: &Ui, cx: &mut Cx<Ui>) -> El {
    let dark = is_dark(s, cx);
    let k = theme::kit(dark);
    let b = theme::brand(dark);
    let chrome = cx.chrome_insets();
    let mut layer: Vec<El> = Vec::new();
    let body = match s.screen {
        Screen::Onboarding => onboarding::view(s, k, &b),
        Screen::Home => col().w_full().h_full().child(top_bar(s, &b, None, chrome)).child(home::view(s, k, &b, &mut layer).grow(1.0).min_h(0.0)),
        Screen::Editor => editor::view(s, k, &b, chrome, &mut layer),
        Screen::Settings => {
            col().w_full().h_full().child(top_bar(s, &b, Some("Settings"), chrome)).child(settings::view(s, k, &b, &mut layer).grow(1.0).min_h(0.0))
        }
    };
    let base = col().key("app").w_full().h_full().pt(chrome.top).fill(b.stage).child(body.grow(1.0).min_h(0.0));
    if let Some(t) = toasts(s, &b) {
        layer.push(t);
    }
    if s.export.open && s.editor.is_some() {
        layer.push(export::dialog(s, k, &b));
    }
    if s.confirm_delete.is_some() {
        layer.push(confirm_delete(s, &b));
    }
    if let Some(mode) = s.hud_preview {
        layer.push(row().key("hud-preview").pin(Some(0.0), None, Some(0.0), Some(24.0)).justify_center().child(hud::preview_pill(mode, s.record_shortcut_label())));
    }
    rune_kit::root(base, layer)
}

/// The window's top bar: mark, title or wordmark, settings.
pub fn top_bar(s: &Ui, b: &Brand, title: Option<&str>, chrome: rune::ChromeInsets) -> El {
    let mut left = row().gap(10.0).items_center().child(icon(&icons::MARK, 22.0).color(b.amber));
    match title {
        Some(t) => {
            let back_label = if s.editor.is_some() { "Back to editor" } else { "Back to recordings" };
            left = left
                .child(icon_button(b, "back", &icons::BACK, back_label, false, |s, _| {
                    if s.editor.is_some() {
                        s.screen = Screen::Editor;
                    } else {
                        s.screen = Screen::Home;
                        s.refresh_library();
                    }
                }))
                .child(txt(t, 15.0, 650.0, b.ink));
        }
        None => left = left.child(txt("Dollyscope", 15.0, 700.0, b.ink)),
    }
    let right = row().gap(6.0).items_center().child(icon_button(b, "open-settings", &icons::GEAR, "Settings", s.screen == Screen::Settings, |s, _| {
        s.open_settings(Some(SettingsTab::General));
    }));
    row()
        .key("top-bar")
        .w_full()
        .h(52.0)
        .pl(16.0 + chrome.leading)
        .pr(16.0 + chrome.trailing)
        .items_center()
        .justify_between()
        .window_drag()
        .fill(b.panel)
        .border_sides([0.0, 0.0, 1.0, 0.0], b.line)
        .child(left)
        .child(right)
}

fn toasts(s: &Ui, b: &Brand) -> Option<El> {
    let live: Vec<_> = s.toasts.iter().filter(|t| t.until > s.clock).collect();
    if live.is_empty() {
        return None;
    }
    let mut stack = col().key("toasts").gap(8.0).pin(None, None, Some(18.0), Some(18.0)).w(340.0).live_region(rune::LiveRegion::Polite);
    for t in live {
        let accent = match t.kind {
            ToastKind::Info => b.muted,
            ToastKind::Success => b.good,
            ToastKind::Error => b.tally,
        };
        let id = t.id;
        let mut card = row()
            .key(format!("toast-{id}"))
            .w_full()
            .gap(10.0)
            .padding(12.0)
            .radius(10.0)
            .fill(b.raised)
            .border(1.0, b.line)
            .shadow(8.0, 28.0, Color::BLACK.alpha(0.3))
            .child(el().w(3.0).h_full().min_h(30.0).radius(2.0).fill(accent))
            .child(col().gap(3.0).grow(1.0).shrink().child(txt(&t.title, 13.0, 650.0, b.ink)).child(txt(&t.body, 12.0, 400.0, b.muted).wrap()));
        if !s.settings.reduce_motion {
            card = card.transition(rune::Transition::blur_replace());
        }
        if let Some(p) = &t.reveal {
            let p = p.clone();
            card = card.child(button(b, &format!("toast-reveal-{id}"), "Show", None, false, move |_, tx| {
                let _ = tx.reveal_path(&p);
            }));
        }
        card = card.child(icon_button(b, &format!("toast-close-{id}"), &icons::CLOSE, "Dismiss", false, move |s, _| s.toasts.retain(|t| t.id != id)));
        stack = stack.child(card);
    }
    Some(stack)
}

fn confirm_delete(s: &Ui, b: &Brand) -> El {
    let name = s
        .confirm_delete
        .as_ref()
        .and_then(|d| {
            s.library
                .iter()
                .find(|e| e.dir == *d)
                .map(|e| e.title.clone())
                .or_else(|| d.path().file_stem().map(|n| n.to_string_lossy().to_string()))
        })
        .unwrap_or_default();
    let body = col()
        .gap(14.0)
        .w(400.0)
        .padding(22.0)
        .radius(14.0)
        .fill(b.panel)
        .border(1.0, b.line)
        .child(txt("Move this recording to the trash?", 16.0, 700.0, b.ink))
        .child(txt(format!("“{name}” moves to the library's .trash folder. You can restore it from there."), 12.5, 400.0, b.muted).wrap())
        .child(row().gap(8.0).justify_end().child(button(b, "delete-cancel", "Cancel", None, false, |s, _| s.confirm_delete = None)).child(button(
            b,
            "delete-confirm",
            "Move to Trash",
            Some(&icons::TRASH),
            true,
            |s, _| {
                if let Some(d) = s.confirm_delete.take() {
                    let lib = model::Library::new(s.library_dir());
                    if let Err(e) = lib.trash(&d) {
                        s.toast(ToastKind::Error, "Couldn't move it", e.to_string());
                    }
                    s.refresh_library();
                }
            },
        )));
    el().key("delete-dialog")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(Color::BLACK.alpha(0.5))
        .modal(true, |s: &mut Ui| s.confirm_delete = None)
        .role("dialog")
        .label("Delete recording")
        .child(body)
}
