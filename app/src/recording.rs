//! Starting and stopping recordings: the area picker, the countdown, the recorder on a worker
//! thread, and opening the result in the editor.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use capture::{Recorder, RecordingRequest, Target};
use media::encode::Codec;
use model::{CaptureTarget, KeyDetail, Library};
use parking_lot::Mutex;
use rune::Tx;

use crate::state::{Recording, Screen, ToastKind, Ui};
use crate::ui::hud::{HudMode, set_hud};

/// Record button, tray item or global shortcut: start (via the picker/countdown) or stop.
pub fn toggle(s: &mut Ui, tx: &mut Tx) {
    if s.recording.is_some() {
        stop(s, tx);
    } else if s.countdown.is_some() {
        cancel_countdown(s);
    } else {
        begin(s, tx);
    }
}

pub fn begin(s: &mut Ui, tx: &mut Tx) {
    if s.recording.is_some() || s.countdown.is_some() {
        return;
    }
    if cfg!(target_os = "macos") && capture::permissions().screen != capture::Permission::Granted && !s.headless {
        capture::request_screen_permission();
        s.toast(
            ToastKind::Info,
            "Allow screen recording",
            "Turn on Dollyscope in System Settings → Privacy & Security → Screen & System Audio Recording, then try again.",
        );
        return;
    }
    if s.settings.recording.target == CaptureTarget::Area {
        show_pickers(s, tx);
        return;
    }
    start_countdown(s, tx);
}

fn show_pickers(s: &mut Ui, tx: &mut Tx) {
    if s.pickers.is_empty() {
        // No overlay support (headless or the platform declined): record the whole display.
        s.pending_area = None;
        start_countdown(s, tx);
        return;
    }
    if let Some(h) = &s.handle {
        h.hide();
    }
    for p in &s.pickers {
        p.update(|p, _| p.reset());
        p.show();
    }
    if let Some(first) = s.pickers.first() {
        first.request_keys();
    }
}

/// Called by a picker when the user confirms an area (display-local points).
pub fn area_chosen(s: &mut Ui, display: String, rect: [f64; 4], tx: &mut Tx) {
    for p in &s.pickers {
        p.hide();
    }
    s.pending_area = Some((display, rect));
    start_countdown(s, tx);
}

pub fn picker_cancelled(s: &mut Ui) {
    for p in &s.pickers {
        p.hide();
    }
    if let Some(h) = &s.handle {
        h.open();
    }
}

pub fn start_countdown(s: &mut Ui, tx: &mut Tx) {
    let n = s.settings.recording.countdown;
    if let Some(h) = &s.handle {
        h.hide();
    }
    if n == 0 {
        start_now(s, tx);
        return;
    }
    s.countdown = Some((std::time::Instant::now(), n));
    s.sync_tray();
    set_hud(s, HudMode::Countdown(n));
    tx.wake_after(std::time::Duration::from_millis(100));
}

pub fn cancel_countdown(s: &mut Ui) {
    s.countdown = None;
    s.pending_area = None;
    s.sync_tray();
    set_hud(s, HudMode::Hidden);
    if let Some(h) = &s.handle {
        h.open();
    }
}

/// Advances the countdown; returns true when state changed.
pub fn poll_countdown(s: &mut Ui, tx: &mut Tx) -> bool {
    let Some((at, n)) = s.countdown else { return false };
    let left = n as f64 - at.elapsed().as_secs_f64();
    if left <= 0.0 {
        s.countdown = None;
        start_now(s, tx);
        return true;
    }
    set_hud(s, HudMode::Countdown(left.ceil() as u32));
    tx.wake_after(std::time::Duration::from_millis(100));
    true
}

fn request(s: &Ui) -> Option<RecordingRequest> {
    let r = &s.settings.recording;
    let display = s.displays.first();
    let target = match r.target {
        CaptureTarget::Display => match display {
            Some(d) => Target::Display(d.id.clone()),
            // Wayland lists one "portal" display; elsewhere an empty list means capture is unavailable.
            None if cfg!(target_os = "linux") => Target::Display("portal".into()),
            None => return None,
        },
        CaptureTarget::Window => match s.windows.first() {
            Some(w) => Target::Window(w.id),
            None if cfg!(target_os = "linux") => Target::Window(0),
            None => return None,
        },
        CaptureTarget::Area => match &s.pending_area {
            Some((id, rect)) => {
                // Pickers report logical points; Windows/X11 capture in physical pixels.
                let scale = if cfg!(target_os = "macos") { 1.0 } else { s.displays.iter().find(|d| &d.id == id).map_or(1.0, |d| d.scale) };
                Target::Area { display: id.clone(), rect: rect.map(|v| v * scale) }
            }
            None => match display {
                Some(d) => Target::Display(d.id.clone()),
                None if cfg!(target_os = "linux") => Target::Display("portal".into()),
                None => return None,
            },
        },
    };
    let lib = Library::new(s.library_dir());
    let dir = lib.create_dir(&model::RecordingMeta::new_id()[..6]).ok()?;
    let title = format!("Recording {}", crate::time_label());
    Some(RecordingRequest {
        target,
        fps: r.fps,
        max_long_side: r.max_long_side,
        mic: r.record_mic.then(|| r.mic_device.clone()),
        system_audio: r.record_system_audio,
        camera: r.record_camera.then(|| r.camera_device.clone()),
        key_detail: if r.record_all_keys { KeyDetail::Full } else { KeyDetail::Shortcuts },
        codec: Codec::H264,
        dir,
        title,
    })
}

