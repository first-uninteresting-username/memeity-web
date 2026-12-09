//! Documents compile to SVG (CLAUDE.md): each layer becomes one fragment, the server renders
//! the result with resvg, and the browser previews the very same markup.
//!
//! [`normalize`] runs on every write: it fills in defaults, checks limits, sanitizes raw SVG
//! and sets each text layer's height from its wrapped lines. [`compile`] then only formats.

use super::fonts::{EMOJI_FAMILY, FAMILY, FILES, Fonts};
use super::model::*;
use super::sanitize::{escape, sanitize};
use std::collections::HashSet;
use std::fmt::Write as _;

/// A number for SVG: at most 2 decimals, no trailing zeros.
fn n(v: f64) -> String {
    let s = format!("{:.2}", if v.is_finite() { v } else { 0.0 });
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Colors end up in attributes; allow only what CSS colors are made of (and no `url(…)`,
/// which would let a paint reference load something).
fn color_ok(c: &str) -> bool {
    !c.is_empty()
        && !c.to_ascii_lowercase().contains("url")
        && c.len() <= 64
        && c.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '#' | '(' | ')' | ',' | '.' | '%' | ' ' | '-')
        })
}

fn check_color(c: &Option<String>, what: &str) -> Result<(), String> {
    match c {
        Some(c) if !color_ok(c) => Err(format!("{what}: “{c}” isn't a color.")),
        _ => Ok(()),
    }
}

pub fn new_layer_id() -> String {
    format!("l_{}", hex::encode(rand::random::<[u8; 4]>()))
}

/// Text lines and the box height they need.
pub fn text_layout(t: &TextLayer, width: f64, fonts: &Fonts) -> (Vec<String>, f64) {
    let text = if t.uppercase {
        t.text.to_uppercase()
    } else {
        t.text.clone()
    };
    let lines = fonts.wrap(&text, t.size, width.max(1.0));
    let pad = outline(t);
    let line_h = t.size * t.line_height;
    let height =
        2.0 * pad + t.size * (fonts.ascent + fonts.descent) + (lines.len().max(1) - 1) as f64 * line_h;
    (lines, height)
}

/// Visible outline thickness in pixels (half the SVG stroke; the other half is under the fill).
fn outline(t: &TextLayer) -> f64 {
    if t.stroke.is_some() {
        t.stroke_width * t.size
    } else {
        0.0
    }
}

