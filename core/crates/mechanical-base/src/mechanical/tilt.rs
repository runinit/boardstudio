//! Sloped-underside (typing wedge) geometry shared by datums, DFM, and case
//! sculpting.
//!
//! The wedge keeps the PCB top at `z = 0` and drops the underside toward the
//! rear (`+y`). `height_at` returns the sloped underside Z at a world XY point;
//! points above that plane (`z >= height_at`) stay solid inside the floor slab,
//! while points below it are clipped away.
use crate::model::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlopedUnderside {
    pub origin: Vec3,
    /// Outward/downward unit normal (`normal.z < 0`).
    pub normal: Vec3,
    pub tan: f64,
    pub cos: f64,
}

impl SlopedUnderside {
    /// A rearward-dropping underside plane for a positive typing angle, anchored
    /// at the front edge (`origin_xy.y`) where the underside sits at `z_front`.
    pub fn from_typing_angle(angle_deg: f64, origin_xy: Vec2, z_front: f64) -> Option<Self> {
        if !angle_deg.is_finite() || angle_deg <= 0.0 {
            return None;
        }
        let theta = angle_deg.to_radians();
        let (sin, cos) = theta.sin_cos();
        Some(Self {
            origin: Vec3 {
                x: origin_xy.x,
                y: origin_xy.y,
                z: z_front,
            },
            normal: Vec3 {
                x: 0.0,
                y: -sin,
                z: -cos,
            },
            tan: theta.tan(),
            cos,
        })
    }

    /// A downward-facing plane from its outward normal, normalized here.
    ///
    /// Accepts any orientation with `normal.z < 0`, so the same struct also
    /// covers future tenting/roll slopes.
    pub fn from_plane(origin: Vec3, normal: Vec3) -> Option<Self> {
        if ![origin.x, origin.y, origin.z, normal.x, normal.y, normal.z]
            .into_iter()
            .all(f64::is_finite)
        {
            return None;
        }
        let norm = normal.x.hypot(normal.y).hypot(normal.z);
        if norm <= 1e-9 {
            return None;
        }
        let normal = Vec3 {
            x: normal.x / norm,
            y: normal.y / norm,
            z: normal.z / norm,
        };
        if normal.z >= -1e-6 {
            return None;
        }
        let cos = -normal.z;
        Some(Self {
            origin,
            normal,
            tan: normal.x.hypot(normal.y) / cos,
            cos,
        })
    }

    /// Sloped underside Z at a world XY point.
    pub fn height_at(&self, p: Vec2) -> f64 {
        self.origin.z
            - ((p.x - self.origin.x) * self.normal.x + (p.y - self.origin.y) * self.normal.y)
                / self.normal.z
    }

    /// Highest point of the sloped surface under a polygon (the shallowest
    /// floor stock); falls back to the plane origin for an empty polygon.
    pub fn max_height_under_polygon(&self, points: &[Vec2]) -> f64 {
        points
            .iter()
            .map(|p| self.height_at(*p))
            .reduce(f64::max)
            .unwrap_or(self.origin.z)
    }

    /// Minimum perpendicular distance from a pocket floor at `pocket_z_min`
    /// up to the sloped underside over `points`.
    pub fn perpendicular_thickness(&self, points: &[Vec2], pocket_z_min: f64) -> f64 {
        let thickness_at = |p: Vec2| {
            -((p.x - self.origin.x) * self.normal.x
                + (p.y - self.origin.y) * self.normal.y
                + (pocket_z_min - self.origin.z) * self.normal.z)
        };
        points
            .iter()
            .map(|p| thickness_at(*p))
            .reduce(f64::min)
            .unwrap_or_else(|| {
                thickness_at(Vec2 {
                    x: self.origin.x,
                    y: self.origin.y,
                })
            })
    }

    /// Vertical room the wedge drop adds beneath the front chin after keeping
    /// `bottom_thickness` perpendicular floor stock: the maximum underside
    /// height under the polygon, less the extra vertical depth a sloped slab
    /// needs to retain the same perpendicular thickness.
    pub fn wedge_gain_for_polygon(&self, points: &[Vec2], bottom_thickness: f64) -> f64 {
        ((self.origin.z - self.max_height_under_polygon(points))
            - bottom_thickness * (1.0 / self.cos - 1.0))
            .max(0.0)
    }

