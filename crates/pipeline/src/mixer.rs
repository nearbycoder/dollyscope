//! Mixes the microphone and system-audio tracks along the edited timeline: cuts and trims skip
//! source time, sped-up spans are silenced (or played fast), each track has its own gain.

use media::audio::{AudioReader, MIX_CHANNELS, MIX_RATE};
use model::{AudioMix, EditMap};

use crate::OpenProject;

/// Tail frames retained across sequential reads so sped-up interpolation/decimation lookahead
/// never forces backward seeks or skips samples on chunk boundaries.
const TAIL_KEEP_FRAMES: usize = 32;

struct Track {
    reader: AudioReader,
    gain: f32,
    /// Recording time at which the track's first sample was captured.
    offset: f64,
    /// Exact integer frame index the reader will produce next (when continuous).
    reader_frame: Option<u64>,
    /// Retained tail of the most recently read samples (`[tail_start .. reader_frame)`).
    tail: Vec<f32>,
    tail_start: u64,
}

impl Track {
    fn reset_pos(&mut self) {
        self.reader_frame = None;
        self.tail.clear();
        self.tail_start = 0;
    }

    /// Adds `frames` frames of this track starting at recording time `src` into `out`.
    fn add(&mut self, src: f64, frames: usize, out: &mut [f32], scratch: &mut Vec<f32>) {
        let t = src - self.offset;
        if t + frames as f64 / MIX_RATE as f64 <= 0.0 {
            self.reset_pos();
            return;
        }
        // Leading silence when the track starts later than `src`.
        let lead = if t < 0.0 { ((-t) * MIX_RATE as f64).round() as usize } else { 0 };
        let start = t.max(0.0);
        let need = frames.saturating_sub(lead);
        if need == 0 {
            return;
        }
        let req_start = (start * MIX_RATE as f64).round() as u64;
        let req_end = req_start + need as u64;

        scratch.clear();
        scratch.resize(need * MIX_CHANNELS, 0.0);
        let mut filled = 0usize;

        if let Some(rf) = self.reader_frame {
            // Fast path 1: request overlaps our retained tail (e.g. sped-up lookahead).
            if req_start >= self.tail_start && req_start < rf {
                let tail_off = (req_start - self.tail_start) as usize;
                let avail = (rf - req_start) as usize;
                let copy = avail.min(need);
                let src_slice = &self.tail[tail_off * MIX_CHANNELS..(tail_off + copy) * MIX_CHANNELS];
                scratch[..copy * MIX_CHANNELS].copy_from_slice(src_slice);
                filled = copy;
            } else if req_start > rf && req_start - rf <= 256 {
                // Fast path 2: tiny forward gap — advance by discarding samples instead of seeking.
                let gap = (req_start - rf) as usize;
                let mut skip_buf = [0f32; 256 * MIX_CHANNELS];
                let _ = self.reader.read(&mut skip_buf[..gap * MIX_CHANNELS]);
                self.reader_frame = Some(req_start);
                self.tail.clear();
                self.tail_start = req_start;
            } else if req_start != rf {
                // Discontinuity: seek cleanly to `req_start`.
                if self.reader.seek(req_start as f64 / MIX_RATE as f64).is_err() {
                    self.reset_pos();
                    return;
                }
                self.reader_frame = Some(req_start);
                self.tail.clear();
                self.tail_start = req_start;
            }
        } else {
            if self.reader.seek(req_start as f64 / MIX_RATE as f64).is_err() {
                self.reset_pos();
                return;
            }
            self.reader_frame = Some(req_start);
            self.tail.clear();
            self.tail_start = req_start;
        }

        let rem = need - filled;
        if rem > 0 {
            let _ = self.reader.read(&mut scratch[filled * MIX_CHANNELS..need * MIX_CHANNELS]);
            self.reader_frame = Some(req_end);
            // Update retained tail to the last `TAIL_KEEP_FRAMES` frames ending at `req_end`.
            let keep = need.min(TAIL_KEEP_FRAMES);
            self.tail.clear();
            self.tail.extend_from_slice(&scratch[(need - keep) * MIX_CHANNELS..need * MIX_CHANNELS]);
            self.tail_start = req_end - keep as u64;
        }

        for (o, s) in out[lead * MIX_CHANNELS..].iter_mut().zip(scratch.iter()) {
            *o += s * self.gain;
        }
    }
}

pub struct Mixer {
    tracks: Vec<Track>,
    edit: EditMap,
    mute_sped_up: bool,
    scratch: Vec<f32>,
    speed_scratch: Vec<f32>,
}

