//! `BodyOp::SubtractSlopedPocket`: a blind vertical-walled pocket from `z_max`
//! down to a sloped floor plane.
//!
//! The band sweep subtracts `ring` as a plain prism on `[floor_top, z_max]`
//! (`floor_top` = highest floor point on the ring) and leaves the material
//! below `floor_top` intact, suppressing the cap the prism would leave at
//! `floor_top`. This module then adds the sloped part: vertical walls along
//! the ring from the floor up to `floor_top`, and the floor face itself. The
//! ring must lie inside solid material through `[floor_min, floor_top]` (the
//! exact kernel's "blind pocket inside a horizontal entry face" rule), so the
//! material under the floor needs no further faces.

use boardstudio_contracts::{ExactRing, Vec3};

use crate::PreviewOptions;
use crate::bands::{self, Band};
use crate::face::{Face, FaceLoop};
use crate::rings::{self, Ring};

pub(crate) struct Pocket {
    id: String,
    /// Counter-clockwise pocket outline on the grid.
    pub(crate) ring: Ring,
    origin: Vec3,
    /// Unit floor-plane normal, pointing down into the material.
    normal: Vec3,
    floor_min: f64,
    /// Highest floor point on the ring; snapped to the band heights.
    pub(crate) floor_top: f64,
}

impl Pocket {
    pub(crate) fn new(
        id: &str,
        ring: &ExactRing,
        z_max: f64,
        floor_origin: Vec3,
        floor_normal: Vec3,
        options: &PreviewOptions,
    ) -> Result<Self, String> {
        let err = |what: &str| format!("SubtractSlopedPocket '{id}': {what}");
        let Some(normal) = bands::normalize(floor_normal) else {
            return Err(err("floor normal must be finite and non-zero"));
        };
        if normal.z >= -1e-9 {
            return Err(err("floor normal must point downward"));
        }
        if ![floor_origin.x, floor_origin.y, floor_origin.z, z_max]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(err("floor origin and z_max must be finite"));
        }
        let mut ring = rings::tessellate(ring, options).map_err(|e| err(&e))?;
        rings::orient(&mut ring, true);
        let mut pocket = Self {
            id: id.to_string(),
            ring,
            origin: floor_origin,
            normal,
            floor_min: f64::INFINITY,
            floor_top: f64::NEG_INFINITY,
        };
        for &p in &pocket.ring {
            let z = pocket.floor_z(rings::mm(p));
            pocket.floor_min = pocket.floor_min.min(z);
            pocket.floor_top = pocket.floor_top.max(z);
        }
        if pocket.floor_top >= z_max {
            return Err(err("floor reaches or exceeds the pocket top"));
        }
        Ok(pocket)
    }

    fn floor_z(&self, [x, y]: [f64; 2]) -> f64 {
        let n = self.normal;
        self.origin.z - (n.x * (x - self.origin.x) + n.y * (y - self.origin.y)) / n.z
    }

    /// Requires the ring inside solid material in every band the floor
    /// crosses.
    pub(crate) fn validate(&self, bands: &[Band]) -> Result<(), String> {
        let ring = [vec![self.ring.clone()]];
        for band in bands
            .iter()
            .filter(|b| b.low < self.floor_top && b.high > self.floor_min)
        {
            for profile in [&band.lower, &band.upper] {
                if !rings::boolean(&ring, &[profile], false).is_empty() {
                    return Err(format!(
                        "SubtractSlopedPocket '{}' collides with existing shell geometry",
                        self.id
                    ));
                }
            }
        }
        Ok(())
    }

    /// Sloped floor face plus the walls from the floor up to `floor_top`.
    pub(crate) fn faces(&self, crease: f64, out: &mut Vec<Face>) {
        let top = self.floor_top;
        let floor: Vec<Vec3> = self
            .ring
            .iter()
            .map(|&p| {
                let [x, y] = rings::mm(p);
                // Snapping moved `floor_top` by at most Z_EPS.
                Vec3 {
                    x,
                    y,
                    z: self.floor_z([x, y]).min(top),
                }
            })
            .collect();
        out.push(Face {
            normal: Vec3 {
                x: -self.normal.x,
                y: -self.normal.y,
                z: -self.normal.z,
            },
            outer: FaceLoop {
                feature: vec![true; floor.len()],
                points: floor.clone(),
                normals: Vec::new(),
            },
            holes: Vec::new(),
        });
        // Walls wind with the material on their left: the pocket is a hole.
        let mut bottom = floor;
        bottom.reverse();
        let mut hole = self.ring.clone();
        hole.reverse();
        let smooth = bands::smooth_flags(&hole, crease);
        let upper: Vec<Vec3> = bottom
            .iter()
            .map(|p| {
                if top - p.z <= 1e-9 {
                    *p
                } else {
                    Vec3 { z: top, ..*p }
                }
            })
            .collect();
        bands::wall_strip(&bottom, &upper, &smooth, [true, false], false, out);
    }
}

