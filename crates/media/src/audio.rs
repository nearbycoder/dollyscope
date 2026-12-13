//! Audio: a streaming, seekable reader that turns any track FFmpeg reads into 48 kHz stereo
//! floats, and a crash-tolerant WAV writer for capture.

use std::collections::VecDeque;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use ffmpeg_sys_next as sys;

use crate::ff::packet::Mut as _;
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
    out_rate: u32,
    out_channels: usize,
    swr: *mut sys::SwrContext,
    swr_in: Option<(i32, i32, u32)>,
    frame_scratch: ff::frame::Audio,
    pkt_scratch: ff::Packet,
    resample_scratch: Vec<f32>,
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

fn av_sample_format_from_i32(fmt: i32) -> Option<sys::AVSampleFormat> {
    use sys::AVSampleFormat::*;
    [
        AV_SAMPLE_FMT_U8,
        AV_SAMPLE_FMT_S16,
        AV_SAMPLE_FMT_S32,
        AV_SAMPLE_FMT_FLT,
        AV_SAMPLE_FMT_DBL,
        AV_SAMPLE_FMT_U8P,
        AV_SAMPLE_FMT_S16P,
        AV_SAMPLE_FMT_S32P,
        AV_SAMPLE_FMT_FLTP,
        AV_SAMPLE_FMT_DBLP,
        AV_SAMPLE_FMT_S64,
        AV_SAMPLE_FMT_S64P,
    ]
    .into_iter()
    .find(|&cand| cand as i32 == fmt)
}

