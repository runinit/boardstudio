//! KiCad S-expression footprint projection (native + wasm), shared 2D pad/bounds
//! helpers, and SVG graphics/pad rendering (wasm).
use boardstudio_core_kernel::generators::Expr;
use boardstudio_model::matrix::splay::rotate;
use boardstudio_model::model::Side;
use boardstudio_model::model::{Pad, PadShape, Vec2};
use {
    crate::generator_preview_defaults::generator_preview_defaults_from_parameters,
    boardstudio_model::model::PartDefinition,
    dioxus::prelude::*,
    std::{
        cell::RefCell,
        collections::{BTreeMap, BTreeSet, VecDeque},
        rc::Rc,
    },
};

pub use crate::board_layer::resolve_board_layer;
pub use crate::generator_preview_defaults::GeneratorPreviewDefaults;

/// Corner radius matching KiCad/BoardStudio 2D pad shapes.
pub fn pad_corner_radius(pad: &Pad) -> f64 {
    match &pad.shape {
        PadShape::Circle | PadShape::Oval => pad.size.x.min(pad.size.y) / 2.0,
        PadShape::Roundrect => pad.size.x.min(pad.size.y) / 4.0,
        PadShape::Rect => 0.0,
    }
}

/// Drill circle CSS class differentiating plated vs mechanical non-plated holes.
pub fn pad_drill_class(pad: &Pad) -> &'static str {
    if pad.plated == Some(false) {
        "fill-canvas stroke-geometry-outline stroke-[0.1] is-mechanical"
    } else {
        "fill-canvas stroke-geometry-outline stroke-[0.1]"
    }
}

/// Centered rectangle corner points for keycap/courtyard outlines.
pub fn rectangle_points(size: Vec2) -> Vec<Vec2> {
    vec![
        Vec2 {
            x: -size.x / 2.0,
            y: -size.y / 2.0,
        },
        Vec2 {
            x: size.x / 2.0,
            y: -size.y / 2.0,
        },
        Vec2 {
            x: size.x / 2.0,
            y: size.y / 2.0,
        },
        Vec2 {
            x: -size.x / 2.0,
            y: size.y / 2.0,
        },
    ]
}

/// Axis-aligned 2D bounding box accumulator for footprint graphics, pads, and outlines.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds2D {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    has_point: bool,
}

impl Bounds2D {
    pub fn include(&mut self, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if !self.has_point {
            self.min_x = x;
            self.min_y = y;
            self.max_x = x;
            self.max_y = y;
            self.has_point = true;
            return;
        }
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x);
        self.max_y = self.max_y.max(y);
    }

    pub fn include_vec2(&mut self, point: Vec2) {
        self.include(point.x, point.y);
    }

    pub fn include_points(&mut self, points: &[Vec2]) {
        for point in points {
            self.include_vec2(*point);
        }
    }

    pub fn include_transformed(&mut self, x: f64, y: f64, at: Vec2, degrees: f64) {
        let point = rotate(Vec2 { x, y }, degrees, Vec2::default());
        self.include(at.x + point.x, at.y + point.y);
    }

    pub fn include_pad(&mut self, pad: &Pad) {
        let rotation = pad.rotation.unwrap_or(0.0);
        for x in [-pad.size.x / 2.0, pad.size.x / 2.0] {
            for y in [-pad.size.y / 2.0, pad.size.y / 2.0] {
                self.include_transformed(x, y, pad.at, rotation);
            }
        }
    }

    pub fn include_graphic(&mut self, graphic: &Graphic) {
        // `point` already converts native Y into the preview frame.
        match &graphic.shape {
            Shape::Line(start, end) | Shape::Rect(start, end) => {
                self.include(start.0, start.1);
                self.include(end.0, end.1);
            }
            Shape::Arc(start, middle, end) => {
                self.include(start.0, start.1);
                self.include(middle.0, middle.1);
                self.include(end.0, end.1);
            }
            Shape::Circle(center, radius) => {
                self.include(center.0 - radius, center.1 - radius);
                self.include(center.0 + radius, center.1 + radius);
            }
            Shape::Polygon(points, _) => {
                for point in points {
                    self.include(point.0, point.1);
                }
            }
            Shape::Text(at, _) => self.include(at.0, at.1),
        }
    }

    /// `(min_x, min_y, max_x, max_y)` when at least one finite point was included.
    pub fn finish(&self) -> Option<(f64, f64, f64, f64)> {
        self.has_point
            .then_some((self.min_x, self.min_y, self.max_x, self.max_y))
    }

    /// `(min_x, min_y, width, height)` for SVG `rect` bounds.
    pub fn rect(&self) -> Option<(f64, f64, f64, f64)> {
        let (min_x, min_y, max_x, max_y) = self.finish()?;
        Some((min_x, min_y, max_x - min_x, max_y - min_y))
    }

    /// SVG `viewBox` string in Y-flipped preview coordinates with symmetric `margin`.
    pub fn view_box(&self, margin: f64) -> Option<String> {
        let (min_x, min_y, max_x, max_y) = self.finish()?;
        Some(format!(
            "{:.3} {:.3} {:.3} {:.3}",
            min_x - margin,
            -(max_y + margin),
            max_x - min_x + margin * 2.0,
            max_y - min_y + margin * 2.0
        ))
    }
}

