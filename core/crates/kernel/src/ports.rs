//! Edge-access port datums shared by automatic envelopes and outline validation.
//!
//! A [`PortInterface`] declares an exterior-access anchor (`at`) and an outward exit
//! direction (`out`) in the part's local frame. Automatic envelopes stop flush at the
//! datum plane instead of wrapping margin past USB-C ports, side switches and TRRS
//! barrels, while validation treats port-face body protrusion as non-blocking as long
//! as the required pads and drills stay supported.
use crate::geometry2d::{FloatPath as Path, FloatShapes as Shapes, snap};
use crate::model::{Part, PartDefinition, Pose2, Side, Vec2};
use boardstudio_contracts::PortInterface;

/// Interfaces for one placement: the definition's declared `port_interfaces` first, else
/// the footprints registry at the part's merged generator parameters (saved definitions
/// predate the metadata). Shares [`live_anchor`] and [`registry_interfaces`] with
/// mechanical-base port resolution, so the staggered-reversible TRRS barrel shift and
/// `out` normalization agree everywhere; interfaces with a non-finite anchor or a
/// degenerate exit direction are dropped.
pub fn resolve_interfaces(part: &Part, definition: &PartDefinition) -> Vec<PortInterface> {
    let mut interfaces = if definition.port_interfaces.is_empty() {
        registry_interfaces(part, definition)
    } else {
        definition.port_interfaces.clone()
    };
    for interface in &mut interfaces {
        interface.at = live_anchor(part, definition, interface);
        let length = interface.out.x.hypot(interface.out.y);
        if length.is_finite() && length > 1e-9 {
            interface.out.x /= length;
            interface.out.y /= length;
        }
    }
    interfaces.retain(|interface| {
        [interface.at.x, interface.at.y]
            .iter()
            .all(|v| v.is_finite())
            && [interface.out.x, interface.out.y]
                .iter()
                .all(|v| v.is_finite())
            && interface.out.x.hypot(interface.out.y) > 1e-9
    });
    interfaces
}

/// The interface anchor with live generator flags applied. The catalogue computes
/// `port_interfaces` at default parameters, but the staggered reversible TRRS layout
/// moves the barrel by half a pin pitch, so the part's merged flags win exactly as
/// they do in the footprint renderer.
pub fn live_anchor(part: &Part, definition: &PartDefinition, interface: &PortInterface) -> Vec2 {
    let mut at = interface.at;
    let trrs = definition
        .generator
        .as_ref()
        .and_then(|generator| generator.source.strip_prefix("ceoloide/"))
        == Some("trrs_pj320a");
    if trrs && interface.id == "trrs" {
        at.x = if trrs_stagger(part, definition) {
            1.15
        } else {
            0.0
        };
    }
    at
}

/// Whether the staggered reversible TRRS layout shifts the barrel center.
pub fn trrs_stagger(part: &Part, definition: &PartDefinition) -> bool {
    part.generator_flag(definition, "reversible", false)
        && !part.generator_flag(definition, "symmetric", false)
}

/// Registry fallback for saved definitions that predate `port_interfaces`.
pub fn registry_interfaces(part: &Part, definition: &PartDefinition) -> Vec<PortInterface> {
    let Some(generator) = definition.generator.as_ref() else {
        return Vec::new();
    };
    if let Some(overrides) = &part.generator_parameters {
        let mut parameters = generator.parameters.clone();
        parameters.extend(overrides.clone());
        boardstudio_footprints::registry::port_interfaces(&generator.source, &parameters)
    } else {
        boardstudio_footprints::registry::port_interfaces(&generator.source, &generator.parameters)
    }
}

/// One port's flush datum in world space: a point on the plane plus the outward unit normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortDatum {
    pub at: Vec2,
    pub out: Vec2,
}

/// Transforms one interface into world space at the part's evaluated pose. `Side::Back`
/// mirrors local X exactly like [`crate::geometry2d::part_to_world`]; the exit direction
/// rotates with the pose but ignores its translation.
pub fn datum_world(side: Side, pose: &Pose2, interface: &PortInterface) -> Option<PortDatum> {
    if ![interface.at.x, interface.at.y]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let length = interface.out.x.hypot(interface.out.y);
    if ![interface.out.x, interface.out.y]
        .iter()
        .all(|v| v.is_finite())
        || !length.is_finite()
        || length <= 1e-9
    {
        return None;
    }
    let x = if side == Side::Back {
        -interface.out.x / length
    } else {
        interface.out.x / length
    };
    let y = interface.out.y / length;
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    Some(PortDatum {
        at: crate::geometry2d::part_to_world(interface.at, pose, side),
        out: Vec2 {
            x: x * cos - y * sin,
            y: x * sin + y * cos,
        },
    })
}

/// Sutherland–Hodgman clip keeping the datum-side half-plane `dot(p - at, out) <= 0`.
/// Points on the plane are kept so a flush edge survives verbatim.
pub fn clip_path_to_datum(path: &[[f64; 2]], datum: &PortDatum) -> Path {
    if path.is_empty() {
        return Path::new();
    }
    let distance =
        |p: &[f64; 2]| (p[0] - datum.at.x) * datum.out.x + (p[1] - datum.at.y) * datum.out.y;
    let mut out = Path::new();
    for (index, current) in path.iter().enumerate() {
        let previous = path[(index + path.len() - 1) % path.len()];
        let current_inside = distance(current) <= 1e-9;
        let previous_inside = distance(&previous) <= 1e-9;
        if current_inside {
            if !previous_inside {
                out.push(datum_crossing(previous, *current, datum));
            }
            out.push(*current);
        } else if previous_inside {
            out.push(datum_crossing(previous, *current, datum));
        }
    }
    out
}