impl AudioReader {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_format(path, MIX_RATE, MIX_CHANNELS)
    }

    /// Opens an audio file converting directly to `out_rate` Hz and `out_channels` interleaved f32
    /// samples (e.g. `16_000, 1` for anti-aliased single-pass Whisper transcription).
    pub fn open_with_format(path: &Path, out_rate: u32, out_channels: usize) -> Result<Self> {
        init();
        let out_rate = out_rate.max(8_000);
        let out_channels = out_channels.clamp(1, 2);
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
            out_rate,
            out_channels,
            swr: std::ptr::null_mut(),
            swr_in: None,
            frame_scratch: ff::frame::Audio::empty(),
            pkt_scratch: ff::Packet::empty(),
            resample_scratch: Vec::new(),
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
        let stream_ts = if self.tb > 0.0 { ((t + self.start) / self.tb).round() as i64 } else { ((t + self.start) * sys::AV_TIME_BASE as f64) as i64 };
        let stream_idx = if self.tb > 0.0 { self.stream as i32 } else { -1 };
        let max_ts = if t <= 0.0 { i64::MAX } else { stream_ts };
        let r = unsafe { sys::avformat_seek_file(self.ictx.as_mut_ptr(), stream_idx, i64::MIN, stream_ts, max_ts, 0) };
        if r < 0 {
            let r2 = unsafe { sys::avformat_seek_file(self.ictx.as_mut_ptr(), stream_idx, i64::MIN, stream_ts, i64::MAX, 0) };
            if r2 < 0 {
                return Err(MediaError::Ffmpeg { context: "seek audio".into(), source: ff::Error::from(r2) });
            }
        }
        self.dec.flush();
        // Reset resampler delay state without tearing down & recomputing polyphase filter tables.
        if !self.swr.is_null() && unsafe { sys::swr_init(self.swr) } < 0 {
            unsafe { sys::swr_free(&mut self.swr) };
            self.swr_in = None;
        }
        self.buf.clear();
        self.buf_t = None;
        self.eof = false;
        // Resolved against the first decoded frame's timestamp.
        self.skip = (t * self.out_rate as f64).round() as i64;
        Ok(())
    }

    /// Fills `out` with interleaved frames (`out_channels` per frame); returns how many frames were
    /// real audio (the rest, past the end, are silence).
    pub fn read(&mut self, out: &mut [f32]) -> Result<usize> {
        let want = out.len();
        while self.buf.len() < want && !self.eof {
            self.decode_some()?;
        }
        let n = want.min(self.buf.len());
        if n > 0 {
            let (front, back) = self.buf.as_slices();
            let first = n.min(front.len());
            out[..first].copy_from_slice(&front[..first]);
            if first < n {
                out[first..n].copy_from_slice(&back[..n - first]);
            }
            self.buf.drain(..n);
        }
        out[n..].fill(0.0);
        if let Some(t) = self.buf_t.as_mut() {
            *t += (n / self.out_channels) as f64 / self.out_rate as f64;
        }
        Ok(n / self.out_channels)
    }

    fn decode_some(&mut self) -> Result<()> {
        if self.dec.receive_frame(&mut self.frame_scratch).is_ok() {
            return self.push_scratch();
        }
        unsafe { sys::av_packet_unref(self.pkt_scratch.as_mut_ptr()) };
        match self.pkt_scratch.read(&mut self.ictx) {
            Ok(()) => {
                if self.pkt_scratch.stream() == self.stream {
                    let _ = self.dec.send_packet(&self.pkt_scratch);
                }
            }
            Err(_) => {
                self.eof = true;
                let _ = self.dec.send_eof();
                while self.dec.receive_frame(&mut self.frame_scratch).is_ok() {
                    self.push_scratch()?;
                }
                self.flush_swr();
            }
        }
        Ok(())
    }

    fn flush_swr(&mut self) {
        if self.swr.is_null() {
            return;
        }
        let delayed = unsafe { sys::swr_get_out_samples(self.swr, 0) };
        if delayed <= 0 {
            return;
        }
        let cap = delayed as usize + 32;
        let need = cap * self.out_channels;
        if self.resample_scratch.len() < need {
            self.resample_scratch.resize(need, 0.0);
        }
        let produced = unsafe {
            let out_ptr = self.resample_scratch.as_mut_ptr() as *mut u8;
            sys::swr_convert(self.swr, &out_ptr, cap as i32, std::ptr::null_mut(), 0)
        };
        if produced > 0 {
            let out_len = produced as usize * self.out_channels;
            let scratch = std::mem::take(&mut self.resample_scratch);
            self.append_samples(&scratch[..out_len], None);
            self.resample_scratch = scratch;
        }
    }

    fn append_samples(&mut self, out: &[f32], pts_sec: Option<f64>) {
        if self.buf_t.is_none() {
            let pts = pts_sec.unwrap_or(0.0);
            let frame_start = (pts * self.out_rate as f64).round() as i64;
            let target = self.skip;
            self.skip = target - frame_start;
            self.buf_t = Some(target as f64 / self.out_rate as f64);
            if self.skip < 0 {
                // Clamp silence padding against corrupt timestamps to avoid unbounded allocation.
                let max_pad = self.out_rate as i64 * 10;
                let pad_frames = (-self.skip).min(max_pad) as usize;
                self.buf.extend(std::iter::repeat_n(0.0, pad_frames * self.out_channels));
                self.skip = 0;
            }
        }
        if self.skip > 0 {
            let drop = (self.skip as usize).min(out.len() / self.out_channels);
            self.skip -= drop as i64;
            self.buf.extend(&out[drop * self.out_channels..]);
        } else {
            self.buf.extend(out);
        }
    }

    fn push_scratch(&mut self) -> Result<()> {
        let frame = &self.frame_scratch;
        let (fmt, rate) = unsafe { ((*frame.as_ptr()).format, (*frame.as_ptr()).sample_rate) };
        let channels = unsafe { (*frame.as_ptr()).ch_layout.nb_channels };
        let pts_sec = frame.pts().map(|p| p as f64 * self.tb - self.start);

        // Zero-swr fast path for native captured f32 WAVs (48 kHz mono/stereo).
        if fmt == sys::AVSampleFormat::AV_SAMPLE_FMT_FLT as i32
            && rate == self.out_rate as i32
            && (channels as usize == self.out_channels || (channels == 1 && self.out_channels == 2))
        {
            let in_samples = frame.samples();
            let raw = frame.data(0);
            let need_bytes = in_samples * channels as usize * 4;
            if raw.len() >= need_bytes {
                let out_len = in_samples * self.out_channels;
                self.resample_scratch.clear();
                self.resample_scratch.reserve(out_len);
                if channels as usize == self.out_channels {
                    for b in raw[..need_bytes].chunks_exact(4) {
                        self.resample_scratch.push(f32::from_ne_bytes([b[0], b[1], b[2], b[3]]));
                    }
                } else {
                    for b in raw[..need_bytes].chunks_exact(4) {
                        let s = f32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
                        self.resample_scratch.push(s);
                        self.resample_scratch.push(s);
                    }
                }
                let scratch = std::mem::take(&mut self.resample_scratch);
                self.append_samples(&scratch[..out_len], pts_sec);
                self.resample_scratch = scratch;
                return Ok(());
            }
        }

        let in_fmt = av_sample_format_from_i32(fmt).ok_or_else(|| MediaError::Other("unsupported audio sample format".into()))?;
        let key = (fmt, channels, rate as u32);
        if self.swr.is_null() || self.swr_in != Some(key) {
            if !self.swr.is_null() {
                unsafe { sys::swr_free(&mut self.swr) };
                self.swr_in = None;
            }
            unsafe {
                let mut out_layout: sys::AVChannelLayout = std::mem::zeroed();
                sys::av_channel_layout_default(&mut out_layout, self.out_channels as i32);
                let mut in_layout: sys::AVChannelLayout = std::mem::zeroed();
                if sys::av_channel_layout_copy(&mut in_layout, &(*frame.as_ptr()).ch_layout) < 0 || in_layout.nb_channels == 0 {
                    sys::av_channel_layout_default(&mut in_layout, channels.max(1));
                }
                let r = sys::swr_alloc_set_opts2(
                    &mut self.swr,
                    &out_layout,
                    sys::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                    self.out_rate as i32,
                    &in_layout,
                    in_fmt,
                    rate,
                    0,
                    std::ptr::null_mut(),
                );
                sys::av_channel_layout_uninit(&mut in_layout);
                sys::av_channel_layout_uninit(&mut out_layout);
                if r < 0 || sys::swr_init(self.swr) < 0 {
                    sys::swr_free(&mut self.swr);
                    return Err(MediaError::Other("can't convert this audio".into()));
                }
            }
            self.swr_in = Some(key);
        }
        let in_samples = frame.samples() as i32;
        let cap = unsafe { sys::swr_get_out_samples(self.swr, in_samples) }.max(0) as usize + 32;
        let need = cap * self.out_channels;
        if self.resample_scratch.len() < need {
            self.resample_scratch.resize(need, 0.0);
        }
        let produced = unsafe {
            let out_ptr = self.resample_scratch.as_mut_ptr() as *mut u8;
            sys::swr_convert(self.swr, &out_ptr, cap as i32, (*frame.as_ptr()).extended_data as *mut *const u8, in_samples)
        };
        if produced < 0 {
            return Err(MediaError::Other("audio conversion failed".into()));
        }
        let out_len = produced as usize * self.out_channels;
        let scratch = std::mem::take(&mut self.resample_scratch);
        self.append_samples(&scratch[..out_len], pts_sec);
        self.resample_scratch = scratch;
        Ok(())
    }
}

