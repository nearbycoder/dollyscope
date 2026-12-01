//! Dollyscope: record your screen; get a polished demo.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autopilot;
mod captioning;
mod codecs;
mod desktop_integration;
mod fixtures;
mod license_store;
mod paths;
mod recording;
mod state;
mod theme;
mod ui;
mod updater;

use std::sync::{Arc, Mutex};

use rune::{App, AppSpec, KeyEvent, MenuItem, OverlayOptions, OverlaySpec, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx};

use crate::state::{Screen, SettingsTab, ToastKind, Ui};

pub const APP_ID: &str = "com.dollyscope.app";

/// "Nov 30 21.10"-style label for new recording titles.
pub fn time_label() -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    now.format(time::macros::format_description!("[month repr:short] [day padding:none], [hour]:[minute]")).unwrap_or_default()
}

/// Posts a system notification unless Dollyscope is in front.
pub fn notify(title: &str, body: &str) {
    if rune_notify::available() && !rune_notify::app_focused() {
        rune_notify::post(&rune_notify::Notification::new(format!("n-{}", std::process::id()), title).body(body));
    }
}

fn init() -> Ui {
    Ui::new(paths::Paths::system())
}

fn setup(s: &mut Ui, waker: rune::Waker) {
    s.images = Some(rune::ImageCache::new(waker));
    ui::home::load_thumbnails(s);
}

fn poll(s: &mut Ui, clock: f64, tx: &mut Tx) -> bool {
    s.clock = clock;
    let mut changed = s.apply_jobs(tx);
    changed |= recording::poll_countdown(s, tx);
    changed |= recording::poll_recording(s, tx);
    if s.toasts.iter().any(|t| t.until <= clock) {
        s.toasts.retain(|t| t.until > clock);
        changed = true;
    }
    if let Some(min) = s.toasts.iter().map(|t| t.until).reduce(f64::min) {
        tx.wake_after(std::time::Duration::from_secs_f64((min - clock).max(0.05)));
    }
    let watermark = s.watermark();
    if let Some(ed) = s.editor.as_mut() {
        if let Some(pb) = &ed.playback {
            ed.playhead = pb.now();
            if pb.finished() {
                ed.playback = None;
            }
            tx.wake_after(std::time::Duration::from_millis(16));
            changed = true;
        }
        ed.request_preview(watermark);
        if ed.dirty_since.is_some() {
            ed.save_if_idle();
            tx.wake_after(std::time::Duration::from_millis(400));
        }
    }
    if let Some(p) = &s.export.progress
        && s.export.result.is_none()
    {
        let _ = p;
        tx.wake_after(std::time::Duration::from_millis(100));
        changed = true;
    }
    if s.images.is_some() && s.library.iter().any(|e| e.has_thumbnail && !s.thumbs.contains_key(e.dir.path())) {
        ui::home::load_thumbnails(s);
        changed = true;
    }
    changed
}

fn on_key(s: &mut Ui, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match &ev.key {
        rune::Key::Command(',') => {
            s.screen = Screen::Settings;
            return true;
        }
        rune::Key::Command('n') if s.screen != Screen::Editor => {
            recording::begin(s, tx);
            return true;
        }
        _ => {}
    }
    if s.screen == Screen::Editor && ui::editor::on_key(s, ev, tx) {
        return true;
    }
    if matches!(ev.key, rune::Key::Escape) {
        if s.license_dialog {
            s.license_dialog = false;
            return true;
        }
        if s.screen == Screen::Settings {
            s.screen = if s.editor.is_some() { Screen::Editor } else { Screen::Home };
            return true;
        }
    }
    false
}

/// `dollyscope://activate?key=…` from the purchase success page (or an email).
pub fn on_open_url(s: &mut Ui, url: &str, tx: &mut Tx) {
    let Some(rest) = url.strip_prefix("dollyscope://") else { return };
    if rest.starts_with("activate") {
        let key = rest.split_once("key=").map(|(_, k)| k.split('&').next().unwrap_or(k)).unwrap_or("");
        let key = licensing::key::normalize(&format!("dollyscope://activate?key={key}"));
        s.screen = Screen::Settings;
        s.settings_tab = SettingsTab::License;
        ui::activate_key(s, &key, tx);
        if s.license_error.is_some() {
            s.license_field = rune::TextEdit::new(&key);
            s.license_dialog = true;
        }
        if let Some(h) = &s.handle {
            h.open();
        }
    }
}

