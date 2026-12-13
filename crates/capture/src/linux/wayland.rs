//! Wayland: the xdg-desktop-portal ScreenCast interface (through ashpd) lets the user pick a
//! monitor or window and hands over a PipeWire node, which a PipeWire thread consumes. Frames
//! arrive as BGRx/BGRA (or RGBx/RGBA) in shared memory, stamped with the buffer's presentation
//! time, and the pointer position comes from the stream's cursor metadata: Wayland doesn't let
//! apps read the global pointer, so that is how the recording follows it.

use std::os::fd::OwnedFd;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use model::SourceKind;
use pipewire as pw;
use pw::buffer::Buffer;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamState};
use spa::buffer::ChunkFlags;
use spa::buffer::meta::{MetaCursor, MetaHeader, MetaHeaderFlags, MetaVideoCrop};
use spa::param::ParamType;
use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use spa::param::video::{VideoFormat, VideoInfoRaw};
use spa::pod::{ChoiceValue, Object, Pod, Property, Value};
use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Id, Rectangle, SpaTypes};

use crate::linux_logic::{self as logic, FramePacer, Image, Rect, Scaler};
use crate::{CaptureError, Display, Frame, FrameData, Geometry, Result, ScreenStream, Sink, StreamConfig, Target, clock};

/// The one display offered on Wayland: the portal's picker chooses the actual monitor.
const PORTAL_DISPLAY: &str = "portal";

/// Restore tokens from the portal (monitor, window), kept in memory for this run only, so later
/// recordings can skip the picker when the desktop allows it.
static RESTORE_TOKENS: Mutex<[Option<String>; 2]> = Mutex::new([None, None]);

/// The last monitor shared through the portal: size in device pixels and device pixels per
/// logical pixel.
static LAST_SCREEN: Mutex<Option<(f64, f64, f64)>> = Mutex::new(None);

/// Apps can't see the monitors on Wayland without the portal, so there's a single entry and the
/// portal's picker chooses. Its bounds are the last shared monitor's, in device pixels like X11's
/// (a 1920×1080 placeholder until one was shared); area targets are taken relative to them, as
/// fractions of whichever monitor the user picks.
pub(super) fn displays() -> Vec<Display> {
    let (width, height, scale) = LAST_SCREEN.lock().ok().and_then(|s| *s).unwrap_or((1920.0, 1080.0, 1.0));
    vec![Display { id: PORTAL_DISPLAY.into(), name: "Screen (chosen when recording starts)".into(), x: 0.0, y: 0.0, width, height, scale, primary: true }]
}

// ---- portal ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Monitor = 0,
    Window = 1,
}

/// A failure, as plain text so it can cross threads.
enum Failure {
    Unavailable(String),
    Failed(String),
}

impl From<Failure> for CaptureError {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Unavailable(m) => CaptureError::Unavailable(m),
            Failure::Failed(m) => CaptureError::Failed(m),
        }
    }
}

fn portal_failure(e: ashpd::Error) -> Failure {
    match e {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => Failure::Unavailable("Screen recording was cancelled.".into()),
        ashpd::Error::PortalNotFound(_) => Failure::Unavailable(
            "Screen recording on Wayland needs xdg-desktop-portal with a ScreenCast backend (xdg-desktop-portal-gnome, -kde or -wlr).".into(),
        ),
        e => Failure::Failed(format!("screen cast portal: {e}")),
    }
}

/// What the portal shared.
struct Shared {
    node_id: u32,
    fd: OwnedFd,
    /// Size in the compositor's logical coordinates (monitors).
    logical: Option<(i32, i32)>,
}

