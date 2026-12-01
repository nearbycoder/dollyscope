//! Dollyscope's look: a dark "stage" theme with tungsten-amber accents (and a "daylight studio"
//! light theme), built on rune-kit's semantic tokens, plus the app's own icons.

use rune::{Color, Icon};
use rune_kit::{Kit, PaletteSeed};

/// `#rrggbb(aa)` (sRGB) to Rune's linear colour, or None if malformed.
pub fn hex(s: &str) -> Option<Color> {
    model::Rgba::parse(s).map(|_| c(s))
}

/// `#rrggbb(aa)` (sRGB) to Rune's linear colour.
pub fn c(hex: &str) -> Color {
    let rgba = model::Rgba::parse(hex).unwrap_or(model::Rgba::rgb(0, 0, 0)).0;
    let dec = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    Color { r: dec(rgba[0]), g: dec(rgba[1]), b: dec(rgba[2]), a: rgba[3] }
}

/// Brand colours that aren't part of rune-kit's palette.
#[derive(Debug, Clone, Copy)]
pub struct Brand {
    pub stage: Color,
    pub panel: Color,
    pub raised: Color,
    pub line: Color,
    pub ink: Color,
    pub muted: Color,
    pub faint: Color,
    pub amber: Color,
    pub amber_ink: Color,
    pub tally: Color,
    pub zoom: Color,
    pub cut: Color,
    pub speed: Color,
    pub good: Color,
}

pub fn brand(dark: bool) -> Brand {
    if dark {
        Brand {
            stage: c("#09090b"),
            panel: c("#121216"),
            raised: c("#1b1b21"),
            line: Color::WHITE.alpha(0.08),
            ink: c("#f4f1ea"),
            muted: c("#a8a39a"),
            faint: c("#6e6a64"),
            amber: c("#ffb13b"),
            amber_ink: c("#1a1206"),
            tally: c("#ff453a"),
            zoom: c("#ffb13b"),
            cut: c("#ff5d55"),
            speed: c("#6aa8ff"),
            good: c("#4fd18b"),
        }
    } else {
        Brand {
            stage: c("#f3f1ec"),
            panel: c("#ffffff"),
            raised: c("#f7f5f0"),
            line: Color::BLACK.alpha(0.09),
            ink: c("#17161a"),
            muted: c("#5f5b55"),
            faint: c("#8f8a83"),
            amber: c("#c97a06"),
            amber_ink: c("#ffffff"),
            tally: c("#e0362b"),
            zoom: c("#c97a06"),
            cut: c("#d93a32"),
            speed: c("#2f6fd6"),
            good: c("#1d9a5a"),
        }
    }
}

/// The rune-kit theme derived from the brand palette.
pub fn kit(dark: bool) -> Kit {
    let b = brand(dark);
    let mut k = Kit::from_palette(PaletteSeed { bg: b.panel, fg: b.ink, accent: b.amber });
    k.c.page = b.stage;
    k.c.text_accent = b.amber;
    k.c.icon_accent = b.amber;
    k.c.border_focus = b.amber;
    k.radius.md = 8.0;
    k.radius.lg = 12.0;
    k
}

pub mod size {
    pub const TITLE: f32 = 26.0;
    pub const HEADING: f32 = 15.0;
    pub const BODY: f32 = 13.0;
    pub const SMALL: f32 = 12.0;
    pub const TINY: f32 = 11.0;
}

macro_rules! icon {
    ($name:ident, $id:literal, $body:literal) => {
        pub static $name: Icon = Icon { name: $id, view: 20.0, body: $body };
    };
}