/// Fills in defaults and checks a document's content. Errors are messages for the client.
pub fn normalize(content: &mut Content, fonts: &Fonts) -> Result<(), String> {
    let c = &mut content.canvas;
    if c.width == 0 || c.height == 0 || c.width > MAX_SIDE || c.height > MAX_SIDE {
        return Err(format!("The canvas must be 1 to {MAX_SIDE} pixels on each side."));
    }
    if !matches!(c.rotation, 0 | 90 | 180 | 270) {
        return Err("Canvas rotation must be 0, 90, 180 or 270.".into());
    }
    check_color(&c.background, "background")?;
    let (cw, ch) = (c.width as f64, c.height as f64);
    if content.layers.len() > MAX_LAYERS {
        return Err(format!("A document can have at most {MAX_LAYERS} layers."));
    }
    let mut ids = HashSet::new();
    let mut slots = HashSet::new();
    let mut points = 0;
    for layer in &mut content.layers {
        if layer.id.is_empty() {
            layer.id = new_layer_id();
        }
        if !layer
            .id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
            || layer.id.len() > 40
        {
            return Err(format!("Layer id “{}”: use letters, digits, - and _.", layer.id));
        }
        if !ids.insert(layer.id.clone()) {
            return Err(format!("Two layers have the id {}.", layer.id));
        }
        layer.opacity = layer.opacity.clamp(0.0, 1.0);
        if layer.name.chars().count() > 100 {
            return Err("Layer names are at most 100 characters.".into());
        }
        if let Some(t) = &layer.transform
            && ![t.x, t.y, t.width, t.height, t.rotation]
                .iter()
                .all(|v| v.is_finite() && v.abs() < 1e6)
        {
            return Err(format!("Layer {}: the transform has invalid numbers.", layer.id));
        }
        let id = layer.id.clone();
        let err = |m: &str| format!("Layer {id}: {m}");
        layer.slot = layer
            .slot
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(slot) = &layer.slot {
            if !matches!(layer.kind, LayerKind::Image(_) | LayerKind::Text(_)) {
                return Err(err("only image and text layers can be template slots."));
            }
            if slot.len() > MAX_SLOT
                || !slot
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
            {
                return Err(err(&format!(
                    "slot names are 1 to {MAX_SLOT} letters, digits, - and _."
                )));
            }
            if !slots.insert(slot.clone()) {
                return Err(format!("Two layers are the slot “{slot}”."));
            }
        }
        let is_slot = layer.slot.is_some();
        match &mut layer.kind {
            LayerKind::Image(img) => {
                if img.source.is_none() && !is_slot {
                    return Err(err(
                        "an image needs a source: {\"meme\": id} or {\"asset\": id} (only template slots may be empty).",
                    ));
                }
                layer.transform.get_or_insert(Transform {
                    x: 0.0,
                    y: 0.0,
                    width: cw,
                    height: ch,
                    rotation: 0.0,
                });
                if layer.name.is_empty() {
                    layer.name = "Image".into();
                }
            }
            LayerKind::Text(t) => {
                if t.text.chars().count() > MAX_TEXT {
                    return Err(err(&format!("text is limited to {MAX_TEXT} characters.")));
                }
                if !(t.size > 0.0 && t.size <= 2000.0) {
                    return Err(err("size must be between 0 and 2000."));
                }
                t.stroke_width = t.stroke_width.clamp(0.0, 0.5);
                t.line_height = t.line_height.clamp(0.5, 5.0);
                check_color(&Some(t.fill.clone()), "fill").map_err(|e| err(&e))?;
                check_color(&t.stroke, "stroke").map_err(|e| err(&e))?;
                let tr = layer.transform.get_or_insert(Transform {
                    x: cw * 0.05,
                    y: ch * 0.03,
                    width: cw * 0.9,
                    height: 0.0,
                    rotation: 0.0,
                });
                tr.width = tr.width.max(1.0);
                tr.height = text_layout(t, tr.width, fonts).1;
                if layer.name.is_empty() {
                    layer.name = t.text.chars().take(30).collect();
                }
            }
            LayerKind::Shape(s) => {
                check_color(&s.fill, "fill").map_err(|e| err(&e))?;
                check_color(&s.stroke, "stroke").map_err(|e| err(&e))?;
                s.stroke_width = s.stroke_width.clamp(0.0, 500.0);
                s.corner_radius = s.corner_radius.max(0.0);
                let line = matches!(s.shape, Shape::Line | Shape::Arrow);
                layer.transform.get_or_insert(Transform {
                    x: cw * 0.3,
                    y: if line { ch * 0.5 - 30.0 } else { ch * 0.4 },
                    width: cw * 0.4,
                    height: if line { 60.0 } else { ch * 0.2 },
                    rotation: 0.0,
                });
                if layer.name.is_empty() {
                    layer.name = format!("{:?}", s.shape);
                }
            }
            LayerKind::Drawing(d) => {
                let tr = layer.transform.get_or_insert(Transform {
                    x: 0.0,
                    y: 0.0,
                    width: cw,
                    height: ch,
                    rotation: 0.0,
                });
                d.view.get_or_insert([tr.width.max(1.0), tr.height.max(1.0)]);
                for s in &d.strokes {
                    check_color(&Some(s.color.clone()), "stroke color").map_err(|e| err(&e))?;
                    points += s.points.len();
                }
                points += d.erase.iter().map(|e| e.points.len()).sum::<usize>();
                if d.strokes
                    .iter()
                    .map(|s| s.width)
                    .chain(d.erase.iter().map(|e| e.width))
                    .any(|w| !(w > 0.0 && w < 1000.0))
                {
                    return Err(err("stroke widths must be between 0 and 1000."));
                }
                if layer.name.is_empty() {
                    layer.name = "Drawing".into();
                }
            }
            LayerKind::Svg(s) => {
                let clean = sanitize(&s.markup, "").map_err(|e| err(&e))?;
                s.markup = clean.to_markup();
                let [_, _, vw, vh] = clean.view_box;
                let w = cw * 0.4;
                layer.transform.get_or_insert(Transform {
                    x: (cw - w) / 2.0,
                    y: (ch - w * vh / vw) / 2.0,
                    width: w,
                    height: w * vh / vw,
                    rotation: 0.0,
                });
                if layer.name.is_empty() {
                    layer.name = "SVG".into();
                }
            }
        }
    }
    if points > MAX_POINTS {
        return Err(format!(
            "Drawings are limited to {MAX_POINTS} points per document."
        ));
    }
    Ok(())
}