async fn open_portal(pick: Pick) -> std::result::Result<(Screencast, ashpd::desktop::Session<Screencast>, Shared), Failure> {
    // A connection of our own rather than ashpd's process-wide one: that one's reader task would
    // live on the first recording's runtime, which ends with the recording.
    let connection = ashpd::zbus::Connection::session().await.map_err(|e| Failure::Unavailable(format!("Can't reach the D-Bus session bus: {e}")))?;
    let proxy = Screencast::with_connection(connection).await.map_err(portal_failure)?;
    let wanted = match pick {
        Pick::Monitor => SourceType::MONITOR,
        Pick::Window => SourceType::WINDOW,
    };
    if let Ok(available) = proxy.available_source_types().await
        && !available.contains(wanted)
    {
        return Err(Failure::Unavailable(match pick {
            Pick::Monitor => "This desktop's screen cast portal can't share screens.".into(),
            Pick::Window => "This desktop's screen cast portal can't share single windows; record the screen instead.".into(),
        }));
    }
    // Metadata: the pointer isn't drawn into the frames but reported next to them (Dollyscope
    // draws its own). Hidden when the portal can't do that.
    let cursor = match proxy.available_cursor_modes().await {
        Ok(modes) if modes.contains(CursorMode::METADATA) => CursorMode::METADATA,
        _ => CursorMode::HIDDEN,
    };
    let session = proxy.create_session(Default::default()).await.map_err(portal_failure)?;
    let token = RESTORE_TOKENS.lock().ok().and_then(|t| t[pick as usize].clone());
    let options = SelectSourcesOptions::default()
        .set_sources(wanted)
        .set_multiple(false)
        .set_cursor_mode(cursor)
        .set_persist_mode(PersistMode::ExplicitlyRevoked)
        .set_restore_token(token.as_deref());
    proxy.select_sources(&session, options).await.map_err(portal_failure)?.response().map_err(portal_failure)?;
    let streams = proxy.start(&session, None, Default::default()).await.map_err(portal_failure)?.response().map_err(portal_failure)?;
    if let Some(t) = streams.restore_token()
        && let Ok(mut tokens) = RESTORE_TOKENS.lock()
    {
        tokens[pick as usize] = Some(t.to_string());
    }
    let stream = streams.streams().first().ok_or_else(|| Failure::Unavailable("Nothing was shared.".into()))?;
    let (node_id, logical) = (stream.pipe_wire_node_id(), stream.size());
    let fd = proxy.open_pipe_wire_remote(&session, Default::default()).await.map_err(portal_failure)?;
    Ok((proxy, session, Shared { node_id, fd, logical }))
}

/// Keeps the portal session (and the D-Bus connection serving it) alive on its own thread; the
/// screen cast ends when this is dropped.
struct PortalSession {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for PortalSession {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Asks the portal for a monitor or window. Blocks while its picker is open.
fn share(pick: Pick) -> Result<(Shared, PortalSession)> {
    let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<Shared, Failure>>();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("dollyscope-portal".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(Failure::Failed(format!("async runtime: {e}"))));
                    return;
                }
            };
            rt.block_on(async move {
                match open_portal(pick).await {
                    Ok((proxy, session, shared)) => {
                        if ready_tx.send(Ok(shared)).is_ok() {
                            // Serve the connection until the recording stops.
                            let _ = stop_rx.await;
                        }
                        let _ = session.close().await;
                        drop(proxy);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            });
        })
        .map_err(CaptureError::Io)?;
    let session = PortalSession { stop: Some(stop_tx), thread: Some(thread) };
    match ready_rx.recv() {
        Ok(Ok(shared)) => Ok((shared, session)),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err(CaptureError::Failed("the screen cast portal stopped".into())),
    }
}

// ---- PipeWire ----

enum PwEvent {
    /// The negotiated picture size.
    Format(u32, u32),
    /// The first picture arrived (the output size is fixed).
    Picture,
    Failed(String),
}

#[derive(Debug, Clone, Copy)]
struct Format {
    width: u32,
    height: u32,
    /// RGBx/RGBA rather than BGRx/BGRA.
    swap_rb: bool,
}

/// The metadata of one buffer.
struct Meta {
    pts: Option<i64>,
    corrupted: bool,
    crop: Option<Rect>,
    cursor: Option<(i32, i32)>,
}

impl Meta {
    fn read(b: &Buffer<'_>) -> Self {
        let header = b.find_meta::<MetaHeader>();
        let crop = b.find_meta::<MetaVideoCrop>().map(MetaVideoCrop::meta_region).filter(|r| r.is_valid()).map(|r| {
            let (p, s) = (r.position(), r.size());
            Rect::new(p.x, p.y, s.width, s.height)
        });
        // An id of 0 means no pointer on this stream (e.g. it's on another monitor).
        let cursor = b.find_meta::<MetaCursor>().filter(|c| c.is_valid()).map(|c| {
            let p = c.position();
            (p.x, p.y)
        });
        Meta { pts: header.map(MetaHeader::pts), corrupted: header.is_some_and(|h| h.flags().contains(MetaHeaderFlags::CORRUPTED)), crop, cursor }
    }
}

