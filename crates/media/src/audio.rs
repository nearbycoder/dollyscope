//! Audio: a streaming, seekable reader that turns any track FFmpeg reads into 48 kHz stereo
//! floats, and a crash-tolerant WAV writer for capture.

use std::collections::VecDeque;
use std::path::Path;

use ffmpeg_sys_next as sys;

use crate::{Context, MediaError, Result, ff, init};

/// Everything is mixed at this rate and channel count.
pub const MIX_RATE: u32 = 48_000;
pub const MIX_CHANNELS: usize = 2;

pub struct AudioReader {
    ictx: ff::format::context::Input,
    stream: usize,
    tb: f64,
    start: f64,
    dec: ff::decoder::Audio,
    swr: *mut sys::SwrContext,
    swr_in: Option<(i32, i32, u32)>,
    buf: VecDeque<f32>,
    /// Time (seconds) of the first frame in `buf`, once known.
    buf_t: Option<f64>,
    /// Frames still to drop (positive) or pad with silence (negative) after a seek.
    skip: i64,
    eof: bool,
    duration: f64,
}

unsafe impl Send for AudioReader {}

impl Drop for AudioReader {
    fn drop(&mut self) {
        if !self.swr.is_null() {
            unsafe { sys::swr_free(&mut self.swr) };
        }
    }
}

