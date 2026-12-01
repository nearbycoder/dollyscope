//! Headless UI tests: the real app runtime driven with scripted input (Rune's headless runtime),
//! asserting on the element tree and the accessibility tree, plus PNG renders of every screen in
//! `target/ui-snapshots/`.

use std::path::{Path, PathBuf};

use rune::{App, Env, Key, KeyEvent, Mods, Runtime};

use crate::paths::Paths;
use crate::state::{Screen, SettingsTab, Ui};

/// Aborts the test process if one test runs far too long, naming it, so a hang fails CI in minutes
/// instead of running into the job timeout. Disarmed when the harness drops.
struct Watchdog(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Watchdog {
    fn arm() -> Self {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = done.clone();
        let name = std::thread::current().name().unwrap_or("a UI test").to_string();
        std::thread::spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(600);
            while std::time::Instant::now() < until {
                if flag.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            eprintln!("{name} has run for 10 minutes; aborting so the hang is visible");
            std::process::abort();
        });
        Self(done)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

struct H {
    _watchdog: Watchdog,
    rt: Runtime<Ui>,
    root: PathBuf,
    /// One renderer for the runtime's life: Rune remembers which glyphs it uploaded, so a second
    /// renderer would miss them.
    gpu: Option<(rune::render::Gpu, rune::render::Renderer, rune::render::Offscreen)>,
    _tmp: tempfile::TempDir,
}

fn harness(prep: impl FnOnce(&Path)) -> H {
    let tmp = tempfile::tempdir().unwrap();
    prep(tmp.path());
    let root = tmp.path().to_path_buf();
    let r2 = root.clone();
    let app = App::new(crate::spec()).init(move || Ui::new(Paths::under(&r2)));
    let handle = app.handle();
    let mut rt = app.headless_runtime((1320.0, 860.0), Env::new(true, 1.0));
    rt.update(move |s, _| s.handle = Some(handle));
    rt.frame(0.0);
    H { _watchdog: Watchdog::arm(), rt, root, gpu: None, _tmp: tmp }
}

fn onboarded(root: &Path) {
    let p = Paths::under(root);
    let s = model::AppSettings { onboarding_done: true, ..Default::default() };
    s.save(&p.settings_file()).unwrap();
}

impl H {
    fn frame(&mut self) {
        self.rt.frame(1.0 / 60.0);
    }
    fn settle(&mut self) {
        for _ in 0..40 {
            self.rt.frame(1.0 / 60.0);
        }
    }
    /// Whether an element keyed `key` is on screen (elements leaving in a transition don't count).
    fn has(&self, key: &str) -> bool {
        self.rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }
    fn text(&self, key: &str) -> String {
        self.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).and_then(|e| e.text).unwrap_or_default()
    }
    /// Clicks the element keyed `key`, then lets transitions finish.
    fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| {
            let keys: Vec<String> = self.rt.elements().into_iter().filter_map(|e| e.key).collect();
            panic!("no element {key}; keys: {keys:?}")
        });
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }
    fn key(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.frame();
    }
    fn type_text(&mut self, s: &str) {
        self.rt.key(KeyEvent { key: Key::Text(s.into()), mods: Mods::default() });
        self.frame();
    }
    /// Lets background jobs (spawned with `Ui::spawn`) land.
    fn wait(&mut self, what: &str, f: impl Fn(&Ui) -> bool) {
        // Generous: CI machines without a GPU composite exports on a software rasterizer.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(240);
        while std::time::Instant::now() < deadline {
            self.rt.frame(1.0 / 60.0);
            if f(&self.rt.state) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}");
    }
    /// Renders the window to `target/ui-snapshots/<name>.png`.
    fn snap(&mut self, name: &str) {
        if self.gpu.is_none() {
            match rune::render::Gpu::try_new(rune::render::Gpu::instance(), None) {
                Ok(gpu) => {
                    let renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
                    let target = rune::render::Offscreen::new(&gpu.device, 1320, 860);
                    self.gpu = Some((gpu, renderer, target));
                }
                Err(e) => {
                    // CI machines without a GPU still run every assertion; only the PNG is skipped.
                    eprintln!("no GPU, skipping snapshot {name}: {e}");
                    return;
                }
            }
        }
        let Some((gpu, renderer, target)) = self.gpu.as_mut() else { return };
        // Glyphs rasterize over a few frames: render until two frames match.
        let mut rgba = Vec::new();
        for _ in 0..12 {
            renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, target, &mut self.rt);
            let next = target.read(&gpu.device);
            let same = next == rgba;
            rgba = next;
            if same {
                break;
            }
        }
        assert!(rgba.as_chunks::<4>().0.iter().any(|p| p[0] > 40 || p[1] > 40 || p[2] > 40), "{name} drew something");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/ui-snapshots");
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 1320, 860);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgba).unwrap();
    }
}

