//! Screen capture with Windows.Graphics.Capture, used directly through the `windows` crate. A
//! worker thread owns the D3D11 device, the capture item, its free-threaded frame pool and the
//! session; the pool's FrameArrived event only wakes that thread. Each kept frame is copied on
//! the GPU (cropped, for an area) into a CPU-readable staging texture and handed to the sink as
//! BGRA: straight from the mapped texture when it already is the output size, else scaled on
//! the CPU.
//!
//! Dollyscope's own windows never show up: Rune marks them `WDA_EXCLUDEFROMCAPTURE`, which
//! Windows.Graphics.Capture honours. The OS cursor is left out (Dollyscope draws its own), and
//! system audio comes from the recorder's WASAPI loopback, so `StreamConfig::system_audio` isn't
//! used here.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::thread::JoinHandle;
use std::time::Duration;

use ::windows::Foundation::Metadata::ApiInformation;
use ::windows::Foundation::TypedEventHandler;
use ::windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem, GraphicsCaptureSession,
};
use ::windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use ::windows::Graphics::DirectX::DirectXPixelFormat;
use ::windows::Graphics::SizeInt32;
use ::windows::Win32::Foundation::{E_FAIL, HMODULE, HWND};
use ::windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use ::windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use ::windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use ::windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, IDXGIDevice};
use ::windows::Win32::Graphics::Gdi::HMONITOR;
use ::windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use ::windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use ::windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use ::windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
use ::windows::core::{HSTRING, IInspectable, Interface};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, select};
use model::SourceKind;

use super::{DpiScope, desktop};
use crate::win_logic::{Bgra, Composer, Pacer, Region, area_region, fit, frame_time, letterbox_geometry};
use crate::{CaptureError, Frame, FrameData, Geometry, Result, ScreenStream, Sink, StreamConfig, Target, clock};

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
/// Frame pool buffers: one being read while the next is captured.
const BUFFERS: i32 = 2;

/// What to capture. Handles travel as numbers: they aren't `Send`.
#[derive(Debug, Clone, Copy)]
enum Source {
    /// A monitor (its HMONITOR and desktop top-left), whole or cropped to an area of it.
    Monitor { handle: usize, origin: (i32, i32), crop: Option<Region> },
    /// A top-level window (its HWND).
    Window { hwnd: usize },
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    source: Source,
    fps: u32,
    max_long_side: u32,
}

/// What the worker reports once frames are on their way.
struct Ready {
    size: (u32, u32),
    geometry: Geometry,
}

pub fn start_screen(cfg: &StreamConfig, sink: Arc<dyn Sink>) -> Result<Box<dyn ScreenStream>> {
    let (source, kind, scale) = {
        let _dpi = DpiScope::per_monitor();
        resolve(&cfg.target)?
    };
    let plan = Plan { source, fps: cfg.fps, max_long_side: cfg.max_long_side };
    // Window capture: the size of the window's picture in the latest frame, for the tracker.
    let content = Arc::new(AtomicU64::new(0));
    let (ready_tx, ready_rx) = bounded(1);
    let (stop_tx, stop_rx) = bounded::<()>(1);
    let worker = {
        let content = content.clone();
        std::thread::Builder::new().name("dollyscope-screen".into()).spawn(move || run(plan, sink, ready_tx, stop_rx, content))?
    };
    let ready = match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(ready)) => ready,
        Ok(Err(e)) => {
            drop(stop_tx);
            let _ = worker.join();
            return Err(e);
        }
        Err(_) => {
            // The worker stops as soon as it sees the stop sender gone; don't wait for it here.
            drop(stop_tx);
            return Err(CaptureError::Failed("screen capture didn't start".into()));
        }
    };
    let mut stream =
        Box::new(WinStream { size: ready.size, geometry: Arc::new(Mutex::new(ready.geometry)), kind, scale, worker: Some((stop_tx, worker)), tracker: None });
    if let Source::Window { hwnd } = source {
        // On failure `stream` is dropped, which stops the capture.
        stream.tracker = Some(spawn_tracker(hwnd, ready.size, content, stream.geometry.clone())?);
    }
    Ok(stream)
}

