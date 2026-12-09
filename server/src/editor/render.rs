//! Rasterizing compiled SVG with resvg. Images are resolved only from the bytes handed in
//! (this instance's meme and asset files, loaded by the caller) or `data:` URIs; resvg's
//! default resolver would read arbitrary local paths.

use super::fonts::Fonts;
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use utoipa::ToSchema;

/// Rendered images are limited to this many pixels (after `scale`).
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;

#[derive(Deserialize, Serialize, ToSchema, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Lossless.
    #[default]
    Png,
    /// Lossless WebP: about 10% smaller than PNG and much faster to encode.
    Webp,
    /// No transparency (composited on white), quality 90.
    Jpeg,
}

impl Format {
    pub fn mime(self) -> &'static str {
        match self {
            Format::Png => "image/png",
            Format::Webp => "image/webp",
            Format::Jpeg => "image/jpeg",
        }
    }
}

/// Renders `svg` at `scale` and encodes it. `images` maps hrefs (`/api/v1/memes/{id}/file`)
/// to file bytes. Runs on the calling thread (use `spawn_blocking`).
pub fn render(
    svg: &str,
    fonts: &Fonts,
    images: HashMap<String, Arc<Vec<u8>>>,
    scale: f32,
    format: Format,
) -> anyhow::Result<Vec<u8>> {
    let font = fonts.resolver();
    let resolvers = usvg::Resolvers {
        font: &font,
        image_href: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(move |href: &str, _: &usvg::Options, _: &usvg::Resolvers| {
                let data = images.get(href)?.clone();
                match image::guess_format(&data).ok()? {
                    image::ImageFormat::Png => Some(usvg::ImageKind::PNG(data)),
                    image::ImageFormat::Jpeg => Some(usvg::ImageKind::JPEG(data)),
                    image::ImageFormat::WebP => Some(usvg::ImageKind::WEBP(data)),
                    _ => None,
                }
            }),
        },
    };
    let tree = usvg::Tree::from_str(svg, &Fonts::options(), &resolvers)?;
    let size = tree.size();
    let (w, h) = (
        (size.width() * scale).round().max(1.0) as u32,
        (size.height() * scale).round().max(1.0) as u32,
    );
    anyhow::ensure!(
        (w as u64) * (h as u64) <= MAX_PIXELS,
        "The image would be {w}×{h} pixels; lower the scale."
    );
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("can't allocate {w}×{h}"))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    encode(pixmap, format)
}

fn encode(pixmap: tiny_skia::Pixmap, format: Format) -> anyhow::Result<Vec<u8>> {
    let (w, h) = (pixmap.width(), pixmap.height());
    let mut out = std::io::Cursor::new(Vec::new());
    match format {
        Format::Png => return Ok(pixmap.encode_png()?),
        Format::Webp => {
            let rgba = image::RgbaImage::from_raw(w, h, pixmap.take_demultiplied())
                .ok_or_else(|| anyhow::anyhow!("pixmap size"))?;
            rgba.write_to(&mut out, image::ImageFormat::WebP)?;
        }
        Format::Jpeg => {
            // Premultiplied RGBA over white: c + 255 * (1 - a).
            let data = pixmap.data();
            let rgb = image::RgbImage::from_fn(w, h, |x, y| {
                let i = 4 * (y * w + x) as usize;
                let a = data[i + 3] as u32;
                let over = |c: u8| (c as u32 + 255 - a).min(255) as u8;
                image::Rgb([over(data[i]), over(data[i + 1]), over(data[i + 2])])
            });
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&rgb)?;
        }
    }
    Ok(out.into_inner())
}