/// Bounding `(x, y, width, height)` of `points`, or `None` when empty/non-finite.
pub fn points_rect(points: &[Vec2]) -> Option<(f64, f64, f64, f64)> {
    let mut bounds = Bounds2D::default();
    bounds.include_points(points);
    bounds.rect()
}

/// Courtyard `(width, height, center)`, falling back to `(fallback.0, fallback.1, (0, 0))`
/// when `points` yields no finite bounding rectangle.
pub fn courtyard_size_and_center(points: &[Vec2], fallback: (f64, f64)) -> (f64, f64, Vec2) {
    let mut bounds = Bounds2D::default();
    bounds.include_points(points);
    match bounds.finish() {
        Some((min_x, min_y, max_x, max_y)) => (
            max_x - min_x,
            max_y - min_y,
            Vec2 {
                x: (min_x + max_x) / 2.0,
                y: (min_y + max_y) / 2.0,
            },
        ),
        None => (fallback.0, fallback.1, Vec2 { x: 0.0, y: 0.0 }),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Point(pub f64, pub f64);

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line(Point, Point),
    Arc(Point, Point, Point),
    Rect(Point, Point),
    Circle(Point, f64),
    Polygon(Vec<Point>, bool),
    Text(Point, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graphic {
    pub layer: String,
    pub shape: Shape,
}

fn child<'a>(form: &'a [Expr], name: &str) -> Option<&'a [Expr]> {
    boardstudio_core_kernel::generators::child(form, name)
}

fn scalar(form: &[Expr], index: usize) -> Option<&str> {
    form.get(index)?.value().ok()
}

fn number(form: &[Expr], index: usize) -> Option<f64> {
    scalar(form, index)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn point(form: Option<&[Expr]>) -> Option<Point> {
    let form = form?;
    Some(Point(number(form, 1)?, -number(form, 2)?))
}

fn descendant<'a>(form: &'a [Expr], name: &str) -> Option<&'a [Expr]> {
    child(form, name).or_else(|| {
        form.iter()
            .filter_map(Expr::as_list)
            .find_map(|v| descendant(v, name))
    })
}

