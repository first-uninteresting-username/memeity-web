//! Text recognition (PLAN.md §2 OCR): PaddleOCR PP-OCRv6 small through `oar-ocr`, chosen in
//! the M0 spike (docs/spikes.md). The engine is loaded when the job queue has work and
//! dropped once it is empty, so its ~290 MiB are only held while OCR runs.

use anyhow::{Context, Result};
use image::RgbImage;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Recognizes the text in one image: lines top to bottom, joined with `\n`.
pub trait Engine: Send {
    fn recognize(&mut self, image: RgbImage) -> Result<String>;
}

/// Creates an engine (called on the blocking thread pool; may take ~100 ms).
pub type Loader = Arc<dyn Fn() -> Result<Box<dyn Engine>> + Send + Sync>;

/// The model files, as baked into the Docker image (`MEMEITY_MODELS`).
pub const MODEL_FILES: [&str; 3] = [
    "pp-ocrv6_small_det.onnx",
    "pp-ocrv6_small_rec.onnx",
    "ppocrv6_dict.txt",
];

/// Recognized lines below this confidence are dropped (same as upstream memeity).
const MIN_CONFIDENCE: f32 = 0.5;

/// A loader for PaddleOCR with the models in `dir`, using `threads` CPU threads.
pub fn paddle(dir: PathBuf, threads: usize) -> Loader {
    Arc::new(move || Ok(Box::new(Paddle::new(&dir, threads)?) as Box<dyn Engine>))
}

struct Paddle(oar_ocr::oarocr::OAROCR);

impl Paddle {
    /// Same detection settings as upstream memeity's `src-tauri/src/ocr/paddle.rs`.
    fn new(dir: &Path, threads: usize) -> Result<Self> {
        use oar_ocr::core::config::OrtSessionConfig;
        use oar_ocr::domain::tasks::TextDetectionConfig;
        for f in MODEL_FILES {
            let path = dir.join(f);
            anyhow::ensure!(
                path.is_file(),
                "OCR model {} is missing (set MEMEITY_MODELS to the folder with the models)",
                path.display()
            );
        }
        let detection = TextDetectionConfig {
            score_threshold: 0.2,
            box_threshold: 0.45,
            unclip_ratio: 1.4,
            max_candidates: 3000,
            ..TextDetectionConfig::default()
        };
        let ocr = oar_ocr::oarocr::OAROCRBuilder::new(
            dir.join(MODEL_FILES[0]),
            dir.join(MODEL_FILES[1]),
            dir.join(MODEL_FILES[2]),
        )
        .text_detection_config(detection)
        .ort_session(OrtSessionConfig::new().with_intra_threads(threads))
        .build()
        .context("loading the OCR models")?;
        Ok(Self(ocr))
    }
}

impl Engine for Paddle {
    fn recognize(&mut self, image: RgbImage) -> Result<String> {
        let results = self.0.predict(vec![image])?;
        let lines: Vec<String> = results
            .first()
            .map(|r| {
                r.text_regions
                    .iter()
                    .filter_map(|region| region.text_with_confidence())
                    .filter(|(text, conf)| *conf >= MIN_CONFIDENCE && !text.trim().is_empty())
                    .map(|(text, _)| text.trim().to_string())
                    .collect()
            })
            .unwrap_or_default();
        Ok(lines.join("\n"))
    }
}

/// Decodes an image file's bytes for OCR. Transparent pixels become white, so dark text on
/// a transparent background stays readable (dropping alpha would often leave black on black).
pub fn decode(bytes: &[u8]) -> Result<RgbImage> {
    let img = image::load_from_memory(bytes).context("unreadable image")?;
    if !img.color().has_alpha() {
        return Ok(img.into_rgb8());
    }
    let rgba = img.into_rgba8();
    Ok(RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over_white = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        image::Rgb([over_white(r), over_white(g), over_white(b)])
    }))
}
