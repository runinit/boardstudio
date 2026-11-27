//! Single source of truth for a footprint's effective courtyard: the authored
//! polygon when one exists, otherwise a conservative inferred rectangle.
use crate::model::{Part, PartDefinition, PartKind, Vec2};
use std::borrow::Cow;

/// Margin (mm) added around pad copper when a courtyard is inferred.
pub const INFERRED_COURTYARD_MARGIN: f64 = 0.25;
/// Cherry-MX-class switch housing footprint (mm), the keep-out a switch needs
/// even when its definition carries only pads.
pub const SWITCH_BODY_MM: f64 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CourtyardSource {
    Authored,
    Inferred,
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedCourtyard<'a> {
    pub source: CourtyardSource,
    pub points: Cow<'a, [Vec2]>,
}

impl ResolvedCourtyard<'_> {
    const MISSING: Self = Self {
        source: CourtyardSource::Missing,
        points: Cow::Borrowed(&[]),
    };

    /// Non-blocking warning for an authored footprint whose courtyard is not
    /// authored; utilities never carry a keep-out.
    pub fn warning(&self, definition: &PartDefinition) -> Option<String> {
        courtyard_warning(definition, self.source)
    }
}

/// Non-blocking warning for an authored footprint whose courtyard is not
/// authored; utilities never carry a keep-out.
pub fn courtyard_warning(definition: &PartDefinition, source: CourtyardSource) -> Option<String> {
    if source == CourtyardSource::Authored || definition.kind == PartKind::Utility {
        return None;
    }
    Some(if source == CourtyardSource::Inferred {
        format!(
            "Footprint {} has no authored courtyard; an approximate rectangle was inferred",
            definition.id
        )
    } else {
        format!(
            "Footprint {} has no courtyard; exports omit its courtyard keep-out",
            definition.id
        )
    })
}

/// Axis-aligned `(min_x, min_y, max_x, max_y)`.
type Rect = (f64, f64, f64, f64);

fn union(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
        (a, b) => a.or(b),
    }
}

impl PartDefinition {
    /// The courtyard every consumer should use. An authored polygon (three or
    /// more points) is borrowed unchanged; otherwise non-utility parts get the
    /// rectangle covering their keycap (or 14 mm switch housing) and every pad
    /// plus [`INFERRED_COURTYARD_MARGIN`]. `part_keycap` overrides the
    /// definition keycap for a placed part.
    pub fn effective_courtyard(&self, part_keycap: Option<Vec2>) -> ResolvedCourtyard<'_> {
        if self.courtyard.len() >= 3 {
            return ResolvedCourtyard {
                source: CourtyardSource::Authored,
                points: Cow::Borrowed(&self.courtyard),
            };
        }
        if self.kind == PartKind::Utility {
            return ResolvedCourtyard::MISSING;
        }
        let body = part_keycap
            .or(self.keycap)
            .filter(|size| size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0)
            .or_else(|| {
                (self.kind == PartKind::Switch).then_some(Vec2 {
                    x: SWITCH_BODY_MM,
                    y: SWITCH_BODY_MM,
                })
            })
            .map(|size| (-size.x * 0.5, -size.y * 0.5, size.x * 0.5, size.y * 0.5));
        let pads = self
            .pads
            .iter()
            .filter(|pad| {
                pad.at.x.is_finite()
                    && pad.at.y.is_finite()
                    && pad.size.x.is_finite()
                    && pad.size.y.is_finite()
                    && pad.size.x > 0.0
                    && pad.size.y > 0.0
                    && pad.rotation.is_none_or(f64::is_finite)
            })
            .map(|pad| {
                let (hx, hy) = (pad.size.x * 0.5, pad.size.y * 0.5);
                let (sin, cos) = pad.rotation.unwrap_or(0.0).to_radians().sin_cos();
                let (ex, ey) = (
                    hx * cos.abs() + hy * sin.abs(),
                    hx * sin.abs() + hy * cos.abs(),
                );
                (
                    pad.at.x - ex - INFERRED_COURTYARD_MARGIN,
                    pad.at.y - ey - INFERRED_COURTYARD_MARGIN,
                    pad.at.x + ex + INFERRED_COURTYARD_MARGIN,
                    pad.at.y + ey + INFERRED_COURTYARD_MARGIN,
                )
            })
            .fold(None, |acc, rect| union(acc, Some(rect)));
        match union(body, pads) {
            Some((min_x, min_y, max_x, max_y))
                if min_x.is_finite()
                    && min_y.is_finite()
                    && max_x.is_finite()
                    && max_y.is_finite()
                    && max_x > min_x
                    && max_y > min_y =>
            {
                ResolvedCourtyard {
                    source: CourtyardSource::Inferred,
                    points: Cow::Owned(vec![
                        Vec2 { x: min_x, y: min_y },
                        Vec2 { x: max_x, y: min_y },
                        Vec2 { x: max_x, y: max_y },
                        Vec2 { x: min_x, y: max_y },
                    ]),
                }
            }
            _ => ResolvedCourtyard::MISSING,
        }
    }
}

impl Part {
    /// Model-only assembly members carry `visualOnly: true` and are not
    /// fabricated components, so courtyard warnings skip them.
    pub fn is_visual_only(&self) -> bool {
        self.properties
            .as_ref()
            .and_then(|properties| properties.get("visualOnly"))
            .and_then(serde_json::Value::as_bool)
            == Some(true)
    }
}