fn shape(form: &[Expr], kind: &str) -> Option<Shape> {
    let start = || point(child(form, "start"));
    let end = || point(child(form, "end"));
    if kind.ends_with("_line") {
        Some(Shape::Line(start()?, end()?))
    } else if kind.ends_with("_arc") {
        let (a, b) = (start()?, end()?);
        if let Some(mid) = point(child(form, "mid")) {
            Some(Shape::Arc(a, mid, b))
        } else {
            let angle = -number(child(form, "angle")?, 1)?.to_radians();
            let rotate = |portion: f64| {
                let (s, c) = (angle * portion).sin_cos();
                Point(
                    a.0 + (b.0 - a.0) * c - (b.1 - a.1) * s,
                    a.1 + (b.0 - a.0) * s + (b.1 - a.1) * c,
                )
            };
            Some(Shape::Arc(b.clone(), rotate(0.5), rotate(1.0)))
        }
    } else if kind.ends_with("_rect") {
        Some(Shape::Rect(start()?, end()?))
    } else if kind.ends_with("_circle") {
        let (c, e) = (point(child(form, "center"))?, end()?);
        Some(Shape::Circle(c.clone(), (e.0 - c.0).hypot(e.1 - c.1)))
    } else if kind.ends_with("_poly") || kind == "zone" {
        let pts: Vec<_> = descendant(form, "pts")?
            .iter()
            .filter_map(Expr::as_list)
            .filter(|v| scalar(v, 0) == Some("xy"))
            .filter_map(|v| point(Some(v)))
            .collect();
        (pts.len() >= 3).then(|| Shape::Polygon(pts, child(form, "keepout").is_some()))
    } else if kind.ends_with("_text") {
        if form
            .iter()
            .any(|v| matches!(v, Expr::Atom(t) if t == "hide"))
            || (kind == "fp_text" && scalar(form, 1) == Some("reference"))
        {
            return None;
        }
        let text = scalar(form, if kind == "fp_text" { 2 } else { 1 })?;
        (!text.is_empty()).then(|| Some(Shape::Text(point(child(form, "at"))?, text.to_owned())))?
    } else {
        None
    }
}

pub fn project(forms: &[Expr]) -> Vec<Graphic> {
    fn visit(node: &Expr, output: &mut Vec<Graphic>) {
        let Some(form) = node.as_list() else { return };
        if let Some(kind) = scalar(form, 0)
            && matches!(
                kind,
                "fp_line"
                    | "gr_line"
                    | "fp_arc"
                    | "gr_arc"
                    | "fp_rect"
                    | "gr_rect"
                    | "fp_circle"
                    | "gr_circle"
                    | "fp_poly"
                    | "gr_poly"
                    | "fp_text"
                    | "gr_text"
                    | "zone"
            )
            && let Some(shape) = shape(form, kind)
        {
            output.push(Graphic {
                layer: child(form, "layer")
                    .and_then(|v| scalar(v, 1))
                    .unwrap_or("Other graphics")
                    .to_owned(),
                shape,
            });
        }
        for item in form {
            visit(item, output);
        }
    }
    let mut output = Vec::new();
    for form in forms {
        visit(form, &mut output);
    }
    output
}

pub type Drawings = Rc<Vec<Graphic>>;

thread_local! {
    static CACHE: RefCell<VecDeque<(String, Drawings)>> = const { RefCell::new(VecDeque::new()) };
}

pub async fn generator_preview_defaults(
    source: &str,
) -> Result<Option<GeneratorPreviewDefaults>, String> {
    if !boardstudio_core_kernel::generators::is_generator(source) {
        return Ok(None);
    }
    let parameters = boardstudio_core_kernel::generators::parameter_schema(source)?;
    Ok(Some(generator_preview_defaults_from_parameters(
        &serde_json::to_value(parameters).map_err(|error| error.to_string())?,
    )))
}

fn drawings_cache_key(
    definition: &PartDefinition,
    parameters: &Option<BTreeMap<String, serde_json::Value>>,
    include_keycap: Option<bool>,
) -> Option<String> {
    let generator = definition.generator.as_ref()?;
    let mut merged = generator.parameters.clone();
    if let Some(overrides) = parameters {
        merged.extend(overrides.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    if let Some(include_keycap) = include_keycap {
        merged.insert(
            "include_keycap".into(),
            serde_json::Value::Bool(include_keycap),
        );
    }
    serde_json::to_string(&(&generator.source, &merged)).ok()
}

pub fn generator_drawings_sync(
    source_definition: &PartDefinition,
    parameters: &Option<BTreeMap<String, serde_json::Value>>,
    include_keycap: Option<bool>,
) -> Result<Option<Drawings>, String> {
    let Some(generator) = source_definition.generator.as_ref() else {
        return Ok(None);
    };
    let key = drawings_cache_key(source_definition, parameters, include_keycap)
        .ok_or_else(|| "Failed to encode footprint generator cache key.".to_owned())?;
    if let Some(result) = CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(k, _)| k == &key)
            .map(|(_, v)| v.clone())
    }) {
        return Ok(Some(result));
    }
    let source = generator.source.as_str();
    if !boardstudio_core_kernel::generators::is_generator(source) {
        return Ok(None);
    }
    let mut definition = source_definition.clone();
    if let Some(generator) = definition.generator.as_mut() {
        if let Some(overrides) = parameters {
            generator
                .parameters
                .extend(overrides.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Some(include_keycap) = include_keycap {
            generator.parameters.insert(
                "include_keycap".into(),
                serde_json::Value::Bool(include_keycap),
            );
        }
    }
    let rendered = boardstudio_core_kernel::generators::render_forms(&definition, None)?;
    let result = Rc::new(project(&rendered));
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 128 {
            cache.pop_front();
        }
        cache.push_back((key, result.clone()));
    });
    Ok(Some(result))
}

