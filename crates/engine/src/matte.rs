//! Subject/background separation on the device (`matte.*`): a small segmentation network runs on
//! the user's CPU, with no service and no key.
//!
//! The weights are never bundled: they are downloaded on first use into the data directory, from a
//! pinned URL, and checked against their SHA-256 and size (the same store the neural voices use).
//!
//! Nothing here touches the project on its own. `matte.preview` computes a mask and reports its
//! coverage; only `matte.splitSubject` writes files and places clips, and only when it is called,
//! so the UI can show the result and ask before anything lands on the timeline.
//!
//! When the network cannot find one subject - the mask covers the whole frame or almost nothing -
//! the call fails with a plain message instead of returning a useless cut-out.

use std::path::{Path, PathBuf};

use filmcraft_media::image;

use serde_json::{Value, json};
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::wildcard_imports)]
use tract_onnx::prelude::*;

use crate::commands::{CommandSpec, always, bad, f64_p, has_seq, str_p};
use crate::{EngineError, Result, Session};

/// The input side the network was trained on.
pub const INPUT: usize = 320;

/// Fraction of the frame below which a mask is treated as "nothing found".
pub const MIN_COVERAGE: f64 = 0.02;
/// Fraction of the frame above which a mask is treated as "no subject to separate".
pub const MAX_COVERAGE: f64 = 0.95;

/// The fast model: 4.6 MB, about a third of a second per photo on a laptop CPU.
pub const FAST: &str = "u2netp";
/// The quality model: 44 MB, slower, slightly cleaner edges on hair.
pub const BEST: &str = "silueta";

/// One downloadable model file. Kept beside the neural-voice list in shape and intent: a pinned
/// URL, the exact byte size and the SHA-256 the file must hash to.
pub fn model_file(quality: &str) -> filmcraft_speech::models::ModelFile {
    match quality {
        BEST => filmcraft_speech::models::ModelFile {
            name: "silueta.onnx",
            url: "https://github.com/danielgatis/rembg/releases/download/v0.0.0/silueta.onnx",
            sha256: "75da6c8d2f8096ec743d071951be73b4a8bc7b3e51d9a6625d63644f90ffeedb",
            size: 44_173_029,
        },
        _ => filmcraft_speech::models::ModelFile {
            name: "u2netp.onnx",
            url: "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx",
            sha256: "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8",
            size: 4_574_861,
        },
    }
}

/// Where the weights live once downloaded.
pub fn model_dir() -> PathBuf {
    crate::autosave::default_data_dir().unwrap_or_else(std::env::temp_dir).join("models").join("matte")
}

/// The model file for `quality`, whether or not it is downloaded yet.
pub fn model_path(quality: &str) -> PathBuf {
    model_dir().join(model_file(quality).name)
}

/// Whether the weights for `quality` are on disk and the right size.
pub fn installed(quality: &str) -> bool {
    let file = model_file(quality);
    std::fs::metadata(model_path(quality)).is_ok_and(|m| m.len() == file.size)
}

/// Read one quality name from the call; a call that names none takes the model chosen in Settings,
/// and Settings itself starts at the fast model.
fn quality_p(p: &Value, cmd: &str, s: &Session) -> Result<String> {
    match str_p(p, "quality") {
        None => Ok(if s.prefs.media_analysis.matte_quality == BEST { BEST.to_string() } else { FAST.to_string() }),
        Some(q) if q == FAST || q == BEST => Ok(q.to_string()),
        Some(q) => Err(bad(cmd, format!("unknown quality {q:?}"))),
    }
}

/// The mask as a row-major `size * size` slice in 0..=1, from a model output.
fn normalize(raw: &[f32]) -> Vec<f32> {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for v in raw {
        if v.is_finite() {
            min = min.min(*v);
            max = max.max(*v);
        }
    }
    if !min.is_finite() || !max.is_finite() || max - min < 1e-6 {
        return vec![0.0; raw.len()];
    }
    let span = max - min;
    raw.iter().map(|v| ((v - min) / span).clamp(0.0, 1.0)).collect()
}

