//! M0 render spike: hand-compile one document with every layer type to SVG, render it with
//! resvg, and write the SVG for a browser to compare against.
//!
//! Usage: render-spike <font.ttf> <base image> <out dir>
//! Writes doc.svg (browser preview, with @font-face), render.png, render.webp (lossless)
//! and prints timings.

use anyhow::{Context, Result};
use base64::Engine as _;

use std::time::Instant;

const W: u32 = 1080;
const H: u32 = 1200;
const FONT: &str = "Anton";

/// Measures text with usvg itself, so wrapping uses exactly the shaping resvg renders with.
struct Measure {
    opts: resvg::usvg::Options,
    fonts: resvg::usvg::FontdbResolver,
}

impl Measure {
    fn parse(&self, svg: &str) -> Result<resvg::usvg::Tree> {
        let resolvers = resvg::usvg::Resolvers { font: &self.fonts, ..Default::default() };
        Ok(resvg::usvg::Tree::from_str(svg, &self.opts, &resolvers)?)
    }
}

impl Measure {
    fn width(&self, text: &str, size: f32) -> Result<f32> {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10000" height="1000"><text x="0" y="500" font-family="{FONT}" font-size="{size}">{}</text></svg>"#,
            xml_escape(text)
        );
        let tree = self.parse(&svg)?;
        Ok(tree.root().abs_bounding_box().map_or(0.0, |r| r.width()))
    }

    /// Greedy line breaking into `box_width`.
    fn wrap(&self, text: &str, size: f32, box_width: f32) -> Result<Vec<String>> {
        let mut lines: Vec<String> = Vec::new();
        let mut line = String::new();
        for word in text.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && self.width(&candidate, size)? > box_width {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        Ok(lines)
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Text layer: centered, uppercase, white fill, black outline drawn under the fill.
fn text_layer(m: &Measure, text: &str, x: f32, y: f32, box_width: f32, size: f32) -> Result<String> {
    let lines = m.wrap(&text.to_uppercase(), size, box_width)?;
    let line_height = size * 1.15;
    let mut out = format!(
        r##"<g id="l2"><text font-family="{FONT}" font-size="{size}" fill="#fff" stroke="#000" stroke-width="12" stroke-linejoin="round" paint-order="stroke" text-anchor="middle">"##
    );
    for (i, line) in lines.iter().enumerate() {
        out += &format!(
            r#"<tspan x="{}" y="{}">{}</tspan>"#,
            x + box_width / 2.0,
            y + size + i as f32 * line_height,
            xml_escape(line)
        );
    }
    out += "</text></g>";
    Ok(out)
}

/// Drawing layer: strokes, with eraser strokes as a mask that only this layer sees.
fn drawing_layer() -> String {
    let strokes = [
        "M 100 700 C 250 600, 400 800, 550 700 S 850 600, 980 720",
        "M 120 780 L 960 780",
    ];
    let erase = "M 500 650 L 600 820";
    let mut out = format!(
        r##"<g id="l4"><mask id="l4-erase" maskUnits="userSpaceOnUse" x="0" y="0" width="{W}" height="{H}"><rect width="{W}" height="{H}" fill="#fff"/><path d="{erase}" stroke="#000" stroke-width="40" stroke-linecap="round" fill="none"/></mask><g mask="url(#l4-erase)">"##
    );
    for (d, color) in strokes.iter().zip(["#e11d48", "#2563eb"]) {
        out += &format!(
            r#"<path d="{d}" stroke="{color}" stroke-width="14" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
        );
    }
    out += "</g></g>";
    out
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let [_, font, base, out] = args.as_slice() else {
        anyhow::bail!("usage: render-spike <font.ttf> <base image> <out dir>");
    };
    let out = std::path::Path::new(out);
    std::fs::create_dir_all(out)?;

    let t = Instant::now();
    let mut db = resvg::usvg::fontdb::Database::new();
    db.load_font_data(std::fs::read(font).context("font")?);
    let opts = resvg::usvg::Options { font_family: FONT.into(), ..Default::default() };
    let m = Measure { opts, fonts: resvg::usvg::FontdbResolver::new(move || db) };
    println!("font load: {:?}", t.elapsed());

    let img = std::fs::read(base).context("base image")?;
    let (iw, ih) = image::image_dimensions(base)?;
    let mime = if base.ends_with(".png") { "image/png" } else { "image/jpeg" };
    let data = base64::engine::general_purpose::STANDARD.encode(&img);
    let img_h = 900.0 * ih as f32 / iw as f32;

    let t = Instant::now();
    let text = text_layer(
        &m,
        "When the server renders the same SVG the browser previews",
        40.0,
        img_h.min(880.0) + 20.0,
        1000.0,
        84.0,
    )?;
    println!("text wrap: {:?}", t.elapsed());

    // Common transform: translate to (x, y), rotate around the box center, scale into the box.
    let shape = r##"<g id="l3" transform="translate(760 60) rotate(-12 130 50)" opacity="0.85"><rect width="260" height="100" rx="16" fill="#facc15" stroke="#000" stroke-width="6"/></g>"##;
    let raw_svg = r##"<g id="l5" transform="translate(860 980)"><svg width="180" height="180" viewBox="0 0 100 100"><circle cx="50" cy="50" r="45" fill="#22c55e"/><path d="M30 52 L45 67 L72 36" stroke="#fff" stroke-width="10" fill="none" stroke-linecap="round"/></svg></g>"##;

    let body = format!(
        r##"<rect width="{W}" height="{H}" fill="#fff"/><g id="l1"><image x="90" y="0" width="900" height="{img_h}" preserveAspectRatio="none" href="data:{mime};base64,{data}"/></g>{shape}{text}{}{raw_svg}"##,
        drawing_layer()
    );
    let svg = |style: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">{style}{body}</svg>"#
        )
    };
    // Browser preview gets the font via @font-face; resvg ignores @font-face and uses fontdb.
    let preview = svg(&format!(
        "<style>@font-face{{font-family:{FONT};src:url(Anton-Regular.ttf)}}</style>"
    ));
    std::fs::write(out.join("doc.svg"), &preview)?;

    let t = Instant::now();
    let tree = m.parse(&preview)?;
    let parse = t.elapsed();
    let t = Instant::now();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(W, H).context("pixmap")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::default(), &mut pixmap.as_mut());
    let render = t.elapsed();
    let t = Instant::now();
    let png = pixmap.encode_png()?;
    let png_time = t.elapsed();
    std::fs::write(out.join("render.png"), &png)?;

    let t = Instant::now();
    let rgba = image::RgbaImage::from_raw(W, H, pixmap.take_demultiplied()).context("rgba")?;
    rgba.save_with_format(out.join("render.webp"), image::ImageFormat::WebP)?;
    let webp_time = t.elapsed();

    println!("parse: {parse:?}  render: {render:?}  png: {png_time:?}  webp(lossless): {webp_time:?}");
    println!(
        "svg {} KiB, png {} KiB, webp {} KiB",
        preview.len() / 1024,
        png.len() / 1024,
        std::fs::metadata(out.join("render.webp"))?.len() / 1024
    );
    Ok(())
}