pub async fn generator_drawings(
    source_definition: PartDefinition,
    parameters: Option<BTreeMap<String, serde_json::Value>>,
    include_keycap: Option<bool>,
) -> Result<Option<Drawings>, String> {
    generator_drawings_sync(&source_definition, &parameters, include_keycap)
}

pub fn render_footprint_graphics(
    definition: &PartDefinition,
    parameters: &Option<BTreeMap<String, serde_json::Value>>,
    hidden_layers: Option<&BTreeSet<String>>,
    part_side: Option<&Side>,
) -> Element {
    let result = generator_drawings_sync(definition, parameters, Some(false));
    match result {
        Ok(Some(items)) => rsx! {
            g { "data-status": "ready", "aria-hidden": "true",
                for (index, graphic) in items.iter().enumerate() {
                    if !hidden_layers
                        .zip(part_side)
                        .is_some_and(|(h, s)| h.contains(&resolve_board_layer(&graphic.layer, s)))
                    {
                        {render_graphic_element(graphic, index)}
                    }
                }
            }
        },
        Ok(None) => rsx! { g { "data-status": "ready", "aria-hidden": "true" } },
        Err(error) => rsx! {
            g { class: "fill-destructive [font:1.5px_var(--theme-font-sans)] pointer-events-none", "data-status": "error",
                title { "Footprint graphics unavailable: {error}. Toggle Footprints to retry." }
                text { x: 0, y: 3, transform: "scale(1,-1)", "Graphics unavailable" }
            }
        },
    }
}

#[component]
pub fn FootprintGraphics(
    definition: PartDefinition,
    parameters: Option<BTreeMap<String, serde_json::Value>>,
    #[props(default)] hidden_layers: Option<BTreeSet<String>>,
    #[props(default)] part_side: Option<Side>,
) -> Element {
    render_footprint_graphics(
        &definition,
        &parameters,
        hidden_layers.as_ref(),
        part_side.as_ref(),
    )
}