/// A `.dollyscope` project opened from the file manager (or dropped on the Dock icon) opens in the
/// editor; anything else is ignored.
pub fn on_open_files(s: &mut Ui, paths: &[std::path::PathBuf], _tx: &mut Tx) {
    let Some(path) =
        paths.iter().find(|p| p.is_dir() && p.extension().is_some_and(|e| e == model::library::BUNDLE_EXT) && p.join(model::library::RECORDING_FILE).exists())
    else {
        return;
    };
    if s.recording.is_some() {
        s.toast(ToastKind::Info, "Recording in progress", "Stop the recording to open another project.");
        return;
    }
    s.open_editor(model::ProjectDir(path.clone()));
    if let Some(h) = &s.handle {
        h.open();
    }
}

fn tray_icon() -> TrayIcon {
    // The brand mark drawn at 2× for a 22 pt menu bar, as a template image macOS tints.
    const N: u32 = 44;
    let mut px = vec![0u8; (N * N * 4) as usize];
    let c = (N as f32 - 1.0) / 2.0;
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 - c, y as f32 - c);
            // Rounded frame.
            let (hx, hy, r) = (17.0f32, 14.0f32, 7.0f32);
            let qx = fx.abs() - (hx - r);
            let qy = fy.abs() - (hy - r);
            let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
            let frame = (1.6 - d.abs()).clamp(0.0, 1.0);
            let lens = (6.5 - (fx * fx + fy * fy).sqrt()).clamp(0.0, 1.0);
            let dot = (2.2 - ((fx - 10.0).powi(2) + (fy + 7.5).powi(2)).sqrt()).clamp(0.0, 1.0);
            let a = frame.max(lens).max(dot);
            let i = ((y * N + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[0, 0, 0, (a * 255.0) as u8]);
        }
    }
    TrayIcon::rgba(N, N, px).template(true)
}

fn tray_menu(recording: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("record", if recording { "Stop Recording" } else { "Start Recording" }),
        TrayItem::action("open", "Open Dollyscope"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Dollyscope"),
    ]
}

fn menu_items() -> Vec<MenuItem<Ui>> {
    vec![
        MenuItem::about("About Dollyscope", |s: &mut Ui, _| {
            s.screen = Screen::Settings;
            s.settings_tab = SettingsTab::About;
        })
        .id("about"),
        MenuItem::new("Settings…", |s: &mut Ui, _| s.screen = Screen::Settings).id("settings").key_equivalent("cmd+,".parse().expect("chord")),
        MenuItem::new("Check for Updates…", |s: &mut Ui, _| crate::updater::check(s, true)).id("check-updates"),
        MenuItem::new("Enter License Key…", |s: &mut Ui, _| {
            s.license_dialog = true;
            s.license_error = None;
        })
        .id("enter-license"),
        MenuItem::new("New Recording", |s: &mut Ui, tx| recording::begin(s, tx))
            .id("new-recording")
            .menu("File")
            .key_equivalent("cmd+n".parse().expect("chord")),
        MenuItem::new("Export…", |s: &mut Ui, _| {
            if s.editor.is_some() {
                s.export.open = true;
            }
        })
        .id("export")
        .menu("File")
        .key_equivalent("cmd+e".parse().expect("chord")),
    ]
}

pub const SCENES: &[(&str, fn(&mut Ui))] = &[
    ("onboarding", |s| {
        s.screen = Screen::Onboarding;
        s.onboarding_step = 0;
    }),
    ("onboarding-permissions", |s| {
        s.screen = Screen::Onboarding;
        s.onboarding_step = 1;
    }),
    ("onboarding-trial", |s| {
        s.screen = Screen::Onboarding;
        s.onboarding_step = 2;
    }),
    ("home", |s| s.screen = Screen::Home),
    ("trial-expired", |s| {
        s.screen = Screen::Home;
        s.ent = licensing::Entitlement::TrialExpired;
    }),
    ("settings-license", |s| {
        s.screen = Screen::Settings;
        s.settings_tab = SettingsTab::License;
    }),
    ("license-dialog", |s| {
        s.screen = Screen::Settings;
        s.settings_tab = SettingsTab::License;
        s.license_dialog = true;
        s.license_field = rune::TextEdit::new("DS1.not-a-real-key");
        s.license_error = Some("This license key isn't valid (its signature doesn't match).".into());
    }),
    ("toast", |s| s.toast(ToastKind::Success, "Export finished", "Demo.mp4 is ready.")),
    ("editor", |s| open_sample(s, 2.4, crate::state::Tab::Background)),
    ("editor-frame", |s| open_sample(s, 0.5, crate::state::Tab::Frame)),
    ("editor-cursor", |s| open_sample(s, 2.05, crate::state::Tab::Cursor)),
    ("editor-zoom", |s| {
        open_sample(s, 2.4, crate::state::Tab::Zoom);
        if let Some(ed) = s.editor.as_mut() {
            ed.selected = ed.op.project.zoom.segments.first().map(|z| crate::state::Sel::Zoom(z.id));
        }
    }),
    ("editor-captions", |s| open_sample(s, 3.0, crate::state::Tab::Overlays)),
    ("export", |s| {
        open_sample(s, 2.4, crate::state::Tab::Background);
        s.export.open = true;
    }),
];