/// Mean alpha of a mask: the fraction of the frame the subject takes.
pub fn coverage(mask: &[f32]) -> f64 {
    if mask.is_empty() {
        return 0.0;
    }
    mask.iter().map(|v| *v as f64).sum::<f64>() / mask.len() as f64
}

/// The guard: a mask that covers everything or nothing is not a separation.
pub fn usable(coverage: f64) -> bool {
    (MIN_COVERAGE..=MAX_COVERAGE).contains(&coverage)
}

/// The message the user sees when the network could not find one subject.
pub const NO_SUBJECT: &str = "مقدرتش أفصل الموضوع عن الخلفية في الصورة دي. جرّب صورة فيها عنصر واضح قدام خلفية مختلفة، أو استخدم silueta من الإعدادات.";

/// The plain-RGB pixels of an image file, decoded once.
fn read_rgb(path: &Path) -> Result<image::RgbImage> {
    let img = image::open(path).map_err(|e| EngineError::Other(format!("{}: {e}", path.display())))?;
    Ok(img.to_rgb8())
}

#[cfg(not(target_arch = "wasm32"))]
/// The network's input tensor: the frame squashed to [`INPUT`] square, ImageNet-normalized, NCHW.
fn input_tensor(rgb: &image::RgbImage) -> Result<Tensor> {
    let small = image::imageops::resize(rgb, INPUT as u32, INPUT as u32, image::imageops::FilterType::Triangle);
    let mut data = vec![0.0f32; 3 * INPUT * INPUT];
    for (x, y, px) in small.enumerate_pixels() {
        for c in 0..3 {
            let mean = [0.485f32, 0.456, 0.406][c];
            let std = [0.229f32, 0.224, 0.225][c];
            let v = px.0[c] as f32 / 255.0;
            data[c * INPUT * INPUT + y as usize * INPUT + x as usize] = (v - mean) / std;
        }
    }
    Tensor::from_shape(&[1, 3, INPUT, INPUT], &data).map_err(|e| EngineError::Other(format!("matte input: {e}")))
}

/// Run the network over one image and return the mask at the frame's own size.
#[cfg(not(target_arch = "wasm32"))]
fn mask_of(quality: &str, rgb: &image::RgbImage) -> Result<image::GrayImage> {
    let path = model_path(quality);
    if !installed(quality) {
        return Err(EngineError::Other(format!("the {quality} model is not downloaded yet")));
    }
    let model = tract_onnx::onnx()
        .model_for_path(&path)
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(|e| EngineError::Other(format!("{}: {e}", path.display())))?;
    let out = model.run(tvec!(input_tensor(rgb)?.into())).map_err(|e| EngineError::Other(format!("matte run: {e}")))?;
    let first = out.first().ok_or_else(|| EngineError::Other("matte run: no output".into()))?;
    let raw = first.to_plain_array_view::<f32>().map_err(|e| EngineError::Other(format!("matte output: {e}")))?;
    let values = normalize(&raw.iter().copied().collect::<Vec<f32>>());
    let small = image::GrayImage::from_raw(INPUT as u32, INPUT as u32, values.iter().map(|v| (v * 255.0).round() as u8).collect())
        .ok_or_else(|| EngineError::Other("matte output: wrong shape".into()))?;
    Ok(image::imageops::resize(&small, rgb.width(), rgb.height(), image::imageops::FilterType::Triangle))
}

/// The web build has no inference runtime: the command reports that plainly.
#[cfg(target_arch = "wasm32")]
fn mask_of(_quality: &str, _rgb: &image::RgbImage) -> Result<image::GrayImage> {
    Err(EngineError::Other("subject separation is not available in the web build".into()))
}

/// The subject as straight-alpha RGBA: the frame's own colours, the mask as alpha, softened by one
/// pixel so the edge does not read as a cut-out at small sizes.
pub fn subject_rgba(rgb: &image::RgbImage, mask: &image::GrayImage) -> image::RgbaImage {
    let soft = image::imageops::blur(mask, 0.7);
    let mut out = image::RgbaImage::new(rgb.width(), rgb.height());
    for (x, y, px) in rgb.enumerate_pixels() {
        let a = soft.get_pixel(x, y).0[0];
        out.put_pixel(x, y, image::Rgba([px.0[0], px.0[1], px.0[2], a]));
    }
    out
}

