//! Captions from the microphone track, transcribed on this computer. The speech model is
//! downloaded once (checksum-verified) and sized to this machine's memory.

use model::CaptionSegment;

use crate::state::{ToastKind, Ui};

/// A one-line note under the Generate button: which model, whether it's downloaded.
pub fn model_note(s: &Ui) -> String {
    let info = captions::pick_model(captions::system_ram());
    let downloaded = s.caption_model_downloaded.unwrap_or_else(|| captions::is_downloaded(&s.paths.models(), info));
    if downloaded {
        format!("Uses the {} speech model on this computer.", info.label)
    } else {
        format!("First use downloads the {} speech model ({} MB) once, then runs offline.", info.label, info.size_mb)
    }
}

pub fn generate(s: &mut Ui) {
    let Some(ed) = s.editor.as_mut() else { return };
    let Some(mic) = ed.op.meta.mic.clone() else { return };
    if ed.captioning.is_some() {
        return;
    }
    ed.captioning = Some(0.0);
    let wav = ed.op.dir.file(&mic.file);
    let offset = mic.start_offset;
    let language = ed.op.project.captions.language.clone();
    let models = s.paths.models();
    let handle = s.handle.clone();
    s.spawn(
        move || -> Result<(Vec<CaptionSegment>, String), String> {
            let info = captions::pick_model(captions::system_ram());
            let reporter = |handle: Option<rune::AppHandle<Ui>>| {
                move |p: f32| {
                    if let Some(h) = &handle {
                        h.update(move |s, _| {
                            if let Some(ed) = s.editor.as_mut() {
                                ed.captioning = Some(p);
                            }
                        });
                    }
                }
            };
            let download = reporter(handle.clone());
            let model = captions::ensure_model(&models, info, |p| download(p * 0.3)).map_err(|e| e.to_string())?;
            let transcribing = reporter(handle);
            let segs = captions::transcribe(&model, &wav, offset, &language, move |p| transcribing(0.3 + p * 0.7)).map_err(|e| e.to_string())?;
            Ok((segs, info.id.to_string()))
        },
        |s, result, _| {
            let Some(ed) = s.editor.as_mut() else { return };
            ed.captioning = None;
            match result {
                Ok((segs, model)) => {
                    let n = segs.len();
                    ed.edit("captions", |p| {
                        p.captions.segments = segs;
                        p.captions.model = model;
                        p.captions.show = true;
                    });
                    s.caption_model_downloaded = Some(true);
                    s.toast(ToastKind::Success, "Captions ready", format!("{n} lines, transcribed on this computer."));
                }
                Err(e) => s.toast(ToastKind::Error, "Couldn't generate captions", e),
            }
        },
    );
}
