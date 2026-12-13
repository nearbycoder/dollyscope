//! Small building blocks shared by the screens.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rune::tok::TextStyle;
use rune::{Color, El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{Kit, SegmentedControl, Slider, Switch};

use crate::state::Ui;
use crate::theme::Brand;

pub fn style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

pub fn txt(s: impl rune::IntoTextStr, size: f32, weight: f32, color: Color) -> El {
    text(s).font(style(size, weight)).color(color)
}

/// Replaces the user's home directory prefix with `~` for cleaner display in headers and settings.
pub fn short_path(path: &Path) -> String {
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    if let Some(home) = HOME.get_or_init(dirs::home_dir)
        && let Ok(rest) = path.strip_prefix(home)
    {
        return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
    }
    path.display().to_string()
}

/// A muted uppercase section label.
pub fn section(b: &Brand, label: &str) -> El {
    txt(label.to_uppercase(), 10.5, 650.0, b.faint)
}

/// A panel with the brand's surface colour and hairline border.
pub fn card(b: &Brand) -> El {
    col().fill(b.panel).border(1.0, b.line).radius(14.0)
}

/// An icon-only button with an accessible label, tooltip and visible focus ring.
pub fn icon_button(b: &Brand, key: &str, i: &'static Icon, label: &str, active: bool, on: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .focus_ring(2.0, 2.0, b.amber)
        .size(34.0, 34.0)
        .center()
        .radius(8.0)
        .fill(if active { b.amber.alpha(0.16) } else { Color::TRANSPARENT })
        .hover_fill(b.ink.alpha(0.07))
        .press_fill(b.ink.alpha(0.12))
        .cursor(rune::Cursor::Pointer)
        .press_on_return()
        .on_press(on)
        .child(icon(i, 18.0).color(if active { b.amber_text } else { b.muted }))
}

/// An icon-only button that is currently unavailable: dimmed, announced disabled, no action.
pub fn icon_button_disabled(b: &Brand, key: &str, i: &'static Icon, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .disabled(true)
        .size(34.0, 34.0)
        .center()
        .radius(8.0)
        .opacity(0.36)
        .child(icon(i, 18.0).color(b.muted))
}

/// An icon-only tab inside a `tablist` (announces `tab` role and checked state).
pub fn tab_icon_button(b: &Brand, key: &str, i: &'static Icon, label: &str, active: bool, on: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    icon_button(b, key, i, label, active, on).role("tab").checked(active)
}

/// A text button: `primary` uses the amber accent, else a quiet outlined button.
pub fn button(b: &Brand, key: &str, label: &str, i: Option<&'static Icon>, primary: bool, on: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    let (bg, fg, border) = if primary { (b.amber, b.amber_ink, b.amber) } else { (b.raised, b.ink, b.line_strong) };
    let mut r = row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .focus_ring(2.0, 2.0, b.amber)
        .h(34.0)
        .px(14.0)
        .gap(8.0)
        .items_center()
        .justify_center()
        .radius(9.0)
        .fill(bg)
        .border(1.0, border)
        .hover_fill(if primary { b.amber.alpha(0.88) } else { b.ink.alpha(0.06) })
        .press_fill(if primary { b.amber.alpha(0.78) } else { b.ink.alpha(0.1) })
        .cursor(rune::Cursor::Pointer)
        .press_on_return()
        .on_press(on);
    if let Some(i) = i {
        r = r.child(icon(i, 15.0).color(fg));
    }
    r.child(txt(label, 13.0, 600.0, fg))
}

/// A button that can't be used right now: dimmed, announced as unavailable, no action.
pub fn button_disabled(b: &Brand, key: &str, label: &str, i: Option<&'static Icon>, primary: bool) -> El {
    let (bg, fg, border) = if primary { (b.amber, b.amber_ink, b.amber) } else { (b.raised, b.ink, b.line) };
    let mut r = row()
        .key(key)
        .role("button")
        .label(label)
        .disabled(true)
        .h(34.0)
        .px(14.0)
        .gap(8.0)
        .items_center()
        .justify_center()
        .radius(9.0)
        .fill(bg)
        .border(1.0, border)
        .opacity(0.42);
    if let Some(i) = i {
        r = r.child(icon(i, 15.0).color(fg));
    }
    r.child(txt(label, 13.0, 600.0, fg))
}

/// A text link that opens `url` in the browser.
pub fn link(b: &Brand, key: &str, label: &str, url: &str) -> El {
    el().key(key).href(url).label(label).focusable(true).focus_ring(2.0, 2.0, b.amber).radius(4.0).cursor(rune::Cursor::Pointer).press_on_return().child(txt(
        label,
        12.0,
        600.0,
        b.amber_text,
    ))
}

/// The big red record button.
pub fn record_button(b: &Brand, key: &str, label: &str, shortcut: &str, on: impl Fn(&mut Ui, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .focus_ring(2.0, 2.0, b.amber)
        .h(46.0)
        .w_full()
        .gap(10.0)
        .items_center()
        .justify_center()
        .radius(11.0)
        .fill(b.tally)
        .hover_fill(b.tally.alpha(0.9))
        .press_fill(b.tally.alpha(0.8))
        .shadow(6.0, 22.0, b.tally.alpha(if b.dark { 0.32 } else { 0.24 }))
        .cursor(rune::Cursor::Pointer)
        .press_on_return()
        .on_press(on)
        .child(el().size(11.0, 11.0).radius(5.5).fill(Color::WHITE))
        .child(txt(label, 15.0, 700.0, Color::WHITE))
        .child(row().h(20.0).px(6.0).items_center().radius(5.0).fill(Color::BLACK.alpha(0.18)).child(txt(shortcut, 11.0, 600.0, Color::WHITE.alpha(0.9))))
}

/// A labelled switch row.
pub fn switch_row(k: &Kit, b: &Brand, key: &str, label: &str, detail: Option<&str>, on: bool, toggle: impl Fn(&mut Ui) + 'static) -> El {
    let mut text_col = col().gap(2.0).grow(1.0).shrink().child(txt(label, 13.0, 500.0, b.ink));
    if let Some(d) = detail {
        text_col = text_col.child(txt(d, 11.5, 400.0, b.muted).wrap());
    }
    row().key(key).w_full().gap(12.0).items_center().child(text_col).child(Switch::new(on).label(label).hide_label().on_toggle(toggle).build(k))
}

/// Width sliders get in the inspector's panel.
pub const PANEL_SLIDER: f32 = 252.0;

/// A labelled slider with a value readout, `width` points wide.
#[allow(clippy::too_many_arguments)]
pub fn slider_row(
    k: &Kit,
    b: &Brand,
    key: &str,
    label: &str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    value_text: String,
    on: impl Fn(&mut Ui, f32) + 'static,
) -> El {
    slider_row_w(k, b, key, label, value, range, step, value_text, PANEL_SLIDER, on)
}

#[allow(clippy::too_many_arguments)]
pub fn slider_row_w(
    k: &Kit,
    b: &Brand,
    key: &str,
    label: &str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    value_text: String,
    width: f32,
    on: impl Fn(&mut Ui, f32) + 'static,
) -> El {
    col()
        .key(key)
        .w_full()
        .gap(6.0)
        .child(row().w_full().justify_between().child(txt(label, 12.5, 500.0, b.ink)).child(txt(value_text.clone(), 12.0, 600.0, b.muted)))
        .child(
            Slider::new(format!("{key}-slider"), value)
                .range(range)
                .step(step)
                .label(label)
                .hide_label()
                .width(width)
                .value_text(value_text)
                .on_change(move |s: &mut Ui, v, _done| on(s, v))
                .build(k),
        )
}

/// A labelled segmented control.
pub fn segmented_row(k: &Kit, b: &Brand, key: &str, label: &str, labels: &[&str], selected: usize, on: impl Fn(&mut Ui, usize) + Clone + 'static) -> El {
    col()
        .key(key)
        .w_full()
        .gap(6.0)
        .child(txt(label, 12.5, 500.0, b.ink))
        .child(SegmentedControl::new(labels, Some(selected)).label(label).width(None).on_pick(move |s: &mut Ui, i, _| on(s, i)).build(k))
}

/// A small status chip.
pub fn chip(text_s: &str, fg: Color, bg: Color) -> El {
    row().h(22.0).px(9.0).items_center().radius(11.0).fill(bg).child(txt(text_s, 11.5, 600.0, fg))
}

/// A keycap for shortcut hints.
pub fn keycap(b: &Brand, s: &str) -> El {
    row().h(22.0).px(7.0).items_center().radius(6.0).fill(b.raised).border(1.0, b.line_strong).child(txt(s, 11.0, 600.0, b.ink))
}