/// Write `img` as a PNG beside the model files and return its path.
fn write_png(dir: &Path, stem: &str, img: &image::RgbaImage) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).map_err(|e| EngineError::Other(format!("{}: {e}", dir.display())))?;
    let path = dir.join(format!("{stem}-subject.png"));
    img.save(&path).map_err(|e| EngineError::Other(format!("{}: {e}", path.display())))?;
    Ok(path)
}

fn status_cmd(_s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({
        "fast": installed(FAST),
        "best": installed(BEST),
        "dir": model_dir().to_string_lossy(),
        "fastBytes": model_file(FAST).size,
        "bestBytes": model_file(BEST).size,
    }))
}

#[cfg(feature = "speech-download")]
fn download_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let quality = quality_p(p, "matte.download", s)?;
    let file = model_file(&quality);
    let dir = model_dir();
    filmcraft_speech::models::download_files(&dir, &[file], &mut |_done, _total, _name| true)
        .map_err(|e| EngineError::Other(format!("model download: {e}")))?;
    Ok(json!({"quality": quality, "path": model_path(&quality).to_string_lossy(), "bytes": file.size}))
}

#[cfg(not(feature = "speech-download"))]
fn download_cmd(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other("this build cannot download models".into()))
}

/// Compute the mask and report what it found, writing nothing into the project.
fn preview_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "matte.preview";
    let quality = quality_p(p, cmd, s)?;
    let path = str_p(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(cmd, "need `path`"))?;
    let rgb = read_rgb(Path::new(path))?;
    let started = web_time::Instant::now();
    let mask = mask_of(&quality, &rgb)?;
    let ms = started.elapsed().as_millis() as u64;
    let cover = coverage(&mask.iter().map(|v| *v as f32 / 255.0).collect::<Vec<f32>>());
    if !usable(cover) {
        return Err(EngineError::Other(NO_SUBJECT.to_string()));
    }
    let dir = model_dir().join("preview");
    std::fs::create_dir_all(&dir).map_err(|e| EngineError::Other(format!("{}: {e}", dir.display())))?;
    let preview = dir.join("mask.png");
    mask.save(&preview).map_err(|e| EngineError::Other(format!("{}: {e}", preview.display())))?;
    Ok(json!({
        "quality": quality,
        "coverage": cover,
        "ms": ms,
        "mask": preview.to_string_lossy(),
        "width": rgb.width(),
        "height": rgb.height(),
    }))
}

/// Separate the frame into the original clip and a subject layer above it. The only command that
/// changes the project, and it runs only when the user has seen the preview and said yes.
fn split_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "matte.splitSubject";
    let quality = quality_p(p, cmd, s)?;
    let path = str_p(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(cmd, "need `path`"))?;
    let start = f64_p(p, "start").unwrap_or(0.0);
    let rgb = read_rgb(Path::new(path))?;
    let started = web_time::Instant::now();
    let mask = mask_of(&quality, &rgb)?;
    let cover = coverage(&mask.iter().map(|v| *v as f32 / 255.0).collect::<Vec<f32>>());
    if !usable(cover) {
        return Err(EngineError::Other(NO_SUBJECT.to_string()));
    }
    let stem = Path::new(path).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "layer".into());
    let subject = write_png(&model_dir().join("layers"), &stem, &subject_rgba(&rgb, &mask))?;
    let ms = started.elapsed().as_millis() as u64;
    // A still has no length of its own: the pair takes the default still length at the sequence rate.
    let (dur, start_ticks) = {
        let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
        let rate = q.settings.frame_rate;
        (rate.snap(filmcraft_time::Tick::from_seconds_f64(5.0)).0, rate.snap(filmcraft_time::Tick::from_seconds_f64(start)).0)
    };
    let base = crate::commands::import_streamed(s, path, None)?;
    let layer = crate::commands::import_streamed(s, &subject.to_string_lossy(), None)?;
    let placed_base = s.execute("timeline.place", json!({"item": base.0, "time": start_ticks, "duration": dur, "video": true, "audio": false}))?;
    let placed_layer = s.execute("timeline.place", json!({"item": layer.0, "time": start_ticks, "duration": dur, "video": true, "audio": false}))?;
    Ok(json!({
        "quality": quality,
        "coverage": cover,
        "ms": ms,
        "subject": subject.to_string_lossy(),
        "baseClips": placed_base["clips"],
        "subjectClips": placed_layer["clips"],
    }))
}

