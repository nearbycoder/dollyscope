//! The built-in backdrops. Each preset is a base colour with a few soft "light pools" blended in
//! OKLab, generated on the GPU at any resolution (crisp at 4K and when the camera zooms), plus a
//! touch of grain so 8-bit video doesn't band.

use std::sync::OnceLock;

use model::Rgba;

#[derive(Debug, Clone, Copy)]
pub struct Blob {
    /// Centre in canvas-normalized coordinates (0–1 across and down).
    pub x: f32,
    pub y: f32,
    /// Radius as a fraction of the canvas height.
    pub r: f32,
    pub strength: f32,
    pub color: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub base: &'static str,
    pub blobs: &'static [Blob],
    /// Swatch colours for the picker (two stops).
    pub swatch: (&'static str, &'static str),
}

const fn b(x: f32, y: f32, r: f32, strength: f32, color: &'static str) -> Blob {
    Blob { x, y, r, strength, color }
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "nightfall",
        name: "Nightfall",
        base: "#0b0d1a",
        swatch: ("#2b2f6e", "#0b0d1a"),
        blobs: &[b(0.15, 0.1, 0.75, 0.85, "#2d2a6e"), b(0.85, 0.85, 0.8, 0.8, "#4b1f5c"), b(0.6, 0.35, 0.45, 0.45, "#1e4a7a")],
    },
    Preset {
        id: "tungsten",
        name: "Tungsten",
        base: "#140c06",
        swatch: ("#ffb13b", "#2a1406"),
        blobs: &[b(0.2, 0.85, 0.8, 0.9, "#a5470f"), b(0.85, 0.15, 0.6, 0.75, "#ffb13b"), b(0.5, 0.5, 0.45, 0.35, "#5e2a0c")],
    },
    Preset {
        id: "aurora",
        name: "Aurora",
        base: "#061214",
        swatch: ("#22c39a", "#122a5a"),
        blobs: &[b(0.1, 0.2, 0.7, 0.8, "#0f7a6a"), b(0.75, 0.1, 0.55, 0.7, "#22c39a"), b(0.9, 0.9, 0.8, 0.8, "#1d2f7a")],
    },
    Preset {
        id: "dawn",
        name: "Dawn",
        base: "#ffd9c4",
        swatch: ("#ff9a8a", "#ffe8b0"),
        blobs: &[b(0.0, 0.0, 0.9, 0.8, "#ff9a8a"), b(1.0, 1.0, 0.9, 0.8, "#ffe8b0"), b(0.7, 0.2, 0.5, 0.5, "#f7b7d2")],
    },
    Preset {
        id: "lagoon",
        name: "Lagoon",
        base: "#0a2a3f",
        swatch: ("#3ec7e0", "#0a2a3f"),
        blobs: &[b(0.2, 0.9, 0.75, 0.85, "#0f6b8a"), b(0.85, 0.2, 0.7, 0.8, "#3ec7e0"), b(0.5, 0.5, 0.4, 0.3, "#155a7a")],
    },
    Preset {
        id: "orchid",
        name: "Orchid",
        base: "#1a0820",
        swatch: ("#d26bff", "#3a0f4a"),
        blobs: &[b(0.15, 0.25, 0.7, 0.85, "#7a2c9e"), b(0.9, 0.75, 0.75, 0.8, "#d26bff"), b(0.55, 0.95, 0.5, 0.5, "#ff6ba8")],
    },
    Preset {
        id: "studio",
        name: "Studio Grey",
        base: "#1c1d21",
        swatch: ("#4a4d55", "#1c1d21"),
        blobs: &[b(0.5, 0.0, 0.9, 0.7, "#4a4d55"), b(0.5, 1.1, 0.7, 0.4, "#0f1013")],
    },
    Preset {
        id: "daylight",
        name: "Daylight",
        base: "#eef1f6",
        swatch: ("#ffffff", "#c9d6ea"),
        blobs: &[b(0.2, 0.0, 0.8, 0.9, "#ffffff"), b(0.9, 1.0, 0.8, 0.7, "#c9d6ea"), b(0.1, 0.9, 0.5, 0.4, "#e6dcf5")],
    },
    Preset {
        id: "ember",
        name: "Ember",
        base: "#1a0504",
        swatch: ("#ff453a", "#3a0806"),
        blobs: &[b(0.8, 0.85, 0.85, 0.9, "#c2261c"), b(0.1, 0.1, 0.6, 0.7, "#ff7a3a"), b(0.5, 0.5, 0.5, 0.35, "#4a0c08")],
    },
    Preset {
        id: "meadow",
        name: "Meadow",
        base: "#0d1a0c",
        swatch: ("#9ad16b", "#1f3a14"),
        blobs: &[b(0.2, 0.8, 0.8, 0.85, "#3f7a2a"), b(0.85, 0.15, 0.6, 0.7, "#9ad16b"), b(0.6, 0.6, 0.4, 0.3, "#2a5a1d")],
    },
    Preset {
        id: "cobalt",
        name: "Cobalt",
        base: "#080f24",
        swatch: ("#4f8cff", "#0b1942"),
        blobs: &[b(0.18, 0.2, 0.75, 0.85, "#2352c9"), b(0.82, 0.8, 0.75, 0.8, "#4f8cff"), b(0.55, 0.45, 0.45, 0.35, "#172d6e")],
    },
    Preset {
        id: "noir",
        name: "Noir",
        base: "#08080a",
        swatch: ("#343640", "#08080a"),
        blobs: &[b(0.5, 0.05, 0.85, 0.55, "#2f313b"), b(0.85, 0.9, 0.65, 0.35, "#3a2b1c")],
    },
];

