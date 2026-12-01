//! Renders real frames on this machine's GPU (or a software adapter) and checks them. PNGs land
//! in `target/render-snapshots/` for a look.

use effects::Composition;
use model::{
    Aspect, Background, CameraShape, CaptionSegment, Click, CursorSample, InputLog, KeyPress, Mods, Project, RecordingMeta, Rgba, SourceKind, VideoTrackMeta,
    ZoomFocus, ZoomOrigin, ZoomSegment,
};
use render::{Nv12, RenderOptions, Renderer, Sources};

const SW: u32 = 1920;
const SH: u32 = 1080;

/// A fake app window: light background, a dark sidebar, a title bar and rows of "text".
fn fake_screen() -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (SW as usize, SH as usize);
    let mut y = vec![0u8; w * h];
    for row in 0..h {
        for col in 0..w {
            let v = if row < 56 {
                200
            } else if col < 300 {
                45
            } else if (row - 56) % 40 < 14 && col > 340 && col < 340 + ((row * 37) % 900) {
                90
            } else {
                235
            };
            y[row * w + col] = v;
        }
    }
    // Neutral chroma except a blue-ish button.
    let mut uv = vec![128u8; w * h / 2];
    for row in 300..340 {
        for col in (1400..1600).step_by(2) {
            let i = (row / 2) * w + col;
            uv[i] = 180;
            uv[i + 1] = 100;
        }
    }
    (y, uv)
}

fn fake_cam() -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (640usize, 480usize);
    let y: Vec<u8> = (0..w * h).map(|i| (40 + (i % w) * 150 / w) as u8).collect();
    let uv: Vec<u8> = (0..w * h / 2).map(|i| if i % 2 == 0 { 110 } else { 160 }).collect();
    (y, uv)
}

fn meta(camera: bool) -> RecordingMeta {
    RecordingMeta {
        version: 1,
        id: "snap".into(),
        created_at: String::new(),
        app_version: "1.0.0".into(),
        platform: "macos".into(),
        source: SourceKind::Display { name: "Display".into() },
        screen: VideoTrackMeta {
            file: "screen.mp4".into(),
            width: SW,
            height: SH,
            fps: 60.0,
            codec: "h264".into(),
            start_offset: 0.0,
            duration: 10.0,
            scale: 2.0,
        },
        camera: camera.then(|| VideoTrackMeta {
            file: "camera.mp4".into(),
            width: 640,
            height: 480,
            fps: 30.0,
            codec: "h264".into(),
            start_offset: 0.0,
            duration: 10.0,
            scale: 1.0,
        }),
        mic: None,
        system_audio: None,
        input: "input.json".into(),
        duration: 10.0,
    }
}

fn input() -> InputLog {
    let mut log = InputLog {
        cursor: (0..600).map(|i| CursorSample { t: i as f64 / 60.0, x: 1450.0 + (i as f32 * 0.3).sin() * 4.0, y: 320.0, shape: 0 }).collect(),
        clicks: vec![Click { t: 4.0, x: 1450.0, y: 320.0, button: 0, up: Some(4.1) }],
        keys: vec![KeyPress { t: 4.1, key: Some("k".into()), mods: Mods { cmd: true, ..Mods::default() } }],
        ..Default::default()
    };
    log.normalize();
    log
}

fn save(name: &str, w: u32, h: u32, rgba: &[u8]) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/render-snapshots");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
}

fn px(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2]]
}