pub fn start_now(s: &mut Ui, _tx: &mut Tx) {
    let Some(req) = request(s) else {
        s.toast(ToastKind::Error, "Nothing to record", "Pick a display or window first.");
        set_hud(s, HudMode::Hidden);
        if let Some(h) = &s.handle {
            h.open();
        }
        return;
    };
    let dir = req.dir.clone();
    let slot: Arc<Mutex<Option<Recorder>>> = Arc::new(Mutex::new(None));
    let cancelled = Arc::new(AtomicBool::new(false));
    s.recording = Some(Recording {
        recorder: slot.clone(),
        cancelled: cancelled.clone(),
        status: Default::default(),
        last_hud: None,
        dir: dir.clone(),
        stopping: false,
    });
    s.sync_tray();
    set_hud(s, HudMode::Recording { elapsed: 0.0, paused: false, level: 0.0 });
    s.spawn(
        move || Recorder::start(req),
        move |s, result, tx| match result {
            Ok(rec) => {
                // If the user discarded before capture finished initializing, tear down immediately.
                if cancelled.load(Ordering::Relaxed) || s.recording.is_none() {
                    std::thread::spawn(move || rec.cancel());
                    return;
                }
                *slot.lock() = Some(rec);
                tx.wake_after(std::time::Duration::from_millis(250));
            }
            Err(e) => {
                if cancelled.load(Ordering::Relaxed) {
                    let _ = std::fs::remove_dir_all(dir.path());
                    return;
                }
                s.recording = None;
                s.sync_tray();
                let _ = std::fs::remove_dir_all(dir.path());
                set_hud(s, HudMode::Hidden);
                if let Some(h) = &s.handle {
                    h.open();
                }
                s.toast(ToastKind::Error, "Couldn't start recording", e.to_string());
            }
        },
    );
}

/// Refreshes the HUD while recording; returns true when state changed.
pub fn poll_recording(s: &mut Ui, tx: &mut Tx) -> bool {
    let Some(rec) = &mut s.recording else { return false };
    if rec.stopping {
        return false;
    }
    tx.wake_after(std::time::Duration::from_millis(250));
    let status = rec.recorder.lock().as_ref().map(|r| r.status());
    let Some(st) = status else { return false };
    let key = (st.elapsed.max(0.0) as u64, st.paused, (st.mic_level.clamp(0.0, 1.0) * 32.0).round() as u8);
    let hud_changed = rec.last_hud != Some(key);
    rec.status = st;
    if hud_changed {
        rec.last_hud = Some(key);
        let mode = HudMode::Recording { elapsed: rec.status.elapsed, paused: rec.status.paused, level: rec.status.mic_level };
        set_hud(s, mode);
    }
    false
}

pub fn pause_resume(s: &mut Ui) {
    if let Some(rec) = &s.recording
        && let Some(r) = rec.recorder.lock().as_ref()
    {
        if r.is_paused() { r.resume() } else { r.pause() }
    }
}

pub fn stop(s: &mut Ui, _tx: &mut Tx) {
    let Some(rec) = s.recording.as_mut() else { return };
    if rec.stopping {
        return;
    }
    rec.stopping = true;
    let slot = rec.recorder.clone();
    let cancelled = rec.cancelled.clone();
    set_hud(s, HudMode::Saving);
    s.spawn(
        move || {
            // The recorder may still be starting; wait briefly for it.
            for _ in 0..50 {
                if slot.lock().is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let rec = slot.lock().take();
            if rec.is_none() {
                // Signal a late-finishing `Recorder::start` to cancel and clean up instead of leaking.
                cancelled.store(true, Ordering::Relaxed);
            }
            rec.map(|r| r.stop())
        },
        |s, result, _tx| {
            let dir = s.recording.take().map(|r| r.dir);
            s.sync_tray();
            set_hud(s, HudMode::Hidden);
            if let Some(h) = &s.handle {
                h.open();
            }
            match result {
                Some(Ok(_meta)) => {
                    s.refresh_library();
                    crate::ui::home::load_thumbnails(s);
                    if let Some(d) = dir {
                        s.open_editor(d);
                    }
                    crate::notify("Recording saved", "Your recording is ready to polish.");
                }
                Some(Err(e)) => {
                    if let Some(d) = dir {
                        std::thread::spawn(move || {
                            let _ = std::fs::remove_dir_all(d.path());
                        });
                    }
                    s.toast(ToastKind::Error, "Recording failed", e.to_string());
                    s.screen = Screen::Home;
                }
                None => {
                    if let Some(d) = dir {
                        std::thread::spawn(move || {
                            let _ = std::fs::remove_dir_all(d.path());
                        });
                    }
                    s.screen = Screen::Home;
                }
            }
        },
    );
}

/// Throws the recording away.
pub fn discard(s: &mut Ui, restart: bool, tx: &mut Tx) {
    let Some(rec) = s.recording.take() else { return };
    rec.cancelled.store(true, Ordering::Relaxed);
    s.sync_tray();
    let slot = rec.recorder.clone();
    std::thread::spawn(move || {
        if let Some(r) = slot.lock().take() {
            r.cancel();
        }
        let _ = std::fs::remove_dir_all(rec.dir.path());
    });
    set_hud(s, HudMode::Hidden);
    if restart {
        start_countdown(s, tx);
    } else if let Some(h) = &s.handle {
        h.open();
    }
}
