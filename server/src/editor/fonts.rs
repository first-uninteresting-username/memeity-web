//! The bundled fonts (PLAN.md §9 F-FONT, F-EMOJI): Anton for text, Noto Emoji as a glyph
//! fallback only. resvg gets them from a font database; the browser preview loads the same
//! files through `GET /fonts/{name}` (`@font-face`), so preview and export match.

use anyhow::Context;
use resvg::usvg;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The one text font, and the emoji fallback.
pub const FAMILY: &str = "Anton";
pub const EMOJI_FAMILY: &str = "Noto Emoji";
/// Files served at `/fonts/{name}`.
pub const FILES: [(&str, &str); 2] = [(FAMILY, "Anton-Regular.ttf"), (EMOJI_FAMILY, "NotoEmoji.ttf")];

pub struct Fonts {
    db: Arc<usvg::fontdb::Database>,
    dir: PathBuf,
    /// Ascent and descent of the text font, per pixel of font size (for line layout).
    pub ascent: f64,
    pub descent: f64,
    /// Measured line widths, keyed by (text, size in 1/100 px). Wrapping re-measures the same
    /// candidate lines often while someone types.
    widths: Mutex<HashMap<(String, u64), f64>>,
}

impl Fonts {
    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        let mut db = usvg::fontdb::Database::new();
        for (_, file) in FILES {
            let path = dir.join(file);
            let data = std::fs::read(&path).with_context(|| format!("reading font {}", path.display()))?;
            db.load_font_data(data);
        }
        let mut fonts = Self {
            db: Arc::new(db),
            dir: dir.to_path_buf(),
            ascent: 0.0,
            descent: 0.0,
            widths: Mutex::new(HashMap::new()),
        };
        // Tallest and deepest glyphs at 100 px, baseline at y = 500.
        let tree = fonts.parse(&text_probe("ÁÉHgjpqy", 100.0))?;
        let bb = tree
            .root()
            .abs_bounding_box()
            .ok_or_else(|| anyhow::anyhow!("the font {FAMILY} didn't load"))?;
        fonts.ascent = (500.0 - bb.top() as f64) / 100.0;
        fonts.descent = (bb.bottom() as f64 - 500.0) / 100.0;
        anyhow::ensure!(fonts.ascent > 0.3, "the font {FAMILY} didn't load");
        Ok(fonts)
    }

    pub fn resolver(&self) -> usvg::FontdbResolver {
        let db = self.db.clone();
        usvg::FontdbResolver::new(move || db)
    }

    pub fn options() -> usvg::Options {
        usvg::Options {
            font_family: FAMILY.into(),
            ..Default::default()
        }
    }

    fn parse(&self, svg: &str) -> anyhow::Result<usvg::Tree> {
        let font = self.resolver();
        let resolvers = usvg::Resolvers {
            font: &font,
            ..Default::default()
        };
        Ok(usvg::Tree::from_str(svg, &Self::options(), &resolvers)?)
    }

    /// Width of one line of text, measured with the shaping resvg renders with.
    pub fn width(&self, text: &str, size: f64) -> f64 {
        let key = (text.to_string(), (size * 100.0) as u64);
        if let Some(w) = self.widths.lock().expect("lock").get(&key) {
            return *w;
        }
        let w = self
            .parse(&text_probe(text, size))
            .ok()
            .and_then(|t| t.root().abs_bounding_box())
            .map(|b| b.width() as f64)
            .unwrap_or(0.0);
        let mut cache = self.widths.lock().expect("lock");
        if cache.len() > 20_000 {
            cache.clear();
        }
        cache.insert(key, w);
        w
    }

    /// Greedy line breaking: explicit newlines start new lines, words wrap at `width`.
    /// A single word wider than the box stays on its own line.
    pub fn wrap(&self, text: &str, size: f64, width: f64) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                let candidate = if line.is_empty() {
                    word.to_string()
                } else {
                    format!("{line} {word}")
                };
                if !line.is_empty() && self.width(&candidate, size) > width {
                    lines.push(std::mem::replace(&mut line, word.to_string()));
                } else {
                    line = candidate;
                }
            }
            lines.push(line);
        }
        lines
    }

    /// The font file behind `/fonts/{name}`.
    pub fn file(&self, name: &str) -> Option<PathBuf> {
        FILES
            .iter()
            .find(|(_, f)| *f == name)
            .map(|(_, f)| self.dir.join(f))
    }
}

fn text_probe(text: &str, size: f64) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="1000"><text x="0" y="500" font-family="{FAMILY}, '{EMOJI_FAMILY}'" font-size="{size}">{}</text></svg>"#,
        super::sanitize::escape(text)
    )
}