/// What to capture for `target`, how to describe it, and the display scale there. Called with a
/// [`DpiScope`] held.
fn resolve(target: &Target) -> Result<(Source, SourceKind, f64)> {
    let no_display = || CaptureError::Unavailable("no display".into());
    match target {
        Target::Display(id) => {
            let m = desktop::find_monitor(id).ok_or_else(no_display)?;
            Ok((Source::Monitor { handle: m.handle, origin: (m.x, m.y), crop: None }, SourceKind::Display { name: m.name }, m.scale))
        }
        Target::Area { display, rect } => {
            let m = desktop::find_monitor(display).ok_or_else(no_display)?;
            let crop = area_region(m.width, m.height, *rect).ok_or_else(|| CaptureError::Unavailable("The selected area is too small to record.".into()))?;
            Ok((Source::Monitor { handle: m.handle, origin: (m.x, m.y), crop: Some(crop) }, SourceKind::Area { display: m.name }, m.scale))
        }
        Target::Window(id) => {
            let hwnd = HWND(*id as usize as *mut c_void);
            // SAFETY (both calls): any handle value is accepted.
            if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                return Err(CaptureError::Unavailable("that window closed".into()));
            }
            if unsafe { IsIconic(hwnd) }.as_bool() {
                return Err(CaptureError::Unavailable("That window is minimized. Restore it, then start recording.".into()));
            }
            let (app, title) = desktop::window_labels(hwnd);
            Ok((Source::Window { hwnd: *id as usize }, SourceKind::Window { app, title }, desktop::window_scale(hwnd)))
        }
    }
}

// ---- the running stream ----

struct WinStream {
    size: (u32, u32),
    geometry: Arc<Mutex<Geometry>>,
    kind: SourceKind,
    scale: f64,
    /// Each thread stops when its sender is dropped.
    worker: Option<(Sender<()>, JoinHandle<()>)>,
    tracker: Option<(Sender<()>, JoinHandle<()>)>,
}

impl WinStream {
    fn shutdown(&mut self) -> Result<()> {
        if let Some((stop, thread)) = self.tracker.take() {
            drop(stop);
            let _ = thread.join();
        }
        if let Some((stop, thread)) = self.worker.take() {
            drop(stop);
            thread.join().map_err(|_| CaptureError::Failed("the screen capture thread crashed".into()))?;
        }
        Ok(())
    }
}

impl Drop for WinStream {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

impl ScreenStream for WinStream {
    fn size(&self) -> (u32, u32) {
        self.size
    }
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
        true
    }
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.shutdown()
    }
}

fn pack(w: u32, h: u32) -> u64 {
    ((w as u64) << 32) | h as u64
}