/// Writes captured audio to a 32-bit IEEE float WAV in bulk chunks, updating the header every
/// second so a crash leaves a readable file.
pub struct WavSink {
    writer: BufWriter<std::fs::File>,
    channels: u16,
    since_flush: usize,
    rate: u32,
    frames: u64,
    data_bytes: u64,
    finished: bool,
}

impl WavSink {
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> Result<Self> {
        let channels = channels.max(1);
        let file = std::fs::File::create(path)?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        let header = wav_header(sample_rate, channels, 0);
        writer.write_all(&header)?;
        Ok(Self { writer, channels, since_flush: 0, rate: sample_rate, frames: 0, data_bytes: 0, finished: false })
    }

    fn write_raw(&mut self, interleaved: &[f32]) -> Result<()> {
        let mut byte_buf = [0u8; 4096];
        let mut pos = 0;
        while pos < interleaved.len() {
            let take = (interleaved.len() - pos).min(byte_buf.len() / 4);
            for (i, &s) in interleaved[pos..pos + take].iter().enumerate() {
                byte_buf[i * 4..i * 4 + 4].copy_from_slice(&s.to_le_bytes());
            }
            self.writer.write_all(&byte_buf[..take * 4])?;
            pos += take;
        }
        let frames = interleaved.len() / self.channels as usize;
        self.frames += frames as u64;
        self.data_bytes += (interleaved.len() * 4) as u64;
        self.since_flush += frames;
        Ok(())
    }

    fn sync_header(&mut self) -> Result<()> {
        self.writer.flush()?;
        let data_size = self.data_bytes.min(u32::MAX as u64 - 36) as u32;
        let riff_size = data_size.saturating_add(36);
        let file = self.writer.get_mut();
        file.seek(SeekFrom::Start(4))?;
        file.write_all(&riff_size.to_le_bytes())?;
        file.seek(SeekFrom::Start(40))?;
        file.write_all(&data_size.to_le_bytes())?;
        file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    pub fn write(&mut self, interleaved: &[f32]) -> Result<()> {
        self.write_raw(interleaved)?;
        if self.since_flush >= self.rate as usize {
            self.since_flush = 0;
            self.sync_header()?;
        }
        Ok(())
    }

    /// Writes `frames` frames of silence (to fill a gap, e.g. a device that started late),
    /// flushing the WAV header once at the end rather than repeatedly inside the loop.
    pub fn write_silence(&mut self, frames: usize) -> Result<()> {
        const ZEROS: [u8; 8192] = [0u8; 8192];
        let frame_bytes = self.channels as usize * 4;
        let mut remaining_bytes = frames * frame_bytes;
        while remaining_bytes > 0 {
            let chunk = remaining_bytes.min(ZEROS.len());
            self.writer.write_all(&ZEROS[..chunk])?;
            remaining_bytes -= chunk;
        }
        self.frames += frames as u64;
        self.data_bytes += (frames * frame_bytes) as u64;
        self.since_flush += frames;
        if self.since_flush >= self.rate as usize {
            self.since_flush = 0;
            self.sync_header()?;
        }
        Ok(())
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn finish(mut self) -> Result<()> {
        self.finished = true;
        self.sync_header()
    }
}

impl Drop for WavSink {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.sync_header();
        }
    }
}

fn wav_header(sample_rate: u32, channels: u16, data_size: u32) -> [u8; 44] {
    let block_align = channels * 4;
    let byte_rate = sample_rate * block_align as u32;
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&data_size.saturating_add(36).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&3u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
    h[22..24].copy_from_slice(&channels.to_le_bytes());
    h[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    h[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    h[32..34].copy_from_slice(&block_align.to_le_bytes());
    h[34..36].copy_from_slice(&32u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_size.to_le_bytes());
    h
}
