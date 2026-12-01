//! A scripted run of the real app for smoke tests: `DOLLYSCOPE_AUTOPILOT=record=5,export=/tmp/out.mp4`
//! records the primary display for 5 s (system audio on, microphone and camera off), stops,
//! opens the result in the editor, exports it, prints a report to stderr and quits. It drives
//! the same handlers the buttons do; it never moves the pointer or clicks anything.

use std::time::Duration;

use rune::AppHandle;

use crate::state::Ui;

fn wait_for(h: &AppHandle<Ui>, what: &str, secs: u64, check: fn(&Ui) -> bool) -> bool {
    for _ in 0..(secs * 10) {
        let (tx, rx) = std::sync::mpsc::channel();
        h.update(move |s, _| {
            let _ = tx.send(check(s));
        });
        if rx.recv_timeout(Duration::from_secs(5)).unwrap_or(false) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("autopilot: timed out waiting for {what}");
    false
}

pub fn start(h: AppHandle<Ui>, spec: String) {
    let mut secs = 5u64;
    let mut export: Option<std::path::PathBuf> = None;
    for part in spec.split(',') {
        match part.split_once('=') {
            Some(("record", v)) => secs = v.parse().unwrap_or(5),
            Some(("export", v)) => export = Some(v.into()),
            _ => {}
        }
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        eprintln!("autopilot: recording the screen for {secs}s");
        h.update(|s, tx| {
            s.settings.onboarding_done = true;
            s.screen = crate::state::Screen::Home;
            let r = &mut s.settings.recording;
            r.target = model::CaptureTarget::Display;
            r.countdown = 0;
            r.record_mic = false;
            r.record_camera = false;
            r.record_system_audio = true;
            crate::recording::begin(s, tx);
        });
        if !wait_for(&h, "the recorder to start", 20, |s| s.recording.as_ref().is_some_and(|r| r.recorder.lock().is_some())) {
            h.quit();
            return;
        }
        std::thread::sleep(Duration::from_secs(secs));
        h.update(|s, _| {
            if let Some(r) = &s.recording {
                eprintln!("autopilot: status {:?}", r.status);
            }
        });
        h.update(crate::recording::stop);
        if !wait_for(&h, "the editor to open", 60, |s| s.editor.is_some()) {
            h.quit();
            return;
        }
        h.update(|s, _| {
            if let Some(ed) = &s.editor {
                eprintln!(
                    "autopilot: editor opened {} ({}×{}, {:.2}s, {} zoom segments, {} clicks, {} cursor samples, system audio: {})",
                    ed.op.dir.path().display(),
                    ed.op.meta.screen.width,
                    ed.op.meta.screen.height,
                    ed.op.meta.duration,
                    ed.op.project.zoom.segments.len(),
                    ed.op.input.clicks.len(),
                    ed.op.input.cursor.len(),
                    ed.op.meta.system_audio.is_some()
                );
            }
        });
        std::thread::sleep(Duration::from_secs(2));
        if let Some(path) = export {
            h.update(move |s, _| {
                s.export.open = true;
                crate::ui::export::start(s, path);
            });
            wait_for(&h, "the export", 300, |s| s.export.result.is_some());
            h.update(|s, _| match &s.export.result {
                Some(Ok(r)) => eprintln!(
                    "autopilot: exported {} ({} frames, {:.1} MB, {:.1}s, {})",
                    r.path.display(),
                    r.frames,
                    r.bytes as f64 / 1e6,
                    r.seconds,
                    r.encoder
                ),
                Some(Err(e)) => eprintln!("autopilot: export failed: {e}"),
                None => {}
            });
        }
        std::thread::sleep(Duration::from_secs(1));
        eprintln!("autopilot: done");
        h.quit();
    });
}