pub mod icons {
    use super::Icon;
    icon!(RECORD, "ds-record", r#"<circle cx="10" cy="10" r="6" fill="currentColor"/>"#);
    icon!(STOP, "ds-stop", r#"<rect x="5" y="5" width="10" height="10" rx="2" fill="currentColor"/>"#);
    icon!(PAUSE, "ds-pause", r#"<rect x="5" y="4" width="3.5" height="12" rx="1" fill="currentColor"/><rect x="11.5" y="4" width="3.5" height="12" rx="1" fill="currentColor"/>"#);
    icon!(PLAY, "ds-play", r#"<path d="M6 4.2v11.6a.8.8 0 0 0 1.2.7l9.4-5.8a.8.8 0 0 0 0-1.4L7.2 3.5A.8.8 0 0 0 6 4.2Z" fill="currentColor"/>"#);
    icon!(BACK, "ds-back", r#"<path d="M12 4 6 10l6 6" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(GEAR, "ds-gear", r#"<circle cx="10" cy="10" r="2.6" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M10 2.5v2M10 15.5v2M17.5 10h-2M4.5 10h-2M15.3 4.7l-1.4 1.4M6.1 13.9l-1.4 1.4M15.3 15.3l-1.4-1.4M6.1 6.1 4.7 4.7" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#);
    icon!(DISPLAY, "ds-display", r#"<rect x="2.5" y="3.5" width="15" height="10" rx="1.5" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M7 16.5h6M10 13.5v3" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#);
    icon!(WINDOW, "ds-window", r#"<rect x="3" y="4" width="14" height="12" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M3 7.5h14" stroke="currentColor" stroke-width="1.4"/><circle cx="5.5" cy="5.8" r=".7" fill="currentColor"/><circle cx="7.6" cy="5.8" r=".7" fill="currentColor"/>"#);
    icon!(AREA, "ds-area", r#"<path d="M3 7V4a1 1 0 0 1 1-1h3M13 3h3a1 1 0 0 1 1 1v3M17 13v3a1 1 0 0 1-1 1h-3M7 17H4a1 1 0 0 1-1-1v-3" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round"/>"#);
    icon!(MIC, "ds-mic", r#"<rect x="7.5" y="2.5" width="5" height="9" rx="2.5" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M4.5 9.5a5.5 5.5 0 0 0 11 0M10 15v2.5" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round"/>"#);
    icon!(SPEAKER, "ds-speaker", r#"<path d="M3.5 7.5h3l4-3.5v12l-4-3.5h-3z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/><path d="M13.5 7a4 4 0 0 1 0 6M15.6 5a7 7 0 0 1 0 10" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round"/>"#);
    icon!(CAMERA, "ds-camera", r#"<rect x="2.5" y="5.5" width="11" height="9" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="m13.5 9 4-2.5v7l-4-2.5" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/>"#);
    icon!(KEYBOARD, "ds-keyboard", r#"<rect x="2.5" y="5" width="15" height="10" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M5.5 8h1M9.5 8h1M13.5 8h1M5.5 11h1M13.5 11h1M8 12h4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#);
    icon!(CURSOR, "ds-cursor", r#"<path d="M5 3v13l3.6-3.4 2.3 5 2.2-1-2.3-4.9H16z" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linejoin="round"/>"#);
    icon!(ZOOM, "ds-zoom", r#"<circle cx="8.5" cy="8.5" r="5" stroke="currentColor" stroke-width="1.5" fill="none"/><path d="m12.3 12.3 4.2 4.2M6.3 8.5h4.4M8.5 6.3v4.4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#);
    icon!(SCISSORS, "ds-scissors", r#"<circle cx="5.5" cy="5.5" r="2.5" stroke="currentColor" stroke-width="1.4" fill="none"/><circle cx="5.5" cy="14.5" r="2.5" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M7.5 7 17 15M7.5 13 17 5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#);
    icon!(SPEED, "ds-speed", r#"<path d="M3 5.5v9l6-4.5zM10 5.5v9l6-4.5z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/>"#);
    icon!(TRASH, "ds-trash", r#"<path d="M4 6h12M8 6V4h4v2M5.5 6l.8 10.2a1 1 0 0 0 1 .8h5.4a1 1 0 0 0 1-.8L14.5 6" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(EXPORT, "ds-export", r#"<path d="M10 12.5V3M6.5 6.5 10 3l3.5 3.5M4 10.5V16h12v-5.5" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(UNDO, "ds-undo", r#"<path d="M7.5 5 4 8.5 7.5 12M4.5 8.5h7a4.5 4.5 0 0 1 0 9H9" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(REDO, "ds-redo", r#"<path d="M12.5 5 16 8.5 12.5 12M15.5 8.5h-7a4.5 4.5 0 0 0 0 9H11" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(PLUS, "ds-plus", r#"<path d="M10 4v12M4 10h12" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#);
    icon!(FOLDER, "ds-folder", r#"<path d="M2.5 6V15a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1V7.5a1 1 0 0 0-1-1H10L8.3 4.5H3.5a1 1 0 0 0-1 1z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/>"#);
    icon!(CAPTIONS, "ds-captions", r#"<rect x="2.5" y="4.5" width="15" height="11" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M8.5 8.4a2 2 0 1 0 0 3.2M14 8.4a2 2 0 1 0 0 3.2" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round"/>"#);
    icon!(LAYOUT, "ds-layout", r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><rect x="5.5" y="6.5" width="9" height="7" rx="1" stroke="currentColor" stroke-width="1.3" fill="none"/>"#);
    icon!(BACKDROP, "ds-backdrop", r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="m3 14 4.5-4.5 3 3 2-2 4.5 4.5" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linejoin="round"/><circle cx="13" cy="7.5" r="1.3" fill="currentColor"/>"#);
    icon!(LOCK, "ds-lock", r#"<rect x="4.5" y="8.5" width="11" height="8" rx="1.5" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M7 8.5V6.5a3 3 0 0 1 6 0v2" stroke="currentColor" stroke-width="1.4" fill="none"/>"#);
    icon!(SHIELD, "ds-shield", r#"<path d="M10 2.5 4 4.8v4.4c0 3.8 2.6 6.8 6 8.3 3.4-1.5 6-4.5 6-8.3V4.8z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/><path d="m7.5 10 1.8 1.8L12.8 8" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(SPARKLE, "ds-sparkle", r#"<path d="M10 2.5c.5 3.6 1.9 5 5.5 5.5-3.6.5-5 1.9-5.5 5.5-.5-3.6-1.9-5-5.5-5.5 3.6-.5 5-1.9 5.5-5.5ZM15.5 13c.2 1.4.8 2 2.2 2.2-1.4.2-2 .8-2.2 2.2-.2-1.4-.8-2-2.2-2.2 1.4-.2 2-.8 2.2-2.2Z" fill="currentColor"/>"#);
    icon!(CHECK, "ds-check", r#"<path d="m4.5 10.5 3.5 3.5 7.5-8" stroke="currentColor" stroke-width="1.7" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(KEY, "ds-key", r#"<circle cx="6.5" cy="13.5" r="3.5" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="m9 11 7.5-7.5M14 6l2 2M12 8l1.5 1.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#);
    icon!(CLOSE, "ds-close", r#"<path d="m5 5 10 10M15 5 5 15" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#);
    icon!(RESTART, "ds-restart", r#"<path d="M4.5 10a5.5 5.5 0 1 0 1.6-3.9M4.5 3.5v3h3" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(MARK, "ds-mark", r#"<rect x="2" y="3" width="16" height="14" rx="4" stroke="currentColor" stroke-width="1.5" fill="none"/><circle cx="10" cy="10" r="3.6" fill="currentColor"/><circle cx="14.6" cy="6.2" r="1.1" fill="currentColor"/>"#);
}