/// Opens the bundled sample project (made on first use) at `t` with `tab` showing.
fn open_sample(s: &mut Ui, t: f64, tab: crate::state::Tab) {
    let dir = std::env::var_os("DOLLYSCOPE_SCENE_PROJECT").map(|p| model::ProjectDir(p.into())).or_else(|| fixtures::sample_project(&s.library_dir()));
    let Some(dir) = dir else { return };
    s.refresh_library();
    s.open_editor(dir);
    let wm = s.watermark();
    if let Some(ed) = s.editor.as_mut() {
        ed.playhead = t.min(ed.duration());
        ed.tab = tab;
        ed.preview_px = (1880, 1060);
        ed.render_now(wm);
    }
}

pub fn spec() -> AppSpec<Ui> {
    AppSpec {
        scenes: SCENES,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        min_size: Some((980.0, 660.0)),
        ..AppSpec::new("Dollyscope", (1320.0, 860.0), init, ui::view)
    }
}

#[cfg(test)]
mod tests;

fn self_test(report: Option<std::path::PathBuf>) -> i32 {
    media::init();
    let h264 = media::encode::working_encoders(media::encode::Codec::H264);
    let hevc = media::encode::working_encoders(media::encode::Codec::Hevc);
    let gpu = render::gpu::Gpu::new().map(|g| format!("{} ({:?})", g.info.name, g.info.backend)).unwrap_or_else(|e| format!("none ({e})"));
    let text = format!(
        "Dollyscope {}\nFFmpeg {}\nH.264 encoders: {:?}\nHEVC encoders: {:?}\nGPU: {}\nlicense keys: {}\n",
        env!("CARGO_PKG_VERSION"),
        media::ffmpeg_version(),
        h264,
        hevc,
        gpu,
        if licensing::production_keys() { "production" } else { "test" },
    );
    print!("{text}");
    if let Some(path) = report
        && std::fs::write(&path, &text).is_err()
    {
        return 2;
    }
    0
}

fn cli_activate(input: &str) -> i32 {
    let key = licensing::key::normalize(input);
    let store = license_store::LicenseStore::new(paths::Paths::system());
    match store.activate(&key) {
        Ok(lic) => {
            println!("Activated Dollyscope for {} (license {}).", lic.email, lic.id);
            0
        }
        Err(e) => {
            eprintln!("Couldn't activate: {e}");
            1
        }
    }
}

