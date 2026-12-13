//! Captions from the microphone track, transcribed on this computer. The speech model is
//! downloaded once (checksum-verified) and sized to this machine's memory.

use model::CaptionSegment;

use crate::state::{ToastKind, Ui};

/// A one-line note under the Generate button: which model, whether it's downloaded.
pub fn model_note(s: &Ui) -> String {
    let info = captions::pick_model(captions::system_ram());
    let downloaded = s.caption_model_downloaded.unwrap_or(false);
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
    let target_dir = ed.op.dir.clone();
    let wav = ed.op.dir.file(&mic.file);
    let offset = mic.start_offset;
    let language = ed.op.project.captions.language.clone();
    let models = s.paths.models();
    let post = s.poster();
    let target_done = target_dir.clone();
    s.spawn(
        move || -> Result<(Vec<CaptionSegment>, String), String> {
            let info = captions::pick_model(captions::system_ram());
            let post_dl = post.clone();
            let dir_dl = target_dir.clone();
            let model = captions::ensure_model(&models, info, move |p| {
                let dir = dir_dl.clone();
                post_dl(Box::new(move |s, _| {
                    if let Some(ed) = s.editor.as_mut()
                        && ed.op.dir == dir
                    {
                        ed.captioning = Some(p * 0.3);
                    }
                }));
            })
            .map_err(|e| e.to_string())?;
            let post_tr = post;
            let dir_tr = target_dir;
            let segs = captions::transcribe(&model, &wav, offset, &language, move |p| {
                let dir = dir_tr.clone();
                post_tr(Box::new(move |s, _| {
                    if let Some(ed) = s.editor.as_mut()
                        && ed.op.dir == dir
                    {
                        ed.captioning = Some(0.3 + p * 0.7);
                    }
                }));
            })
            .map_err(|e| e.to_string())?;
            Ok((segs, info.id.to_string()))
        },
        move |s, result, _| {
            if result.is_ok() {
                s.caption_model_downloaded = Some(true);
            }
            let Some(ed) = s.editor.as_mut().filter(|e| e.op.dir == target_done) else { return };
            ed.captioning = None;
            match result {
                Ok((segs, model)) => {
                    let n = segs.len();
                    ed.edit("captions", |p| {
                        p.captions.segments = segs;
                        p.captions.model = model;
                        p.captions.show = true;
                    });
                    s.toast(ToastKind::Success, "Captions ready", format!("{n} lines, transcribed on this computer."));
                }
                Err(e) => s.toast(ToastKind::Error, "Couldn't generate captions", e),
            }
        },
    );
}