/// Whether a buffer carries a picture (cursor-only updates come with an empty chunk).
fn has_picture(b: &mut Buffer<'_>) -> bool {
    b.datas_mut().first().is_some_and(|d| !d.as_raw().chunk.is_null() && d.chunk().size() > 0 && !d.chunk().flags().contains(ChunkFlags::CORRUPTED))
}

/// The stream listener's state, on the PipeWire thread.
struct PwState {
    sink: Arc<dyn Sink>,
    events: mpsc::Sender<PwEvent>,
    area: [f64; 4],
    max_long: u32,
    /// Output size: fixed by the first picture (or by `start_screen` when none comes in time).
    out: Arc<OnceLock<(u32, u32)>>,
    format: Option<Format>,
    pacer: FramePacer,
    scaler: Scaler,
    canvas: Vec<u8>,
    /// The producer's crop region of the last picture (cursor-only buffers may not repeat it).
    crop: Option<Rect>,
    announced: bool,
    streaming: bool,
    failed: bool,
    warned: bool,
}

impl PwState {
    fn fail(&mut self, message: String) {
        if std::mem::replace(&mut self.failed, true) {
            return;
        }
        // Before the first picture `start_screen` may still be waiting for the stream.
        if self.announced {
            self.sink.error(message);
        } else if let Err(mpsc::SendError(PwEvent::Failed(message))) = self.events.send(PwEvent::Failed(message)) {
            self.sink.error(message);
        }
    }

    fn on_state(&mut self, new: StreamState) {
        match new {
            StreamState::Error(e) => self.fail(format!("The screen stream failed: {e}")),
            StreamState::Unconnected if self.streaming => self.fail("The screen share ended.".into()),
            StreamState::Streaming => self.streaming = true,
            _ => {}
        }
    }