pub fn render_graphic_element(graphic: &Graphic, key_index: usize) -> Element {
    let layer = graphic.layer.as_str();
    match &graphic.shape {
        Shape::Line(a, b) => {
            rsx! { line { key: "{key_index}", class: "fill-none stroke-geometry-graphic [stroke-width:0.15] [stroke-linecap:round] [stroke-linejoin:round] pointer-events-none", "data-layer": "{layer}", x1: a.0, y1: a.1, x2: b.0, y2: b.1 } }
        }
        Shape::Arc(a, m, b) => {
            rsx! { path { key: "{key_index}", class: "fill-none stroke-geometry-graphic [stroke-width:0.15] [stroke-linecap:round] [stroke-linejoin:round] pointer-events-none", "data-layer": "{layer}", d: format!("M {} {} Q {} {} {} {}", a.0, a.1, 2.0 * m.0 - (a.0 + b.0) / 2.0, 2.0 * m.1 - (a.1 + b.1) / 2.0, b.0, b.1) } }
        }
        Shape::Rect(a, b) => {
            rsx! { rect { key: "{key_index}", class: "fill-none stroke-geometry-graphic [stroke-width:0.15] [stroke-linecap:round] [stroke-linejoin:round] pointer-events-none", "data-layer": "{layer}", x: a.0.min(b.0), y: a.1.min(b.1), width: (b.0 - a.0).abs(), height: (b.1 - a.1).abs() } }
        }
        Shape::Circle(c, r) => {
            rsx! { circle { key: "{key_index}", class: "fill-none stroke-geometry-graphic [stroke-width:0.15] [stroke-linecap:round] [stroke-linejoin:round] pointer-events-none", "data-layer": "{layer}", cx: c.0, cy: c.1, r: *r } }
        }
        Shape::Polygon(pts, keepout) => {
            rsx! { polygon { key: "{key_index}", class: if *keepout { "fill-none stroke-geometry-graphic [stroke-width:0.12] [stroke-dasharray:0.5_0.5] pointer-events-none" } else { "fill-geometry-zone stroke-geometry-graphic [stroke-width:0.12] pointer-events-none" }, "data-layer": "{layer}", points: pts.iter().map(|p| format!("{},{}", p.0, p.1)).collect::<Vec<_>>().join(" ") } }
        }
        Shape::Text(at, text) => {
            rsx! { text { key: "{key_index}", class: "fill-geometry-label [font:0.8px_var(--theme-font-mono)] pointer-events-none", "data-layer": "{layer}", transform: "scale(1,-1)", x: at.0, y: -at.1, "{text}" } }
        }
    }
}

#[component]
pub fn GraphicElement(graphic: Graphic, hidden: bool) -> Element {
    if hidden {
        return rsx! {};
    }
    render_graphic_element(&graphic, 0)
}

pub fn pad_transform(pad: &Pad) -> String {
    format!(
        "translate({} {}) rotate({})",
        pad.at.x,
        pad.at.y,
        pad.rotation.unwrap_or(0.0)
    )
}

pub struct PadRenderStyle<'a> {
    pub show_copper: bool,
    pub show_drill: bool,
    pub show_number: bool,
    pub copper_layer: Option<&'a str>,
    pub drill_layer: Option<&'a str>,
    pub rect_class: Option<&'a str>,
    pub drill_class: &'a str,
    pub require_positive_drill: bool,
}

pub fn render_pad_contents(pad: &Pad, style: PadRenderStyle<'_>) -> Element {
    let rx = pad_corner_radius(pad);
    let drill = pad
        .drill
        .filter(|drill| style.show_drill && (!style.require_positive_drill || *drill > 0.0));
    rsx! {
        if style.show_copper {
            rect {
                class: style.rect_class,
                "data-layer": style.copper_layer,
                x: "{-pad.size.x / 2.0}",
                y: "{-pad.size.y / 2.0}",
                width: "{pad.size.x}",
                height: "{pad.size.y}",
                rx: "{rx}",
            }
        }
        if let Some(drill) = drill {
            circle {
                class: "{style.drill_class}",
                "data-layer": style.drill_layer,
                r: "{drill / 2.0}",
            }
        }
        if style.show_number {
            text {
                class: "font-mono text-[1.8px] fill-geometry-label pointer-events-none",
                "data-layer": "Pad numbers",
                transform: "scale(1,-1)",
                text_anchor: "middle",
                x: "0",
                y: "{-pad.size.y / 2.0 - 0.7}",
                "{pad.number}"
            }
        }
    }
}