fn datum_crossing(a: [f64; 2], b: [f64; 2], datum: &PortDatum) -> [f64; 2] {
    let da = (a[0] - datum.at.x) * datum.out.x + (a[1] - datum.at.y) * datum.out.y;
    let db = (b[0] - datum.at.x) * datum.out.x + (b[1] - datum.at.y) * datum.out.y;
    let span = da - db;
    if !span.is_finite() || span.abs() < 1e-12 {
        return a;
    }
    let t = (da / span).clamp(0.0, 1.0);
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
}

/// Clips every ring of expanded shapes against one datum, snapping the survivors back to
/// the document grid. Returns `None` when no outer ring survives.
pub fn clip_shapes_to_datum(shapes: &Shapes, datum: &PortDatum) -> Option<Shapes> {
    let mut clipped = Shapes::new();
    for shape in shapes {
        let Some(outer) = shape.first() else {
            continue;
        };
        let mut rings = vec![clip_path_to_datum(outer, datum)];
        if rings[0].len() < 3 {
            continue;
        }
        rings.extend(
            shape
                .iter()
                .skip(1)
                .map(|hole| clip_path_to_datum(hole, datum))
                .filter(|hole| hole.len() >= 3),
        );
        for ring in &mut rings {
            for point in ring.iter_mut() {
                point[0] = snap(point[0]);
                point[1] = snap(point[1]);
            }
        }
        clipped.push(rings);
    }
    (!clipped.is_empty()).then_some(clipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface() -> PortInterface {
        PortInterface {
            id: "usb-c".into(),
            label: "USB-C".into(),
            at: Vec2 { x: 0.0, y: 16.5 },
            out: Vec2 { x: 0.0, y: 2.0 },
            width: 9.0,
            z_bottom: 1.5,
            height: 4.5,
            corner_radius: 1.2,
            max_reach: None,
            cable_access: None,
        }
    }

    #[test]
    fn datum_world_mirrors_back_side_and_ignores_translation_for_out() {
        let pose = Pose2 {
            at: Vec2 { x: 10.0, y: 20.0 },
            rotation: 90.0,
        };
        let front = datum_world(Side::Front, &pose, &interface()).unwrap();
        assert!((front.at.x - -6.5).abs() < 1e-9 && (front.at.y - 20.0).abs() < 1e-9);
        assert!((front.out.x - -1.0).abs() < 1e-9 && front.out.y.abs() < 1e-9);
        let back = datum_world(Side::Back, &pose, &interface()).unwrap();
        assert!((back.at.x - -6.5).abs() < 1e-9 && (back.at.y - 20.0).abs() < 1e-9);
        assert!((back.out.x - -1.0).abs() < 1e-9 && back.out.y.abs() < 1e-9);
        let tilted = PortInterface {
            out: Vec2 { x: 1.0, y: 0.0 },
            ..interface()
        };
        let front_tilted = datum_world(Side::Front, &pose, &tilted).unwrap();
        let back_tilted = datum_world(Side::Back, &pose, &tilted).unwrap();
        assert!((front_tilted.out.y - 1.0).abs() < 1e-9);
        assert!((back_tilted.out.y + 1.0).abs() < 1e-9);
    }

    #[test]
    fn resolve_prefers_declared_interfaces_and_drops_degenerate_ones() {
        let part: Part = serde_json::from_value(serde_json::json!({
            "id": "p1", "definitionId": "d1", "reference": "J1", "side": "front",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}
        }))
        .unwrap();
        let declared = interface();
        let definition: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "d1", "name": "D1", "kind": "custom", "courtyard": [], "pads": [],
            "portInterfaces": [
                {"id": "usb-c", "label": "USB-C", "at": {"x": 0.0, "y": 16.5},
                 "out": {"x": 0.0, "y": 2.0}, "width": 9.0, "zBottom": 1.5,
                 "height": 4.5, "cornerRadius": 1.2},
                {"id": "usb-c", "label": "USB-C", "at": {"x": 0.0, "y": 16.5},
                 "out": {"x": 0.0, "y": 0.0}, "width": 9.0, "zBottom": 1.5,
                 "height": 4.5, "cornerRadius": 1.2}
            ]
        }))
        .unwrap();
        // Declared interfaces win over the registry (which has no "d1" source anyway).
        let resolved = resolve_interfaces(&part, &definition);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].id, declared.id);
        // ... while the degenerate exit direction is dropped.
        assert!((resolved[0].out.y - 1.0).abs() < 1e-9);
    }

    #[test]
    fn clip_keeps_datum_side_and_plane_points() {
        let datum = PortDatum {
            at: Vec2 { x: 0.0, y: 5.0 },
            out: Vec2 { x: 0.0, y: 1.0 },
        };
        let clipped = clip_path_to_datum(&[[0.0, 0.0], [4.0, 0.0], [4.0, 8.0], [0.0, 8.0]], &datum);
        assert!(clipped.iter().all(|p| p[1] <= 5.0 + 1e-9));
        assert!(clipped.iter().any(|p| (p[1] - 5.0).abs() < 1e-9));
        assert_eq!(
            clip_path_to_datum(&[[0.0, 6.0], [4.0, 6.0], [4.0, 8.0]], &datum).len(),
            0
        );
        let shapes = clip_shapes_to_datum(
            &vec![vec![vec![[0.0, 6.0], [4.0, 6.0], [4.0, 8.0]]]],
            &datum,
        );
        assert!(shapes.is_none());
    }
}
