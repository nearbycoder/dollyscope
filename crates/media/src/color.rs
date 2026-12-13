//! 4:2:0 YCbCr conversions between colour spaces, on the CPU.
//!
//! Everything the compositor samples is NV12 in BT.709 limited range ([`YuvSpace::VIDEO`]), which
//! is what the OS/GPU H.264 encoders get and give back. Motion JPEG is the exception: JPEG
//! (JFIF) pictures are full-range BT.601 ([`YuvSpace::JPEG`]). These routines map one space onto
//! the other exactly (one affine transform in 16.16 fixed point, no trip through 8-bit RGB), so a
//! Motion JPEG recording decodes to the same NV12 a VideoToolbox recording of the same screen
//! would. Chroma never depends on luma (grey stays grey in every space), so chroma converts at
//! chroma resolution; luma takes a small correction from its 2×2 block's chroma.

use std::sync::OnceLock;

/// The YCbCr matrix (luma weights) of a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    /// ITU-R BT.601 (JPEG/JFIF, SD video).
    Bt601,
    /// ITU-R BT.709 (HD video, our recordings and exports).
    Bt709,
}

impl Matrix {
    /// (Kr, Kb) luma weights.
    fn kr_kb(self) -> (f64, f64) {
        match self {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
        }
    }
}

/// A YCbCr colour space: matrix plus range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YuvSpace {
    pub matrix: Matrix,
    /// Full range (0–255) rather than limited ("video") range (16–235 luma, 16–240 chroma).
    pub full_range: bool,
}

impl YuvSpace {
    /// What the compositor samples and the hardware encoders take: BT.709, limited range.
    pub const VIDEO: YuvSpace = YuvSpace { matrix: Matrix::Bt709, full_range: false };
    /// Baseline JPEG (JFIF): BT.601, full range.
    pub const JPEG: YuvSpace = YuvSpace { matrix: Matrix::Bt601, full_range: true };

    const ALL: [YuvSpace; 4] = [
        YuvSpace { matrix: Matrix::Bt601, full_range: false },
        YuvSpace { matrix: Matrix::Bt601, full_range: true },
        YuvSpace { matrix: Matrix::Bt709, full_range: false },
        YuvSpace { matrix: Matrix::Bt709, full_range: true },
    ];

    #[inline(always)]
    fn index(self) -> usize {
        (usize::from(self.matrix == Matrix::Bt709) << 1) | usize::from(self.full_range)
    }

    /// (offset, scale) of luma code values.
    fn luma(self) -> (f64, f64) {
        if self.full_range { (0.0, 255.0) } else { (16.0, 219.0) }
    }

    /// Scale of chroma code values around 128.
    fn chroma(self) -> f64 {
        if self.full_range { 255.0 } else { 224.0 }
    }

    /// Normalized R'G'B' → (Y, Cb, Cr) matrix for this space's luma weights.
    fn rgb_to_ycc(self) -> [[f64; 3]; 3] {
        let (kr, kb) = self.matrix.kr_kb();
        let kg = 1.0 - kr - kb;
        [[kr, kg, kb], [-kr / (2.0 * (1.0 - kb)), -kg / (2.0 * (1.0 - kb)), 0.5], [0.5, -kg / (2.0 * (1.0 - kr)), -kb / (2.0 * (1.0 - kr))]]
    }
}

const SHIFT: u32 = 16;
const ONE: f64 = (1u32 << SHIFT) as f64;
const HALF: i32 = 1 << (SHIFT - 1);

/// The affine map from one [`YuvSpace`]'s code values to another's, in fixed point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YuvMap {
    /// Output luma from (Y, Cb − 128, Cr − 128); `y_bias` folds `(y_out << SHIFT) + HALF - y[0]*y_in`.
    y: [i32; 3],
    y_bias: i32,
    /// Output Cb − 128 and Cr − 128 from (Cb − 128, Cr − 128).
    cb: [i32; 2],
    cr: [i32; 2],
    identity: bool,
}