impl Mixer {
    pub fn new(op: &OpenProject) -> Self {
        let mix: &AudioMix = &op.project.audio;
        let mut tracks = Vec::new();
        for (meta, gain, muted) in [(&op.meta.mic, mix.mic_volume, mix.mic_muted), (&op.meta.system_audio, mix.system_volume, mix.system_muted)] {
            let Some(m) = meta else { continue };
            if muted || gain <= 0.0 {
                continue;
            }
            match AudioReader::open(&op.dir.file(&m.file)) {
                Ok(reader) => tracks.push(Track { reader, gain, offset: m.start_offset, reader_frame: None, tail: Vec::new(), tail_start: 0 }),
                Err(e) => log::warn!("audio track {}: {e}", m.file),
            }
        }
        Self {
            tracks,
            edit: EditMap::new(&op.project.timeline, op.meta.duration),
            mute_sped_up: mix.mute_sped_up,
            scratch: Vec::new(),
            speed_scratch: Vec::new(),
        }
    }

    pub fn is_silent(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Fills `out` (interleaved stereo at 48 kHz) with the mix for output time `t0` onwards.
    pub fn render(&mut self, t0: f64, out: &mut [f32]) {
        out.fill(0.0);
        if self.tracks.is_empty() {
            return;
        }
        let total = out.len() / MIX_CHANNELS;
        let mut done = 0usize;
        while done < total {
            let t = t0 + done as f64 / MIX_RATE as f64;
            let Some(piece) = self.edit.piece_at_out(t).copied() else { break };
            if t >= self.edit.out_duration() {
                break;
            }
            // Frames until the piece ends (at least one so we always progress).
            let left = (((piece.out_end() - t) * MIX_RATE as f64).ceil() as usize).max(1);
            let n = left.min(total - done);
            let slice = &mut out[done * MIX_CHANNELS..(done + n) * MIX_CHANNELS];
            let src = piece.src_start + (t - piece.out_start).max(0.0) * piece.speed;
            if (piece.speed - 1.0).abs() < 1e-9 {
                for tr in &mut self.tracks {
                    tr.add(src, n, slice, &mut self.scratch);
                }
            } else if !self.mute_sped_up {
                // Played fast: read `n × speed` source frames (+extra for interpolation/decimation).
                let pad = if piece.speed >= 1.5 { (piece.speed * 0.5).ceil() as usize + 1 } else { 1 };
                let src_frames = ((n as f64 * piece.speed).ceil() as usize + pad).max(2);
                self.speed_scratch.clear();
                self.speed_scratch.resize(src_frames * MIX_CHANNELS, 0.0);
                for tr in &mut self.tracks {
                    tr.add(src, src_frames, &mut self.speed_scratch, &mut self.scratch);
                }
                let last = src_frames - 1;
                if piece.speed >= 1.5 {
                    // Box-windowed decimation eliminates high-frequency aliasing at 2x-16x speeds.
                    let half = piece.speed * 0.5;
                    for i in 0..n {
                        let center = i as f64 * piece.speed;
                        let lo = (center - half).floor().max(0.0) as usize;
                        let hi = ((center + half).ceil() as usize).min(last);
                        let count = (hi - lo + 1) as f32;
                        let (mut l, mut r) = (0.0f32, 0.0f32);
                        for k in lo..=hi {
                            l += self.speed_scratch[k * MIX_CHANNELS];
                            r += self.speed_scratch[k * MIX_CHANNELS + 1];
                        }
                        let inv = 1.0 / count;
                        slice[i * MIX_CHANNELS] = l * inv;
                        slice[i * MIX_CHANNELS + 1] = r * inv;
                    }
                } else {
                    for i in 0..n {
                        let pos = i as f64 * piece.speed;
                        let s0 = (pos as usize).min(last);
                        let s1 = (s0 + 1).min(last);
                        let frac = (pos - s0 as f64).clamp(0.0, 1.0) as f32;
                        let base0 = s0 * MIX_CHANNELS;
                        let base1 = s1 * MIX_CHANNELS;
                        let out_base = i * MIX_CHANNELS;
                        for c in 0..MIX_CHANNELS {
                            let a = self.speed_scratch[base0 + c];
                            let b = self.speed_scratch[base1 + c];
                            slice[out_base + c] = a + (b - a) * frac;
                        }
                    }
                }
            } else {
                for tr in &mut self.tracks {
                    tr.reset_pos();
                }
            }
            done += n;
        }
        // Soft clip so loud mixes don't wrap.
        for s in out.iter_mut() {
            let a = s.abs();
            if a > 0.95 {
                *s = s.signum() * (0.95 + (a - 0.95).tanh() * 0.05);
            }
        }
    }
}