fn unpack(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

/// The mapping for a window's `content_w`×`content_h` picture fitted into an `out` frame, placed
/// where the window is now.
fn window_geometry(hwnd: usize, content_w: u32, content_h: u32, out: (u32, u32)) -> Option<Geometry> {
    let r = desktop::window_bounds(HWND(hwnd as *mut c_void))?;
    Some(letterbox_geometry(r.left as f64, r.top as f64, content_w, content_h, out.0, out.1))
}

/// Follows a captured window as it moves or changes size, like the macOS tracker.
fn spawn_tracker(hwnd: usize, out: (u32, u32), content: Arc<AtomicU64>, geometry: Arc<Mutex<Geometry>>) -> std::io::Result<(Sender<()>, JoinHandle<()>)> {
    let (stop_tx, stop_rx) = bounded::<()>(1);
    let thread = std::thread::Builder::new().name("dollyscope-window-tracker".into()).spawn(move || {
        let _dpi = DpiScope::per_monitor();
        // Polls every 100 ms until the stream drops its sender.
        while let Err(RecvTimeoutError::Timeout) = stop_rx.recv_timeout(Duration::from_millis(100)) {
            // SAFETY: any handle value is accepted. A minimized window keeps its last mapping.
            if unsafe { IsIconic(HWND(hwnd as *mut c_void)) }.as_bool() {
                continue;
            }
            let (w, h) = unpack(content.load(Ordering::Relaxed));
            if let Some(g) = window_geometry(hwnd, w, h, out)
                && let Ok(mut lock) = geometry.lock()
            {
                *lock = g;
            }
        }
    })?;
    Ok((stop_tx, thread))
}

// ---- the worker ----

fn run(plan: Plan, sink: Arc<dyn Sink>, ready: Sender<Result<Ready>>, stop: Receiver<()>, content: Arc<AtomicU64>) {
    let _dpi = DpiScope::per_monitor();
    // SAFETY: joins this thread to the multithreaded apartment; balanced below.
    let winrt = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    {
        let (frames_tx, frames_rx) = bounded::<()>(1);
        let (closed_tx, closed_rx) = bounded::<()>(1);
        match Capture::open(plan, frames_tx, closed_tx, content) {
            Ok((mut capture, r)) => {
                let _ = ready.send(Ok(r));
                loop {
                    select! {
                        // A message or the stream dropping its sender.
                        recv(stop) -> _ => break,
                        recv(frames_rx) -> msg => match msg {
                            Ok(()) => {
                                if capture.drain(&*sink) {
                                    break;
                                }
                            }
                            Err(_) => break,
                        },
                        recv(closed_rx) -> msg => match msg {
                            Ok(()) => sink.error(capture.closed_message().into()),
                            Err(_) => break,
                        },
                    }
                }
            }
            Err(e) => {
                let _ = ready.send(Err(e));
            }
        }
    }
    if winrt {
        // SAFETY: balances RoInitialize; this thread's WinRT objects are all released by now.
        unsafe { RoUninitialize() };
    }
}

fn failed(what: &'static str) -> impl Fn(::windows::core::Error) -> CaptureError {
    move |e| CaptureError::Failed(format!("{what}: {e}"))
}

struct Capture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_token: Option<i64>,
    closed_token: Option<i64>,
    pool_size: SizeInt32,
    /// Two alternating staging textures to avoid driver resource-hazard stalls between `Unmap`
    /// and the next `CopySubresourceRegion`.
    staging: Option<([ID3D11Texture2D; 2], u32, u32)>,
    staging_idx: usize,
    source: Source,
    size: (u32, u32),
    pacer: Pacer,
    composer: Composer,
    content: Arc<AtomicU64>,
    reported: bool,
}