    /// Whether the configuration can recess a battery into the typing wedge.
    ///
    /// Flat sheet bottoms and Sandwich stacks cannot carry a sculpted pocket
    /// under their floor slab, so they keep the legacy flat placement.
    pub fn supports_wedge_recess(config: &MechanicalConfiguration) -> bool {
        let angle = config.exterior_profile.typing_angle_deg;
        angle.is_finite()
            && angle > 0.0
            && !crate::mechanical::rules::uses_sheet_bottom(config)
            && !matches!(
                config.architecture,
                Some(EnclosureArchitecture::Sandwich { .. })
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        framed_sandwich_layers, part_process, rigid_configuration, two_piece_spec,
    };

    fn close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn from_typing_angle_rejects_nonpositive_and_nonfinite_angles() {
        let origin = Vec2 { x: 10.0, y: -5.0 };
        for angle in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                SlopedUnderside::from_typing_angle(angle, origin, 2.0).is_none(),
                "angle {angle} must be rejected"
            );
        }
        let sloped = SlopedUnderside::from_typing_angle(6.0, origin, 2.0).unwrap();
        let theta = 6.0f64.to_radians();
        let (sin, cos) = theta.sin_cos();
        assert_eq!(
            sloped.origin,
            Vec3 {
                x: 10.0,
                y: -5.0,
                z: 2.0
            }
        );
        assert_eq!(
            sloped.normal,
            Vec3 {
                x: 0.0,
                y: -sin,
                z: -cos
            }
        );
        close(sloped.tan, theta.tan());
        close(sloped.cos, cos);
    }

    #[test]
    fn from_plane_round_trips_a_typing_angle_plane() {
        let sloped =
            SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 12.0, y: 3.0 }, 1.5).unwrap();
        let round = SlopedUnderside::from_plane(sloped.origin, sloped.normal).unwrap();
        assert_eq!(round.origin, sloped.origin);
        close(round.tan, sloped.tan);
        close(round.cos, sloped.cos);
        for p in [
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 20.0, y: 30.0 },
            Vec2 { x: -5.0, y: 12.5 },
        ] {
            close(round.height_at(p), sloped.height_at(p));
        }
    }

    #[test]
    fn from_plane_rejects_upward_degenerate_and_nonfinite_planes() {
        let origin = Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        assert!(
            SlopedUnderside::from_plane(
                origin,
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0
                }
            )
            .is_none()
        );
        assert!(
            SlopedUnderside::from_plane(
                origin,
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0
                }
            )
            .is_none()
        );
        assert!(
            SlopedUnderside::from_plane(
                Vec3 {
                    x: f64::NAN,
                    y: 0.0,
                    z: 0.0
                },
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: -1.0
                },
            )
            .is_none()
        );
        assert!(
            SlopedUnderside::from_plane(
                origin,
                Vec3 {
                    x: f64::INFINITY,
                    y: 0.0,
                    z: -1.0
                },
            )
            .is_none()
        );
    }

    #[test]
    fn height_at_matches_the_analytic_typing_angle_ramp() {
        let sloped =
            SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 25.0, y: 0.0 }, -2.0).unwrap();
        close(sloped.height_at(Vec2 { x: 25.0, y: 0.0 }), -2.0);
        close(
            sloped.height_at(Vec2 { x: 25.0, y: 10.0 }),
            -2.0 - 10.0 * sloped.tan,
        );
        assert_eq!(sloped.max_height_under_polygon(&[]), sloped.origin.z);
    }

    #[test]
    fn perpendicular_thickness_is_vertical_gap_times_cos() {
        let sloped =
            SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 25.0, y: 0.0 }, 0.0).unwrap();
        let points = [
            Vec2 { x: 10.0, y: 12.0 },
            Vec2 { x: 40.0, y: 12.0 },
            Vec2 { x: 40.0, y: 22.0 },
            Vec2 { x: 10.0, y: 22.0 },
        ];
        let pocket_z = -1.5;
        close(
            sloped.perpendicular_thickness(&points, pocket_z),
            (pocket_z - sloped.max_height_under_polygon(&points)) * sloped.cos,
        );
        assert!(sloped.perpendicular_thickness(&points, 10.0) > 0.0);
        assert!(sloped.perpendicular_thickness(&points, -100.0) < 0.0);
    }

    #[test]
    fn wedge_gain_trades_wedge_drop_against_thicker_sloped_floor() {
        let sloped =
            SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 25.0, y: 0.0 }, 0.0).unwrap();
        let points = [
            Vec2 { x: 10.0, y: 10.0 },
            Vec2 { x: 40.0, y: 10.0 },
            Vec2 { x: 40.0, y: 30.0 },
            Vec2 { x: 10.0, y: 30.0 },
        ];
        let bottom_thickness = 1.5;
        let expected = 10.0 * sloped.tan - bottom_thickness * (1.0 / sloped.cos - 1.0);
        close(
            sloped.wedge_gain_for_polygon(&points, bottom_thickness),
            expected,
        );
        let flat_points = [
            Vec2 { x: 10.0, y: 0.0 },
            Vec2 { x: 40.0, y: 0.0 },
            Vec2 { x: 40.0, y: 0.0 },
        ];
        assert_eq!(
            sloped.wedge_gain_for_polygon(&flat_points, bottom_thickness),
            0.0
        );
    }

    #[test]
    fn supports_wedge_recess_rejects_flat_and_sandwich_bottoms() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 6.0;
        assert!(SlopedUnderside::supports_wedge_recess(&config));

        config.architecture = Some(EnclosureArchitecture::TwoPiece {
            spec: two_piece_spec(0.0, None, None),
        });
        assert!(SlopedUnderside::supports_wedge_recess(&config));

        config.architecture = Some(EnclosureArchitecture::Tray);
        assert!(SlopedUnderside::supports_wedge_recess(&config));

        config.architecture = None;
        config.bottom_style = Some(MechanicalBottomStyle::Sheet);
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
        config.bottom_style = None;

        for method in [PlateMethod::CutSheet, PlateMethod::PcbFr4] {
            let mut process = part_process("bottom");
            process.method = method;
            config.part_processes = Some(vec![process]);
            assert!(!SlopedUnderside::supports_wedge_recess(&config));
        }
        config.part_processes = None;

        config.architecture = Some(EnclosureArchitecture::Sandwich {
            layers: framed_sandwich_layers(),
        });
        assert!(!SlopedUnderside::supports_wedge_recess(&config));

        config.exterior_profile.typing_angle_deg = 0.0;
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
        config.exterior_profile.typing_angle_deg = -1.0;
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
        config.exterior_profile.typing_angle_deg = f64::NAN;
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
    }
}