fn signing_key() -> ed25519_dalek::SigningKey {
    let sk = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    licensing::override_public_key(Some(sk.verifying_key().to_bytes()));
    sk
}

fn test_key(email: &str) -> String {
    let sk = signing_key();
    let payload = format!(r#"{{"v":1,"p":"dollyscope","id":"lic_test0001","e":"{email}","n":"Ada","m":1,"t":1764547200,"k":"standard"}}"#);
    licensing::key::sign_for_tests(&sk, &payload)
}

/// Whether the sample project can be made here: with an OS/GPU H.264 encoder, or the Motion JPEG
/// fallback every build has (so the editor tests also run on CI machines without a GPU encoder).
fn has_encoder() -> bool {
    use media::encode::{Codec, working_encoders};
    !working_encoders(Codec::H264).is_empty() || !working_encoders(Codec::Mjpeg).is_empty()
}

/// Exports composite on the GPU; CI machines without one skip that part.
fn has_gpu() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| render::gpu::Gpu::new().is_ok())
}

#[test]
fn onboarding_walks_through_to_home() {
    let mut h = harness(|_| {});
    assert_eq!(h.rt.state.screen, Screen::Onboarding);
    assert!(h.has("onboarding-welcome"));
    h.snap("onboarding-1-welcome");
    h.click("onboarding-next");
    assert!(h.has("onboarding-permissions"));
    assert!(h.has("perm-screen") && h.has("perm-mic") && h.has("perm-input"));
    h.snap("onboarding-2-permissions");
    h.click("onboarding-next");
    assert!(h.has("onboarding-trial"));
    assert!(h.has("regular-price"), "the regular price is shown struck through");
    h.snap("onboarding-3-trial");
    h.click("onboarding-back");
    assert!(h.has("onboarding-permissions"), "back works");
    h.click("onboarding-next");
    h.click("onboarding-next");
    assert!(h.has("onboarding-ready"));
    h.click("onboarding-next");
    assert_eq!(h.rt.state.screen, Screen::Home);
    assert!(h.rt.state.settings.onboarding_done);
    let saved = model::AppSettings::load(&Paths::under(&h.root).settings_file());
    assert!(saved.onboarding_done, "onboarding completion is saved");
}

#[test]
fn home_shows_the_record_panel_and_empty_library() {
    let mut h = harness(onboarded);
    assert_eq!(h.rt.state.screen, Screen::Home);
    assert!(h.has("record-panel") && h.has("record") && h.has("library-empty"));
    assert!(h.has("badge-trial"), "a fresh install is on the trial");
    let mic = h.rt.state.settings.recording.record_mic;
    let (x, y) = {
        let els = h.rt.elements();
        let sw = els.iter().find(|e| e.role == "switch" && e.label.as_deref() == Some("Microphone")).expect("mic switch");
        (sw.rect[0] + sw.rect[2] / 2.0, sw.rect[1] + sw.rect[3] / 2.0)
    };
    h.rt.pointer_down(x, y);
    h.rt.pointer_up(x, y);
    h.frame();
    assert_eq!(h.rt.state.settings.recording.record_mic, !mic, "the switch toggles the setting");
    h.snap("home-empty");
}

