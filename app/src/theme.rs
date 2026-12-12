//! Dollyscope's look: a dark "stage" theme with tungsten-amber accents (and a "daylight studio"
//! light theme), built on rune-kit's semantic tokens, plus the app's own icons.

use std::sync::OnceLock;

use rune::{Color, Icon};
use rune_kit::{Kit, PaletteFocus, PaletteSeed, SegmentedMetrics, StandardSwitchMetrics, SwitchLook};

fn rgba_to_linear(rgba: model::Rgba) -> Color {
    let [r, g, b, a] = rgba.0;
    let dec = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    Color { r: dec(r), g: dec(g), b: dec(b), a }
}

/// `#rrggbb(aa)` (sRGB) to Rune's linear colour, or None if malformed.
pub fn hex(s: &str) -> Option<Color> {
    model::Rgba::parse(s).map(rgba_to_linear)
}

/// `#rrggbb(aa)` (sRGB) to Rune's linear colour.
pub fn c(hex: &str) -> Color {
    rgba_to_linear(model::Rgba::parse(hex).unwrap_or(model::Rgba::rgb(0, 0, 0)))
}

/// Brand colours that aren't part of rune-kit's palette.
#[derive(Debug, Clone, Copy)]
pub struct Brand {
    pub dark: bool,
    pub stage: Color,
    pub panel: Color,
    pub raised: Color,
    pub line: Color,
    pub line_strong: Color,
    pub ink: Color,
    pub muted: Color,
    pub faint: Color,
    pub amber: Color,
    pub amber_text: Color,
    pub amber_ink: Color,
    pub tally: Color,
    pub zoom: Color,
    pub cut: Color,
    pub speed: Color,
    pub good: Color,
}

pub fn brand(dark: bool) -> Brand {
    static BRANDS: OnceLock<[Brand; 2]> = OnceLock::new();
    let pair = BRANDS.get_or_init(|| [build_brand(false), build_brand(true)]);
    pair[usize::from(dark)]
}

fn build_brand(dark: bool) -> Brand {
    if dark {
        Brand {
            dark: true,
            stage: c("#09090c"),
            panel: c("#111116"),
            raised: c("#191920"),
            line: Color::WHITE.alpha(0.085),
            line_strong: Color::WHITE.alpha(0.15),
            ink: c("#f5f3ee"),
            muted: c("#aba7a0"),
            faint: c("#7e7a74"),
            amber: c("#ffb13b"),
            amber_text: c("#ffb84d"),
            amber_ink: c("#161004"),
            tally: c("#ff453a"),
            zoom: c("#ffb13b"),
            cut: c("#ff5d55"),
            speed: c("#6aa8ff"),
            good: c("#4fd18b"),
        }
    } else {
        Brand {
            dark: false,
            stage: c("#f2f0eb"),
            panel: c("#ffffff"),
            raised: c("#f6f4ef"),
            line: Color::BLACK.alpha(0.095),
            line_strong: Color::BLACK.alpha(0.16),
            ink: c("#161519"),
            muted: c("#55514b"),
            faint: c("#6f6a62"),
            amber: c("#c47400"),
            amber_text: c("#935200"),
            amber_ink: c("#ffffff"),
            tally: c("#d92d20"),
            zoom: c("#b86b00"),
            cut: c("#cf322a"),
            speed: c("#2563c7"),
            good: c("#137a45"),
        }
    }
}

/// The rune-kit theme derived from the brand palette (cached for dark and light modes).
///
/// Seeds `PaletteSeed` with achromatic foreground ink so dark/light control tracks stay pure
/// obsidian or studio stone instead of inheriting warm ivory chroma.
pub fn kit(dark: bool) -> &'static Kit {
    static KITS: OnceLock<[Kit; 2]> = OnceLock::new();
    let pair = KITS.get_or_init(|| [build_kit(false), build_kit(true)]);
    &pair[usize::from(dark)]
}

