//! Mixes the microphone and system-audio tracks along the edited timeline: cuts and trims skip
//! source time, sped-up spans are silenced (or played fast), each track has its own gain.

use media::audio::{AudioReader, MIX_CHANNELS, MIX_RATE};
use model::{AudioMix, EditMap};

use crate::OpenProject;

struct Track {
    reader: AudioReader,
    gain: f32,
    /// Recording time at which the track's first sample was captured.
    offset: f64,
    /// Track time the reader will produce next (to avoid needless seeks).
    pos: Option<f64>,
}

impl Track {
    /// Adds `frames` frames of this track starting at recording time `src` into `out`.
    fn add(&mut self, src: f64, frames: usize, out: &mut [f32], scratch: &mut Vec<f32>) {
        let t = src - self.offset;
        if t + frames as f64 / MIX_RATE as f64 <= 0.0 {
            self.pos = None;
            return;
        }
        // Leading silence when the track starts later than `src`.
        let lead = if t < 0.0 { ((-t) * MIX_RATE as f64).round() as usize } else { 0 };
        let start = t.max(0.0);
        let need = frames.saturating_sub(lead);
        if need == 0 {
            return;
        }
        if self.pos.is_none_or(|p| (p - start).abs() > 1.5 / MIX_RATE as f64) && self.reader.seek(start).is_err() {
            self.pos = None;
            return;
        }
        scratch.clear();
        scratch.resize(need * MIX_CHANNELS, 0.0);
        let _ = self.reader.read(scratch);
        self.pos = Some(start + need as f64 / MIX_RATE as f64);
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
                Ok(reader) => tracks.push(Track { reader, gain, offset: m.start_offset, pos: None }),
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
                // Played fast: read `n × speed` source frames (+1 for linear interpolation).
                let src_frames = ((n as f64 * piece.speed).ceil() as usize + 1).max(2);
                self.speed_scratch.clear();
                self.speed_scratch.resize(src_frames * MIX_CHANNELS, 0.0);
                for tr in &mut self.tracks {
                    tr.add(src, src_frames, &mut self.speed_scratch, &mut self.scratch);
                }
                let last = src_frames - 1;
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
            } else {
                for tr in &mut self.tracks {
                    tr.pos = None;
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