/// Options for [`compile`].
#[derive(Clone, Copy, Default)]
pub struct CompileOptions {
    /// Add `@font-face` rules for the browser (resvg ignores them and uses its own fonts).
    pub font_faces: bool,
}

/// The document as one SVG. Expects normalized content.
pub fn compile(content: &Content, fonts: &Fonts, opts: CompileOptions) -> String {
    let c = &content.canvas;
    let (ow, oh) = c.output_size();
    let mut s = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{ow}" height="{oh}" viewBox="0 0 {ow} {oh}">"#
    );
    if opts.font_faces {
        s += "<style>";
        for (family, file) in FILES {
            let _ = write!(
                s,
                "@font-face{{font-family:'{family}';src:url(/api/v1/fonts/{file})}}"
            );
        }
        s += "</style>";
    }
    let (w, h) = (c.width, c.height);
    let rotate = match c.rotation {
        90 => format!("translate({h} 0) rotate(90)"),
        180 => format!("translate({w} {h}) rotate(180)"),
        270 => format!("translate(0 {w}) rotate(270)"),
        _ => String::new(),
    };
    if rotate.is_empty() {
        s += "<g>";
    } else {
        let _ = write!(s, r#"<g transform="{rotate}">"#);
    }
    if let Some(bg) = &c.background {
        let _ = write!(s, r#"<rect width="{w}" height="{h}" fill="{}"/>"#, escape(bg));
    }
    for layer in content.layers.iter().filter(|l| l.visible) {
        layer_svg(&mut s, layer, fonts);
    }
    s += "</g></svg>";
    s
}

fn layer_svg(s: &mut String, layer: &Layer, fonts: &Fonts) {
    let t = layer.transform();
    let (w, h) = (t.width.max(0.0), t.height.max(0.0));
    let _ = write!(
        s,
        r#"<g data-layer="{}" transform="translate({} {})"#,
        escape(&layer.id),
        n(t.x),
        n(t.y)
    );
    if t.rotation != 0.0 {
        let _ = write!(s, " rotate({} {} {})", n(t.rotation), n(w / 2.0), n(h / 2.0));
    }
    s.push('"');
    if layer.opacity < 1.0 {
        let _ = write!(s, r#" opacity="{}""#, n(layer.opacity));
    }
    s.push('>');
    match &layer.kind {
        LayerKind::Image(img) => {
            let href = match &img.source {
                Some(ImageSource::Meme { meme }) => format!("/api/v1/memes/{meme}/file"),
                Some(ImageSource::Asset { asset }) => format!("/api/v1/assets/{asset}/file"),
                None => {
                    placeholder_svg(s, w, h);
                    *s += "</g>";
                    return;
                }
            };
            let _ = write!(
                s,
                r#"<image width="{}" height="{}" preserveAspectRatio="none" href="{}"/>"#,
                n(w),
                n(h),
                escape(&href)
            );
        }
        LayerKind::Text(text) => {
            let (lines, _) = text_layout(text, w, fonts);
            let pad = outline(text);
            let (anchor, x) = match text.align {
                Align::Left => ("start", 0.0),
                Align::Center => ("middle", w / 2.0),
                Align::Right => ("end", w),
            };
            let _ = write!(
                s,
                r#"<text font-family="{FAMILY}, '{EMOJI_FAMILY}'" font-size="{}" fill="{}" text-anchor="{anchor}" xml:space="preserve""#,
                n(text.size),
                escape(&text.fill)
            );
            if let Some(stroke) = &text.stroke {
                let _ = write!(
                    s,
                    r#" stroke="{}" stroke-width="{}" stroke-linejoin="round" paint-order="stroke""#,
                    escape(stroke),
                    n(2.0 * pad)
                );
            }
            s.push('>');
            let line_h = text.size * text.line_height;
            for (i, line) in lines.iter().enumerate() {
                let y = pad + text.size * fonts.ascent + i as f64 * line_h;
                let _ = write!(s, r#"<tspan x="{}" y="{}">{}</tspan>"#, n(x), n(y), escape(line));
            }
            *s += "</text>";
        }
        LayerKind::Shape(shape) => shape_svg(s, shape, w, h),
        LayerKind::Drawing(d) => {
            let [vw, vh] = d.view.unwrap_or([w.max(1.0), h.max(1.0)]);
            let _ = write!(
                s,
                r#"<svg width="{}" height="{}" viewBox="0 0 {} {}" preserveAspectRatio="none" overflow="visible">"#,
                n(w),
                n(h),
                n(vw),
                n(vh)
            );
            let masked = !d.erase.is_empty();
            if masked {
                let mask = format!("{}-erase", layer.id);
                let _ = write!(
                    s,
                    r##"<mask id="{mask}" maskUnits="userSpaceOnUse" x="{}" y="{}" width="{}" height="{}"><rect x="{}" y="{}" width="{}" height="{}" fill="#fff"/>"##,
                    n(-vw),
                    n(-vh),
                    n(3.0 * vw),
                    n(3.0 * vh),
                    n(-vw),
                    n(-vh),
                    n(3.0 * vw),
                    n(3.0 * vh)
                );
                for e in &d.erase {
                    let _ = write!(
                        s,
                        r##"<path d="{}" stroke="#000" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"##,
                        path_d(&e.points),
                        n(e.width)
                    );
                }
                let _ = write!(s, r#"</mask><g mask="url(#{mask})">"#);
            }
            for st in &d.strokes {
                let _ = write!(
                    s,
                    r#"<path d="{}" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
                    path_d(&st.points),
                    escape(&st.color),
                    n(st.width)
                );
            }
            if masked {
                *s += "</g>";
            }
            *s += "</svg>";
        }
        LayerKind::Svg(svg) => {
            if let Ok(clean) = sanitize(&svg.markup, &format!("{}-", layer.id)) {
                let [x, y, vw, vh] = clean.view_box;
                let _ = write!(
                    s,
                    r#"<svg width="{}" height="{}" viewBox="{} {} {} {}" preserveAspectRatio="{}"{}>{}</svg>"#,
                    n(w),
                    n(h),
                    x,
                    y,
                    vw,
                    vh,
                    clean.preserve_aspect_ratio.as_deref().unwrap_or("none"),
                    clean.attrs,
                    clean.body
                );
            }
        }
    }
    *s += "</g>";
}

/// An empty image slot: a grey box with a dashed outline and a picture symbol.
fn placeholder_svg(s: &mut String, w: f64, h: f64) {
    let m = w.min(h);
    let sw = (m * 0.01).max(2.0);
    let _ = write!(
        s,
        r##"<rect width="{}" height="{}" fill="#d4d4d8"/><rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="#71717a" stroke-width="{}" stroke-dasharray="{} {}"/>"##,
        n(w),
        n(h),
        n(sw / 2.0),
        n(sw / 2.0),
        n((w - sw).max(0.0)),
        n((h - sw).max(0.0)),
        n(sw),
        n(sw * 3.0),
        n(sw * 2.0)
    );
    // Mountains and a sun in a square of a third of the shorter side, centered.
    let k = m / 3.0;
    let (x0, y0) = ((w - k) / 2.0, (h - k) / 2.0);
    let p = |x: f64, y: f64| format!("{},{}", n(x0 + x * k), n(y0 + y * k));
    let _ = write!(
        s,
        r##"<circle cx="{}" cy="{}" r="{}" fill="#a1a1aa"/><polygon points="{} {} {} {} {}" fill="#a1a1aa"/>"##,
        n(x0 + 0.72 * k),
        n(y0 + 0.28 * k),
        n(0.12 * k),
        p(0.0, 1.0),
        p(0.35, 0.4),
        p(0.6, 0.75),
        p(0.75, 0.6),
        p(1.0, 1.0)
    );
}

fn shape_svg(s: &mut String, shape: &ShapeLayer, w: f64, h: f64) {
    let sw = if shape.stroke.is_some() {
        shape.stroke_width
    } else {
        0.0
    };
    let stroke = match &shape.stroke {
        Some(c) => format!(r#" stroke="{}" stroke-width="{}""#, escape(c), n(sw)),
        None => String::new(),
    };
    let fill = shape.fill.as_deref().map_or("none".to_string(), escape);
    match shape.shape {
        // Inset by half the stroke so the outline stays inside the box.
        Shape::Rect => {
            let _ = write!(
                s,
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{fill}"{stroke} stroke-linejoin="round"/>"#,
                n(sw / 2.0),
                n(sw / 2.0),
                n((w - sw).max(0.0)),
                n((h - sw).max(0.0)),
                n(shape.corner_radius)
            );
        }
        Shape::Ellipse => {
            let _ = write!(
                s,
                r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="{fill}"{stroke}/>"#,
                n(w / 2.0),
                n(h / 2.0),
                n(((w - sw) / 2.0).max(0.0)),
                n(((h - sw) / 2.0).max(0.0))
            );
        }
        Shape::Line | Shape::Arrow => {
            let color = shape.stroke.as_deref().unwrap_or("#000");
            let y = h / 2.0;
            let head = if shape.shape == Shape::Arrow {
                (sw * 3.0 + 12.0).min(w * 0.5)
            } else {
                0.0
            };
            let _ = write!(
                s,
                r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}" stroke-linecap="round"/>"#,
                n(sw / 2.0),
                n(y),
                n(w - head.max(sw / 2.0)),
                n(y),
                escape(color),
                n(sw)
            );
            if head > 0.0 {
                let _ = write!(
                    s,
                    r#"<polygon points="{},{} {},{} {},{}" fill="{}" stroke="{}" stroke-width="{}" stroke-linejoin="round"/>"#,
                    n(w),
                    n(y),
                    n(w - head),
                    n(y - head * 0.6),
                    n(w - head),
                    n(y + head * 0.6),
                    escape(color),
                    escape(color),
                    n(sw / 2.0)
                );
            }
        }
    }
}

/// A polyline through the points; a single point becomes a dot.
fn path_d(points: &[[f64; 2]]) -> String {
    let mut d = String::new();
    for (i, [x, y]) in points.iter().enumerate() {
        let _ = write!(d, "{}{} {}", if i == 0 { "M" } else { " L" }, n(*x), n(*y));
    }
    if points.len() == 1 {
        d += " l0.01 0";
    }
    d
}

/// The meme and asset files a compiled SVG refers to (`href="/api/v1/…/file"`).
pub fn referenced_files(svg: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = svg;
    while let Some(i) = rest.find("href=\"") {
        rest = &rest[i + 6..];
        let Some(end) = rest.find('"') else { break };
        let href = &rest[..end];
        if super::sanitize::instance_file(href).is_some() && !out.iter().any(|h| h == href) {
            out.push(href.to_string());
        }
        rest = &rest[end..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(n(1.0), "1");
        assert_eq!(n(1.256), "1.26");
        assert_eq!(n(-0.001), "0");
        assert_eq!(n(f64::NAN), "0");
    }

    #[test]
    fn colors_cannot_break_out() {
        assert!(color_ok("#fff") && color_ok("rgb(1, 2, 3)") && color_ok("transparent"));
        assert!(!color_ok("red\" onload=\"x") && !color_ok("url(x)") && !color_ok(""));
    }

    #[test]
    fn finds_referenced_files() {
        let svg = r##"<image href="/api/v1/memes/m_1/file"/><use href="#a"/><image href="/api/v1/assets/a_2/file"/><image href="/api/v1/memes/m_1/file"/>"##;
        assert_eq!(
            referenced_files(svg),
            ["/api/v1/memes/m_1/file", "/api/v1/assets/a_2/file"]
        );
    }
}