impl YuvMap {
    pub fn new(from: YuvSpace, to: YuvSpace) -> Self {
        static TABLE: OnceLock<[[YuvMap; 4]; 4]> = OnceLock::new();
        let table = TABLE.get_or_init(|| YuvSpace::ALL.map(|f| YuvSpace::ALL.map(|t| Self::compute(f, t))));
        table[from.index()][to.index()]
    }

    fn compute(from: YuvSpace, to: YuvSpace) -> Self {
        let (y_in, ys_in) = from.luma();
        let (y_out, ys_out) = to.luma();
        let (cs_in, cs_out) = (from.chroma(), to.chroma());
        // code (relative) = S · M · rgb, so out = S_to · M_to · M_from⁻¹ · S_from⁻¹ · in.
        let m_from = from.rgb_to_ycc();
        let m_to = to.rgb_to_ycc();
        let inv = invert3(m_from);
        let mut a = [[0.0f64; 3]; 3];
        let s_in = [ys_in, cs_in, cs_in];
        let s_out = [ys_out, cs_out, cs_out];
        for (r, row) in a.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                let mut sum = 0.0;
                for (k, inv_row) in inv.iter().enumerate() {
                    sum += m_to[r][k] * inv_row[c];
                }
                *v = s_out[r] * sum / s_in[c];
            }
        }
        let fx = |v: f64| (v * ONE).round() as i32;
        let y0 = fx(a[0][0]);
        let y_bias = ((y_out as i32) << SHIFT) + HALF - y0 * (y_in as i32);
        Self {
            y: [y0, fx(a[0][1]), fx(a[0][2])],
            y_bias,
            cb: [fx(a[1][1]), fx(a[1][2])],
            cr: [fx(a[2][1]), fx(a[2][2])],
            identity: from == to,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.identity
    }

    /// One block's chroma pair, and the luma correction (including folded luma offset & rounding).
    #[inline(always)]
    fn chroma(&self, cb: u8, cr: u8) -> (u8, u8, i32) {
        let (b, r) = (cb as i32 - 128, cr as i32 - 128);
        let ob = 128 + ((self.cb[0] * b + self.cb[1] * r + HALF) >> SHIFT);
        let or = 128 + ((self.cr[0] * b + self.cr[1] * r + HALF) >> SHIFT);
        (clamp(ob), clamp(or), self.y[1] * b + self.y[2] * r + self.y_bias)
    }

    #[inline(always)]
    fn luma(&self, y: u8, correction: i32) -> u8 {
        clamp((self.y[0] * y as i32 + correction) >> SHIFT)
    }

    /// Maps one pixel (for tests and spot checks).
    pub fn pixel(&self, y: u8, cb: u8, cr: u8) -> (u8, u8, u8) {
        let (ob, or, corr) = self.chroma(cb, cr);
        (self.luma(y, corr), ob, or)
    }
}