pub fn render_pad_svg(pad: &Pad, style: PadRenderStyle<'_>) -> Element {
    let transform = pad_transform(pad);
    rsx! {
        g { transform: "{transform}",
            {render_pad_contents(pad, style)}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_core_kernel::generators::parse_forms;

    fn sample_pad(shape: PadShape, size: Vec2, plated: Option<bool>) -> Pad {
        Pad {
            id: "pad-1".into(),
            number: "1".into(),
            at: Vec2 { x: 2.0, y: -1.0 },
            size,
            shape,
            drill: Some(1.0),
            plated,
            side: None,
            rotation: Some(90.0),
            net_id: None,
        }
    }

    #[test]
    fn pad_radius_and_drill_class_match_pad_shape_and_plating() {
        let roundrect = sample_pad(PadShape::Roundrect, Vec2 { x: 4.0, y: 2.0 }, Some(true));
        let circle = sample_pad(PadShape::Circle, Vec2 { x: 4.0, y: 2.0 }, Some(false));
        let rect = sample_pad(PadShape::Rect, Vec2 { x: 4.0, y: 2.0 }, None);

        assert_eq!(pad_corner_radius(&roundrect), 0.5);
        assert_eq!(pad_corner_radius(&circle), 1.0);
        assert_eq!(pad_corner_radius(&rect), 0.0);
        assert_ne!(
            pad_drill_class(&circle),
            pad_drill_class(&roundrect),
            "an unplated drill is styled apart from a plated one"
        );
    }

    #[test]
    fn bounds2d_and_courtyard_helpers_track_points_and_rotated_pads() {
        let pts = [Vec2 { x: -2.0, y: 1.0 }, Vec2 { x: 4.0, y: 5.0 }];
        assert_eq!(points_rect(&pts), Some((-2.0, 1.0, 6.0, 4.0)));
        assert_eq!(
            courtyard_size_and_center(&pts, (10.0, 6.0)),
            (6.0, 4.0, Vec2 { x: 1.0, y: 3.0 })
        );
        assert_eq!(
            courtyard_size_and_center(&[], (10.0, 6.0)),
            (10.0, 6.0, Vec2 { x: 0.0, y: 0.0 })
        );

        let mut bounds = Bounds2D::default();
        let rotated = sample_pad(PadShape::Rect, Vec2 { x: 4.0, y: 2.0 }, None);
        bounds.include_pad(&rotated);
        let (min_x, min_y, max_x, max_y) = bounds.finish().expect("pad bounds");
        assert!((min_x - 1.0).abs() < 1e-9);
        assert!((max_x - 3.0).abs() < 1e-9);
        assert!((min_y - (-3.0)).abs() < 1e-9);
        assert!((max_y - 1.0).abs() < 1e-9);
        let view_box = bounds.view_box(3.0).expect("view box");
        let [x, y, w, h]: [f64; 4] = view_box
            .split_whitespace()
            .map(|number| number.parse().expect("numeric view box"))
            .collect::<Vec<_>>()
            .try_into()
            .expect("four view box numbers");
        // Y is flipped into render space, so only X is asserted as an origin; Y as a span.
        assert!((x - (min_x - 3.0)).abs() < 1e-9);
        assert!(y.is_finite());
        assert!((w - (max_x - min_x + 6.0)).abs() < 1e-9);
        assert!((h - (max_y - min_y + 6.0)).abs() < 1e-9);
    }

    #[test]
    fn projects_nested_graphics_arcs_text_and_keepouts() {
        let forms = parse_forms(
            r#"(footprint part
                (fp_line (start 2 3) (end 4 -5) (layer "F.SilkS"))
                (fp_text reference REF** (at 0 0))
                (fp_text user "Hello" (at 1 2))
                (fp_text user hidden (at 1 2) hide)
                (fp_line (start NaN 0) (end 1 2))
                (fp_arc (start 1 0) (mid 0 1) (end -1 0))
                (gr_arc (start 0 0) (end 1 0) (angle 180))
                (zone (keepout) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 2)))))"#,
        )
        .unwrap();
        let res = project(&forms);
        assert_eq!(
            res[0],
            Graphic {
                layer: "F.SilkS".into(),
                shape: Shape::Line(Point(2.0, -3.0), Point(4.0, 5.0))
            }
        );
        assert_eq!(res[1].shape, Shape::Text(Point(1.0, -2.0), "Hello".into()));
        assert_eq!(
            res[2].shape,
            Shape::Arc(Point(1.0, 0.0), Point(0.0, -1.0), Point(-1.0, 0.0))
        );
        assert!(matches!(res[3].shape, Shape::Arc(_, _, _)));
        assert!(matches!(res[4].shape, Shape::Polygon(ref pts, true) if pts.len() == 3));
    }
}

#[cfg(test)]
mod behavior_tests;