/// The commands this module adds.
pub fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "matte.status",
            label: "Subject Separation Models",
            menu: &[],
            shortcut: None,
            params: r#"{}"#,
            enabled: always,
            run: status_cmd,
            journal: false,
            named: crate::commands::NamedKeys::NONE,
        },
        CommandSpec {
            id: "matte.download",
            label: "Download Subject Model",
            menu: &[],
            shortcut: None,
            params: r#"{"quality":str?}"#,
            enabled: always,
            run: download_cmd,
            journal: true,
            named: crate::commands::NamedKeys::NONE,
        },
        CommandSpec {
            id: "matte.preview",
            label: "Preview Subject Separation",
            menu: &[],
            shortcut: None,
            params: r#"{"path":str,"quality":str?}"#,
            enabled: always,
            run: preview_cmd,
            journal: false,
            named: crate::commands::NamedKeys::NONE,
        },
        CommandSpec {
            id: "matte.splitSubject",
            label: "Split Subject and Background",
            menu: &[],
            shortcut: None,
            params: r#"{"path":str,"quality":str?,"start":n?}"#,
            enabled: has_seq,
            run: split_cmd,
            journal: true,
            named: crate::commands::NamedKeys::NONE,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_that_covers_everything_or_nothing_is_refused() {
        assert!(!usable(0.0));
        assert!(!usable(0.01));
        assert!(usable(0.3));
        assert!(usable(0.95));
        assert!(!usable(0.99));
    }

    #[test]
    fn coverage_is_the_mean_alpha() {
        assert_eq!(coverage(&[0.0, 1.0, 1.0, 0.0]), 0.5);
        assert_eq!(coverage(&[]), 0.0);
    }

    #[test]
    fn normalize_maps_a_flat_output_to_zero() {
        assert_eq!(normalize(&[3.0, 3.0, 3.0]), vec![0.0, 0.0, 0.0]);
        assert_eq!(normalize(&[0.0, 1.0]), vec![0.0, 1.0]);
    }

    #[test]
    fn the_subject_keeps_the_frame_colours_and_takes_the_mask_as_alpha() {
        // Wide enough that the edge softening (sigma 0.7) cannot reach the pixels we read: the
        // left half is the subject, the right half is background.
        let mut rgb = image::RgbImage::new(16, 16);
        for (_x, _y, px) in rgb.enumerate_pixels_mut() {
            *px = image::Rgb([10, 20, 30]);
        }
        let mut mask = image::GrayImage::new(16, 16);
        for (x, _y, px) in mask.enumerate_pixels_mut() {
            *px = image::Luma([if x < 8 { 255 } else { 0 }]);
        }
        let out = subject_rgba(&rgb, &mask);
        assert_eq!(out.get_pixel(1, 1).0[0..3], [10, 20, 30]);
        assert!(out.get_pixel(1, 1).0[3] > 200, "subject alpha {}", out.get_pixel(1, 1).0[3]);
        assert!(out.get_pixel(14, 1).0[3] < 40, "background alpha {}", out.get_pixel(14, 1).0[3]);
        assert_eq!(out.get_pixel(14, 1).0[0..3], [10, 20, 30]);
    }

    #[test]
    fn the_quality_names_are_the_two_models_and_nothing_else() {
        assert_eq!(model_file(FAST).name, "u2netp.onnx");
        assert_eq!(model_file(BEST).name, "silueta.onnx");
        assert_eq!(model_file("other").name, "u2netp.onnx");
        assert_eq!(model_path(FAST).file_name().unwrap(), "u2netp.onnx");
    }
}
