//! System audio on Linux: what the default output plays, captured from its PipeWire monitor
//! (`stream.capture.sink`). PulseAudio apps play through PipeWire too under pipewire-pulse, and
//! none of it depends on the display server, so this works the same in X11 and Wayland sessions.
//! The stream runs its own PipeWire main loop on its own thread, apart from the screen cast's.

// The recorder (mic.rs) is the only user.
#![cfg_attr(not(feature = "recorder"), allow(dead_code))]

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::Receiver;
use pipewire as pw;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamState};
use spa::param::ParamType;
use spa::param::audio::{AudioFormat, AudioInfoRaw};
use spa::param::format::{MediaSubtype, MediaType};
use spa::pod::{Object, Pod, Value};
use spa::utils::{Direction, SpaTypes};

use crate::linux_logic as logic;
use crate::{CaptureError, Result, clock};

/// What we ask for; PipeWire converts whatever the output plays to it.
const RATE: u32 = 48_000;
const CHANNELS: u32 = 2;

/// Receives interleaved samples (`channels` per frame, see [`SystemAudio`]), the capture-clock
/// time of their first frame, and their peak level (0–1).
pub(crate) type OnAudio = Box<dyn FnMut(Vec<f32>, f64, f32) + Send>;

/// A running capture of the default output. Stops (and joins its thread) when dropped.
pub(crate) struct SystemAudio {
    pub rate: u32,
    pub channels: u16,
    stop: Option<pw::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

enum Event {
    /// The negotiated rate and the channel count delivered (1 or 2).
    Format(u32, u16),
    Failed(String),
}

impl SystemAudio {
    /// Connects to PipeWire and starts capturing; returns once the stream is linked to the default
    /// output and its format is known.
    pub(crate) fn start(pool_rx: Receiver<Vec<f32>>, on_audio: OnAudio) -> Result<Self> {
        let (events_tx, events) = mpsc::channel();
        let (stop_tx, stop_rx) = pw::channel::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("dollyscope-pipewire-audio".into())
            .spawn(move || {
                if let Err(e) = run(pool_rx, on_audio, events_tx.clone(), stop_rx) {
                    let _ = events_tx.send(Event::Failed(e));
                }
            })
            .map_err(CaptureError::Io)?;
        // Dropping `capture` on an error path stops the thread. Linking takes well under a second
        // when a session manager runs; this only bounds the wait when none does.
        let mut capture = SystemAudio { rate: RATE, channels: CHANNELS as u16, stop: Some(stop_tx), thread: Some(thread) };
        match events.recv_timeout(Duration::from_secs(3)) {
            Ok(Event::Format(rate, channels)) => {
                (capture.rate, capture.channels) = (rate, channels);
                Ok(capture)
            }
            Ok(Event::Failed(e)) => Err(CaptureError::Unavailable(format!("system audio needs PipeWire: {e}"))),
            Err(_) => Err(CaptureError::Unavailable(
                "system audio needs PipeWire: no audio output was linked to the recording (is a session manager such as WirePlumber running?)".into(),
            )),
        }
    }
}

impl Drop for SystemAudio {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The stream listener's state, on the PipeWire thread.
struct State {
    pool_rx: Receiver<Vec<f32>>,
    on_audio: OnAudio,
    events: mpsc::Sender<Event>,
    /// Negotiated rate and channel count.
    format: Option<(u32, u32)>,
    /// What the recording gets, fixed by the first format: rate and channels (1 or 2).
    out: Option<(u32, u16)>,
    streaming: bool,
    failed: bool,
}

impl State {
    fn fail(&mut self, message: String) {
        if std::mem::replace(&mut self.failed, true) {
            return;
        }
        // Before the format is known `start` is still waiting; after that, only the log can tell.
        if self.out.is_some() {
            log::warn!("system audio: {message}");
        } else {
            let _ = self.events.send(Event::Failed(message));
        }
    }

    fn on_state(&mut self, new: StreamState) {
        match new {
            StreamState::Error(e) => self.fail(format!("the stream failed: {e}")),
            StreamState::Unconnected if self.streaming => log::warn!("system audio: the PipeWire stream disconnected"),
            StreamState::Streaming => self.streaming = true,
            _ => {}
        }
    }

    fn on_param(&mut self, id: u32, param: Option<&Pod>) {
        let Some(param) = param else { return };
        if id != ParamType::Format.as_raw() {
            return;
        }
        let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param) else { return };
        if media_type != MediaType::Audio || media_subtype != MediaSubtype::Raw {
            return;
        }
        let mut info = AudioInfoRaw::new();
        if info.parse(param).is_err() {
            return;
        }
        if info.format() != AudioFormat::F32LE {
            self.fail(format!("unexpected sample format {:?}", info.format()));
            return;
        }
        let (rate, channels) = (info.rate(), info.channels());
        if rate == 0 || channels == 0 {
            self.fail("the stream has no rate or channels".into());
            return;
        }
        self.format = Some((rate, channels));
        match self.out {
            None => {
                let out = (rate, channels.min(2) as u16);
                self.out = Some(out);
                let _ = self.events.send(Event::Format(out.0, out.1));
            }
            Some((out_rate, _)) if out_rate != rate => {
                log::warn!("system audio: the output changed to {rate} Hz (recording at {out_rate} Hz); skipping it until it's back");
            }
            Some(_) => {}
        }
    }