#[test]
fn trial_expiry_switches_to_the_watermark_state() {
    let mut h = harness(|root| {
        onboarded(root);
        let p = Paths::under(root);
        let old = crate::license_store::now() - 15 * 86_400;
        std::fs::create_dir_all(&p.config).unwrap();
        std::fs::write(p.trial_file(), format!(r#"{{"first_run":{old},"last_seen":{old}}}"#)).unwrap();
    });
    assert_eq!(h.rt.state.ent, licensing::Entitlement::TrialExpired);
    assert!(h.rt.state.watermark());
    assert!(h.has("badge-expired"));
    h.snap("home-trial-expired");
    h.rt.update(|s, _| {
        s.screen = Screen::Settings;
        s.settings_tab = SettingsTab::License;
    });
    h.frame();
    assert!(h.has("buy-card") && h.has("license-buy") && h.has("license-enter"));
    h.snap("settings-license-expired");
}

#[test]
fn license_key_activation_and_errors() {
    let key = test_key("ada@example.com");
    let mut h = harness(onboarded);
    h.rt.update(|s, _| {
        s.screen = Screen::Settings;
        s.settings_tab = SettingsTab::License;
    });
    h.frame();
    h.click("license-enter");
    assert!(h.has("license-dialog"));
    // A bad key shows an error and leaves the trial as it was.
    h.click("license-input");
    h.type_text("DS1.garbage.key");
    h.click("license-activate");
    assert!(h.has("license-error"), "invalid keys explain themselves");
    assert!(h.text("license-error").contains("doesn't look like"), "{}", h.text("license-error"));
    h.snap("license-dialog-error");
    // A good key activates.
    h.rt.update(|s, _| s.license_field = rune::TextEdit::new(""));
    h.frame();
    h.click("license-input");
    h.type_text(&key);
    h.key(Key::Enter, Mods::default());
    assert!(h.rt.state.ent.is_licensed(), "{:?}", h.rt.state.license_error);
    assert!(!h.has("license-dialog"));
    assert!(h.has("license-card"));
    assert!(h.text("license-email").contains("a•••@example.com"));
    h.snap("settings-licensed");
    // Deactivate (to move to another computer) goes back to the trial.
    h.click("license-deactivate");
    assert!(!h.rt.state.ent.is_licensed());
    assert!(h.has("buy-card"));
}

#[test]
fn deep_link_activates_the_app() {
    let key = test_key("grace@example.com");
    let mut h = harness(onboarded);
    let link = format!("dollyscope://activate?key={}", key.replace('.', "%2E"));
    h.rt.update(move |s, tx| crate::on_open_url(s, &link, tx));
    h.frame();
    assert!(h.rt.state.ent.is_licensed());
    assert_eq!(h.rt.state.screen, Screen::Settings);
    assert_eq!(h.rt.state.settings_tab, SettingsTab::License);
    // A broken link opens the dialog with the key and an explanation.
    h.rt.update(|s, tx| {
        crate::license_store::LicenseStore::new(s.paths.clone()).deactivate();
        s.refresh_entitlement();
        crate::on_open_url(s, "dollyscope://activate?key=DS1.bogus.sig", tx);
    });
    h.frame();
    assert!(h.rt.state.license_dialog && h.rt.state.license_error.is_some());
    assert!(!h.rt.state.ent.is_licensed());
}

#[test]
fn settings_tabs_and_accessibility() {
    let mut h = harness(onboarded);
    h.click("open-settings");
    assert_eq!(h.rt.state.screen, Screen::Settings);
    for (tab, panel) in [
        ("general", "settings-general"),
        ("recording", "settings-recording"),
        ("license", "settings-license"),
        ("updates", "settings-updates"),
        ("about", "settings-about"),
    ] {
        h.click(&format!("settings-tab-{tab}"));
        assert!(h.has(panel), "{panel}");
        h.snap(&format!("settings-{tab}"));
    }
    h.key(Key::Escape, Mods::default());
    assert_eq!(h.rt.state.screen, Screen::Home);
    let a11y = h.rt.accessibility_json().to_string();
    for label in ["Record", "Settings", "Microphone", "System audio", "Show in Folder"] {
        assert!(a11y.contains(label), "accessible label {label:?} missing");
    }
}

#[test]
fn editor_keyboard_edits_undo_and_export() {
    if !has_encoder() {
        eprintln!("no H.264 encoder on this machine; skipping editor test");
        return;
    }
    let mut h = harness(onboarded);
    let lib = h.rt.state.library_dir();
    let dir = crate::fixtures::try_sample_project(&lib).expect("sample project");
    h.rt.update(move |s, _| s.open_editor(dir));
    h.frame();
    assert_eq!(h.rt.state.screen, Screen::Editor);
    assert!(h.has("preview") && h.has("timeline") && h.has("inspector") && h.has("play"));
    let ed = h.rt.state.editor.as_ref().unwrap();
    let zooms = ed.op.project.zoom.segments.len();
    assert!(zooms >= 1, "auto zoom found the clicks");
    // Z adds a zoom, C a cut, S a speed-up; ⌘Z undoes, ⇧⌘Z redoes.
    h.rt.update(|s, _| s.editor.as_mut().unwrap().seek(0.5));
    h.key(Key::Text("z".into()), Mods::default());
    assert_eq!(h.rt.state.editor.as_ref().unwrap().op.project.zoom.segments.len(), zooms + 1);
    h.key(Key::Text("c".into()), Mods::default());
    assert_eq!(h.rt.state.editor.as_ref().unwrap().op.project.timeline.cuts.len(), 1);
    let d_cut = h.rt.state.editor.as_ref().unwrap().duration();
    assert!(d_cut < 6.0 - 1.0, "the cut shortened the output: {d_cut}");
    h.key(Key::Text("s".into()), Mods::default());
    assert_eq!(h.rt.state.editor.as_ref().unwrap().op.project.timeline.speed.len(), 1);
    h.key(Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert!(h.rt.state.editor.as_ref().unwrap().op.project.timeline.speed.is_empty(), "undo");
    h.key(Key::Command('z'), Mods { cmd: true, shift: true, ..Mods::default() });
    assert_eq!(h.rt.state.editor.as_ref().unwrap().op.project.timeline.speed.len(), 1, "redo");
    h.key(Key::Backspace, Mods::default());
    assert!(h.rt.state.editor.as_ref().unwrap().op.project.timeline.speed.is_empty(), "delete the selected span");
    // Inspector tabs.
    for (tab, panel) in [
        ("tab-frame", "panel-frame"),
        ("tab-cursor", "panel-cursor"),
        ("tab-zoom", "panel-zoom"),
        ("tab-audio", "panel-audio"),
        ("tab-background", "panel-background"),
    ] {
        h.click(tab);
        assert!(h.has(panel), "{panel}");
    }
    h.click("bg-aurora");
    assert!(matches!(&h.rt.state.editor.as_ref().unwrap().op.project.background, model::Background::Preset { id } if id == "aurora"));
    h.settle();
    h.snap("editor");

    // Export a small GIF through the dialog and the (scripted) save panel.
    h.key(Key::Command('e'), Mods { cmd: true, ..Mods::default() });
    assert!(h.has("export-dialog"));
    if !has_gpu() {
        eprintln!("no GPU on this machine; skipping the export half of the editor test");
        return;
    }
    h.rt.update(|s, _| s.export.preset = crate::state::ExportPreset::Gif);
    h.frame();
    h.snap("export-dialog");
    h.click("export-go");
    assert!(h.rt.file_dialog().is_some(), "a save dialog opened");
    let out = h.root.join("out.gif");
    h.rt.resolve_file_dialog(Some(out.clone())).expect("a save dialog was open");
    h.frame();
    h.wait("the export", |s| s.export.result.is_some());
    assert!(matches!(&h.rt.state.export.result, Some(Ok(_))), "{:?}", h.rt.state.export.result.as_ref().map(|r| r.as_ref().err()));
    assert!(out.exists() && std::fs::metadata(&out).unwrap().len() > 1000);
    h.frame();
    assert!(h.has("export-done"));
    h.snap("export-done");
    // Edits were saved to disk.
    h.rt.update(|s, _| s.close_editor());
    h.frame();
    let lib = model::Library::new(h.rt.state.library_dir());
    let entry = lib.list().into_iter().next().unwrap();
    let saved = entry.dir.load_project(6.0).unwrap();
    assert_eq!(saved.timeline.cuts.len(), 1, "the cut was saved");
}

#[test]
fn export_errors_are_reported() {
    if !has_encoder() {
        return;
    }
    let mut h = harness(onboarded);
    let lib = h.rt.state.library_dir();
    let dir = crate::fixtures::try_sample_project(&lib).expect("sample project");
    h.rt.update(move |s, _| {
        s.open_editor(dir);
        s.export.open = true;
    });
    h.frame();
    // A destination that can't be written.
    h.rt.update(|s, _| crate::ui::export::start(s, PathBuf::from("/nonexistent-dir/x/out.mp4")));
    h.wait("the failed export", |s| s.export.result.is_some());
    assert!(matches!(h.rt.state.export.result, Some(Err(_))));
    h.frame();
    assert!(h.has("export-error"));
}

#[test]
fn webcam_bubble_drags_in_the_preview() {
    if !has_encoder() {
        eprintln!("no H.264 encoder on this machine; skipping");
        return;
    }
    let mut h = harness(onboarded);
    let lib = h.rt.state.library_dir();
    let dir = crate::fixtures::try_sample_project(&lib).expect("sample project");
    h.rt.update(move |s, _| {
        s.open_editor(dir);
        // Pretend the sample has a camera track (the preview isn't decoded in headless runs).
        let ed = s.editor.as_mut().unwrap();
        ed.op.meta.camera = Some(model::VideoTrackMeta {
            file: "camera.mp4".into(),
            width: 1280,
            height: 720,
            fps: 30.0,
            codec: "h264".into(),
            start_offset: 0.0,
            duration: 6.0,
            scale: 1.0,
        });
        ed.op.project.camera.show = true;
        ed.op.project.camera.size = 0.3;
        ed.op.project.camera.position = [0.8, 0.7];
    });
    h.settle();
    let preview = h.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("preview")).expect("preview");
    let [x, y, w, hgt] = preview.rect;
    let (bx, by) = (x + 0.8 * w, y + 0.7 * hgt);
    h.rt.pointer_down(bx, by);
    h.rt.pointer_move(bx - 0.2 * w, by - 0.2 * hgt);
    h.rt.pointer_move(bx - 0.4 * w, by - 0.4 * hgt);
    h.rt.pointer_up(bx - 0.4 * w, by - 0.4 * hgt);
    h.frame();
    let pos = h.rt.state.editor.as_ref().unwrap().op.project.camera.position;
    assert!((pos[0] - 0.4).abs() < 0.03 && (pos[1] - 0.3).abs() < 0.03, "bubble moved to {pos:?}");
    // A press outside the bubble doesn't move it.
    h.rt.pointer_down(x + 0.1 * w, y + 0.9 * hgt);
    h.rt.pointer_move(x + 0.3 * w, y + 0.9 * hgt);
    h.rt.pointer_up(x + 0.3 * w, y + 0.9 * hgt);
    h.frame();
    assert_eq!(h.rt.state.editor.as_ref().unwrap().op.project.camera.position, pos);
    // One undo step puts it back.
    h.key(Key::Command('z'), Mods { cmd: true, ..Mods::default() });
    assert_eq!(h.rt.state.editor.as_ref().unwrap().op.project.camera.position, [0.8, 0.7]);
}

#[test]
fn opening_a_project_folder_opens_the_editor() {
    if !has_encoder() {
        return;
    }
    let mut h = harness(onboarded);
    let lib = h.rt.state.library_dir();
    let dir = crate::fixtures::try_sample_project(&lib).expect("sample project");
    let other = h.root.join("notes.txt");
    std::fs::write(&other, "not a project").unwrap();
    let paths = vec![other, dir.path().to_path_buf()];
    h.rt.update(move |s, tx| crate::on_open_files(s, &paths, tx));
    h.settle();
    assert_eq!(h.rt.state.screen, Screen::Editor);
    assert!(h.has("timeline"));
}

/// Key of the focused element, if any.
fn focused(h: &H) -> Option<String> {
    h.rt.elements().into_iter().find(|e| e.focused && !e.exiting).and_then(|e| e.key)
}

#[test]
fn onboarding_works_with_the_keyboard_alone() {
    let mut h = harness(|_| {});
    // Tab until the primary button has focus, then Enter, through every step.
    for step in ["onboarding-permissions", "onboarding-trial", "onboarding-ready"] {
        let mut tabs = 0;
        while focused(&h).as_deref() != Some("onboarding-next") {
            h.key(Key::Tab, Mods::default());
            tabs += 1;
            assert!(tabs < 30, "Tab never reached the Next button (focus: {:?})", focused(&h));
        }
        h.key(Key::Enter, Mods::default());
        h.settle();
        assert!(h.has(step), "Enter on Next reached {step}");
    }
    for tabs in 0.. {
        if focused(&h).as_deref() == Some("onboarding-next") {
            break;
        }
        assert!(tabs < 30, "Tab never reached the last Next button (focus: {:?})", focused(&h));
        h.key(Key::Tab, Mods::default());
    }
    h.key(Key::Text(" ".into()), Mods::default());
    h.settle();
    assert_eq!(h.rt.state.screen, Screen::Home, "Space activates the focused button too");
}

#[test]
fn record_with_nothing_to_capture_explains_itself() {
    let mut h = harness(onboarded);
    // Headless runs list no displays, like a machine where capture is unavailable.
    h.rt.update(crate::recording::start_now);
    // macOS/Windows refuse at once; Linux asks the (absent) portal and fails in the background.
    h.wait("the recording attempt to end", |s| s.recording.is_none());
    h.settle();
    let toast = h.rt.state.toasts.iter().find(|t| t.kind == crate::state::ToastKind::Error).expect("an error toast explains why");
    assert!(toast.title == "Nothing to record" || toast.title == "Couldn't start recording", "{}", toast.title);
    assert!(h.rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some(toast.title.as_str())), "the toast is on screen");
    h.snap("error-nothing-to-record");
}

/// A computer without an H.264 encoder (Linux without VA-API H.264, Windows N, a VM): MP4 export
/// offers the one-time OpenH264 download from Cisco with Cisco's attribution, GIF export stays
/// available, a failed download explains itself and can be retried, and Settings shows the
/// codec with a Remove button.
#[test]
fn no_h264_encoder_offers_the_openh264_download() {
    use crate::codecs::OpenH264State;
    use crate::state::ExportPreset;
    const ATTRIBUTION: &str = "OpenH264 Video Codec provided by Cisco Systems, Inc.";
    let mut h = harness(onboarded);
    let lib = h.rt.state.library_dir();
    // Recorded as such a computer would: Motion JPEG.
    let dir = crate::fixtures::try_sample_project(&lib).expect("sample project");
    // The "download" is a local file that passes the hash checks but is no library Cisco built,
    // so it installs and then fails to load: no network, nothing loaded.
    let (src, bin) = crate::codecs::fake_download(&h.root);
    let src2 = src.clone();
    h.rt.update(move |s, _| {
        s.codecs.hardware = Some(Vec::new());
        s.codecs.openh264 = OpenH264State::Missing;
        s.codecs.local_source = Some((src2, bin));
        s.open_editor(dir);
        s.export.open = true;
        s.export.preset = ExportPreset::Original;
    });
    h.settle();
    let el = |h: &H, key: &str| h.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no element {key}"));
    assert!(h.has("codec-download-card"), "the card replaces the MP4 settings");
    assert!(!h.has("export-quality") && !h.has("export-summary"));
    assert_eq!(h.text("codec-attribution"), ATTRIBUTION);
    let download = el(&h, "codec-download");
    assert_eq!(download.role, "button");
    assert!(download.label.as_deref().is_some_and(|l| l.starts_with("Download OpenH264 (") && l.ends_with(" MB)")), "{:?}", download.label);
    assert_eq!(el(&h, "codec-license").role, "link");
    assert_eq!(el(&h, "codec-download-card").label.as_deref(), Some("H.264 codec needed"));
    assert!(!el(&h, "export-go").focusable, "Export is unavailable until there's an encoder");
    let a11y = h.rt.accessibility_json().to_string();
    for label in ["H.264 codec needed", "Cisco's license", ATTRIBUTION] {
        assert!(a11y.contains(label), "accessible text {label:?} missing");
    }
    h.snap("export-codec-card");
    // GIF needs no encoder.
    h.rt.update(|s, _| s.export.preset = ExportPreset::Gif);
    h.settle();
    assert!(!h.has("codec-download-card") && el(&h, "export-go").focusable);
    h.rt.update(|s, _| s.export.preset = ExportPreset::Web);
    h.settle();

    // The download verifies and installs, but this file won't load: an error and Try Again, and
    // nothing is left installed or turned on.
    h.click("codec-download");
    h.wait("the download to finish", |s| matches!(s.codecs.openh264, OpenH264State::Failed(_)));
    h.settle();
    assert!(h.has("codec-download-error") && h.has("codec-download-retry"), "{:?}", h.rt.state.codecs.openh264);
    assert!(h.text("codec-download-error").starts_with("Couldn't install OpenH264"), "{}", h.text("codec-download-error"));
    assert!(!media::openh264::is_installed(&h.rt.state.paths.codecs(), bin) && !media::openh264::is_active());
    h.snap("export-codec-error");
    // A corrupted download fails its checksum before anything is unpacked.
    let mut bytes = std::fs::read(&src).unwrap();
    bytes[40] ^= 0x01;
    std::fs::write(&src, &bytes).unwrap();
    h.click("codec-download-retry");
    h.wait("the retry to finish", |s| matches!(&s.codecs.openh264, OpenH264State::Failed(e) if e.contains("checksum")));
    h.settle();
    assert!(h.text("codec-download-error").contains("checksum"), "{}", h.text("codec-download-error"));

    // Once OpenH264 is installed, MP4 export is back and the dialog credits Cisco.
    h.rt.update(|s, _| s.codecs.openh264 = OpenH264State::Installed);
    h.settle();
    assert!(!h.has("codec-download-card") && h.has("export-quality") && el(&h, "export-go").focusable);
    assert!(h.has("export-openh264-note"));
    assert!(h.rt.accessibility_json().to_string().contains(&format!("H.264 by OpenH264 · {ATTRIBUTION}")));

    // Settings → Recording: what records and exports, the codec, and Remove.
    h.rt.update(|s, _| {
        s.export.open = false;
        s.screen = Screen::Settings;
        s.settings_tab = SettingsTab::Recording;
    });
    h.settle();
    assert!(h.has("encoder-status") && h.has("openh264-status"));
    assert_eq!(h.text("openh264-attribution"), ATTRIBUTION);
    let remove = el(&h, "openh264-remove");
    assert_eq!((remove.role, remove.label.as_deref()), ("button", Some("Remove OpenH264")));
    h.snap("settings-recording-openh264");
    h.click("openh264-remove");
    assert_eq!(h.rt.state.codecs.openh264, OpenH264State::Missing);
    assert!(h.has("openh264-download"), "it can be downloaded again from here");
    assert_eq!(el(&h, "openh264-download").label.as_deref(), Some("Download OpenH264"));
    h.click("settings-tab-about");
    assert!(h.text("about-openh264").starts_with(ATTRIBUTION), "{}", h.text("about-openh264"));
}

#[test]
fn update_card_shows_download_progress_and_verification() {
    let mut h = harness(onboarded);
    h.rt.update(|s, _| {
        s.screen = Screen::Settings;
        s.settings_tab = SettingsTab::Updates;
        s.update = crate::state::UpdateState::Available("1.0.1".into());
        s.update_info = Some(crate::state::UpdateInfo {
            version: "1.0.1".into(),
            notes: "Fixes.".into(),
            url: "https://example.invalid/download/".into(),
            asset: Some(licensing::UpdateAsset {
                name: "Dollyscope-1.0.1.dmg".into(),
                url: "https://example.invalid/x.dmg".into(),
                sha256: "00".repeat(32),
                size: 42 << 20,
            }),
            ..Default::default()
        });
    });
    h.settle();
    assert!(h.has("update-card"));
    assert!(h.text("update-download").is_empty() || h.has("update-download"));
    assert!(h.rt.elements().iter().any(|e| e.label.as_deref() == Some("Download (42 MB)")), "the size is on the button");
    h.snap("settings-update-available");
    h.rt.update(|s, _| s.update_info.as_mut().unwrap().progress = Some(0.4));
    h.settle();
    assert!(h.has("update-progress") && !h.has("update-download"));
    h.rt.update(|s, _| {
        let i = s.update_info.as_mut().unwrap();
        i.progress = None;
        i.error = Some("The download didn't match the signed checksum, so it was deleted.".into());
    });
    h.settle();
    assert!(h.has("update-error") && h.has("update-download"), "a failed download can be retried");
    h.rt.update(|s, _| {
        let i = s.update_info.as_mut().unwrap();
        i.error = None;
        i.file = Some(PathBuf::from("/tmp/Dollyscope-1.0.1.dmg"));
    });
    h.settle();
    assert!(h.has("update-verified") && h.has("update-open"));
}
