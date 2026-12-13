//! Keystroke chips: shortcuts and special keys as screencast-style caps ("⌘⇧4", "Ctrl+C",
//! "Enter ×3"). Plain typing only shows in [`KeystrokeMode::All`], so a password typed during a
//! recording never ends up in an export by default.

use std::borrow::Cow;
use std::sync::Arc;

use model::{KeyPress, KeystrokeMode, Mods};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

impl Platform {
    pub fn from_name(name: &str) -> Self {
        match name {
            "macos" => Platform::Mac,
            "windows" => Platform::Windows,
            _ => Platform::Linux,
        }
    }
}

/// A chip on screen, in source time.
#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    pub start: f64,
    pub end: f64,
    pub text: Arc<str>,
}

/// How long a chip stays after its last key.
pub const CHIP_HOLD: f64 = 1.3;
const FADE_IN: f64 = 0.12;
const FADE_OUT: f64 = 0.28;
/// Most chips shown at once.
pub const MAX_CHIPS: usize = 3;

fn is_special(key: &str) -> bool {
    matches!(
        key,
        "Enter"
            | "Return"
            | "Escape"
            | "Esc"
            | "Tab"
            | "Delete"
            | "Up"
            | "Down"
            | "Left"
            | "Right"
            | "Home"
            | "End"
            | "PageUp"
            | "PageDown"
            | "F1"
            | "F2"
            | "F3"
            | "F4"
            | "F5"
            | "F6"
            | "F7"
            | "F8"
            | "F9"
            | "F10"
            | "F11"
            | "F12"
    )
}

fn key_label(key: &str, platform: Platform) -> Cow<'_, str> {
    let mac = platform == Platform::Mac;
    match key {
        "Enter" | "Return" => Cow::Borrowed(if mac { "↩" } else { "Enter" }),
        "Escape" | "Esc" => Cow::Borrowed(if mac { "⎋" } else { "Esc" }),
        "Tab" => Cow::Borrowed(if mac { "⇥" } else { "Tab" }),
        "Backspace" => Cow::Borrowed(if mac { "⌫" } else { "Backspace" }),
        "Delete" => Cow::Borrowed(if mac { "⌦" } else { "Del" }),
        "Space" | " " => Cow::Borrowed(if mac { "␣" } else { "Space" }),
        "Up" => Cow::Borrowed("↑"),
        "Down" => Cow::Borrowed("↓"),
        "Left" => Cow::Borrowed("←"),
        "Right" => Cow::Borrowed("→"),
        "PageUp" => Cow::Borrowed(if mac { "⇞" } else { "PgUp" }),
        "PageDown" => Cow::Borrowed(if mac { "⇟" } else { "PgDn" }),
        k => {
            let mut it = k.chars();
            if let (Some(ch), None) = (it.next(), it.next()) {
                if ch.is_ascii_uppercase() { Cow::Borrowed(k) } else { Cow::Owned(ch.to_uppercase().collect()) }
            } else {
                Cow::Borrowed(k)
            }
        }
    }
}

/// The text a chip shows for one press, or None if this press isn't shown in `mode`.
pub fn press_label(k: &KeyPress, _mode: KeystrokeMode, platform: Platform) -> Option<String> {
    let key = k.key.as_deref()?;
    let special = is_special(key);
    let command = k.mods.any_command();
    if !command && !special {
        return None; // plain typing (or Shift+letter) is handled as text in All mode
    }
    Some(chord(k.mods, &key_label(key, platform), platform))
}

fn chord(m: Mods, key: &str, platform: Platform) -> String {
    match platform {
        Platform::Mac => {
            let mut s = String::with_capacity(key.len() + 12);
            if m.ctrl {
                s.push('⌃');
            }
            if m.alt {
                s.push('⌥');
            }
            if m.shift {
                s.push('⇧');
            }
            if m.cmd {
                s.push('⌘');
            }
            s.push_str(key);
            s
        }
        _ => {
            let mut s = String::with_capacity(key.len() + 24);
            let mut push_part = |part: &str| {
                if !s.is_empty() {
                    s.push('+');
                }
                s.push_str(part);
            };
            if m.ctrl {
                push_part("Ctrl");
            }
            if m.alt {
                push_part("Alt");
            }
            if m.shift {
                push_part("Shift");
            }
            if m.cmd {
                push_part(if platform == Platform::Windows { "Win" } else { "Super" });
            }
            push_part(key);
            s
        }
    }
}

/// Builds the chips for a recording's key presses.
pub fn chips(keys: &[KeyPress], mode: KeystrokeMode, platform: Platform) -> Vec<Chip> {
    struct RawChip {
        start: f64,
        end: f64,
        text: String,
    }
    let mut out: Vec<RawChip> = Vec::new();
    // Typed text accumulates into one chip while presses keep coming within a second.
    let mut typing: Option<usize> = None;
    let mut repeat: Option<(usize, String, u32)> = None;
    for k in keys {
        if let Some(label) = press_label(k, mode, platform) {
            typing = None;
            if let Some((idx, base, n)) = &mut repeat
                && *base == label
                && k.t - out[*idx].end + CHIP_HOLD < 0.9
            {
                *n += 1;
                out[*idx].text = format!("{base} ×{n}");
                out[*idx].end = k.t + CHIP_HOLD;
                continue;
            }
            out.push(RawChip { start: k.t, end: k.t + CHIP_HOLD, text: label.clone() });
            repeat = Some((out.len() - 1, label, 1));
            continue;
        }
        repeat = None;
        if mode != KeystrokeMode::All {
            continue;
        }
        let Some(key) = k.key.as_deref() else { continue };
        let ch = match key {
            "Space" | " " => Some(' '),
            "Backspace" => None,
            k if k.chars().count() == 1 => k.chars().next(),
            _ => continue,
        };
        match typing {
            Some(idx) if k.t - (out[idx].end - CHIP_HOLD) < 1.0 => {
                let chip = &mut out[idx];
                match ch {
                    Some(c) => chip.text.push(c),
                    None => {
                        chip.text.pop();
                    }
                }
                chip.end = k.t + CHIP_HOLD;
            }
            _ => {
                let Some(c) = ch else { continue };
                out.push(RawChip { start: k.t, end: k.t + CHIP_HOLD, text: c.to_string() });
                typing = Some(out.len() - 1);
            }
        }
    }
    out.into_iter()
        .filter_map(|mut c| {
            if c.text.chars().count() > 28
                && let Some((byte_idx, _)) = c.text.char_indices().rev().nth(26)
            {
                let tail = &c.text[byte_idx..];
                let mut truncated = String::with_capacity('…'.len_utf8() + tail.len());
                truncated.push('…');
                truncated.push_str(tail);
                c.text = truncated;
            }
            if c.text.trim().is_empty() {
                None
            } else {
                Some(Chip { start: c.start, end: c.end, text: Arc::from(c.text) })
            }
        })
        .collect()
}