impl Capture {
    fn open(plan: Plan, frames: Sender<()>, closed: Sender<()>, content: Arc<AtomicU64>) -> Result<(Capture, Ready)> {
        // Free-threaded frame pools and HWND/HMONITOR capture items came with Windows 10 1903
        // (UniversalApiContract 8); IsSupported alone already says yes on 1803.
        let contract = ApiInformation::IsApiContractPresentByMajor(&HSTRING::from("Windows.Foundation.UniversalApiContract"), 8).unwrap_or(false);
        if !contract || !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(CaptureError::Unavailable("Screen recording needs Windows 10 version 1903 or later.".into()));
        }
        let (device, context) = create_device()?;
        let winrt_device = winrt_device(&device).map_err(failed("Direct3D device"))?;
        let item = capture_item(plan.source).map_err(failed("capture item"))?;
        let item_size = item.Size().map_err(failed("capture item"))?;
        let (iw, ih) = (item_size.Width.max(0) as u32, item_size.Height.max(0) as u32);
        let region = match plan.source {
            Source::Monitor { crop: Some(crop), .. } => crop.clip(iw, ih),
            _ => Region::full(iw, ih).clip(iw, ih),
        }
        .ok_or_else(|| CaptureError::Unavailable("There's nothing to record there.".into()))?;
        let size = fit(region.w as f64, region.h as f64, plan.max_long_side);
        let geometry = match plan.source {
            Source::Monitor { origin, .. } => {
                letterbox_geometry((origin.0 as i64 + region.x as i64) as f64, (origin.1 as i64 + region.y as i64) as f64, region.w, region.h, size.0, size.1)
            }
            Source::Window { hwnd } => {
                content.store(pack(region.w, region.h), Ordering::Relaxed);
                window_geometry(hwnd, region.w, region.h, size).unwrap_or_else(|| letterbox_geometry(0.0, 0.0, region.w, region.h, size.0, size.1))
            }
        };

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt_device, PIXEL_FORMAT, BUFFERS, item_size).map_err(failed("frame pool"))?;
        let session = pool.CreateCaptureSession(&item).map_err(failed("capture session"))?;
        let mut capture = Capture {
            device,
            context,
            winrt_device,
            item,
            pool,
            session,
            frame_token: None,
            closed_token: None,
            pool_size: item_size,
            staging: None,
            staging_idx: 0,
            source: plan.source,
            size,
            pacer: Pacer::new(plan.fps),
            composer: Composer::default(),
            content,
            reported: false,
        };
        // From here on, dropping `capture` unregisters and closes everything.
        configure(&capture.session);
        let on_frame = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
            let _ = frames.try_send(());
            Ok(())
        });
        capture.frame_token = Some(capture.pool.FrameArrived(&on_frame).map_err(failed("frame events"))?);
        let on_closed = TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
            let _ = closed.try_send(());
            Ok(())
        });
        capture.closed_token = capture.item.Closed(&on_closed).ok();
        capture.session.StartCapture().map_err(failed("start"))?;
        Ok((capture, Ready { size, geometry }))
    }

    fn closed_message(&self) -> &'static str {
        match self.source {
            Source::Window { .. } => "The window being recorded was closed.",
            Source::Monitor { .. } => "The display being recorded was disconnected.",
        }
    }

    /// Handles the newest frame in the pool; older ones go straight back to it. Returns true on a
    /// fatal GPU device removal/reset so the worker exits cleanly instead of spinning.
    fn drain(&mut self, sink: &dyn Sink) -> bool {
        let mut newest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        let Some(frame) = newest else { return false };
        if let Err(e) = self.process(frame, sink) {
            let fatal = matches!(e.code(), DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET);
            if !self.reported {
                self.reported = true;
                sink.error(format!("screen capture: {e}"));
            }
            return fatal;
        }
        false
    }

    fn process(&mut self, frame: Direct3D11CaptureFrame, sink: &dyn Sink) -> ::windows::core::Result<()> {
        // SystemRelativeTime is QueryPerformanceCounter time in 100 ns ticks: clock::now's clock.
        let time = frame_time(frame.SystemRelativeTime()?.Duration, clock::now());
        let content = frame.ContentSize()?;
        let result = if sink.is_accepting() && self.pacer.admit(time) { self.deliver(&frame, content, time, sink) } else { Ok(()) };
        // Release the frame before recreating the pool (WGC requires no outstanding frames when
        // Recreate swaps the swap chain).
        drop(frame);
        if (content.Width, content.Height) != (self.pool_size.Width, self.pool_size.Height) && content.Width > 0 && content.Height > 0 {
            self.pool.Recreate(&self.winrt_device, PIXEL_FORMAT, BUFFERS, content)?;
            self.pool_size = content;
        }
        result
    }

    fn deliver(&mut self, frame: &Direct3D11CaptureFrame, content: SizeInt32, time: f64, sink: &dyn Sink) -> ::windows::core::Result<()> {
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: a COM query for the surface's D3D11 texture.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: fills `desc`.
        unsafe { texture.GetDesc(&mut desc) };
        // The picture is the content size, within the buffer (smaller than it, or cut off by it,
        // until the pool catches up with a resize).
        let (w, h) = ((content.Width.max(0) as u32).min(desc.Width), (content.Height.max(0) as u32).min(desc.Height));
        let region = match self.source {
            Source::Monitor { crop: Some(crop), .. } => crop.clip(w, h),
            _ => Region::full(w, h).clip(w, h),
        };
        let Some(region) = region else { return Ok(()) };
        if let Source::Window { .. } = self.source {
            self.content.store(pack(region.w, region.h), Ordering::Relaxed);
        }
        let staging = self.staging(region.w, region.h)?;
        let crop = D3D11_BOX { left: region.x, top: region.y, front: 0, right: region.x + region.w, bottom: region.y + region.h, back: 1 };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: both textures are alive and BGRA, the box lies inside the source and matches the
        // staging texture's size, and Map waits for the copy to land.
        unsafe {
            self.context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&crop as *const D3D11_BOX));
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped as *mut D3D11_MAPPED_SUBRESOURCE))?;
        }
        let (rw, rh) = (region.w as usize, region.h as usize);
        let pitch = mapped.RowPitch as usize;
        if !mapped.pData.is_null() && pitch >= rw * 4 {
            // SAFETY: while mapped, pData points at the staging texture's `rh` rows, `pitch` bytes
            // apart; the slice ends with the last row's pixels and is dropped before Unmap.
            let data = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * (rh - 1) + rw * 4) };
            let (ow, oh) = self.size;
            if (region.w, region.h) == (ow, oh) {
                sink.frame(Frame { time, width: ow, height: oh, data: FrameData::Bgra { data, stride: pitch } });
            } else if let Some(pixels) = self.composer.compose(Bgra { data, stride: pitch, width: rw, height: rh }, ow as usize, oh as usize) {
                sink.frame(Frame { time, width: ow, height: oh, data: FrameData::Bgra { data: pixels, stride: ow as usize * 4 } });
            }
        }
        // SAFETY: mapped above; nothing refers to its memory any more.
        unsafe { self.context.Unmap(&staging, 0) };
        Ok(())
    }

    /// Next CPU-readable texture in the double-buffered staging pair, `w`×`h`, reused while the size holds.
    fn staging(&mut self, w: u32, h: u32) -> ::windows::core::Result<ID3D11Texture2D> {
        if let Some((pair, sw, sh)) = &self.staging
            && (*sw, *sh) == (w, h)
        {
            let idx = self.staging_idx;
            self.staging_idx ^= 1;
            return Ok(pair[idx].clone());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let make = || -> ::windows::core::Result<ID3D11Texture2D> {
            let mut texture = None;
            // SAFETY: `desc` describes a plain CPU-readable texture; the out-parameter receives it.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }?;
            texture.ok_or_else(|| ::windows::core::Error::from(E_FAIL))
        };
        let pair = [make()?, make()?];
        self.staging_idx = 1;
        let first = pair[0].clone();
        self.staging = Some((pair, w, h));
        Ok(first)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(token) = self.frame_token.take() {
            let _ = self.pool.RemoveFrameArrived(token);
        }
        if let Some(token) = self.closed_token.take() {
            let _ = self.item.RemoveClosed(token);
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// A hardware D3D11 device (WARP if there is none) with BGRA support, as capture requires.
fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut error = None;
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let (mut device, mut context) = (None, None);
        // SAFETY: out-parameters for the new device and its immediate context.
        let created = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        match (created, device, context) {
            (Ok(()), Some(device), Some(context)) => {
                // The capture runtime creates the pool's buffers on this device from its own
                // threads: serialize the immediate context against that.
                if let Ok(mt) = context.cast::<ID3D11Multithread>() {
                    // SAFETY: a flag on the device's lock.
                    let _ = unsafe { mt.SetMultithreadProtected(true) };
                }
                return Ok((device, context));
            }
            (Err(e), ..) => error = Some(e),
            _ => {}
        }
    }
    Err(CaptureError::Failed(match error {
        Some(e) => format!("no Direct3D 11 device: {e}"),
        None => "no Direct3D 11 device".into(),
    }))
}

/// The WinRT wrapper of a D3D11 device that Windows.Graphics.Capture takes.
fn winrt_device(device: &ID3D11Device) -> ::windows::core::Result<IDirect3DDevice> {
    let dxgi: IDXGIDevice = device.cast()?;
    // SAFETY: wraps a live DXGI device.
    let inspectable: IInspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?;
    inspectable.cast()
}

fn capture_item(source: Source) -> ::windows::core::Result<GraphicsCaptureItem> {
    let interop = ::windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // SAFETY: the handles named a live monitor or window moments ago; a stale one makes the call
    // fail rather than misbehave.
    unsafe {
        match source {
            Source::Monitor { handle, .. } => interop.CreateForMonitor(HMONITOR(handle as *mut c_void)),
            Source::Window { hwnd } => interop.CreateForWindow(HWND(hwnd as *mut c_void)),
        }
    }
}

/// No OS cursor in the frames (Dollyscope draws its own) and, on Windows 11, no yellow capture
/// border. Both are newer than capture itself, so failures are ignored: the cursor setting needs
/// Windows 10 2004, and older versions just show the cursor (or the border).
fn configure(session: &GraphicsCaptureSession) {
    let _ = session.SetIsCursorCaptureEnabled(false);
    request_borderless_access();
    let _ = session.SetIsBorderRequired(false);
}

/// Windows honours `IsBorderRequired = false` once borderless capture was requested (OBS does
/// the same). Asked once per process, waiting at most two seconds for the answer.
fn request_borderless_access() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Ok(request) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) else { return };
        let (tx, rx) = bounded::<()>(1);
        let waiting = request.when(move |_| {
            let _ = tx.send(());
        });
        if waiting.is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
    });
}