#[cfg(test)]
mod tests {
    use boardstudio_contracts::{BodyOp, Pose3, Vec3};

    use crate::bands::test_support::*;
    use crate::{PreviewOptions, mesh_body};

    fn pocket_ops(ring: boardstudio_contracts::ExactRing) -> Vec<BodyOp> {
        vec![
            extrude(rect(0.0, 0.0, 40.0, 40.0), vec![], 0.0, 10.0),
            BodyOp::SubtractSlopedPocket {
                id: "battery".into(),
                ring,
                z_max: 10.0,
                floor_origin: Vec3 {
                    x: 20.0,
                    y: 20.0,
                    z: 5.0,
                },
                // z_floor = 5 + 0.2 (x - 20): 3 at x = 10, 7 at x = 30.
                floor_normal: Vec3 {
                    x: 0.2,
                    y: 0.0,
                    z: -1.0,
                },
                semantic: None,
            },
        ]
    }

    #[test]
    fn sloped_pocket_keeps_material_below_floor() {
        let ops = pocket_ops(rect(10.0, 10.0, 30.0, 30.0));
        let m = mesh(ops.clone());
        // Pocket depth is linear in x, so its volume is area × mean depth.
        assert_solid(&m, 16000.0 - 400.0 * 5.0, 1e-5);
        assert_bbox(&m, [0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
        let faces = sweep_faces(&ops);
        assert_face_conventions(&faces);
        let floor = faces
            .faces
            .iter()
            .filter(|f| f.normal.z > 0.5 && f.normal.z < 0.999)
            .count();
        assert_eq!(floor, 1, "one sloped floor face");
        // Floor outline (4) + pocket mouth (4) + body outlines (8) + pocket
        // corner seams (4 above the floor top, 2 below it: the x = 30 corners
        // sit at the floor top) + body corners split at z = 7 (8).
        assert_eq!(edge_count(&m), 4 + 4 + 8 + 4 + 2 + 8);
    }

    #[test]
    fn round_sloped_pocket_and_collisions() {
        let r = 6.0;
        let m = mesh(pocket_ops(circle_ring(20.0, 20.0, r)));
        // Floor depth at the centre is 5; a plane's mean over a centred
        // polygon is its centre value.
        let n = f64::from(PreviewOptions::default().cylinder_segments);
        let area = n / 2.0 * r * r * (std::f64::consts::TAU / n).sin();
        assert_solid(&m, 16000.0 - area * 5.0, 1e-4);
        let mut ops = pocket_ops(rect(10.0, 10.0, 30.0, 30.0));
        ops.insert(
            1,
            BodyOp::SubtractCylinder {
                id: "hole".into(),
                at: v2(12.0, 20.0),
                radius: 1.0,
                z_min: 0.0,
                z_max: 4.0,
                semantic: None,
            },
        );
        assert!(
            mesh_body(&body(ops, Pose3::IDENTITY), &PreviewOptions::default()).is_err(),
            "a pocket floor that breaks into a bore falls back"
        );
    }
}