#[inline(always)]
fn clamp(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

fn invert3(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d = 1.0 / det;
    [
        [(m[1][1] * m[2][2] - m[1][2] * m[2][1]) * d, (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * d, (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * d],
        [(m[1][2] * m[2][0] - m[1][0] * m[2][2]) * d, (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * d, (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * d],
        [(m[1][0] * m[2][1] - m[1][1] * m[2][0]) * d, (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * d, (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * d],
    ]
}

/// A borrowed plane: bytes and row stride.
pub type Plane<'a> = (&'a [u8], usize);
/// A mutable plane: bytes and row stride.
pub type PlaneMut<'a> = (&'a mut [u8], usize);

const TILE: usize = 256;

#[inline]
fn deinterleave_uv_row(uv_row: &[u8], u_row: &mut [u8], v_row: &mut [u8]) {
    let n = u_row.len().min(v_row.len()).min(uv_row.len() / 2);
    let mut i = 0;
    while i + 16 <= n {
        let src = &uv_row[i * 2..i * 2 + 32];
        let u = &mut u_row[i..i + 16];
        let v = &mut v_row[i..i + 16];
        for k in 0..16 {
            u[k] = src[k * 2];
            v[k] = src[k * 2 + 1];
        }
        i += 16;
    }
    for k in i..n {
        u_row[k] = uv_row[k * 2];
        v_row[k] = uv_row[k * 2 + 1];
    }
}

#[inline]
fn interleave_uv_row(u_row: &[u8], v_row: &[u8], uv_row: &mut [u8]) {
    let n = u_row.len().min(v_row.len()).min(uv_row.len() / 2);
    let mut i = 0;
    while i + 16 <= n {
        let u = &u_row[i..i + 16];
        let v = &v_row[i..i + 16];
        let dst = &mut uv_row[i * 2..i * 2 + 32];
        for k in 0..16 {
            dst[k * 2] = u[k];
            dst[k * 2 + 1] = v[k];
        }
        i += 16;
    }
    for k in i..n {
        uv_row[k * 2] = u_row[k];
        uv_row[k * 2 + 1] = v_row[k];
    }
}

/// NV12 (`map`'s source space) → planar 4:2:0 (`map`'s target space). `w` and `h` must be even.
pub fn nv12_to_i420(map: &YuvMap, w: usize, h: usize, (y, ys): Plane<'_>, (uv, uvs): Plane<'_>, dst: [PlaneMut<'_>; 3]) {
    let [(dy, dys), (du, dus), (dv, dvs)] = dst;
    let (cw, ch) = (w / 2, h / 2);
    if map.identity {
        if ys == w && dys == w {
            dy[..w * h].copy_from_slice(&y[..w * h]);
        } else {
            for r in 0..h {
                dy[r * dys..r * dys + w].copy_from_slice(&y[r * ys..r * ys + w]);
            }
        }
        if uvs == w && dus == cw && dvs == cw {
            deinterleave_uv_row(&uv[..w * ch], &mut du[..cw * ch], &mut dv[..cw * ch]);
        } else {
            for row in 0..ch {
                deinterleave_uv_row(&uv[row * uvs..row * uvs + 2 * cw], &mut du[row * dus..row * dus + cw], &mut dv[row * dvs..row * dvs + cw]);
            }
        }
        return;
    }
    let mut corr = [0i32; TILE];
    for row in 0..ch {
        let uv_row = &uv[row * uvs..row * uvs + 2 * cw];
        let u_row = &mut du[row * dus..row * dus + cw];
        let v_row = &mut dv[row * dvs..row * dvs + cw];
        let (y0_in, y1_in) = (&y[(2 * row) * ys..(2 * row) * ys + w], &y[(2 * row + 1) * ys..(2 * row + 1) * ys + w]);
        let (dy0_all, dy1_all) = dy.split_at_mut((2 * row + 1) * dys);
        let y0_out = &mut dy0_all[(2 * row) * dys..(2 * row) * dys + w];
        let y1_out = &mut dy1_all[..w];
        let mut x0 = 0;
        while x0 < cw {
            let n = (cw - x0).min(TILE);
            for k in 0..n {
                let (b, r, c) = map.chroma(uv_row[(x0 + k) * 2], uv_row[(x0 + k) * 2 + 1]);
                u_row[x0 + k] = b;
                v_row[x0 + k] = r;
                corr[k] = c;
            }
            let px0 = x0 * 2;
            let px1 = px0 + n * 2;
            for ((o, s), &c) in y0_out[px0..px1].chunks_exact_mut(2).zip(y0_in[px0..px1].chunks_exact(2)).zip(&corr[..n]) {
                o[0] = map.luma(s[0], c);
                o[1] = map.luma(s[1], c);
            }
            for ((o, s), &c) in y1_out[px0..px1].chunks_exact_mut(2).zip(y1_in[px0..px1].chunks_exact(2)).zip(&corr[..n]) {
                o[0] = map.luma(s[0], c);
                o[1] = map.luma(s[1], c);
            }
            x0 += n;
        }
    }
}

/// Planar 4:2:0 (`map`'s source space) → tightly packed NV12 (`map`'s target space). `w` and `h`
/// must be even; `y_out` holds `w × h` bytes and `uv_out` `w × h / 2`.
pub fn i420_to_nv12(map: &YuvMap, w: usize, h: usize, src: [Plane<'_>; 3], y_out: &mut [u8], uv_out: &mut [u8]) {
    let [(y, ys), (u, us), (v, vs)] = src;
    let (cw, ch) = (w / 2, h / 2);
    if map.identity {
        if ys == w {
            y_out[..w * h].copy_from_slice(&y[..w * h]);
        } else {
            for r in 0..h {
                y_out[r * w..(r + 1) * w].copy_from_slice(&y[r * ys..r * ys + w]);
            }
        }
        if us == cw && vs == cw {
            interleave_uv_row(&u[..cw * ch], &v[..cw * ch], &mut uv_out[..w * ch]);
        } else {
            for row in 0..ch {
                interleave_uv_row(&u[row * us..row * us + cw], &v[row * vs..row * vs + cw], &mut uv_out[row * w..row * w + 2 * cw]);
            }
        }
        return;
    }
    let mut corr = [0i32; TILE];
    for row in 0..ch {
        let (u_row, v_row) = (&u[row * us..row * us + cw], &v[row * vs..row * vs + cw]);
        let uv_row = &mut uv_out[row * w..row * w + 2 * cw];
        let (y0_in, y1_in) = (&y[(2 * row) * ys..(2 * row) * ys + w], &y[(2 * row + 1) * ys..(2 * row + 1) * ys + w]);
        let (y0_out, y1_out) = y_out[(2 * row) * w..(2 * row + 2) * w].split_at_mut(w);
        let mut x0 = 0;
        while x0 < cw {
            let n = (cw - x0).min(TILE);
            for k in 0..n {
                let (b, r, c) = map.chroma(u_row[x0 + k], v_row[x0 + k]);
                uv_row[(x0 + k) * 2] = b;
                uv_row[(x0 + k) * 2 + 1] = r;
                corr[k] = c;
            }
            let px0 = x0 * 2;
            let px1 = px0 + n * 2;
            for ((o, s), &c) in y0_out[px0..px1].chunks_exact_mut(2).zip(y0_in[px0..px1].chunks_exact(2)).zip(&corr[..n]) {
                o[0] = map.luma(s[0], c);
                o[1] = map.luma(s[1], c);
            }
            for ((o, s), &c) in y1_out[px0..px1].chunks_exact_mut(2).zip(y1_in[px0..px1].chunks_exact(2)).zip(&corr[..n]) {
                o[0] = map.luma(s[0], c);
                o[1] = map.luma(s[1], c);
            }
            x0 += n;
        }
    }
}

/// NV12 (`map`'s source space) → tightly packed NV12 (`map`'s target space). `w` and `h` must be
/// even; `y_out` holds `w × h` bytes and `uv_out` `w × h / 2`.
pub fn nv12_to_nv12(map: &YuvMap, w: usize, h: usize, (y, ys): Plane<'_>, (uv, uvs): Plane<'_>, y_out: &mut [u8], uv_out: &mut [u8]) {
    let (cw, ch) = (w / 2, h / 2);
    if map.identity {
        if ys == w {
            y_out[..w * h].copy_from_slice(&y[..w * h]);
        } else {
            for r in 0..h {
                y_out[r * w..(r + 1) * w].copy_from_slice(&y[r * ys..r * ys + w]);
            }
        }
        if uvs == w {
            uv_out[..w * ch].copy_from_slice(&uv[..w * ch]);
        } else {
            for r in 0..ch {
                uv_out[r * w..(r + 1) * w].copy_from_slice(&uv[r * uvs..r * uvs + w]);
            }
        }
        return;
    }
    let mut corr = [0i32; TILE];
    for row in 0..ch {
        let uv_in = &uv[row * uvs..row * uvs + 2 * cw];
        let uv_dst = &mut uv_out[row * w..row * w + 2 * cw];
        let (y0_in, y1_in) = (&y[(2 * row) * ys..(2 * row) * ys + w], &y[(2 * row + 1) * ys..(2 * row + 1) * ys + w]);
        let (y0_out, y1_out) = y_out[(2 * row) * w..(2 * row + 2) * w].split_at_mut(w);
        let mut x0 = 0;
        while x0 < cw {
            let n = (cw - x0).min(TILE);
            for k in 0..n {
                let (b, r, c) = map.chroma(uv_in[(x0 + k) * 2], uv_in[(x0 + k) * 2 + 1]);
                uv_dst[(x0 + k) * 2] = b;
                uv_dst[(x0 + k) * 2 + 1] = r;
                corr[k] = c;
            }
            let px0 = x0 * 2;
            let px1 = px0 + n * 2;
            for ((o, s), &c) in y0_out[px0..px1].chunks_exact_mut(2).zip(y0_in[px0..px1].chunks_exact(2)).zip(&corr[..n]) {
                o[0] = map.luma(s[0], c);
                o[1] = map.luma(s[1], c);
            }
            for ((o, s), &c) in y1_out[px0..px1].chunks_exact_mut(2).zip(y1_in[px0..px1].chunks_exact(2)).zip(&corr[..n]) {
                o[0] = map.luma(s[0], c);
                o[1] = map.luma(s[1], c);
            }
            x0 += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// sRGB-encoded RGB (0–255) → YCbCr code values, in floating point.
    fn encode(s: YuvSpace, rgb: [f64; 3]) -> [f64; 3] {
        let m = s.rgb_to_ycc();
        let n = rgb.map(|c| c / 255.0);
        let (y0, ys) = s.luma();
        let cs = s.chroma();
        let y = m[0][0] * n[0] + m[0][1] * n[1] + m[0][2] * n[2];
        let cb = m[1][0] * n[0] + m[1][1] * n[1] + m[1][2] * n[2];
        let cr = m[2][0] * n[0] + m[2][1] * n[1] + m[2][2] * n[2];
        [y0 + ys * y, 128.0 + cs * cb, 128.0 + cs * cr]
    }

    #[test]
    fn known_colours_map_between_spaces() {
        let map = YuvMap::new(YuvSpace::JPEG, YuvSpace::VIDEO);
        for rgb in [
            [0.0, 0.0, 0.0],
            [255.0, 255.0, 255.0],
            [128.0, 128.0, 128.0],
            [255.0, 0.0, 0.0],
            [0.0, 255.0, 0.0],
            [0.0, 0.0, 255.0],
            [255.0, 177.0, 59.0],
            [30.0, 90.0, 200.0],
        ] {
            let j = encode(YuvSpace::JPEG, rgb).map(|v| v.round().clamp(0.0, 255.0) as u8);
            let want = encode(YuvSpace::VIDEO, rgb);
            let got = map.pixel(j[0], j[1], j[2]);
            for (g, w) in [got.0, got.1, got.2].into_iter().zip(want) {
                assert!((g as f64 - w).abs() <= 1.5, "{rgb:?}: got {got:?}, want {want:?}");
            }
        }
    }

    #[test]
    fn grey_stays_grey_and_ranges_line_up() {
        let to_video = YuvMap::new(YuvSpace::JPEG, YuvSpace::VIDEO);
        assert_eq!(to_video.pixel(0, 128, 128), (16, 128, 128));
        assert_eq!(to_video.pixel(255, 128, 128), (235, 128, 128));
        let to_jpeg = YuvMap::new(YuvSpace::VIDEO, YuvSpace::JPEG);
        assert_eq!(to_jpeg.pixel(16, 128, 128), (0, 128, 128));
        assert_eq!(to_jpeg.pixel(235, 128, 128), (255, 128, 128));
        assert!(YuvMap::new(YuvSpace::VIDEO, YuvSpace::VIDEO).is_identity());
    }

    #[test]
    fn video_to_jpeg_and_back_is_nearly_lossless() {
        let there = YuvMap::new(YuvSpace::VIDEO, YuvSpace::JPEG);
        let back = YuvMap::new(YuvSpace::JPEG, YuvSpace::VIDEO);
        let mut worst = 0;
        for y in (16..=235).step_by(7) {
            for cb in (16..=240).step_by(16) {
                for cr in (16..=240).step_by(16) {
                    let (a, b, c) = there.pixel(y, cb, cr);
                    let (y2, cb2, cr2) = back.pixel(a, b, c);
                    // Out-of-gamut combinations clip in JPEG's range; only check in-gamut ones.
                    if [a, b, c].iter().any(|&v| v == 0 || v == 255) {
                        continue;
                    }
                    worst = worst.max((y2 as i32 - y as i32).abs()).max((cb2 as i32 - cb as i32).abs()).max((cr2 as i32 - cr as i32).abs());
                }
            }
        }
        assert!(worst <= 2, "round trip error {worst}");
    }

    #[test]
    fn plane_converters_match_the_pixel_map() {
        let (w, h) = (6usize, 4usize);
        let y: Vec<u8> = (0..w * h).map(|i| (16 + i * 9) as u8).collect();
        let uv: Vec<u8> = (0..w * h / 2).map(|i| (60 + i * 13) as u8).collect();
        let map = YuvMap::new(YuvSpace::VIDEO, YuvSpace::JPEG);
        let (mut py, mut pu, mut pv) = (vec![0u8; w * h], vec![0u8; w * h / 4], vec![0u8; w * h / 4]);
        nv12_to_i420(&map, w, h, (&y, w), (&uv, w), [(&mut py, w), (&mut pu, w / 2), (&mut pv, w / 2)]);
        for row in 0..h {
            for x in 0..w {
                let c = (row / 2) * w + (x / 2) * 2;
                let (ey, eu, ev) = map.pixel(y[row * w + x], uv[c], uv[c + 1]);
                assert_eq!(py[row * w + x], ey);
                assert_eq!((pu[(row / 2) * (w / 2) + x / 2], pv[(row / 2) * (w / 2) + x / 2]), (eu, ev));
            }
        }
        // And back with the identity map: an exact re-interleave.
        let (mut ny, mut nuv) = (vec![0u8; w * h], vec![0u8; w * h / 2]);
        let id = YuvMap::new(YuvSpace::JPEG, YuvSpace::JPEG);
        i420_to_nv12(&id, w, h, [(&py, w), (&pu, w / 2), (&pv, w / 2)], &mut ny, &mut nuv);
        assert_eq!(ny, py);
        assert_eq!(nuv.chunks(2).map(|p| p[0]).collect::<Vec<_>>(), pu);
        assert_eq!(nuv.chunks(2).map(|p| p[1]).collect::<Vec<_>>(), pv);

        // NV12 -> NV12 non-identity map matches `map.pixel`.
        let (mut my, mut muv) = (vec![0u8; w * h], vec![0u8; w * h / 2]);
        nv12_to_nv12(&map, w, h, (&y, w), (&uv, w), &mut my, &mut muv);
        assert_eq!(my, py);
        assert_eq!(muv.chunks(2).map(|p| p[0]).collect::<Vec<_>>(), pu);
        assert_eq!(muv.chunks(2).map(|p| p[1]).collect::<Vec<_>>(), pv);
    }
}
