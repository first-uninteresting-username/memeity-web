//! Raw SVG is untrusted (CLAUDE.md): rebuild it from a whitelist of elements and attributes.
//! resvg never runs scripts, but the browser preview inlines this markup into the page.
//!
//! Dropped: scripts, `<style>`, `foreignObject`, animation, event handlers, DTDs, and every
//! reference that leaves the document except images that are `data:` URIs or this instance's
//! meme and asset files. IDs are prefixed per layer so two layers can't clash.

use std::fmt::Write as _;

/// Elements that survive. Everything else is dropped with its children.
const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "marker",
    "image",
    "title",
    "desc",
    "filter",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
];

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// A sanitized `<svg>`: the root's view box and attributes, and the cleaned children.
#[derive(Debug, Clone)]
pub struct CleanSvg {
    /// `[min-x, min-y, width, height]`.
    pub view_box: [f64; 4],
    pub preserve_aspect_ratio: Option<String>,
    /// Other root attributes (presentation, e.g. `fill`), already serialized.
    pub attrs: String,
    pub body: String,
}

impl CleanSvg {
    /// The markup as stored: a self-contained `<svg>` element.
    pub fn to_markup(&self) -> String {
        let [x, y, w, h] = self.view_box;
        let mut s = format!(r#"<svg xmlns="{SVG_NS}" viewBox="{x} {y} {w} {h}""#);
        if let Some(p) = &self.preserve_aspect_ratio {
            let _ = write!(s, r#" preserveAspectRatio="{}""#, escape(p));
        }
        s += &self.attrs;
        s += ">";
        s += &self.body;
        s += "</svg>";
        s
    }
}

/// Cleans `markup`. `prefix` is prepended to every ID (and the references to them).
pub fn sanitize(markup: &str, prefix: &str) -> Result<CleanSvg, String> {
    if markup.len() > super::model::MAX_SVG {
        return Err("The SVG is larger than 256 KiB.".into());
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        ..Default::default()
    };
    let doc =
        roxmltree::Document::parse_with_options(markup, opts).map_err(|e| format!("Invalid SVG: {e}."))?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" || root.tag_name().namespace().is_some_and(|n| n != SVG_NS) {
        return Err("The markup must be one <svg> element.".into());
    }
    let num = |name: &str| {
        root.attribute(name)
            .and_then(|v| v.trim().trim_end_matches("px").parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    let view_box = match root.attribute("viewBox") {
        Some(vb) => {
            let parts: Vec<f64> = vb
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse().ok())
                .collect();
            match parts.as_slice() {
                [x, y, w, h] if *w > 0.0 && *h > 0.0 && parts.iter().all(|v| v.is_finite()) => {
                    [*x, *y, *w, *h]
                }
                _ => return Err("The viewBox must be four numbers with a positive size.".into()),
            }
        }
        None => match (num("width"), num("height")) {
            (Some(w), Some(h)) => [0.0, 0.0, w, h],
            _ => return Err("The <svg> needs a viewBox (or a width and height).".into()),
        },
    };
    let mut attrs = String::new();
    for a in root.attributes() {
        if a.namespace().is_none()
            && !matches!(
                a.name(),
                "viewBox" | "width" | "height" | "x" | "y" | "preserveAspectRatio"
            )
            && let Some((name, value)) = clean_attr("svg", a.name(), None, a.value(), prefix)
        {
            let _ = write!(attrs, r#" {name}="{}""#, escape(&value));
        }
    }
    let mut body = String::new();
    for child in root.children() {
        write_node(&mut body, child, prefix);
    }
    Ok(CleanSvg {
        view_box,
        preserve_aspect_ratio: root
            .attribute("preserveAspectRatio")
            .filter(|p| p.chars().all(|c| c.is_ascii_alphanumeric() || c == ' '))
            .map(str::to_string),
        attrs,
        body,
    })
}

fn write_node(out: &mut String, node: roxmltree::Node, prefix: &str) {
    if node.is_text() {
        // Only text inside text elements matters; elsewhere it is whitespace.
        if let Some(t) = node.text()
            && node
                .parent_element()
                .is_some_and(|p| matches!(p.tag_name().name(), "text" | "tspan" | "title" | "desc"))
        {
            out.push_str(&escape(t));
        }
        return;
    }
    if !node.is_element() {
        return;
    }
    let tag = node.tag_name();
    // Markup without xmlns is common (and what browsers accept inline): treat it as SVG.
    if tag.namespace().is_some_and(|n| n != SVG_NS) || !ELEMENTS.contains(&tag.name()) {
        return;
    }
    let name = tag.name();
    let _ = write!(out, "<{name}");
    for a in node.attributes() {
        if let Some((attr, value)) = clean_attr(name, a.name(), a.namespace(), a.value(), prefix) {
            let _ = write!(out, r#" {attr}="{}""#, escape(&value));
        }
    }
    out.push('>');
    for child in node.children() {
        write_node(out, child, prefix);
    }
    let _ = write!(out, "</{name}>");
}

/// Whether an attribute survives, and its (possibly rewritten) name and value.
fn clean_attr(
    element: &str,
    name: &str,
    ns: Option<&str>,
    value: &str,
    prefix: &str,
) -> Option<(String, String)> {
    let name = match ns {
        None => name,
        Some(XLINK_NS) if name == "href" => "href",
        Some(_) => return None,
    };
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("on") || lower == "style" && !style_ok(value) {
        return None;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':')
    {
        return None;
    }
    if lower.contains("javascript") || value.to_ascii_lowercase().contains("javascript:") {
        return None;
    }
    match name {
        "id" => Some(("id".into(), format!("{prefix}{value}"))),
        "href" => {
            let v = value.trim();
            if let Some(id) = v.strip_prefix('#') {
                Some(("href".into(), format!("#{prefix}{id}")))
            } else if element == "image" && image_href_ok(v) {
                Some(("href".into(), v.to_string()))
            } else {
                None
            }
        }
        _ => {
            if value.contains("url(") {
                rewrite_urls(value, prefix).map(|v| (name.to_string(), v))
            } else {
                Some((name.to_string(), value.to_string()))
            }
        }
    }
}

/// Images may only come from inside the document or from this instance's files.
pub fn image_href_ok(href: &str) -> bool {
    let data = href.strip_prefix("data:image/").is_some_and(|rest| {
        ["png;", "jpeg;", "jpg;", "webp;", "gif;"]
            .iter()
            .any(|t| rest.starts_with(t))
    });
    data || instance_file(href).is_some()
}

/// `/api/v1/memes/{id}/file` → ("memes", id); likewise assets.
pub fn instance_file(href: &str) -> Option<(&str, &str)> {
    let rest = href.strip_prefix("/api/v1/")?;
    let (kind, rest) = rest.split_once('/')?;
    let id = rest.strip_suffix("/file")?;
    (matches!(kind, "memes" | "assets")
        && !id.is_empty()
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some((kind, id))
}

/// `url(#x)` → `url(#<prefix>x)`; any other `url(...)` drops the attribute.
fn rewrite_urls(value: &str, prefix: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(i) = rest.find("url(") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 4..];
        let end = after.find(')')?;
        let inner = after[..end].trim().trim_matches(|c| c == '"' || c == '\'');
        let id = inner.strip_prefix('#')?;
        let _ = write!(out, "url(#{prefix}{id})");
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

fn style_ok(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    !v.contains("url(") && !v.contains("expression") && !v.contains("@import") && !v.contains('\\')
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(s: &str) -> String {
        sanitize(s, "p-").unwrap().to_markup()
    }

    #[test]
    fn keeps_drawing_and_drops_active_content() {
        let out = clean(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" onload="alert(1)">
              <script>alert(1)</script><style>*{}</style>
              <foreignObject><div xmlns="http://www.w3.org/1999/xhtml">x</div></foreignObject>
              <circle cx="5" cy="5" r="4" fill="red" onclick="x()"/>
              <a href="https://evil.example"><rect width="1" height="1"/></a>
              <animate attributeName="href" to="javascript:alert(1)"/>
            </svg>"#,
        );
        assert!(
            out.contains(r#"<circle cx="5" cy="5" r="4" fill="red"></circle>"#),
            "{out}"
        );
        for bad in [
            "script",
            "style",
            "foreignObject",
            "onload",
            "onclick",
            "evil",
            "animate",
            "alert",
        ] {
            assert!(!out.contains(bad), "{bad} in {out}");
        }
    }

    #[test]
    fn references_stay_inside_and_get_prefixed() {
        let out = clean(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="10">
              <defs><linearGradient id="g"><stop offset="0" stop-color="red"/></linearGradient></defs>
              <rect width="20" height="10" fill="url(#g)"/>
              <rect width="1" height="1" fill="url(https://evil.example/x)"/>
              <use xlink:href="#g"/><use href="https://evil.example/x.svg#a"/>
              <image href="https://evil.example/a.png"/><image href="/api/v1/memes/m_1/file"/>
              <image href="data:image/png;base64,AAAA"/><image href="data:text/html,x"/>
            </svg>"##,
        );
        assert!(out.contains(r#"viewBox="0 0 20 10""#), "{out}");
        assert!(
            out.contains(r#"id="p-g""#) && out.contains("url(#p-g)") && out.contains(r##"href="#p-g""##),
            "{out}"
        );
        assert!(!out.contains("evil") && !out.contains("text/html"), "{out}");
        assert!(
            out.contains("/api/v1/memes/m_1/file") && out.contains("data:image/png"),
            "{out}"
        );
    }

    #[test]
    fn rejects_non_svg_and_dtds() {
        assert!(sanitize("<html/>", "").is_err());
        assert!(sanitize(r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#, "").is_err());
        assert!(
            sanitize(
                r#"<!DOCTYPE svg [<!ENTITY a "aaaa">]><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1">&a;</svg>"#,
                ""
            )
            .is_err()
        );
    }
}