    fn on_param(&mut self, stream: &Stream, id: u32, param: Option<&Pod>) {
        let Some(param) = param else { return };
        if id != ParamType::Format.as_raw() {
            return;
        }
        let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param) else { return };
        if media_type != MediaType::Video || media_subtype != MediaSubtype::Raw {
            return;
        }
        let mut info = VideoInfoRaw::new();
        if info.parse(param).is_err() {
            return;
        }
        let f = info.format();
        let swap_rb = if f == VideoFormat::BGRx || f == VideoFormat::BGRA {
            false
        } else if f == VideoFormat::RGBx || f == VideoFormat::RGBA {
            true
        } else {
            self.fail(format!("The screen stream uses an unsupported pixel format ({f:?})."));
            return;
        };
        let size = info.size();
        self.format = Some(Format { width: size.width, height: size.height, swap_rb });
        let _ = self.events.send(PwEvent::Format(size.width, size.height));
        // Shared-memory buffers, and the metadata read below.
        match stream_params() {
            Ok(pods) => {
                let mut params: Vec<&Pod> = pods.iter().filter_map(|b| Pod::from_bytes(b)).collect();
                if let Err(e) = stream.update_params(&mut params) {
                    log::warn!("PipeWire: can't set buffer parameters: {e}");
                }
            }
            Err(e) => log::warn!("{e}"),
        }
    }

    fn on_process(&mut self, stream: &Stream) {
        // Drain the queue: every buffer's pointer position counts, only the newest picture is
        // recorded (older ones go back to the stream as they're dropped).
        let mut newest = None;
        while let Some(mut buffer) = stream.dequeue_buffer() {
            let meta = Meta::read(&buffer);
            let t = logic::buffer_time(meta.pts, clock::now());
            let picture = !meta.corrupted && has_picture(&mut buffer);
            if picture {
                self.crop = meta.crop;
            }
            if let Some(pos) = meta.cursor {
                self.on_cursor(pos, meta.crop.or(self.crop), t);
            }
            if picture {
                newest = Some((buffer, meta.crop, t));
            }
        }
        if let Some((mut buffer, crop, t)) = newest {
            self.on_picture(&mut buffer, crop, t);
        }
    }

    fn on_cursor(&mut self, pos: (i32, i32), crop: Option<Rect>, t: f64) {
        let (Some(f), Some(&out)) = (self.format, self.out.get()) else { return };
        if let Some(view) = logic::buffer_view((f.width, f.height), crop, self.area, out) {
            let (x, y) = logic::cursor_in_output(pos, &view);
            self.sink.cursor(t, x, y);
        }
    }

    fn on_picture(&mut self, b: &mut Buffer<'_>, crop: Option<Rect>, t: f64) {
        let Some(f) = self.format else { return };
        if self.announced && !self.sink.is_accepting() {
            return;
        }
        if !self.pacer.take(t) {
            return;
        }
        let whole = Rect::new(0, 0, f.width, f.height);
        let content = crop.and_then(|c| c.intersect(&whole)).unwrap_or(whole);
        let out = *self.out.get_or_init(|| logic::area_output((content.w, content.h), self.area, self.max_long));
        if !self.announced {
            self.announced = true;
            let _ = self.events.send(PwEvent::Picture);
        }
        if !self.sink.is_accepting() {
            return;
        }
        let Some(view) = logic::buffer_view((f.width, f.height), crop, self.area, out) else { return };
        let Some(d) = b.datas_mut().first_mut() else { return };
        let (offset, size, stride) = {
            let c = d.chunk();
            (c.offset() as usize, c.size() as usize, c.stride())
        };
        let stride = usize::try_from(stride).ok().filter(|&s| s > 0).unwrap_or(f.width as usize * 4);
        let kind = d.type_();
        let Some(bytes) = d.data() else {
            if !std::mem::replace(&mut self.warned, true) {
                self.sink.error(format!("The screen stream sent buffers this app can't read ({kind:?})."));
            }
            return;
        };
        let src = view.src;
        let start = (src.y as usize).checked_mul(stride).and_then(|v| v.checked_add(src.x as usize * 4)).and_then(|v| v.checked_add(offset));
        let end = offset.saturating_add(size).min(bytes.len());
        let Some(px) = start.and_then(|s| bytes.get(s..end)) else { return };
        if !logic::fits(px.len(), src.w, src.h, stride) {
            return;
        }
        let p = view.placement;
        if p.direct && !f.swap_rb {
            self.sink.frame(Frame { time: t, width: out.0, height: out.1, data: FrameData::Bgra { data: px, stride } });
        } else if logic::compose(&mut self.scaler, &Image { data: px, width: src.w, height: src.h, stride }, &p, &mut self.canvas, out.0, out.1, f.swap_rb) {
            self.sink.frame(Frame { time: t, width: out.0, height: out.1, data: FrameData::Bgra { data: &self.canvas, stride: out.0 as usize * 4 } });
        }
    }
}

fn serialize(value: Value) -> std::result::Result<Vec<u8>, String> {
    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
        .map(|(cursor, _)| cursor.into_inner())
        .map_err(|e| format!("PipeWire: can't build stream parameters ({e:?})"))
}

/// The formats we take: raw 32-bit RGB in either channel order, any size, up to `fps`.
fn format_pod(fps: u32) -> std::result::Result<Vec<u8>, String> {
    serialize(Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: vec![
            spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
            spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
            spa::pod::property!(
                FormatProperties::VideoFormat,
                Choice,
                Enum,
                Id,
                VideoFormat::BGRx,
                VideoFormat::BGRx,
                VideoFormat::BGRA,
                VideoFormat::RGBx,
                VideoFormat::RGBA
            ),
            spa::pod::property!(
                FormatProperties::VideoSize,
                Choice,
                Range,
                Rectangle,
                Rectangle { width: 1920, height: 1080 },
                Rectangle { width: 1, height: 1 },
                Rectangle { width: 16384, height: 16384 }
            ),
            spa::pod::property!(
                FormatProperties::VideoFramerate,
                Choice,
                Range,
                Fraction,
                Fraction { num: fps, denom: 1 },
                Fraction { num: 0, denom: 1 },
                Fraction { num: 360, denom: 1 }
            ),
        ],
    }))
}

