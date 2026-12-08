//! M0 OCR spike: run one engine over every sample, one model load, print JSON lines.
//!
//! Usage: ocr-spike <ocrs|paddle> <models dir> <samples dir> [threads]
//! Each line: {"file", "ms", "text"}; the first line is {"load_ms"}.
//! Run under `time -v` for peak RSS.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::Instant;

trait Engine {
    fn recognize(&self, path: &Path) -> Result<String>;
}

#[cfg(feature = "ocrs")]
struct Ocrs(ocrs::OcrEngine);

#[cfg(feature = "ocrs")]
impl Ocrs {
    fn new(dir: &Path) -> Result<Self> {
        let det = rten::Model::load_file(dir.join("text-detection.onnx"))?;
        let rec = rten::Model::load_file(dir.join("text-recognition.onnx"))?;
        Ok(Self(ocrs::OcrEngine::new(ocrs::OcrEngineParams {
            detection_model: Some(det),
            recognition_model: Some(rec),
            ..Default::default()
        })?))
    }
}

#[cfg(feature = "ocrs")]
impl Engine for Ocrs {
    fn recognize(&self, path: &Path) -> Result<String> {
        let img = image::open(path)?.into_rgb8();
        let src = ocrs::ImageSource::from_bytes(img.as_raw(), img.dimensions())?;
        let input = self.0.prepare_input(src)?;
        Ok(self.0.get_text(&input)?)
    }
}

#[cfg(feature = "paddle")]
/// Same settings as upstream memeity's `src-tauri/src/ocr/paddle.rs`.
struct Paddle(oar_ocr::oarocr::OAROCR);

#[cfg(feature = "paddle")]
impl Paddle {
    fn new(dir: &Path, threads: usize) -> Result<Self> {
        use oar_ocr::core::config::OrtSessionConfig;
        use oar_ocr::domain::tasks::TextDetectionConfig;
        let detection = TextDetectionConfig {
            score_threshold: 0.2,
            box_threshold: 0.45,
            unclip_ratio: 1.4,
            max_candidates: 3000,
            ..TextDetectionConfig::default()
        };
        let ocr = oar_ocr::oarocr::OAROCRBuilder::new(
            dir.join("pp-ocrv6_small_det.onnx"),
            dir.join("pp-ocrv6_small_rec.onnx"),
            dir.join("ppocrv6_dict.txt"),
        )
        .text_detection_config(detection)
        .ort_session(OrtSessionConfig::new().with_intra_threads(threads))
        .build()?;
        Ok(Self(ocr))
    }
}

#[cfg(feature = "paddle")]
impl Engine for Paddle {
    fn recognize(&self, path: &Path) -> Result<String> {
        let img = image::open(path)?.into_rgb8();
        let results = self.0.predict(vec![img])?;
        let lines: Vec<String> = results
            .first()
            .map(|r| {
                r.text_regions
                    .iter()
                    .filter_map(|region| region.text_with_confidence())
                    .filter(|(text, conf)| *conf >= 0.5 && !text.trim().is_empty())
                    .map(|(text, _)| text.trim().to_string())
                    .collect()
            })
            .unwrap_or_default();
        Ok(lines.join("\n"))
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let [_, engine, models, samples, rest @ ..] = args.as_slice() else {
        anyhow::bail!("usage: ocr-spike <ocrs|paddle> <models dir> <samples dir> [threads]");
    };
    #[allow(unused)]
    let threads: usize = rest.first().map_or(Ok(2), |t| t.parse())?;
    let models = Path::new(models);

    let start = Instant::now();
    let engine: Box<dyn Engine> = match engine.as_str() {
        #[cfg(feature = "ocrs")]
        "ocrs" => Box::new(Ocrs::new(models)?),
        #[cfg(feature = "paddle")]
        "paddle" => Box::new(Paddle::new(models, threads)?),
        other => anyhow::bail!("unknown engine {other}"),
    };
    println!("{}", serde_json::json!({ "load_ms": start.elapsed().as_millis() }));

    let mut files: Vec<PathBuf> = std::fs::read_dir(samples)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    files.retain(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("jpg" | "png")));
    files.sort();

    for path in files {
        let start = Instant::now();
        let text = engine.recognize(&path).with_context(|| path.display().to_string())?;
        let ms = start.elapsed().as_millis();
        let file = path.file_name().unwrap().to_string_lossy();
        println!("{}", serde_json::json!({ "file": file, "ms": ms, "text": text }));
    }
    Ok(())
}
