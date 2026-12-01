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

use licensing::Entitlement;
use rune::{Color, Cx, El, Tx, col, el, icon, row};
use rune_kit::Kit;

use crate::state::{Screen, SettingsTab, ToastKind, Ui};
use crate::theme::{self, Brand, icons};
use widgets::*;

pub const BUY_URL: &str = "https://nearbycoder.github.io/dollyscope-site/buy/";
pub const SITE_URL: &str = "https://nearbycoder.github.io/dollyscope-site/";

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
    let mut layer: Vec<El> = Vec::new();
    let body = match s.screen {
        Screen::Onboarding => onboarding::view(s, &k, &b),
        Screen::Home => col().w_full().h_full().child(top_bar(s, &b, None)).child(home::view(s, &k, &b, &mut layer).grow(1.0).min_h(0.0)),
        Screen::Editor => editor::view(s, &k, &b, &mut layer),
        Screen::Settings => col().w_full().h_full().child(top_bar(s, &b, Some("Settings"))).child(settings::view(s, &k, &b, &mut layer).grow(1.0).min_h(0.0)),
    };
    let base = col().key("app").w_full().h_full().fill(b.stage).child(body.grow(1.0).min_h(0.0));
    if let Some(t) = toasts(s, &b) {
        layer.push(t);
    }
    if s.license_dialog {
        layer.push(license_dialog(s, &k, &b));
    }
    if s.export.open && s.editor.is_some() {
        layer.push(export::dialog(s, &k, &b));
    }
    if s.confirm_delete.is_some() {
        layer.push(confirm_delete(s, &b));
    }
    rune_kit::root(base, layer)
}

/// The window's top bar: mark, title or wordmark, trial status, settings.
pub fn top_bar(s: &Ui, b: &Brand, title: Option<&str>) -> El {
    let mut left = row().gap(10.0).items_center().child(icon(&icons::MARK, 22.0).color(b.amber));
    match title {
        Some(t) => {
            left = left
                .child(icon_button(b, "back", &icons::BACK, "Back to recordings", false, |s, _| {
                    s.screen = Screen::Home;
                    s.refresh_library();
                }))
                .child(txt(t, 15.0, 650.0, b.ink));
        }
        None => left = left.child(txt("Dollyscope", 15.0, 700.0, b.ink)),
    }
    let status = entitlement_badge(s, b);
    let right = row()
        .gap(6.0)
        .items_center()
        .child(status)
        .child(icon_button(b, "open-settings", &icons::GEAR, "Settings", s.screen == Screen::Settings, |s, _| {
            s.screen = Screen::Settings;
            s.settings_tab = SettingsTab::General;
        }));
    row().key("top-bar").w_full().h(52.0).px(16.0).items_center().justify_between().border_sides([0.0, 0.0, 1.0, 0.0], b.line).child(left).child(right)
}