/// Buffer and metadata parameters, sent once the format is known: memory we can map (MemFd or
/// MemPtr, not DMA-BUF, which would need a GPU import), the header (timestamps), the crop region
/// and cursor metadata (with room for a bitmap, which producers expect).
fn stream_params() -> std::result::Result<Vec<Vec<u8>>, String> {
    use spa::sys;
    let meta = |ty: u32, size: Value| {
        Value::Object(Object {
            type_: SpaTypes::ObjectParamMeta.as_raw(),
            id: ParamType::Meta.as_raw(),
            properties: vec![Property::new(sys::SPA_PARAM_META_type, Value::Id(Id(ty))), Property::new(sys::SPA_PARAM_META_size, size)],
        })
    };
    let cursor_size = |w, h| logic::cursor_meta_size(std::mem::size_of::<sys::spa_meta_cursor>(), std::mem::size_of::<sys::spa_meta_bitmap>(), w, h);
    let cursor_range = ChoiceEnum::Range { default: cursor_size(64, 64), min: cursor_size(1, 1), max: cursor_size(1024, 1024) };
    let mappable = (1i32 << sys::SPA_DATA_MemFd) | (1i32 << sys::SPA_DATA_MemPtr);
    [
        Value::Object(Object {
            type_: SpaTypes::ObjectParamBuffers.as_raw(),
            id: ParamType::Buffers.as_raw(),
            properties: vec![Property::new(sys::SPA_PARAM_BUFFERS_dataType, Value::Int(mappable))],
        }),
        meta(sys::SPA_META_Header, Value::Int(std::mem::size_of::<sys::spa_meta_header>() as i32)),
        meta(sys::SPA_META_VideoCrop, Value::Int(std::mem::size_of::<sys::spa_meta_region>() as i32)),
        meta(sys::SPA_META_Cursor, Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), cursor_range)))),
    ]
    .into_iter()
    .map(serialize)
    .collect()
}

/// Runs the stream until a message on `stop`.
fn run(fd: OwnedFd, node_id: u32, fps: u32, state: PwState, stop: pw::channel::Receiver<()>) -> std::result::Result<(), String> {
    super::init_pipewire();
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("PipeWire: {e}"))?;
    let context = pw::context::ContextBox::new(mainloop.loop_(), None).map_err(|e| format!("PipeWire: {e}"))?;
    let core = context.connect_fd(fd, None).map_err(|e| format!("PipeWire: can't connect to the portal's remote: {e}"))?;
    let props = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    };
    let stream = pw::stream::StreamBox::new(&core, "dollyscope-screen", props).map_err(|e| format!("PipeWire: {e}"))?;
    let listener = stream
        .add_local_listener_with_user_data(state)
        .state_changed(|_, st, _, new| st.on_state(new))
        .param_changed(|stream, st, id, param| st.on_param(stream, id, param))
        .process(|stream, st| st.on_process(stream))
        .register()
        .map_err(|e| format!("PipeWire: {e}"))?;
    let format = format_pod(fps)?;
    let format = Pod::from_bytes(&format).ok_or_else(|| "PipeWire: bad format parameters".to_string())?;
    stream
        .connect(Direction::Input, Some(node_id), StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut [format])
        .map_err(|e| format!("PipeWire: can't connect to the screen stream: {e}"))?;
    let weak = mainloop.downgrade();
    let _stop = stop.attach(mainloop.loop_(), move |()| {
        if let Some(mainloop) = weak.upgrade() {
            mainloop.quit();
        }
    });
    mainloop.run();
    // Unhook the callbacks first so disconnecting isn't reported as the share ending.
    drop(listener);
    let _ = stream.disconnect();
    Ok(())
}