fn build_kit(dark: bool) -> Kit {
    let b = brand(dark);
    let neutral_fg = if dark { c("#ededf0") } else { c("#17171a") };
    let mut k = Kit::from_palette_focus(PaletteSeed { bg: b.panel, fg: neutral_fg, accent: b.amber }, PaletteFocus::Accent);
    k.c.page = b.stage;
    k.c.text_accent = b.amber_text;
    k.c.icon_accent = b.amber;
    k.c.border_focus = b.amber;
    k.c.knob = Color::WHITE;
    k.c.knob_on = Color::WHITE;
    if !dark {
        k.c.layer_04 = c("#b5b1a8");
    }
    k.radius.sm = 6.0;
    k.radius.md = 8.0;
    k.radius.lg = 12.0;
    k.metrics.segmented = Some(SegmentedMetrics { height: 30.0, padding_x: 10.0, ..SegmentedMetrics::kit(&k) });
    k.metrics.standard_switch = Some(StandardSwitchMetrics { track_width: 36.0, track_height: 20.0, ..StandardSwitchMetrics::kit(&k) });
    k.metrics.switch_look = Some(SwitchLook { track_border: 1.0, ..SwitchLook::flat(&k) });
    k
}

macro_rules! icon {
    ($name:ident, $id:literal, $body:literal) => {
        pub static $name: Icon = Icon { name: $id, view: 20.0, body: $body };
    };
}