impl AudioReader {
    pub fn open(path: &Path) -> Result<Self> {
        init();
        let ictx = ff::format::input(&path).ctx(format!("open {}", path.display()))?;
        let st = ictx.streams().best(ff::media::Type::Audio).ok_or_else(|| MediaError::Other(format!("{} has no audio", path.display())))?;
        let stream = st.index();
        let tb = f64::from(st.time_base());
        let start = if st.start_time() == sys::AV_NOPTS_VALUE { 0.0 } else { st.start_time() as f64 * tb };
        let duration = if st.duration() > 0 {
            st.duration() as f64 * tb
        } else if ictx.duration() > 0 {
            ictx.duration() as f64 / sys::AV_TIME_BASE as f64
        } else {
            0.0
        };
        let dec = ff::codec::context::Context::from_parameters(st.parameters()).ctx("audio parameters")?.decoder().audio().ctx("open audio decoder")?;
        Ok(Self {
            ictx,
            stream,
            tb,
            start,
            dec,
            swr: std::ptr::null_mut(),
            swr_in: None,
            buf: VecDeque::new(),
            buf_t: Some(0.0),
            skip: 0,
            eof: false,
            duration,
        })
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// Positions the reader so the next `read` starts at `t` seconds (sample-accurate).
    pub fn seek(&mut self, t: f64) -> Result<()> {
        let t = t.max(0.0);
        let ts = ((t + self.start) * sys::AV_TIME_BASE as f64) as i64;
        self.ictx.seek(ts, ..ts).ctx("seek audio")?;
        self.dec.flush();
        if !self.swr.is_null() {
            unsafe { sys::swr_free(&mut self.swr) };
            self.swr_in = None;
        }
        self.buf.clear();
        self.buf_t = None;
        self.eof = false;
        // Resolved against the first decoded frame's timestamp.
        self.skip = (t * MIX_RATE as f64).round() as i64;
        Ok(())
    }

    /// Fills `out` with interleaved stereo frames; returns how many frames were real audio (the
    /// rest, past the end, are silence).
    pub fn read(&mut self, out: &mut [f32]) -> Result<usize> {
        let want = out.len();
        while self.buf.len() < want && !self.eof {
            self.decode_some()?;
        }
        let n = want.min(self.buf.len());
        for (o, s) in out.iter_mut().zip(self.buf.drain(..n)) {
            *o = s;
        }
        out[n..].fill(0.0);
        if let Some(t) = self.buf_t.as_mut() {
            *t += (n / MIX_CHANNELS) as f64 / MIX_RATE as f64;
        }
        Ok(n / MIX_CHANNELS)
    }

    fn decode_some(&mut self) -> Result<()> {
        let mut frame = ff::frame::Audio::empty();
        if self.dec.receive_frame(&mut frame).is_ok() {
            return self.push(&frame);
        }
        let mut pkt = ff::Packet::empty();
        match pkt.read(&mut self.ictx) {
            Ok(()) => {
                if pkt.stream() == self.stream {
                    let _ = self.dec.send_packet(&pkt);
                }
            }
            Err(_) => {
                self.eof = true;
                let _ = self.dec.send_eof();
                while self.dec.receive_frame(&mut frame).is_ok() {
                    self.push(&frame)?;
                }
            }
        }
        Ok(())
    }

    fn push(&mut self, frame: &ff::frame::Audio) -> Result<()> {
        let (fmt, rate) = unsafe { ((*frame.as_ptr()).format, (*frame.as_ptr()).sample_rate) };
        let channels = unsafe { (*frame.as_ptr()).ch_layout.nb_channels };
        let key = (fmt, channels, rate as u32);
        if self.swr.is_null() || self.swr_in != Some(key) {
            if !self.swr.is_null() {
                unsafe { sys::swr_free(&mut self.swr) };
            }
            unsafe {
                let mut out_layout: sys::AVChannelLayout = std::mem::zeroed();
                sys::av_channel_layout_default(&mut out_layout, MIX_CHANNELS as i32);
                let mut in_layout: sys::AVChannelLayout = std::mem::zeroed();
                if sys::av_channel_layout_copy(&mut in_layout, &(*frame.as_ptr()).ch_layout) < 0 || in_layout.nb_channels == 0 {
                    sys::av_channel_layout_default(&mut in_layout, channels.max(1));
                }
                let r = sys::swr_alloc_set_opts2(
                    &mut self.swr,
                    &out_layout,
                    sys::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                    MIX_RATE as i32,
                    &in_layout,
                    std::mem::transmute::<i32, sys::AVSampleFormat>(fmt),
                    rate,
                    0,
                    std::ptr::null_mut(),
                );
                sys::av_channel_layout_uninit(&mut in_layout);
                sys::av_channel_layout_uninit(&mut out_layout);
                if r < 0 || sys::swr_init(self.swr) < 0 {
                    return Err(MediaError::Other("can't convert this audio".into()));
                }
            }
            self.swr_in = Some(key);
        }
        let in_samples = frame.samples() as i32;
        let cap = unsafe { sys::swr_get_out_samples(self.swr, in_samples) }.max(0) as usize + 32;
        let mut out = vec![0f32; cap * MIX_CHANNELS];
        let produced = unsafe {
            let out_ptr = out.as_mut_ptr() as *mut u8;
            sys::swr_convert(self.swr, &out_ptr, cap as i32, (*frame.as_ptr()).extended_data as *mut *const u8, in_samples)
        };
        if produced < 0 {
            return Err(MediaError::Other("audio conversion failed".into()));
        }
        out.truncate(produced as usize * MIX_CHANNELS);

        if self.buf_t.is_none() {
            // First frame after a seek: line its timestamp up with the requested time.
            let pts = frame.pts().map(|p| p as f64 * self.tb - self.start).unwrap_or(0.0);
            let frame_start = (pts * MIX_RATE as f64).round() as i64;
            let target = self.skip;
            self.skip = target - frame_start;
            self.buf_t = Some(target as f64 / MIX_RATE as f64);
            if self.skip < 0 {
                // The audio starts after the target: pad with silence.
                self.buf.extend(std::iter::repeat_n(0.0, (-self.skip) as usize * MIX_CHANNELS));
                self.skip = 0;
            }
        }
        if self.skip > 0 {
            let drop = (self.skip as usize).min(out.len() / MIX_CHANNELS);
            self.skip -= drop as i64;
            self.buf.extend(&out[drop * MIX_CHANNELS..]);
        } else {
            self.buf.extend(out);
        }
        Ok(())
    }
}

/// Writes captured audio to a 32-bit float WAV, updating the header every second so a crash
/// leaves a readable file.
pub struct WavSink {
    writer: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    channels: u16,
    since_flush: usize,
    rate: u32,
    frames: u64,
}

impl WavSink {
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> Result<Self> {
        let spec = hound::WavSpec { channels, sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let writer = hound::WavWriter::create(path, spec).map_err(|e| MediaError::Other(format!("create {}: {e}", path.display())))?;
        Ok(Self { writer, channels, since_flush: 0, rate: sample_rate, frames: 0 })
    }

    pub fn write(&mut self, interleaved: &[f32]) -> Result<()> {
        for &s in interleaved {
            self.writer.write_sample(s).map_err(|e| MediaError::Other(format!("write audio: {e}")))?;
        }
        let frames = interleaved.len() / self.channels.max(1) as usize;
        self.frames += frames as u64;
        self.since_flush += frames;
        if self.since_flush >= self.rate as usize {
            self.since_flush = 0;
            self.writer.flush().map_err(|e| MediaError::Other(format!("flush audio: {e}")))?;
        }
        Ok(())
    }

    /// Writes `frames` frames of silence (to fill a gap, e.g. a device that started late).
    pub fn write_silence(&mut self, frames: usize) -> Result<()> {
        let zeros = vec![0.0f32; frames * self.channels as usize];
        self.write(&zeros)
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn finish(self) -> Result<()> {
        self.writer.finalize().map_err(|e| MediaError::Other(format!("finish audio: {e}")))
    }
}
