//! The layered document (PLAN.md §6): a canvas and a stack of layers, bottom to top. Every
//! layer is a box (`transform`) whose content is drawn in the box's own coordinates, so move,
//! resize and rotate work the same for every type.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Limits that keep one document from exhausting a small server.
pub const MAX_SIDE: u32 = 8192;
pub const MAX_LAYERS: usize = 200;
pub const MAX_TEXT: usize = 2000;
pub const MAX_SVG: usize = 256 * 1024;
pub const MAX_POINTS: usize = 50_000;
pub const MAX_SLOT: usize = 40;

/// What the editor draws on.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct Canvas {
    #[schema(example = 1080, minimum = 1, maximum = 8192)]
    pub width: u32,
    #[schema(example = 1200, minimum = 1, maximum = 8192)]
    pub height: u32,
    /// CSS color, or `null` for transparent.
    #[serde(default)]
    #[schema(example = "#ffffff")]
    pub background: Option<String>,
    /// Clockwise rotation of the whole result: 0, 90, 180 or 270. The output is
    /// `height × width` for 90 and 270.
    #[serde(default)]
    pub rotation: u32,
}

/// A layer's box in canvas pixels. Content is scaled into it; `rotation` (degrees,
/// clockwise) turns it around its center.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq, Default)]
pub struct Transform {
    #[schema(example = 40)]
    pub x: f64,
    #[schema(example = 40)]
    pub y: f64,
    #[schema(example = 1000)]
    pub width: f64,
    /// For text layers the server sets this from the wrapped lines.
    #[schema(example = 200)]
    pub height: f64,
    #[serde(default)]
    pub rotation: f64,
}

/// One layer. `type` picks the kind; the other fields are common to all kinds.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct Layer {
    /// Assigned by the server when omitted.
    #[serde(default)]
    #[schema(example = "l_3f2a1b0c")]
    pub id: String,
    /// Shown in the layer list.
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub visible: bool,
    /// The editor won't select or move a locked layer (the API still changes it).
    #[serde(default)]
    pub locked: bool,
    /// 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
    /// Defaults depend on the kind (e.g. a new image fills the canvas).
    #[serde(default)]
    pub transform: Option<Transform>,
    /// Template slot name (image and text layers only): `fill` in `POST /documents` replaces
    /// a text slot's text or an image slot's picture. Letters, digits, `-` and `_`.
    #[serde(default)]
    #[schema(example = "top")]
    pub slot: Option<String>,
    #[serde(flatten)]
    pub kind: LayerKind,
}

fn yes() -> bool {
    true
}
fn one() -> f64 {
    1.0
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerKind {
    /// A bitmap: a meme from the library or an uploaded asset, stretched to the box. An image
    /// slot without a source is an empty placeholder.
    Image(ImageLayer),
    /// A caption. Lines wrap to the box width; the server sets the box height.
    Text(TextLayer),
    /// A rectangle, ellipse, line or arrow filling the box. Lines and arrows run left to
    /// right through the middle of the box; rotate the layer to point them elsewhere.
    Shape(ShapeLayer),
    /// Freehand strokes. The eraser only removes this layer's own strokes.
    Drawing(DrawingLayer),
    /// Raw SVG markup, sanitized on write (no scripts, event handlers, foreignObject or
    /// external references).
    Svg(SvgLayer),
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct ImageLayer {
    /// `null` only for an empty template slot (drawn as a placeholder).
    #[serde(default)]
    pub source: Option<ImageSource>,
}

/// Where an image layer's pixels come from.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum ImageSource {
    /// A meme in the library.
    Meme {
        #[schema(example = "m_8c1b2a3d4e5f6071")]
        meme: String,
    },
    /// An uploaded asset (`POST /assets`).
    Asset {
        #[schema(example = "a_1a2b3c4d5e6f7081")]
        asset: String,
    },
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct TextLayer {
    #[schema(example = "WHEN THE API WORKS")]
    pub text: String,
    /// Font size in canvas pixels.
    #[serde(default = "text_size")]
    #[schema(example = 96)]
    pub size: f64,
    #[serde(default = "white")]
    #[schema(example = "#ffffff")]
    pub fill: String,
    /// Outline color, drawn under the fill; `null` for none.
    #[serde(default = "black")]
    #[schema(example = "#000000")]
    pub stroke: Option<String>,
    /// Outline width as a fraction of `size` (the classic meme look is about 0.08).
    #[serde(default = "stroke_ratio")]
    pub stroke_width: f64,
    #[serde(default)]
    pub align: Align,
    /// Line height as a multiple of `size`.
    #[serde(default = "line_height")]
    pub line_height: f64,
    #[serde(default = "yes")]
    pub uppercase: bool,
}

fn text_size() -> f64 {
    72.0
}
fn white() -> String {
    "#ffffff".into()
}
fn black() -> Option<String> {
    Some("#000000".into())
}
fn stroke_ratio() -> f64 {
    0.08
}
fn line_height() -> f64 {
    1.15
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct ShapeLayer {
    pub shape: Shape,
    /// `null` for no fill (lines and arrows have none).
    #[serde(default)]
    #[schema(example = "#facc15")]
    pub fill: Option<String>,
    #[serde(default = "black")]
    #[schema(example = "#000000")]
    pub stroke: Option<String>,
    #[serde(default = "shape_stroke")]
    pub stroke_width: f64,
    /// Rounded corners for rectangles.
    #[serde(default)]
    pub corner_radius: f64,
}

fn shape_stroke() -> f64 {
    8.0
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Rect,
    Ellipse,
    Line,
    Arrow,
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq, Default)]
pub struct DrawingLayer {
    /// The coordinate space of the points, `[width, height]`; scaled to the box. Defaults to
    /// the box size when the layer is created.
    #[serde(default)]
    pub view: Option<[f64; 2]>,
    #[serde(default)]
    pub strokes: Vec<Stroke>,
    /// Eraser strokes: they cut through this layer's strokes only.
    #[serde(default)]
    pub erase: Vec<EraseStroke>,
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct Stroke {
    /// `[[x, y], …]` in `view` coordinates.
    #[schema(value_type = Vec<Vec<f64>>, example = json!([[10, 10], [200, 80]]))]
    pub points: Vec<[f64; 2]>,
    #[serde(default = "black_color")]
    pub color: String,
    #[serde(default = "pen")]
    pub width: f64,
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct EraseStroke {
    #[schema(value_type = Vec<Vec<f64>>)]
    pub points: Vec<[f64; 2]>,
    #[serde(default = "eraser")]
    pub width: f64,
}

fn black_color() -> String {
    "#000000".into()
}
fn pen() -> f64 {
    6.0
}
fn eraser() -> f64 {
    24.0
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct SvgLayer {
    /// A complete `<svg>` element. It is scaled into the box using its `viewBox`.
    #[schema(example = "<svg viewBox='0 0 100 100'><circle cx='50' cy='50' r='40' fill='red'/></svg>")]
    pub markup: String,
}

/// A document's content: what `PUT /documents/{id}` and `POST /render` take.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq)]
pub struct Content {
    pub canvas: Canvas,
    #[serde(default)]
    pub layers: Vec<Layer>,
}

impl Layer {
    pub fn transform(&self) -> Transform {
        self.transform.clone().unwrap_or_default()
    }
}

impl Canvas {
    /// Output size after rotation.
    pub fn output_size(&self) -> (u32, u32) {
        if self.rotation % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}