/// The PipeWire thread; stopped (and joined) when dropped.
struct PwThread {
    stop: Option<pw::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl PwThread {
    fn halt(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PwThread {
    fn drop(&mut self) {
        self.halt();
    }
}

struct WaylandStream {
    size: (u32, u32),
    geometry: Arc<Mutex<Geometry>>,
    kind: SourceKind,
    scale: f64,
    // Fields drop in order: PipeWire first, then the portal session.
    pw: PwThread,
    _session: PortalSession,
}

impl ScreenStream for WaylandStream {
    fn size(&self) -> (u32, u32) {
        self.size
    }
    /// Unused on Wayland (no global pointer to map): positions arrive in video pixels through
    /// [`Sink::cursor`].
    fn geometry(&self) -> Arc<Mutex<Geometry>> {
        self.geometry.clone()
    }
    fn describe(&self) -> SourceKind {
        self.kind.clone()
    }
    fn display_scale(&self) -> f64 {
        self.scale
    }
    fn clicks_observable(&self) -> bool {
        false
    }
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.pw.halt();
        Ok(())
    }
}

/// Shares a monitor (display and area targets) or window through the portal and starts the
/// PipeWire stream. Blocks while the portal's picker is open.
pub(super) fn start_screen(cfg: &StreamConfig, sink: Arc<dyn Sink>) -> Result<Box<dyn ScreenStream>> {
    let (pick, area, kind) = match &cfg.target {
        Target::Display(_) => (Pick::Monitor, logic::FULL_AREA, SourceKind::Display { name: "Screen".into() }),
        Target::Area { rect, .. } => {
            // Relative to the size `displays()` reports for the portal's screen.
            let bounds = displays().first().map_or((1920.0, 1080.0), |d| (d.width, d.height));
            let area = logic::area_fractions(*rect, bounds).ok_or_else(|| CaptureError::Unavailable("The selected area is empty.".into()))?;
            (Pick::Monitor, area, SourceKind::Area { display: "Screen".into() })
        }
        Target::Window(_) => (Pick::Window, logic::FULL_AREA, SourceKind::Window { app: "Window".into(), title: String::new() }),
    };
    let (shared, session) = share(pick)?;
    let (events_tx, events) = mpsc::channel();
    let out_cell = Arc::new(OnceLock::new());
    let fps = cfg.fps.clamp(1, 240);
    let state = PwState {
        sink,
        events: events_tx.clone(),
        area,
        max_long: cfg.max_long_side,
        out: out_cell.clone(),
        format: None,
        pacer: FramePacer::new(fps),
        scaler: Scaler::default(),
        canvas: Vec::new(),
        crop: None,
        announced: false,
        streaming: false,
        failed: false,
        warned: false,
    };
    let (stop_tx, stop_rx) = pw::channel::channel::<()>();
    let (node_id, fd) = (shared.node_id, shared.fd);
    let thread = std::thread::Builder::new()
        .name("dollyscope-pipewire".into())
        .spawn(move || {
            if let Err(e) = run(fd, node_id, fps, state, stop_rx) {
                let _ = events_tx.send(PwEvent::Failed(e));
            }
        })
        .map_err(CaptureError::Io)?;
    let pw = PwThread { stop: Some(stop_tx), thread: Some(thread) };
    // Wait for the format, then the first picture, which fixes the output size. A still screen
    // may send nothing for a while: then go by the format.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut format = None;
    loop {
        let wait = if format.is_some() { Duration::from_secs(3) } else { deadline.saturating_duration_since(Instant::now()) };
        match events.recv_timeout(wait) {
            Ok(PwEvent::Format(w, h)) => format = Some((w, h)),
            Ok(PwEvent::Picture) => break,
            Ok(PwEvent::Failed(e)) => return Err(CaptureError::Failed(e)),
            Err(_) if format.is_some() => break,
            Err(_) => return Err(CaptureError::Failed("The screen stream didn't start.".into())),
        }
    }
    let (fw, fh) = format.unwrap_or((0, 0));
    let out = *out_cell.get_or_init(|| logic::area_output((fw.max(1), fh.max(1)), area, cfg.max_long_side));
    // Device pixels per logical pixel: the stream's pixel width over the monitor's logical width.
    let scale = match (pick, shared.logical) {
        (Pick::Monitor, Some((lw, lh))) if lw > 0 && lh > 0 && fw > 0 && fh > 0 => {
            let s = fw as f64 / lw as f64;
            if let Ok(mut last) = LAST_SCREEN.lock() {
                *last = Some((fw as f64, fh as f64, s));
            }
            s
        }
        _ => 1.0,
    };
    let geometry = Arc::new(Mutex::new(Geometry { origin_x: 0.0, origin_y: 0.0, scale_x: 1.0, scale_y: 1.0 }));
    Ok(Box::new(WaylandStream { size: out, geometry, kind, scale, pw, _session: session }))
}
