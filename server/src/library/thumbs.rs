//! Thumbnails (cached in `.memeity/thumbs/`, safe to delete) and format conversion.

use crate::error::{ApiError, ApiResult};
use image::{DynamicImage, ImageFormat};
use std::path::{Path, PathBuf};

/// Thumbnail widths the API serves; others are rounded up to the next one.
pub const WIDTHS: [u32; 3] = [160, 320, 640];

pub fn snap_width(w: u32) -> u32 {
    WIDTHS
        .into_iter()
        .find(|&s| s >= w)
        .unwrap_or(WIDTHS[WIDTHS.len() - 1])
}

fn cache_path(dir: &Path, hash: &str, width: u32, ext: &str) -> PathBuf {
    dir.join(format!("{hash}-{width}.{ext}"))
}

/// A thumbnail at most `width` wide: JPEG, or PNG if the image has transparency.
pub async fn get(dir: &Path, source: &Path, hash: &str, width: u32) -> ApiResult<(Vec<u8>, &'static str)> {
    let width = snap_width(width);
    for (ext, mime) in [("jpg", "image/jpeg"), ("png", "image/png")] {
        if let Ok(bytes) = tokio::fs::read(cache_path(dir, hash, width, ext)).await {
            return Ok((bytes, mime));
        }
    }
    let (dir, source, hash) = (dir.to_path_buf(), source.to_path_buf(), hash.to_string());
    tokio::task::spawn_blocking(move || -> ApiResult<(Vec<u8>, &'static str)> {
        let img = image::open(&source)
            .map_err(|e| ApiError::from(anyhow::anyhow!("decoding {}: {e}", source.display())))?;
        let img = if img.width() > width {
            img.thumbnail(width, u32::MAX)
        } else {
            img
        };
        let (bytes, ext, mime) = if img.color().has_alpha() {
            (encode(&img, ImageFormat::Png)?, "png", "image/png")
        } else {
            (
                encode(&DynamicImage::ImageRgb8(img.to_rgb8()), ImageFormat::Jpeg)?,
                "jpg",
                "image/jpeg",
            )
        };
        let _ = std::fs::write(cache_path(&dir, &hash, width, ext), &bytes);
        Ok((bytes, mime))
    })
    .await
    .map_err(|e| ApiError::from(anyhow::anyhow!(e)))?
}

pub async fn remove(dir: &Path, hash: &str) {
    for w in WIDTHS {
        for ext in ["jpg", "png"] {
            let _ = tokio::fs::remove_file(cache_path(dir, hash, w, ext)).await;
        }
    }
}

fn encode(img: &DynamicImage, format: ImageFormat) -> ApiResult<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, format)
        .map_err(|e| ApiError::from(anyhow::anyhow!("encoding: {e}")))?;
    Ok(out.into_inner())
}

/// Re-encodes a file to PNG (lossless; what browsers can put on the clipboard).
pub async fn to_png(source: &Path) -> ApiResult<Vec<u8>> {
    let source = source.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let img = image::open(&source).map_err(|e| ApiError::from(anyhow::anyhow!("decoding: {e}")))?;
        encode(&img, ImageFormat::Png)
    })
    .await
    .map_err(|e| ApiError::from(anyhow::anyhow!(e)))?
}
