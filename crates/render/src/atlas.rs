//! One RGBA atlas (premultiplied) for cursor images and glyphs, packed in shelves.

use std::collections::HashMap;

pub const ATLAS_SIZE: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Slot {
    /// Normalized UV rectangle `[u0, v0, u1, v1]`.
    pub fn uv(&self) -> [f32; 4] {
        let s = ATLAS_SIZE as f32;
        [self.x as f32 / s, self.y as f32 / s, (self.x + self.w) as f32 / s, (self.y + self.h) as f32 / s]
    }
}

struct Shelf {
    y: u32,
    h: u32,
    x: u32,
}

/// CPU side of the atlas: allocation plus a queue of uploads for the GPU texture.
pub struct Atlas {
    shelves: Vec<Shelf>,
    next_y: u32,
    slots: HashMap<String, Slot>,
    generation: u64,
    pub pending: Vec<(Slot, Vec<u8>)>,
}

impl Default for Atlas {
    fn default() -> Self {
        Self::new()
    }
}

impl Atlas {
    pub fn new() -> Self {
        Self { shelves: Vec::new(), next_y: 0, slots: HashMap::new(), generation: 0, pending: Vec::new() }
    }

    /// Incremented whenever the atlas is cleared so downstream glyph/layout caches invalidate.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn get(&self, key: &str) -> Option<Slot> {
        self.slots.get(key).copied()
    }

    /// Adds premultiplied RGBA pixels under `key` (1 px transparent gutter so bilinear taps don't
    /// bleed between neighbours). Returns None when the atlas is full.
    pub fn insert(&mut self, key: &str, w: u32, h: u32, rgba: Vec<u8>) -> Option<Slot> {
        if let Some(s) = self.slots.get(key) {
            return Some(*s);
        }
        let (gw, gh) = (w + 2, h + 2);
        if gw > ATLAS_SIZE || gh > ATLAS_SIZE {
            return None;
        }
        let shelf = match self.shelves.iter_mut().find(|s| s.h >= gh && s.h <= gh + gh / 2 + 4 && s.x + gw <= ATLAS_SIZE) {
            Some(s) => s,
            None => {
                if self.next_y + gh > ATLAS_SIZE {
                    return None;
                }
                self.shelves.push(Shelf { y: self.next_y, h: gh, x: 0 });
                self.next_y += gh;
                self.shelves.last_mut().unwrap()
            }
        };
        let slot = Slot { x: shelf.x + 1, y: shelf.y + 1, w, h };
        shelf.x += gw;
        self.slots.insert(key.to_string(), slot);
        self.pending.push((slot, rgba));
        Some(slot)
    }

    pub fn is_full_enough_to_reset(&self) -> bool {
        self.next_y > ATLAS_SIZE * 7 / 8
    }

    /// Forgets everything (the caller re-adds what it needs and re-uploads).
    pub fn clear(&mut self) {
        self.shelves.clear();
        self.next_y = 0;
        self.slots.clear();
        self.pending.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_without_overlap_and_dedupes_by_key() {
        let mut a = Atlas::new();
        let mut slots = Vec::new();
        for i in 0..200 {
            let (w, h) = (10 + (i % 7) * 5, 12 + (i % 5) * 4);
            slots.push(a.insert(&format!("k{i}"), w, h, vec![0; (w * h * 4) as usize]).unwrap());
        }
        for (i, s) in slots.iter().enumerate() {
            for t in &slots[i + 1..] {
                let overlap = s.x < t.x + t.w && t.x < s.x + s.w && s.y < t.y + t.h && t.y < s.y + s.h;
                assert!(!overlap, "{s:?} overlaps {t:?}");
            }
        }
        let again = a.insert("k3", 1, 1, vec![]).unwrap();
        assert_eq!(again, slots[3]);
        assert!(a.insert("huge", 5000, 10, vec![]).is_none());
    }
}
