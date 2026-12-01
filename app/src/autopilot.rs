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
    let mut window: Option<String> = None;
    for part in spec.split(',') {
        match part.split_once('=') {
            Some(("record", v)) => secs = v.parse().unwrap_or(5),
            Some(("export", v)) => export = Some(v.into()),
            Some(("window", v)) => window = Some(v.to_string()),
            _ => {}
        }
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        if let Some(ref needle) = window {
            let needle_l = needle.to_lowercase();
            let _ = wait_for(&h, "target window to appear", 15, |s| !s.windows.is_empty());
            eprintln!("autopilot: recording window matching {needle:?} for {secs}s");
            h.update(move |s, tx| {
                s.settings.onboarding_done = true;
                s.screen = crate::state::Screen::Home;
                if let Some(idx) = s.windows.iter().position(|w| w.title.to_lowercase().contains(&needle_l) || w.app.to_lowercase().contains(&needle_l)) {
                    let w = s.windows.remove(idx);
                    eprintln!("autopilot: matched window {} — {} ({}×{})", w.app, w.title, w.width, w.height);
                    s.windows.insert(0, w);
                } else {
                    eprintln!(
                        "autopilot: warning: no window matched {needle_l:?}; available: {:?}",
                        s.windows.iter().map(|w| (&w.app, &w.title)).collect::<Vec<_>>()
                    );
                }
                let r = &mut s.settings.recording;
                r.target = model::CaptureTarget::Window;
                r.countdown = 0;
                r.record_mic = false;
                r.record_camera = false;
                r.record_system_audio = false;
                r.record_all_keys = true;
                crate::recording::begin(s, tx);
            });
        } else {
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
        }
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
            if let Some(ed) = &mut s.editor {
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
        std::thread::sleep(Duration::from_secs(1));
        if let Some(path) = export {
            let is_gif = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("gif"));
            h.update(move |s, _| {
                if is_gif {
                    s.export.preset = crate::state::ExportPreset::Gif;
                    if let Some(ed) = s.editor.as_mut() {
                        ed.op.project.export.gif_width = 860;
                        ed.op.project.export.gif_fps = 12;
                        ed.op.project.keystrokes.show = true;
                        ed.op.project.background = model::Background::Preset { id: "tungsten".into() };
                        ed.comp = ed.op.composition();
                    }
                }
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