pub mod icons {
    use super::Icon;
    icon!(STOP, "ds-stop", r#"<rect x="5" y="5" width="10" height="10" rx="2" fill="currentColor"/>"#);
    icon!(
        PAUSE,
        "ds-pause",
        r#"<rect x="5" y="4" width="3.5" height="12" rx="1" fill="currentColor"/><rect x="11.5" y="4" width="3.5" height="12" rx="1" fill="currentColor"/>"#
    );
    icon!(PLAY, "ds-play", r#"<path d="M6 4.2v11.6a.8.8 0 0 0 1.2.7l9.4-5.8a.8.8 0 0 0 0-1.4L7.2 3.5A.8.8 0 0 0 6 4.2Z" fill="currentColor"/>"#);
    icon!(BACK, "ds-back", r#"<path d="M12 4 6 10l6 6" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#);
    icon!(
        SKIP_START,
        "ds-skip-start",
        r#"<path d="M5 4.5v11" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/><path d="M15 4.8v10.4a.6.6 0 0 1-.9.5L6.8 10.5a.6.6 0 0 1 0-1l7.3-5.2a.6.6 0 0 1 .9.5Z" fill="currentColor"/>"#
    );
    icon!(
        GEAR,
        "ds-gear",
        r#"<circle cx="10" cy="10" r="2.7" stroke="currentColor" stroke-width="1.5" fill="none"/><path d="M8.7 2.5h2.6l.4 2.1a5.8 5.8 0 0 1 1.5.8l2-.8 1.3 2.3-1.6 1.4a5.8 5.8 0 0 1 0 1.6l1.6 1.4-1.3 2.3-2-.8a5.8 5.8 0 0 1-1.5.8l-.4 2.1H8.7l-.4-2.1a5.8 5.8 0 0 1-1.5-.8l-2 .8-1.3-2.3 1.6-1.4a5.8 5.8 0 0 1 0-1.6L3.5 6.9l1.3-2.3 2 .8a5.8 5.8 0 0 1 1.5-.8Z" stroke="currentColor" stroke-width="1.35" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        DISPLAY,
        "ds-display",
        r#"<rect x="2.5" y="3.5" width="15" height="10" rx="1.5" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M7 16.5h6M10 13.5v3" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#
    );
    icon!(
        AREA,
        "ds-area",
        r#"<path d="M3 7V4a1 1 0 0 1 1-1h3M13 3h3a1 1 0 0 1 1 1v3M17 13v3a1 1 0 0 1-1 1h-3M7 17H4a1 1 0 0 1-1-1v-3" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round"/>"#
    );
    icon!(
        SPEAKER,
        "ds-speaker",
        r#"<path d="M3.5 7.5h3l4-3.5v12l-4-3.5h-3z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/><path d="M13.5 7a4 4 0 0 1 0 6M15.6 5a7 7 0 0 1 0 10" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round"/>"#
    );
    icon!(
        CAMERA,
        "ds-camera",
        r#"<rect x="2.5" y="5.5" width="11" height="9" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="m13.5 9 4-2.5v7l-4-2.5" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        CURSOR,
        "ds-cursor",
        r#"<path d="M5 3v13l3.6-3.4 2.3 5 2.2-1-2.3-4.9H16z" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        ZOOM,
        "ds-zoom",
        r#"<circle cx="8.5" cy="8.5" r="5" stroke="currentColor" stroke-width="1.5" fill="none"/><path d="m12.3 12.3 4.2 4.2M6.3 8.5h4.4M8.5 6.3v4.4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#
    );
    icon!(
        SCISSORS,
        "ds-scissors",
        r#"<circle cx="5.5" cy="5.5" r="2.5" stroke="currentColor" stroke-width="1.4" fill="none"/><circle cx="5.5" cy="14.5" r="2.5" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M7.5 7 17 15M7.5 13 17 5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#
    );
    icon!(SPEED, "ds-speed", r#"<path d="M3 5.5v9l6-4.5zM10 5.5v9l6-4.5z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/>"#);
    icon!(
        TRASH,
        "ds-trash",
        r#"<path d="M4 6h12M8 6V4h4v2M5.5 6l.8 10.2a1 1 0 0 0 1 .8h5.4a1 1 0 0 0 1-.8L14.5 6" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        DOWNLOAD,
        "ds-download",
        r#"<path d="M10 3v9.5M6.5 9 10 12.5 13.5 9M4 13.5V16h12v-2.5" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        EXPORT,
        "ds-export",
        r#"<path d="M10 12.5V3M6.5 6.5 10 3l3.5 3.5M4 10.5V16h12v-5.5" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        UNDO,
        "ds-undo",
        r#"<path d="M7.5 5 4 8.5 7.5 12M4.5 8.5h7a4.5 4.5 0 0 1 0 9H9" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        REDO,
        "ds-redo",
        r#"<path d="M12.5 5 16 8.5 12.5 12M15.5 8.5h-7a4.5 4.5 0 0 0 0 9H11" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(PLUS, "ds-plus", r#"<path d="M10 4v12M4 10h12" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#);
    icon!(
        FOLDER,
        "ds-folder",
        r#"<path d="M2.5 6V15a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1V7.5a1 1 0 0 0-1-1H10L8.3 4.5H3.5a1 1 0 0 0-1 1z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        CAPTIONS,
        "ds-captions",
        r#"<rect x="2.5" y="4.5" width="15" height="11" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M8.5 8.4a2 2 0 1 0 0 3.2M14 8.4a2 2 0 1 0 0 3.2" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round"/>"#
    );
    icon!(
        LAYOUT,
        "ds-layout",
        r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><rect x="5.5" y="6.5" width="9" height="7" rx="1" stroke="currentColor" stroke-width="1.3" fill="none"/>"#
    );
    icon!(
        BACKDROP,
        "ds-backdrop",
        r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="m3 14 4.5-4.5 3 3 2-2 4.5 4.5" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linejoin="round"/><circle cx="13" cy="7.5" r="1.3" fill="currentColor"/>"#
    );
    icon!(
        SHIELD,
        "ds-shield",
        r#"<path d="M10 2.5 4 4.8v4.4c0 3.8 2.6 6.8 6 8.3 3.4-1.5 6-4.5 6-8.3V4.8z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/><path d="m7.5 10 1.8 1.8L12.8 8" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        SPARKLE,
        "ds-sparkle",
        r#"<path d="M10 2.5c.5 3.6 1.9 5 5.5 5.5-3.6.5-5 1.9-5.5 5.5-.5-3.6-1.9-5-5.5-5.5 3.6-.5 5-1.9 5.5-5.5ZM15.5 13c.2 1.4.8 2 2.2 2.2-1.4.2-2 .8-2.2 2.2-.2-1.4-.8-2-2.2-2.2 1.4-.2 2-.8 2.2-2.2Z" fill="currentColor"/>"#
    );
    icon!(
        CHECK,
        "ds-check",
        r#"<path d="m4.5 10.5 3.5 3.5 7.5-8" stroke="currentColor" stroke-width="1.7" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(CLOSE, "ds-close", r#"<path d="m5 5 10 10M15 5 5 15" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#);
    icon!(
        RESTART,
        "ds-restart",
        r#"<path d="M4.5 10a5.5 5.5 0 1 0 1.6-3.9M4.5 3.5v3h3" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        EXTERNAL,
        "ds-external",
        r#"<path d="M11 4h5v5M16 4l-6.5 6.5M14 11.5V15a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h3.5" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        MARK,
        "ds-mark",
        r#"<rect x="2" y="3" width="16" height="14" rx="4" stroke="currentColor" stroke-width="1.5" fill="none"/><circle cx="10" cy="10" r="3.6" fill="currentColor"/><circle cx="14.6" cy="6.2" r="1.1" fill="currentColor"/>"#
    );
}