fn main() {
    let _ = env_logger_init();
    // `dollyscope --self-test <report-file>`: load the bundled libraries and report, then exit.
    // Installers are smoke-tested with it in CI (a GUI build on Windows has no console, hence the file).
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--self-test") {
        std::process::exit(self_test(args.get(2).map(std::path::PathBuf::from)));
    }
    // `dollyscope --activate <key or dollyscope://activate link>`: the deep link's code path without
    // the UI, for scripted installs and the end-to-end purchase test.
    if args.get(1).map(String::as_str) == Some("--activate") {
        std::process::exit(cli_activate(args.get(2).map(String::as_str).unwrap_or("")));
    }
    // `dollyscope --check-update [as-version]`: the update check without the UI. Verifies the newest
    // release's signed manifest and says whether it's newer than this (or the given) version.
    if args.get(1).map(String::as_str) == Some("--check-update") {
        let current = args.get(2).cloned().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
        std::process::exit(match updater::fetch_newest(&current) {
            Ok(Some(m)) => {
                let asset = m.asset_for_this_platform();
                println!("Newest release: {} ({}), manifest signature verified.", m.version, m.date);
                println!("Installer for this computer: {}", asset.map_or("none".into(), |a| format!("{} ({} bytes, sha256 {})", a.url, a.size, a.sha256)));
                println!("{}", if m.is_newer_than(&current) { format!("An update from {current} is available.") } else { format!("{current} is up to date.") });
                0
            }
            Ok(None) => {
                println!("No release with a signed manifest yet.");
                0
            }
            Err(e) => {
                eprintln!("Update check failed: {e}");
                1
            }
        });
    }
    if args.get(1).map(String::as_str) == Some("--version") {
        println!("Dollyscope {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    rune::url_schemes(["dollyscope"]);
    if !rune::single_instance(APP_ID) {
        return;
    }
    desktop_integration::integrate();
    #[cfg(target_os = "macos")]
    rune_mac::launch();
    let _ = rune_notify::register(&rune_notify::Identity::new(APP_ID, "Dollyscope"));
    rune::prewarm_gpu();

    rune::run_windows(|displays| {
        let mut app = App::new(spec())
            .app_id(APP_ID)
            .keep_running()
            .on_open_url(on_open_url)
            .on_open_files(on_open_files)
            .global_shortcut("mod+shift+2", |s: &mut Ui, tx: &mut Tx| recording::toggle(s, tx));
        for item in menu_items() {
            app = app.menu_item(item);
        }
        let handle = app.handle();

        let hud = app.overlay(
            OverlaySpec { margin: 14.0, interactive: true, ..OverlaySpec::new("Dollyscope recording", (480.0, 60.0), ui::hud::view) }
                .options(OverlayOptions { exclude_from_capture: true, ..Default::default() }),
            ui::hud::Hud { app: Some(handle.clone()), ..Default::default() },
        );
        let mut pickers = Vec::new();
        for d in displays {
            let target = d.id.clone().map_or(rune::DisplayTarget::Primary, rune::DisplayTarget::Id);
            // Matched to a capture display by origin (same global coordinate space) when used.
            let mut picker = ui::hud::Picker::new(d.native_bounds());
            picker.app = Some(handle.clone());
            let ov = app.overlay(
                OverlaySpec { interactive: true, ..OverlaySpec::new("Dollyscope area", (800.0, 600.0), ui::hud::picker_view) }
                    .options(OverlayOptions {
                        display: target,
                        placement: Some(rune::OverlayPlacement::FullScreen),
                        level: rune::OverlayLevel::AboveStatus,
                        input: rune::OverlayInput::All,
                        exclude_from_capture: true,
                        keys: rune::KeyPolicy::OnDemand,
                        ..Default::default()
                    })
                    .on_key(ui::hud::picker_key),
                picker,
            );
            pickers.push(ov);
        }

        let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));
        let (h2, tray2) = (handle.clone(), tray_slot.clone());
        app = app.on_ready(move |_w| {
            if tray2.lock().map(|t| t.is_some()).unwrap_or(true) || rune::tooling::headless_run().is_some() {
                return;
            }
            let h3 = h2.clone();
            let spec = TraySpec::new(APP_ID, "Dollyscope", tray_icon()).tooltip("Dollyscope").menu(tray_menu(false));
            match Tray::new(spec, move |ev| match ev {
                TrayEvent::Activate { .. } => h3.open(),
                TrayEvent::Menu(id) => match id.as_str() {
                    "record" => h3.update(recording::toggle),
                    "open" => h3.open(),
                    "quit" => h3.quit(),
                    _ => {}
                },
                _ => {}
            }) {
                Ok(t) => {
                    if let Ok(mut slot) = tray2.lock() {
                        *slot = Some(t);
                    }
                }
                Err(e) => log::warn!("tray unavailable: {e}"),
            }
            if let Ok(spec) = std::env::var("DOLLYSCOPE_AUTOPILOT") {
                autopilot::start(h2.clone(), spec);
            }
            h2.update(|s, _| {
                s.refresh_sources();
                updater::check(s, false);
                codecs::init(s);
                let hevc = !media::encode::working_encoders(media::encode::Codec::Hevc).is_empty();
                s.hevc_available = hevc;
            });
        });

        let h4 = handle.clone();
        let tray3 = tray_slot.clone();
        handle.update(move |s, _| {
            s.handle = Some(h4);
            s.hud = Some(hud);
            s.pickers = pickers;
            let _ = tray3;
        });
        // Keep the tray menu's Start/Stop label in sync with the recording state.
        let tray4 = tray_slot.clone();
        let h5 = handle.clone();
        std::thread::spawn(move || {
            let mut last = None;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let (tx, rx) = std::sync::mpsc::channel();
                h5.update(move |s, _| {
                    let _ = tx.send(s.recording.is_some() || s.countdown.is_some());
                });
                let Ok(rec) = rx.recv_timeout(std::time::Duration::from_secs(5)) else { continue };
                if last != Some(rec) {
                    last = Some(rec);
                    if let Ok(guard) = tray4.lock()
                        && let Some(t) = guard.as_ref()
                    {
                        t.set_menu(tray_menu(rec));
                        t.set_title(if rec { "●" } else { "" });
                    }
                }
            }
        });
        vec![rune::WindowSpec::from_app("main", app)]
    });
}

fn env_logger_init() -> Result<(), ()> {
    // Minimal stderr logger (warnings and up unless DOLLYSCOPE_LOG is set).
    struct L(log::LevelFilter);
    impl log::Log for L {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= self.0
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                eprintln!("[{}] {}: {}", r.level(), r.target(), r.args());
            }
        }
        fn flush(&self) {}
    }
    let level = if std::env::var_os("DOLLYSCOPE_LOG").is_some() { log::LevelFilter::Info } else { log::LevelFilter::Warn };
    let logger: &'static L = Box::leak(Box::new(L(level)));
    log::set_logger(logger).map_err(|_| ())?;
    log::set_max_level(level);
    Ok(())
}