/// Chips visible at `t` with their opacity, newest last (at most [`MAX_CHIPS`]).
pub fn visible(chips: &[Chip], t: f64) -> Vec<(&Chip, f32)> {
    // Chips produced by `chips()` have monotonically non-decreasing `start` and `end`, so once
    // walking backward past `end_idx` reaches a chip whose fade-out ended at or before `t`, no
    // earlier chip can still be visible.
    let end_idx = chips.partition_point(|c| c.start <= t);
    let mut v = Vec::new();
    for c in chips[..end_idx].iter().rev() {
        if t < c.end + FADE_OUT {
            if v.is_empty() {
                v.reserve(MAX_CHIPS);
            }
            let a_in = ((t - c.start) / FADE_IN).clamp(0.0, 1.0);
            let a_out = 1.0 - ((t - c.end) / FADE_OUT).clamp(0.0, 1.0);
            v.push((c, (a_in * a_out) as f32));
            if v.len() == MAX_CHIPS {
                break;
            }
        } else {
            break;
        }
    }
    v.reverse();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(t: f64, key: &str, mods: Mods) -> KeyPress {
        KeyPress { t, key: Some(key.into()), mods }
    }
    const CMD: Mods = Mods { cmd: true, ctrl: false, alt: false, shift: false };
    const CTRL_SHIFT: Mods = Mods { cmd: false, ctrl: true, alt: false, shift: true };

    #[test]
    fn shortcuts_render_per_platform() {
        let k = press(1.0, "c", CMD);
        assert_eq!(press_label(&k, KeystrokeMode::Shortcuts, Platform::Mac).unwrap(), "⌘C");
        let k = press(1.0, "t", CTRL_SHIFT);
        assert_eq!(press_label(&k, KeystrokeMode::Shortcuts, Platform::Windows).unwrap(), "Ctrl+Shift+T");
        let k = press(1.0, "Enter", Mods::default());
        assert_eq!(press_label(&k, KeystrokeMode::Shortcuts, Platform::Mac).unwrap(), "↩");
        assert_eq!(press_label(&k, KeystrokeMode::Shortcuts, Platform::Linux).unwrap(), "Enter");
    }

    #[test]
    fn plain_typing_is_hidden_unless_all_mode() {
        let keys = vec![press(1.0, "h", Mods::default()), press(1.1, "i", Mods::default())];
        assert!(chips(&keys, KeystrokeMode::Shortcuts, Platform::Mac).is_empty());
        let c = chips(&keys, KeystrokeMode::All, Platform::Mac);
        assert_eq!(c.len(), 1);
        assert_eq!(&*c[0].text, "hi");
    }

    #[test]
    fn repeated_shortcuts_count_up() {
        let keys = vec![press(1.0, "z", CMD), press(1.3, "z", CMD), press(1.6, "z", CMD)];
        let c = chips(&keys, KeystrokeMode::Shortcuts, Platform::Mac);
        assert_eq!(c.len(), 1);
        assert_eq!(&*c[0].text, "⌘Z ×3");
    }

    #[test]
    fn typing_handles_backspace_and_long_text() {
        let mut keys: Vec<KeyPress> = "hello wurld".chars().enumerate().map(|(i, ch)| press(i as f64 * 0.1, &ch.to_string(), Mods::default())).collect();
        keys.push(press(1.2, "Backspace", Mods::default()));
        let c = chips(&keys, KeystrokeMode::All, Platform::Linux);
        assert_eq!(&*c[0].text, "hello wurl");
        let long: Vec<KeyPress> = (0..40).map(|i| press(i as f64 * 0.05, "a", Mods::default())).collect();
        let c = chips(&long, KeystrokeMode::All, Platform::Linux);
        assert!(c[0].text.starts_with('…') && c[0].text.chars().count() == 28);
    }

    #[test]
    fn visibility_fades_and_caps() {
        let keys: Vec<KeyPress> = (0..5).map(|i| press(i as f64 * 0.2, &format!("F{}", i + 1), Mods::default())).collect();
        let c = chips(&keys, KeystrokeMode::Shortcuts, Platform::Mac);
        assert_eq!(c.len(), 5);
        let v = visible(&c, 0.9);
        assert_eq!(v.len(), MAX_CHIPS);
        assert_eq!(&*v.last().unwrap().0.text, "F5");
        assert!(visible(&c, 0.0)[0].1 < 0.01, "fading in");
        assert!(visible(&c, 10.0).is_empty());
    }
}