pub fn entitlement_badge(s: &Ui, b: &Brand) -> El {
    match &s.ent {
        Entitlement::Licensed(_) => chip("Licensed", b.good, b.good.alpha(0.14)).key("badge-licensed"),
        Entitlement::Trial { days_left } => row()
            .key("badge-trial")
            .gap(8.0)
            .items_center()
            .child(chip(&format!("Trial · {days_left} day{} left", if *days_left == 1 { "" } else { "s" }), b.amber, b.amber.alpha(0.14)))
            .child(button(b, "buy", "Buy — $59", None, true, |_, tx| {
                let _ = tx.open_url(BUY_URL);
            })),
        Entitlement::TrialExpired => row()
            .key("badge-expired")
            .gap(8.0)
            .items_center()
            .child(chip("Trial ended · exports watermarked", b.tally, b.tally.alpha(0.14)))
            .child(button(b, "buy", "Buy — $59", None, true, |_, tx| {
                let _ = tx.open_url(BUY_URL);
            })),
    }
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
            .transition(rune::Transition::blur_replace())
            .child(el().w(3.0).h_full().min_h(30.0).radius(2.0).fill(accent))
            .child(col().gap(3.0).grow(1.0).shrink().child(txt(&t.title, 13.0, 650.0, b.ink)).child(txt(&t.body, 12.0, 400.0, b.muted).wrap()));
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

/// The "Enter license key" dialog.
pub fn license_dialog(s: &Ui, k: &Kit, b: &Brand) -> El {
    let field = rune::text_input(&s.license_field, style(13.0, 400.0))
        .key("license-input")
        .label("License key")
        .color(b.ink)
        .on_edit(|s: &mut Ui| &mut s.license_field)
        .on_submit(|s: &mut Ui, tx: &mut Tx| activate_from_field(s, tx));
    let mut body = col()
        .gap(14.0)
        .w(460.0)
        .padding(22.0)
        .radius(14.0)
        .fill(b.panel)
        .border(1.0, b.line)
        .shadow(20.0, 60.0, Color::BLACK.alpha(0.45))
        .child(row().gap(10.0).items_center().child(icon(&icons::KEY, 20.0).color(b.amber)).child(txt("Enter your license key", 16.0, 700.0, b.ink)))
        .child(txt("Paste the key from your purchase email or the success page. It's checked on this computer — nothing is sent anywhere.", 12.5, 400.0, b.muted).wrap())
        .child(el().key("license-field").w_full().min_h(64.0).padding(10.0).radius(9.0).fill(b.raised).border(1.0, b.line).child(field.wrap()));
    if let Some(e) = &s.license_error {
        body = body.child(txt(e, 12.5, 500.0, b.tally).key("license-error").wrap());
    }
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(button(b, "license-cancel", "Cancel", None, false, |s, _| {
                s.license_dialog = false;
                s.license_error = None;
            }))
            .child(button(b, "license-activate", "Activate", None, true, |s, tx| activate_from_field(s, tx))),
    );
    let _ = k;
    el().key("license-dialog")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(Color::BLACK.alpha(0.5))
        .modal(true, |s: &mut Ui| {
            s.license_dialog = false;
        })
        .role("dialog")
        .label("Enter license key")
        .child(body)
}

pub fn activate_from_field(s: &mut Ui, tx: &mut Tx) {
    let key = s.license_field.text.to_string();
    activate_key(s, &key, tx);
}

pub fn activate_key(s: &mut Ui, key: &str, _tx: &mut Tx) {
    let store = crate::license_store::LicenseStore::new(s.paths.clone());
    match store.activate(key) {
        Ok(lic) => {
            s.license_error = None;
            s.license_dialog = false;
            s.license_field = rune::TextEdit::new("");
            s.refresh_entitlement();
            s.toast(ToastKind::Success, "Dollyscope is activated", format!("Licensed to {}. Thank you!", lic.masked_email()));
        }
        Err(e) => {
            s.license_error = Some(e.to_string());
        }
    }
}

fn confirm_delete(s: &Ui, b: &Brand) -> El {
    let name = s.confirm_delete.as_ref().and_then(|d| d.path().file_stem()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let body = col()
        .gap(14.0)
        .w(400.0)
        .padding(22.0)
        .radius(14.0)
        .fill(b.panel)
        .border(1.0, b.line)
        .child(txt("Move this recording to the trash?", 16.0, 700.0, b.ink))
        .child(txt(format!("“{name}” moves to the library's .trash folder. You can restore it from there."), 12.5, 400.0, b.muted).wrap())
        .child(
            row()
                .gap(8.0)
                .justify_end()
                .child(button(b, "delete-cancel", "Cancel", None, false, |s, _| s.confirm_delete = None))
                .child(button(b, "delete-confirm", "Move to Trash", Some(&icons::TRASH), true, |s, _| {
                    if let Some(d) = s.confirm_delete.take() {
                        let lib = model::Library::new(s.library_dir());
                        if let Err(e) = lib.trash(&d) {
                            s.toast(ToastKind::Error, "Couldn't move it", e.to_string());
                        }
                        s.refresh_library();
                    }
                })),
        );
    el().key("delete-dialog")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(Color::BLACK.alpha(0.5))
        .modal(true, |s: &mut Ui| s.confirm_delete = None)
        .role("dialog")
        .label("Delete recording")
        .child(body)
}