pub fn preset(id: &str) -> &'static Preset {
    PRESETS.iter().find(|p| p.id == id).unwrap_or(&PRESETS[0])
}

/// Precomputed GPU uniform payload for a backdrop preset so per-frame rendering avoids hex
/// parsing and OKLab `powf`/`cbrt` conversions.
#[derive(Debug, Clone, Copy)]
pub struct PresetOklab {
    pub base: [f32; 4],
    pub count: u32,
    pub stops: [[f32; 4]; 8],
    pub blobs: [[f32; 4]; 8],
}

pub fn preset_oklab(id: &str) -> &'static PresetOklab {
    static CACHE: OnceLock<Vec<(&'static str, PresetOklab)>> = OnceLock::new();
    let table = CACHE.get_or_init(|| {
        PRESETS
            .iter()
            .map(|p| {
                let b = to_oklab(hex(p.base));
                let mut stops = [[0.0; 4]; 8];
                let mut blobs = [[0.0; 4]; 8];
                for (i, blob) in p.blobs.iter().take(8).enumerate() {
                    stops[i] = [blob.x, blob.y, -1.0 / (blob.r * blob.r).max(1e-4), blob.strength];
                    let lab = to_oklab(hex(blob.color));
                    blobs[i] = [lab[0], lab[1], lab[2], 1.0];
                }
                (p.id, PresetOklab { base: [b[0], b[1], b[2], 1.0], count: p.blobs.len().min(8) as u32, stops, blobs })
            })
            .collect()
    });
    table.iter().find(|(k, _)| *k == id).map(|(_, v)| v).unwrap_or(&table[0].1)
}

/// Gradient presets offered next to the backdrops (stored in the project as plain gradients).
pub const GRADIENTS: &[(&str, f32, &[(f32, &str)])] = &[
    ("Sunset", 135.0, &[(0.0, "#ff7a59"), (0.5, "#ff3d77"), (1.0, "#6a2cff")]),
    ("Ocean", 160.0, &[(0.0, "#22d3ee"), (1.0, "#1e3a8a")]),
    ("Mono", 180.0, &[(0.0, "#2a2a2e"), (1.0, "#0c0c0e")]),
    ("Citrus", 120.0, &[(0.0, "#fde047"), (1.0, "#f97316")]),
    ("Glacier", 200.0, &[(0.0, "#e0f2fe"), (1.0, "#a5b4fc")]),
    ("Forest", 150.0, &[(0.0, "#064e3b"), (1.0, "#10b981")]),
];

pub fn hex(s: &str) -> [f32; 3] {
    let c = Rgba::parse(s).unwrap_or(Rgba::rgb(0, 0, 0));
    [c.0[0], c.0[1], c.0[2]]
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// sRGB-encoded colour to OKLab.
pub fn to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(srgb_to_linear);
    let l = 0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_of_white_and_black() {
        let w = to_oklab([1.0, 1.0, 1.0]);
        assert!((w[0] - 1.0).abs() < 1e-3 && w[1].abs() < 1e-3 && w[2].abs() < 1e-3);
        let k = to_oklab([0.0, 0.0, 0.0]);
        assert!(k[0].abs() < 1e-6);
    }

    #[test]
    fn every_preset_parses_and_fits_the_uniforms() {
        for p in PRESETS {
            assert!(p.blobs.len() <= 8, "{}", p.id);
            assert!(model::Rgba::parse(p.base).is_some());
            for b in p.blobs {
                assert!(model::Rgba::parse(b.color).is_some(), "{} {}", p.id, b.color);
            }
        }
        assert_eq!(preset("missing").id, "nightfall");
    }
}