    fn on_process(&mut self, stream: &Stream) {
        let (Some((rate, channels)), Some((out_rate, out_channels))) = (self.format, self.out) else {
            // Not negotiated yet: give the buffers back.
            while stream.dequeue_buffer().is_some() {}
            return;
        };
        // Everything queued is recorded (audio can't skip buffers) and stamped as one batch that
        // ends now. Reuse pooled buffers to avoid per-callback heap allocation on the RT thread.
        let mut samples = self.pool_rx.try_recv().unwrap_or_else(|_| Vec::with_capacity(4096));
        samples.clear();
        let mut peak = 0.0f32;
        while let Some(mut buffer) = stream.dequeue_buffer() {
            let Some(d) = buffer.datas_mut().first_mut() else { continue };
            if d.as_raw().chunk.is_null() {
                continue;
            }
            let (offset, size) = {
                let c = d.chunk();
                (c.offset() as usize, c.size() as usize)
            };
            let Some(bytes) = d.data() else { continue };
            let end = offset.saturating_add(size).min(bytes.len());
            if rate == out_rate
                && let Some(bytes) = bytes.get(offset..end)
            {
                let p = logic::remix_f32le_into(bytes, channels as usize, out_channels as usize, &mut samples);
                peak = peak.max(p);
            }
        }
        let frames = samples.len() / out_channels.max(1) as usize;
        if frames > 0 {
            let first = logic::first_frame_time(clock::now(), frames, out_rate);
            (self.on_audio)(samples, first, peak);
        }
    }
}

/// F32LE, 48 kHz, stereo (front left/right).
fn format_pod() -> std::result::Result<Vec<u8>, String> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(RATE);
    info.set_channels(CHANNELS);
    let mut position = [0; spa::sys::SPA_AUDIO_MAX_CHANNELS as usize];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let format = Object { type_: SpaTypes::ObjectParamFormat.as_raw(), id: ParamType::EnumFormat.as_raw(), properties: info.into() };
    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(format))
        .map(|(cursor, _)| cursor.into_inner())
        .map_err(|e| format!("can't build the audio format ({e:?})"))
}

/// Runs the capture until a message on `stop`.
fn run(pool_rx: Receiver<Vec<f32>>, on_audio: OnAudio, events: mpsc::Sender<Event>, stop: pw::channel::Receiver<()>) -> std::result::Result<(), String> {
    super::init_pipewire();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("can't create a main loop ({e})"))?;
    let context = pw::context::ContextBox::new(mainloop.loop_(), None).map_err(|e| format!("can't create a context ({e})"))?;
    let core = context.connect(None).map_err(|e| format!("it isn't running or can't be reached ({e})"))?;
    // Capture the sink's monitor: the session manager links this to the default output (and
    // follows it when the person switches outputs).
    let props = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::STREAM_CAPTURE_SINK => "true",
        *pw::keys::NODE_NAME => "dollyscope-system-audio",
        *pw::keys::NODE_DESCRIPTION => "Dollyscope system audio",
    };
    let stream = pw::stream::StreamBox::new(&core, "dollyscope-system-audio", props).map_err(|e| format!("can't create a stream ({e})"))?;
    let state = State { pool_rx, on_audio, events, format: None, out: None, streaming: false, failed: false };
    let listener = stream
        .add_local_listener_with_user_data(state)
        .state_changed(|_, st, _, new| st.on_state(new))
        .param_changed(|_, st, id, param| st.on_param(id, param))
        .process(|stream, st| st.on_process(stream))
        .register()
        .map_err(|e| format!("can't listen to the stream ({e})"))?;
    let format = format_pod()?;
    let format = Pod::from_bytes(&format).ok_or_else(|| "bad audio format parameters".to_string())?;
    stream
        .connect(Direction::Input, None, StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut [format])
        .map_err(|e| format!("can't connect the capture stream ({e})"))?;
    let weak = mainloop.downgrade();
    let _stop = stop.attach(mainloop.loop_(), move |()| {
        if let Some(mainloop) = weak.upgrade() {
            mainloop.quit();
        }
    });
    mainloop.run();
    // Unhook the callbacks before disconnecting, then let the last samples' sender go.
    drop(listener);
    let _ = stream.disconnect();
    Ok(())
}
