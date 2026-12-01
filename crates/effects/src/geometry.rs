//! Canvas geometry. The canvas is the output frame in "canvas units": its height is 1.0 and its
//! width is its aspect ratio. The card is where the screen recording sits on it.

use model::Layout;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }
    pub fn lerp(&self, other: &Rect, t: f64) -> Rect {
        Rect::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
            self.w + (other.w - self.w) * t,
            self.h + (other.h - self.h) * t,
        )
    }
    pub fn to_f32(self) -> [f32; 4] {
        [self.x as f32, self.y as f32, self.w as f32, self.h as f32]
    }
}

/// Where everything sits on the canvas for one project.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Canvas {
    /// Canvas width in canvas units (height is 1).
    pub width: f64,
    /// The screen recording's rectangle.
    pub card: Rect,
    /// Source pixels visible in the card after the inset crop: `[x, y, w, h]`.
    pub source_crop: Rect,
    pub source_w: f64,
    pub source_h: f64,
    /// Corner radius in canvas units.
    pub radius: f64,
}

impl Canvas {
    pub fn new(source_w: u32, source_h: u32, layout: &Layout) -> Self {
        let (sw, sh) = (source_w.max(1) as f64, source_h.max(1) as f64);
        let inset = (layout.inset as f64).clamp(0.0, (sw.min(sh) * 0.25).floor());
        let crop = Rect::new(inset, inset, sw - 2.0 * inset, sh - 2.0 * inset);
        let src_aspect = crop.w / crop.h;
        let p = layout.padding.clamp(0.0, 0.3) as f64;

        let (width, card) = match layout.aspect.ratio() {
            None => {
                // The canvas takes the source's shape plus padding on every side, where padding is
                // a fraction of the canvas's shorter side.
                if src_aspect >= 1.0 {
                    let card_h = 1.0 - 2.0 * p;
                    let card_w = card_h * src_aspect;
                    (card_w + 2.0 * p, Rect::new(p, p, card_w, card_h))
                } else {
                    let w = 1.0 / ((1.0 - 2.0 * p) / src_aspect + 2.0 * p);
                    let card_w = w * (1.0 - 2.0 * p);
                    let card_h = card_w / src_aspect;
                    (w, Rect::new(p * w, (1.0 - card_h) * 0.5, card_w, card_h))
                }
            }
            Some(ratio) => {
                let w = ratio;
                let pad = p * w.min(1.0);
                let (room_w, room_h) = ((w - 2.0 * pad).max(0.01), (1.0 - 2.0 * pad).max(0.01));
                let (card_w, card_h) = if room_w / room_h > src_aspect {
                    (room_h * src_aspect, room_h)
                } else {
                    (room_w, room_w / src_aspect)
                };
                (w, Rect::new((w - card_w) * 0.5, (1.0 - card_h) * 0.5, card_w, card_h))
            }
        };
        let radius = (layout.radius as f64 / 1080.0).min(card.w.min(card.h) * 0.5);
        Canvas { width, card, source_crop: crop, source_w: sw, source_h: sh, radius }
    }

    /// The full canvas rectangle.
    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, 1.0)
    }

    /// Maps a point in source pixels to canvas units.
    pub fn source_to_canvas(&self, x: f64, y: f64) -> (f64, f64) {
        let c = &self.source_crop;
        (self.card.x + (x - c.x) / c.w * self.card.w, self.card.y + (y - c.y) / c.h * self.card.h)
    }

    /// Output pixel size for a short side of `short` pixels, rounded to even numbers (encoders want
    /// even dimensions for 4:2:0 chroma).
    pub fn output_size(&self, short: u32) -> (u32, u32) {
        let short = short.max(2) as f64;
        let (w, h) = if self.width >= 1.0 { (short * self.width, short) } else { (short, short / self.width) };
        let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
        (even(w), even(h))
    }

    /// Output size whose width is `width` pixels (for GIFs).
    pub fn output_size_for_width(&self, width: u32) -> (u32, u32) {
        let w = width.max(2) as f64;
        let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
        (even(w), even(w / self.width))
    }
}

/// Picks a sensible export short side that never upscales the source by more than 1.5×.
pub fn default_short_side(source_w: u32, source_h: u32) -> u32 {
    let short = source_w.min(source_h);
    if short >= 2000 { 2160 } else if short >= 1300 { 1440 } else { 1080 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Aspect;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn auto_aspect_wraps_the_source_in_even_padding() {
        let layout = Layout { padding: 0.1, ..Layout::default() };
        let c = Canvas::new(1920, 1080, &layout);
        assert!(close(c.card.y, 0.1) && close(c.card.h, 0.8));
        assert!(close(c.card.w / c.card.h, 16.0 / 9.0));
        assert!(close(c.width - c.card.right(), 0.1), "right padding matches");
    }

    #[test]
    fn auto_aspect_handles_portrait_sources() {
        let layout = Layout { padding: 0.1, ..Layout::default() };
        let c = Canvas::new(1080, 1920, &layout);
        assert!(c.width < 1.0);
        assert!(close(c.card.x, 0.1 * c.width), "padding is a fraction of the shorter side");
        assert!(close(c.card.w / c.card.h, 1080.0 / 1920.0));
        assert!(close(c.card.y, (1.0 - c.card.h) / 2.0));
    }

    #[test]
    fn fixed_aspects_letterbox_inside_the_padding() {
        let layout = Layout { aspect: Aspect::Vertical, padding: 0.05, ..Layout::default() };
        let c = Canvas::new(1920, 1080, &layout);
        assert!(close(c.width, 9.0 / 16.0));
        assert!(close(c.card.w / c.card.h, 16.0 / 9.0));
        assert!(c.card.x >= 0.0 && c.card.right() <= c.width + 1e-9);
        let (w, h) = c.output_size(1080);
        assert_eq!((w, h), (1080, 1920));
    }

    #[test]
    fn inset_crops_the_source_and_maps_points() {
        let layout = Layout { inset: 10.0, padding: 0.0, ..Layout::default() };
        let c = Canvas::new(1000, 500, &layout);
        assert_eq!(c.source_crop, Rect::new(10.0, 10.0, 980.0, 480.0));
        let (x, y) = c.source_to_canvas(10.0, 10.0);
        assert!(close(x, c.card.x) && close(y, c.card.y));
        let (x, y) = c.source_to_canvas(990.0, 490.0);
        assert!(close(x, c.card.right()) && close(y, c.card.bottom()));
    }

    #[test]
    fn output_sizes_are_even() {
        let c = Canvas::new(1366, 768, &Layout::default());
        let (w, h) = c.output_size(1080);
        assert_eq!(h, 1080);
        assert_eq!(w % 2, 0);
        let (w, h) = c.output_size_for_width(801);
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);
    }
}