#[test]
fn renders_the_core_looks() {
    let mut r = match Renderer::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("no GPU available, skipping: {e}");
            return;
        }
    };
    eprintln!("rendering on {}", r.gpu().describe());
    let (sy, suv) = fake_screen();
    let (cy, cuv) = fake_cam();
    let screen = Nv12 { width: SW, height: SH, y: &sy, uv: &suv };
    let cam = Nv12 { width: 640, height: 480, y: &cy, uv: &cuv };

    // 1. Default look at zoom 1, with cursor, chip, caption, webcam and watermark.
    let mut p = Project::default();
    p.zoom.auto = false;
    p.keystrokes.show = true;
    p.captions.show = true;
    p.captions.segments.push(CaptionSegment { start: 3.5, end: 5.0, text: "Press ⌘K to open the command palette".into() });
    p.camera.shape = CameraShape::Circle;
    let comp = Composition::new(&p, &meta(true), input());
    r.prepare_cursors(&comp, None);
    let f = comp.frame(4.25);
    let (w, h) = comp.canvas.output_size(1080);
    r.render(&comp, &f, Sources { screen: Some(screen), webcam: Some(cam) }, (w, h), RenderOptions { watermark: true });
    let img = r.read_rgba();
    save("default", w, h, &img);
    let corner = px(&img, w, 4, 4);
    assert!(corner != [0, 0, 0], "background drawn at the corner: {corner:?}");
    let (ccx, ccy) = comp.canvas.card.center();
    let mid = px(&img, w, (ccx * h as f64) as u32 + 60, (ccy * h as f64) as u32 + 100);
    assert!(mid.iter().all(|&c| c > 150), "screen content in the card: {mid:?}");

    // 2. Zoomed in on the click.
    let mut pz = p.clone();
    pz.zoom.add(ZoomSegment {
        id: 0,
        start: 1.0,
        end: 8.0,
        level: 2.0,
        focus: ZoomFocus::Point { x: 0.75, y: 0.3 },
        origin: ZoomOrigin::Manual,
        enabled: true,
    });
    let comp = Composition::new(&pz, &meta(false), input());
    let f = comp.frame(5.0);
    assert!(f.view.zoom > 1.9);
    r.render(&comp, &f, Sources { screen: Some(screen), webcam: None }, (w, h), RenderOptions::default());
    let img = r.read_rgba();
    save("zoomed", w, h, &img);
    let edge = px(&img, w, 2, h / 2);
    assert!(edge[0] > 150 || edge[1] > 150, "zoomed view shows only the screen (no background at the edge): {edge:?}");

    // 3. Gradient background, 9:16.
    let mut pv = p.clone();
    pv.layout.aspect = Aspect::Vertical;
    pv.background = Background::Gradient { angle: 135.0, stops: vec![(0.0, Rgba::rgb(255, 122, 89)), (1.0, Rgba::rgb(106, 44, 255))] };
    let comp = Composition::new(&pv, &meta(false), input());
    let (vw, vh) = comp.canvas.output_size(1080);
    assert_eq!((vw, vh), (1080, 1920));
    r.render(&comp, &comp.frame(2.0), Sources { screen: Some(screen), webcam: None }, (vw, vh), RenderOptions::default());
    let img = r.read_rgba();
    save("vertical-gradient", vw, vh, &img);
    let top = px(&img, vw, 10, 10);
    let bottom = px(&img, vw, vw - 10, vh - 10);
    assert!(top[0] > bottom[0] && bottom[2] > top[2], "gradient runs orange → violet: {top:?} {bottom:?}");

    // 4. Blurred backdrop.
    let mut pb = p.clone();
    pb.background = Background::Blur { amount: 0.7 };
    let comp = Composition::new(&pb, &meta(false), input());
    r.render(&comp, &comp.frame(2.0), Sources { screen: Some(screen), webcam: None }, (w, h), RenderOptions::default());
    let img = r.read_rgba();
    save("blur", w, h, &img);

    // 5. NV12 export path round-trips colours.
    let comp = Composition::new(&p, &meta(false), input());
    r.render(&comp, &comp.frame(2.0), Sources { screen: Some(screen), webcam: None }, (w, h), RenderOptions::default());
    let rgba = r.read_rgba();
    let (y, uv) = r.read_nv12();
    assert_eq!(y.len(), (w * h) as usize);
    assert_eq!(uv.len(), (w * h / 2) as usize);
    let (x0, y0) = (w / 2 + 50, h / 2 + 50);
    let luma = y[(y0 * w + x0) as usize] as f32;
    let c = px(&rgba, w, x0, y0);
    let expect = 16.0 + 219.0 * (0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32) / 255.0;
    assert!((luma - expect).abs() < 3.0, "luma {luma} vs {expect}");
}
