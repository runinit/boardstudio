//! Sloped-underside (typing wedge) geometry shared by datums, DFM, and case
//! sculpting.
//!
//! The wedge keeps the PCB top at `z = 0` and drops the underside toward the
//! rear (`+y`). `height_at` returns the sloped underside Z at a world XY point;
//! points above that plane (`z >= height_at`) stay solid inside the floor slab,
//! while points below it are clipped away.
use super::datums::EnclosureDatums;
use crate::model::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlopedUnderside {
    pub origin: Vec3,
    /// Outward/downward unit normal (`normal.z < 0`).
    pub normal: Vec3,
    pub tan: f64,
    pub cos: f64,
}

/// Whether the enclosure architecture and bottom material support sculpting a
/// local interior battery pocket into the bottom case slab.
///
/// Flat sheet bottoms and Sandwich stacks cannot carry a sculpted pocket
/// under their floor slab, so they keep the non-recessed placement.
pub fn supports_solid_battery_pocket(config: &MechanicalConfiguration) -> bool {
    !crate::mechanical::rules::uses_sheet_bottom(config)
        && !matches!(config.architecture, EnclosureArchitecture::Sandwich { .. })
}

/// Overlap spec for an architecture carrying a two-piece exterior skirt
/// (`None` = existing flush seam). Shared read-only selector across sculpting,
/// DFM, and Case UI.
pub fn overlap_spec_for_architecture(
    architecture: &EnclosureArchitecture,
) -> Option<ShellOverlapSpec> {
    match architecture {
        EnclosureArchitecture::TwoPiece { spec } => spec.overlap,
        EnclosureArchitecture::TopMount { two_piece } => two_piece.overlap,
        EnclosureArchitecture::BottomMount { two_piece } => two_piece.overlap,
        EnclosureArchitecture::IntegratedPlate { two_piece } => two_piece.overlap,
        EnclosureArchitecture::Gasket { two_piece, .. } => {
            two_piece.as_ref().and_then(|spec| spec.overlap)
        }
        _ => None,
    }
}

/// Skirt lower edge Z below a structural parting line (plan C2:
/// `structural_parting_z - drop_mm`).
pub fn overlap_skirt_lower_z(parting_z: f64, overlap: &ShellOverlapSpec) -> f64 {
    parting_z - overlap.drop_mm.max(0.0)
}

/// Skirt lower edge Z at one XY over a tilted underside: the drop line
/// clipped cleanly along the tilt so it never runs closer than
/// `edge_clearance_mm` to the sloped exterior (plan C2).
pub fn clipped_skirt_edge_z_at(
    point: Vec2,
    plane: &SlopedUnderside,
    parting_z: f64,
    overlap: &ShellOverlapSpec,
) -> f64 {
    overlap_skirt_lower_z(parting_z, overlap)
        .max(plane.height_at(point) + overlap.edge_clearance_mm.max(0.0))
}

/// Whether a recessed pocket ring keeps the overlap edge-clearance web from
/// the shell outer contours, so the pocket never undercuts the skirt seat
/// wall at partial or near-full coverage. Non-hole contours only (holes are
/// interior cutouts, not seat walls); zero clearance always passes.
pub fn pocket_clears_overlap_skirt(
    pocket_points: &[Vec2],
    shell_contours: &[Contour],
    overlap: &ShellOverlapSpec,
) -> bool {
    let web = overlap.edge_clearance_mm.max(0.0);
    if web <= 1e-9 || pocket_points.is_empty() {
        return true;
    }
    pocket_points.iter().all(|point| {
        shell_contours
            .iter()
            .filter(|contour| !contour.hole)
            .all(|contour| {
                crate::geometry2d::point_ring_distance(*point, &contour.points) >= web - 1e-6
            })
    })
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

    /// Whether the exterior profile carries any underside tilt: a positive
    /// typing angle or a non-zero tenting angle.
    pub fn has_underside_tilt(profile: &ExteriorProfileSpec) -> bool {
        (profile.typing_angle_deg.is_finite() && profile.typing_angle_deg > 0.0)
            || (profile.tenting_angle_deg.is_finite() && profile.tenting_angle_deg.abs() > 1e-9)
    }

    /// A compound underside plane tilted toward the rear by `typing_angle_deg`
    /// and sideways by `tenting_angle_deg`.
    ///
    /// A positive tenting angle raises the right (`+x`) edge so the underside
    /// drops toward `+x`; a negative angle raises the left (`-x`) edge and
    /// drops toward `-x`. The shallow front corner anchors the plane at
    /// `z_origin`, and pure typing angles delegate to [`Self::from_typing_angle`]
    /// so their geometry stays bit-identical.
    pub fn from_tilt_angles(
        typing_angle_deg: f64,
        tenting_angle_deg: f64,
        lo: Vec2,
        hi: Vec2,
        z_origin: f64,
    ) -> Option<Self> {
        if !typing_angle_deg.is_finite()
            || !tenting_angle_deg.is_finite()
            || !lo.is_finite()
            || !hi.is_finite()
            || !z_origin.is_finite()
            || typing_angle_deg < 0.0
        {
            return None;
        }
        if typing_angle_deg <= 1e-9 && tenting_angle_deg.abs() <= 1e-9 {
            return None;
        }
        if tenting_angle_deg.abs() <= 1e-9 {
            return Self::from_typing_angle(
                typing_angle_deg,
                Vec2 {
                    x: (lo.x + hi.x) / 2.0,
                    y: lo.y,
                },
                z_origin,
            );
        }
        let tan_p = typing_angle_deg.to_radians().tan();
        let tan_t = tenting_angle_deg.to_radians().tan();
        let x0 = if tan_t > 0.0 { lo.x } else { hi.x };
        let y0 = lo.y;
        let s = (tan_t * tan_t + tan_p * tan_p + 1.0).sqrt();
        Some(Self {
            origin: Vec3 {
                x: x0,
                y: y0,
                z: z_origin,
            },
            normal: Vec3 {
                x: -tan_t / s,
                y: -tan_p / s,
                z: -1.0 / s,
            },
            tan: tan_t.hypot(tan_p),
            cos: 1.0 / s,
        })
    }

    /// Sloped underside Z at a world XY point.
    pub fn height_at(&self, p: Vec2) -> f64 {
        self.origin.z
            - ((p.x - self.origin.x) * self.normal.x + (p.y - self.origin.y) * self.normal.y)
                / self.normal.z
    }

    /// Lowest sloped underside Z over the four corners of `[lo, hi]`.
    pub fn min_height_over_bounds(&self, lo: Vec2, hi: Vec2) -> f64 {
        [
            Vec2 { x: lo.x, y: lo.y },
            Vec2 { x: hi.x, y: lo.y },
            Vec2 { x: lo.x, y: hi.y },
            Vec2 { x: hi.x, y: hi.y },
        ]
        .into_iter()
        .map(|p| self.height_at(p))
        .reduce(f64::min)
        .unwrap_or(self.origin.z)
    }

    /// Lowest sloped underside Z over the actual non-hole exterior shell contours.
    pub fn min_height_over_contours(&self, contours: &[Contour]) -> f64 {
        contours
            .iter()
            .filter(|contour| !contour.hole)
            .flat_map(|contour| contour.points.iter())
            .map(|point| self.height_at(*point))
            .reduce(f64::min)
            .unwrap_or(self.origin.z)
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

    /// Signed perpendicular distance from `(p.x, p.y, z)` to the sloped underside plane.
    pub fn perpendicular_distance_at(&self, p: Vec2, z: f64) -> f64 {
        -((p.x - self.origin.x) * self.normal.x
            + (p.y - self.origin.y) * self.normal.y
            + (z - self.origin.z) * self.normal.z)
    }

    /// Minimum perpendicular distance from a pocket floor at `pocket_z_min`
    /// up to the sloped underside over `points`.
    pub fn perpendicular_thickness(&self, points: &[Vec2], pocket_z_min: f64) -> f64 {
        points
            .iter()
            .map(|p| self.perpendicular_distance_at(*p, pocket_z_min))
            .reduce(f64::min)
            .unwrap_or_else(|| {
                self.perpendicular_distance_at(
                    Vec2 {
                        x: self.origin.x,
                        y: self.origin.y,
                    },
                    pocket_z_min,
                )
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

    /// Whether the configuration can recess a battery into the typing wedge
    /// or tenting slope.
    ///
    /// Flat sheet bottoms and Sandwich stacks cannot carry a sculpted pocket
    /// under their floor slab, so they keep the legacy flat placement.
    pub fn supports_wedge_recess(config: &MechanicalConfiguration) -> bool {
        Self::has_underside_tilt(&config.exterior_profile) && supports_solid_battery_pocket(config)
    }

    /// Right-handed orthonormal frame `(plane_x, plane_y, up)` for the sloped
    /// underside plane, with `up` pointing into the solid.
    pub fn sloped_frame(&self) -> (Vec3, Vec3, Vec3) {
        let up = Vec3 {
            x: -self.normal.x,
            y: -self.normal.y,
            z: -self.normal.z,
        };
        let raw_x = Vec3 {
            x: 1.0 - up.x * up.x,
            y: -up.x * up.y,
            z: -up.x * up.z,
        };
        let norm = raw_x.x.hypot(raw_x.y).hypot(raw_x.z);
        let plane_x = if norm > 1e-12 {
            Vec3 {
                x: raw_x.x / norm,
                y: raw_x.y / norm,
                z: raw_x.z / norm,
            }
        } else {
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            }
        };
        let plane_y = Vec3 {
            x: up.y * plane_x.z - up.z * plane_x.y,
            y: up.z * plane_x.x - up.x * plane_x.z,
            z: up.x * plane_x.y - up.y * plane_x.x,
        };
        (plane_x, plane_y, up)
    }

    /// Pose of a battery cell sitting on the underside plane at
    /// `floor_z_at_center`, tilted with the plane and yawed by its own angle.
    pub fn battery_pose_on_floor(
        &self,
        battery: &MechanicalBattery,
        floor_z_at_center: f64,
    ) -> Pose3 {
        let (plane_x, plane_y, up) = self.sloped_frame();
        let theta = if battery.angle_deg.is_finite() {
            battery.angle_deg.to_radians()
        } else {
            0.0
        };
        let (sin, cos) = theta.sin_cos();
        let x_axis = Vec3 {
            x: plane_x.x * cos + plane_y.x * sin,
            y: plane_x.y * cos + plane_y.y * sin,
            z: plane_x.z * cos + plane_y.z * sin,
        };
        let y_axis = Vec3 {
            x: -plane_x.x * sin + plane_y.x * cos,
            y: -plane_x.y * sin + plane_y.y * cos,
            z: -plane_x.z * sin + plane_y.z * cos,
        };
        let half_height = battery.size.z / 2.0;
        Pose3 {
            origin: Vec3 {
                x: battery.at.x + up.x * half_height,
                y: battery.at.y + up.y * half_height,
                z: floor_z_at_center + up.z * half_height,
            },
            x_axis,
            y_axis,
            z_axis: up,
        }
    }

    /// Exact vertical rise from `floor_z_at_center` to the highest corner of
    /// the tilted battery box.
    pub fn sloped_battery_top_offset(&self, battery: &MechanicalBattery) -> f64 {
        let pose = self.battery_pose_on_floor(battery, 0.0);
        0.5 * battery.size.x * pose.x_axis.z.abs()
            + 0.5 * battery.size.y * pose.y_axis.z.abs()
            + battery.size.z * self.cos
    }

    /// Vertical room the sloped pocket adds over a horizontal pocket that
    /// keeps the same perpendicular floor stock.
    pub fn sloped_battery_wedge_gain(
        &self,
        battery: &MechanicalBattery,
        bottom_thickness: f64,
    ) -> f64 {
        let z_pocket_at_center = self.height_at(battery.at) + bottom_thickness / self.cos;
        let z_top_max = z_pocket_at_center + self.sloped_battery_top_offset(battery);
        ((self.origin.z + bottom_thickness + battery.size.z) - z_top_max).max(0.0)
    }

    /// Highest plane origin Z for a sloped battery pocket that still clears
    /// `ceiling_z` at the cell top and keeps `min_floor` over the pocket entry.
    ///
    /// `self` must be constructed with `z_origin = 0.0`; the returned value is
    /// the offset to add to the plane origin.
    pub fn max_origin_z_for_sloped_pocket(
        &self,
        ceiling_z: f64,
        floor_top: f64,
        battery: &MechanicalBattery,
        pocket_points: &[Vec2],
        min_floor: f64,
    ) -> f64 {
        let limit_ceiling = ceiling_z
            - self.sloped_battery_top_offset(battery)
            - self.height_at(battery.at)
            - min_floor / self.cos;
        let limit_entry = (floor_top - 1e-3)
            - self.max_height_under_polygon(pocket_points)
            - min_floor / self.cos;
        limit_ceiling.min(limit_entry)
    }
}

/// Chin-clamped wedge front Z: the requested `enclosure_top_z - chin`, capped so
/// at least 1.0 mm of flat floor stays above `floor_top`. Without a positive
/// finite chin the nominal `old_base` passes through unchanged. Pure shared
/// core: [`ResolvedUnderside::resolve`] warns on the clamp while the silent
/// shell resolution below reuses the exact same value.
pub fn chin_clamped_front_z(
    profile: &ExteriorProfileSpec,
    enclosure_top_z: f64,
    old_base: f64,
    floor_top: f64,
) -> f64 {
    let Some(chin) = profile
        .front_chin_height_mm
        .filter(|chin| chin.is_finite() && *chin > 0.0)
    else {
        return old_base;
    };
    (enclosure_top_z - chin).min(floor_top - 1.0)
}

/// Non-hole XY bounds of shell contours, or `None` when empty or non-finite.
/// Holes are interior cutouts and never anchor the underside plane.
fn outer_bounds(contours: &[Contour]) -> Option<(Vec2, Vec2)> {
    let mut lo = Vec2 {
        x: f64::INFINITY,
        y: f64::INFINITY,
    };
    let mut hi = Vec2 {
        x: f64::NEG_INFINITY,
        y: f64::NEG_INFINITY,
    };
    let mut any = false;
    for contour in contours {
        if contour.hole {
            continue;
        }
        for p in &contour.points {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
            any = true;
        }
    }
    (any && lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// Silent shell-builder underside shared by the rigid two-piece and gasket
/// overlap paths: the same clamped plane [`ResolvedUnderside::resolve`]
/// computes (same bounds, same chin clamp, same deepest/stock derivation),
/// minus datums, battery front limits, and diagnostics. The rigid path passes
/// its solved enclosure top; the gasket path passes its built top
/// (`parting + top_height`) since it resolves without datums. Sculpting
/// re-resolves the authoritative plane (chin plus battery limits) for the
/// bottom wedge clip and the XY-varying skirt clip.
///
/// Returns `None` on flat profiles and degenerate contours so callers fall
/// back to the flat bottom exterior.
pub fn resolve_shell_underside(
    profile: &ExteriorProfileSpec,
    bottom_outer: &[Contour],
    bottom_z: f64,
    floor_z: f64,
    enclosure_top_z: f64,
) -> Option<ResolvedUnderside> {
    if !SlopedUnderside::has_underside_tilt(profile) {
        return None;
    }
    let (lo, hi) = outer_bounds(bottom_outer)?;
    let z_front = chin_clamped_front_z(profile, enclosure_top_z, bottom_z, floor_z);
    ResolvedUnderside::from_front(profile, bottom_outer, lo, hi, z_front)
}

/// Finalized underside tilt plane and stock extension computed from a shell's
/// actual outer bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedUnderside {
    pub plane: SlopedUnderside,
    pub lo: Vec2,
    pub hi: Vec2,
    /// Clamped exterior Z at the front edge of the shell.
    pub z_front: f64,
    /// Exact exterior minimum Z on the outer shell boundary (`min_height_over_contours`).
    pub z_deepest: f64,
    /// Conservative AABB stock Z bottom from which the base stock & bottom-entry through-holes
    /// extrude before the planar clip (`min_height_over_bounds - 1.0`).
    pub stock_z_min: f64,
}

impl ResolvedUnderside {
    /// Plane, deepest contour exterior, and AABB stock for an explicit front Z
    /// over `lo`/`hi`. Shared by [`resolve_shell_underside`] and [`Self::resolve`]
    /// so shell limits and sculpting clips derive from one plane core.
    fn from_front(
        profile: &ExteriorProfileSpec,
        outer_contours: &[Contour],
        lo: Vec2,
        hi: Vec2,
        z_front: f64,
    ) -> Option<Self> {
        let sloped = SlopedUnderside::from_tilt_angles(
            profile.typing_angle_deg,
            profile.tenting_angle_deg,
            lo,
            hi,
            z_front,
        )?;
        let z_deepest = sloped.min_height_over_contours(outer_contours);
        let stock_z_min = sloped.min_height_over_bounds(lo, hi) - 1.0;
        Some(Self {
            plane: sloped,
            lo,
            hi,
            z_front,
            z_deepest,
            stock_z_min,
        })
    }

    /// Resolve the clamped underside plane for `outer_contours` and nominal
    /// `[old_base, floor_top]`. Emits chin-clamp / battery-tilt warnings into
    /// `diagnostics` once, without mutating any ops.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve(
        config: &MechanicalConfiguration,
        datums: &EnclosureDatums,
        outer_contours: &[Contour],
        old_base: f64,
        floor_top: f64,
        max_front_for_battery: Option<f64>,
        body_id: &str,
        diagnostics: &mut Vec<Finding>,
    ) -> Option<Self> {
        if !SlopedUnderside::has_underside_tilt(&config.exterior_profile) {
            return None;
        }
        let (lo, hi) = outer_bounds(outer_contours)?;

        let profile = &config.exterior_profile;
        let enclosure_top = datums.enclosure_top_for_config(config);
        let mut z_front = chin_clamped_front_z(profile, enclosure_top, old_base, floor_top);
        if let Some(chin) = profile
            .front_chin_height_mm
            .filter(|chin| chin.is_finite() && *chin > 0.0)
        {
            let requested = enclosure_top - chin;
            let max_front = floor_top - 1.0;
            if requested > max_front {
                diagnostics.push(super::types::case_finding(
                    "mechanical:typing-wedge-chin",
                    Severity::Warning,
                    format!(
                        "Front chin height {chin:.2} mm would thin the front floor below 1.0 mm; \
                         the wedge front was clamped to {max_front:.2} mm."
                    ),
                    vec![body_id.to_string()],
                ));
            }
            if let Some(limit) = max_front_for_battery
                && z_front > limit + 1e-6
            {
                z_front = limit;
                diagnostics.push(super::types::case_finding(
                    "mechanical:battery-tilt-clearance",
                    Severity::Warning,
                    format!(
                        "The requested front chin leaves less than required sloped floor \
                         above the battery pocket; the wedge front was lowered to {limit:.2} mm."
                    ),
                    vec!["battery".into(), body_id.to_string()],
                ));
            }
        }

        Self::from_front(profile, outer_contours, lo, hi, z_front)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        assert_close, framed_sandwich_layers, part_process, rigid_configuration, two_piece_spec,
    };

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
        assert_close(sloped.tan, theta.tan());
        assert_close(sloped.cos, cos);
    }

    #[test]
    fn from_plane_round_trips_a_typing_angle_plane() {
        let sloped =
            SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 12.0, y: 3.0 }, 1.5).unwrap();
        let round = SlopedUnderside::from_plane(sloped.origin, sloped.normal).unwrap();
        assert_eq!(round.origin, sloped.origin);
        assert_close(round.tan, sloped.tan);
        assert_close(round.cos, sloped.cos);
        for p in [
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 20.0, y: 30.0 },
            Vec2 { x: -5.0, y: 12.5 },
        ] {
            assert_close(round.height_at(p), sloped.height_at(p));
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
        assert_close(sloped.height_at(Vec2 { x: 25.0, y: 0.0 }), -2.0);
        assert_close(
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
        assert_close(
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
        assert_close(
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

        config.architecture = EnclosureArchitecture::TwoPiece {
            spec: two_piece_spec(0.0, None, None),
        };
        assert!(SlopedUnderside::supports_wedge_recess(&config));

        config.architecture = EnclosureArchitecture::default();
        assert!(SlopedUnderside::supports_wedge_recess(&config));

        config.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Sheet,
            middle_frame: false,
        };
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
        config.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        };

        for method in [PlateMethod::CutSheet, PlateMethod::PcbFr4] {
            let mut process = part_process("bottom");
            process.method = method;
            config.part_processes = Some(vec![process]);
            assert!(!SlopedUnderside::supports_wedge_recess(&config));
        }
        config.part_processes = None;

        config.architecture = EnclosureArchitecture::Sandwich {
            layers: framed_sandwich_layers(),
        };
        assert!(!SlopedUnderside::supports_wedge_recess(&config));

        config.exterior_profile.typing_angle_deg = 0.0;
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
        config.exterior_profile.typing_angle_deg = -1.0;
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
        config.exterior_profile.typing_angle_deg = f64::NAN;
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
    }

    fn bounds() -> (Vec2, Vec2) {
        (Vec2 { x: -30.0, y: -10.0 }, Vec2 { x: 30.0, y: 20.0 })
    }

    #[test]
    fn pure_tenting_anchors_the_shallow_edge_and_drops_toward_the_raised_side() {
        let (lo, hi) = bounds();
        let right = SlopedUnderside::from_tilt_angles(0.0, 10.0, lo, hi, 0.0)
            .expect("positive tenting angle");
        let theta = 10f64.to_radians();
        let (sin, cos) = theta.sin_cos();
        assert_eq!(
            right.origin,
            Vec3 {
                x: lo.x,
                y: lo.y,
                z: 0.0
            }
        );
        assert_close(right.normal.x, -sin);
        assert_close(right.normal.y, 0.0);
        assert_close(right.normal.z, -cos);
        assert_close(right.cos, cos);
        assert_close(right.tan, sin / cos);
        assert!(
            right.height_at(Vec2 { x: lo.x, y: 0.0 }) > right.height_at(Vec2 { x: hi.x, y: 0.0 })
        );

        let left = SlopedUnderside::from_tilt_angles(0.0, -10.0, lo, hi, 0.0)
            .expect("negative tenting angle");
        assert_eq!(
            left.origin,
            Vec3 {
                x: hi.x,
                y: lo.y,
                z: 0.0
            }
        );
        assert_close(left.normal.x, sin);
        assert_close(left.normal.y, 0.0);
        assert_close(left.normal.z, -cos);
        assert!(
            left.height_at(Vec2 { x: hi.x, y: 0.0 }) > left.height_at(Vec2 { x: lo.x, y: 0.0 })
        );
    }

    #[test]
    fn compound_tilt_matches_the_analytic_plane_and_min_height() {
        let (lo, hi) = bounds();
        let typing = 6.0;
        let tenting = 10.0;
        let sloped =
            SlopedUnderside::from_tilt_angles(typing, tenting, lo, hi, 4.0).expect("compound tilt");
        let tan_p = typing.to_radians().tan();
        let tan_t = tenting.to_radians().tan();
        let s = (tan_t * tan_t + tan_p * tan_p + 1.0).sqrt();
        assert_eq!(
            sloped.origin,
            Vec3 {
                x: lo.x,
                y: lo.y,
                z: 4.0
            }
        );
        assert_close(sloped.normal.x, -tan_t / s);
        assert_close(sloped.normal.y, -tan_p / s);
        assert_close(sloped.normal.z, -1.0 / s);
        assert_close(sloped.cos, 1.0 / s);
        assert_close(sloped.tan, tan_t.hypot(tan_p));

        let corners = [
            Vec2 { x: lo.x, y: lo.y },
            Vec2 { x: hi.x, y: lo.y },
            Vec2 { x: lo.x, y: hi.y },
            Vec2 { x: hi.x, y: hi.y },
        ];
        let expected = corners
            .into_iter()
            .map(|p| sloped.height_at(p))
            .reduce(f64::min)
            .expect("corners");
        assert_close(sloped.min_height_over_bounds(lo, hi), expected);
        assert_close(
            sloped.min_height_over_bounds(lo, hi),
            sloped.height_at(Vec2 { x: hi.x, y: hi.y }),
        );
        assert!(
            sloped.min_height_over_bounds(lo, hi) < sloped.height_at(Vec2 { x: lo.x, y: lo.y })
        );
    }

    #[test]
    fn pure_typing_delegates_bit_identically_to_from_typing_angle() {
        let (lo, hi) = bounds();
        let sloped =
            SlopedUnderside::from_tilt_angles(6.0, 0.0, lo, hi, -2.0).expect("pure typing angle");
        let typing = SlopedUnderside::from_typing_angle(
            6.0,
            Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: lo.y,
            },
            -2.0,
        )
        .expect("typing angle");
        assert_eq!(sloped, typing);
    }

    #[test]
    fn from_tilt_angles_rejects_degenerate_and_nonfinite_inputs() {
        let (lo, hi) = bounds();
        assert!(SlopedUnderside::from_tilt_angles(0.0, 0.0, lo, hi, 0.0).is_none());
        assert!(SlopedUnderside::from_tilt_angles(1e-12, -1e-12, lo, hi, 0.0).is_none());
        assert!(SlopedUnderside::from_tilt_angles(-1.0, 0.0, lo, hi, 0.0).is_none());
        assert!(SlopedUnderside::from_tilt_angles(f64::NAN, 10.0, lo, hi, 0.0).is_none());
        assert!(SlopedUnderside::from_tilt_angles(6.0, f64::INFINITY, lo, hi, 0.0).is_none());
        assert!(SlopedUnderside::from_tilt_angles(6.0, 10.0, lo, hi, f64::NAN).is_none());
        assert!(
            SlopedUnderside::from_tilt_angles(
                6.0,
                10.0,
                Vec2 {
                    x: f64::NAN,
                    y: 0.0
                },
                hi,
                0.0
            )
            .is_none()
        );
        assert!(
            SlopedUnderside::from_tilt_angles(
                6.0,
                10.0,
                lo,
                Vec2 {
                    x: 0.0,
                    y: f64::INFINITY
                },
                0.0
            )
            .is_none()
        );
    }

    #[test]
    fn has_underside_tilt_accepts_typing_or_tenting_only() {
        let mut profile = ExteriorProfileSpec::default();
        assert!(!SlopedUnderside::has_underside_tilt(&profile));
        profile.typing_angle_deg = 6.0;
        assert!(SlopedUnderside::has_underside_tilt(&profile));
        profile.typing_angle_deg = 0.0;
        profile.tenting_angle_deg = -10.0;
        assert!(SlopedUnderside::has_underside_tilt(&profile));
        profile.tenting_angle_deg = f64::NAN;
        assert!(!SlopedUnderside::has_underside_tilt(&profile));
    }

    #[test]
    fn supports_wedge_recess_accepts_tenting_only_solid_bottoms() {
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 0.0;
        config.exterior_profile.tenting_angle_deg = 10.0;
        assert!(SlopedUnderside::supports_wedge_recess(&config));

        config.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Sheet,
            middle_frame: false,
        };
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
        config.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        };

        config.architecture = EnclosureArchitecture::Sandwich {
            layers: framed_sandwich_layers(),
        };
        assert!(!SlopedUnderside::supports_wedge_recess(&config));
    }

    #[test]
    fn sloped_frame_is_right_handed_orthonormal_and_matches_typing_only() {
        let (lo, hi) = bounds();
        let sloped =
            SlopedUnderside::from_tilt_angles(6.0, -10.0, lo, hi, 0.0).expect("compound tilt");
        let (plane_x, plane_y, up) = sloped.sloped_frame();
        let dot = |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
        for axis in [plane_x, plane_y, up] {
            assert_close(dot(axis, axis).sqrt(), 1.0);
        }
        assert_close(dot(plane_x, plane_y), 0.0);
        assert_close(dot(plane_y, up), 0.0);
        assert_close(dot(up, plane_x), 0.0);
        let cross = Vec3 {
            x: plane_x.y * plane_y.z - plane_x.z * plane_y.y,
            y: plane_x.z * plane_y.x - plane_x.x * plane_y.z,
            z: plane_x.x * plane_y.y - plane_x.y * plane_y.x,
        };
        assert_close(cross.x, up.x);
        assert_close(cross.y, up.y);
        assert_close(cross.z, up.z);

        let typing = SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 0.0, y: 0.0 }, 0.0)
            .expect("typing angle");
        let theta = 6f64.to_radians();
        let (sin, cos) = theta.sin_cos();
        let (x, y, z) = typing.sloped_frame();
        assert_close(x.x, 1.0);
        assert_close(x.y, 0.0);
        assert_close(x.z, 0.0);
        assert_close(y.x, 0.0);
        assert_close(y.y, cos);
        assert_close(y.z, -sin);
        assert_close(z.x, 0.0);
        assert_close(z.y, sin);
        assert_close(z.z, cos);
    }

    #[test]
    fn battery_pose_on_floor_is_a_valid_orthonormal_pose() {
        let battery = crate::test_support::battery();
        let sloped = SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 0.0, y: 0.0 }, 0.0)
            .expect("typing angle");
        let pose = sloped.battery_pose_on_floor(&battery, -4.0);
        pose.validate().expect("valid battery pose");
        assert_close(pose.origin.z, -4.0 + 0.5 * battery.size.z * sloped.cos);
        assert_eq!(pose.z_axis.z, sloped.cos);
    }

    #[test]
    fn sloped_battery_wedge_gain_beats_the_flush_pocket_gain() {
        let mut battery = crate::test_support::battery();
        // Keep the whole pocket behind the plane origin so the flush wedge
        // gain is positive and the two gains are directly comparable.
        battery.at.y = 25.0;
        battery.cable_exit.y = 25.0;
        let angle = 6.0;
        let sloped = SlopedUnderside::from_typing_angle(angle, Vec2 { x: 0.0, y: 0.0 }, 0.0)
            .expect("typing angle");
        let pocket = [
            Vec2 {
                x: battery.at.x - battery.size.x / 2.0,
                y: battery.at.y - battery.size.y / 2.0,
            },
            Vec2 {
                x: battery.at.x + battery.size.x / 2.0,
                y: battery.at.y - battery.size.y / 2.0,
            },
            Vec2 {
                x: battery.at.x + battery.size.x / 2.0,
                y: battery.at.y + battery.size.y / 2.0,
            },
            Vec2 {
                x: battery.at.x - battery.size.x / 2.0,
                y: battery.at.y + battery.size.y / 2.0,
            },
        ];
        let bottom_thickness = 1.5;
        let gain = sloped.sloped_battery_wedge_gain(&battery, bottom_thickness);
        let flush = sloped.wedge_gain_for_polygon(&pocket, bottom_thickness);
        assert!(gain > flush);
        let theta = angle.to_radians();
        let expected_delta = 0.5 * battery.size.y * (theta.tan() - theta.sin())
            + battery.size.z * (1.0 - theta.cos());
        assert_close(gain - flush, expected_delta);
    }

    #[test]
    fn max_origin_z_for_sloped_pocket_satisfies_ceiling_and_entry_limits() {
        let battery = crate::test_support::battery();
        let sloped = SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 0.0, y: 0.0 }, 0.0)
            .expect("typing angle");
        let pocket = [
            Vec2 { x: -20.0, y: -8.0 },
            Vec2 { x: 20.0, y: -8.0 },
            Vec2 { x: 20.0, y: 12.0 },
            Vec2 { x: -20.0, y: 12.0 },
        ];
        let min_floor = 1.2;
        let ceiling_z = -3.0;
        let floor_top = -1.0;
        let origin_z = sloped
            .max_origin_z_for_sloped_pocket(ceiling_z, floor_top, &battery, &pocket, min_floor);
        let limit_ceiling = ceiling_z
            - sloped.sloped_battery_top_offset(&battery)
            - sloped.height_at(battery.at)
            - min_floor / sloped.cos;
        let limit_entry =
            (floor_top - 1e-3) - sloped.max_height_under_polygon(&pocket) - min_floor / sloped.cos;
        assert_close(origin_z, limit_ceiling.min(limit_entry));
        assert!(origin_z <= limit_ceiling + 1e-12);
        assert!(origin_z <= limit_entry + 1e-12);
    }

    #[test]
    fn compound_tilt_resolved_underside_separates_aabb_stock_from_contour_exterior_minimum() {
        let notched = [Contour {
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 100.0, y: 0.0 },
                Vec2 { x: 100.0, y: 40.0 },
                Vec2 { x: 70.0, y: 40.0 },
                Vec2 { x: 70.0, y: 70.0 },
                Vec2 { x: 0.0, y: 70.0 },
            ],
            hole: false,
        }];
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 6.0;
        cfg.exterior_profile.tenting_angle_deg = 4.0;
        let datums =
            EnclosureDatums::solve(crate::mechanical::datums::DatumSolveInput::new(&cfg, -3.0));
        let mut diags = Vec::new();
        let resolved = ResolvedUnderside::resolve(
            &cfg,
            &datums,
            &notched,
            datums.bottom_z,
            datums.floor_z,
            None,
            "bottom",
            &mut diags,
        )
        .expect("resolved compound tilt");
        let aabb_min = resolved
            .plane
            .min_height_over_bounds(resolved.lo, resolved.hi);
        let contour_min = resolved.plane.min_height_over_contours(&notched);
        assert!(
            contour_min > aabb_min + 1.0,
            "removing deepest AABB corner (100, 70) makes actual contour minimum shallower: contour={contour_min}, aabb={aabb_min}"
        );
        assert_close(resolved.z_deepest, contour_min);
        assert_close(resolved.stock_z_min, aabb_min - 1.0);
    }

    fn overlap_fixture() -> ShellOverlapSpec {
        ShellOverlapSpec {
            drop_mm: 6.0,
            skirt_thickness_mm: 2.0,
            radial_clearance_mm: 0.3,
            edge_clearance_mm: 1.0,
            seam_gasket: None,
        }
    }

    fn gasket_with_two_piece(two_piece: Option<TwoPieceSpec>) -> EnclosureArchitecture {
        let architecture = crate::test_support::rectangle_gasket_fixture()
            .0
            .mechanical
            .as_ref()
            .map(|config| config.architecture.clone())
            .unwrap();
        let EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            tuning,
            pad,
            ..
        } = architecture
        else {
            panic!("gasket fixture carries a gasket architecture");
        };
        EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            tuning,
            pad,
            two_piece,
        }
    }

    #[test]
    fn overlap_spec_covers_every_two_piece_architecture() {
        let overlap = overlap_fixture();
        let mut spec = two_piece_spec(4.0, None, None);
        spec.overlap = Some(overlap);
        for architecture in [
            EnclosureArchitecture::TwoPiece { spec: spec.clone() },
            EnclosureArchitecture::TopMount {
                two_piece: spec.clone(),
            },
            EnclosureArchitecture::BottomMount {
                two_piece: spec.clone(),
            },
            EnclosureArchitecture::IntegratedPlate {
                two_piece: spec.clone(),
            },
            gasket_with_two_piece(Some(spec.clone())),
        ] {
            assert_eq!(overlap_spec_for_architecture(&architecture), Some(overlap));
        }
        assert_eq!(
            overlap_spec_for_architecture(&gasket_with_two_piece(None)),
            None
        );
        assert_eq!(
            overlap_spec_for_architecture(&EnclosureArchitecture::Tray {
                profile: TrayProfile::Recessed,
                rim_height_mm: None,
            }),
            None
        );
        assert_eq!(
            overlap_spec_for_architecture(&EnclosureArchitecture::Rigid {
                integrated_plate_frame: false,
                bottom_style: MechanicalBottomStyle::Shell,
                middle_frame: false,
            }),
            None
        );
    }

    #[test]
    fn skirt_edge_clips_cleanly_along_the_tilt() {
        let overlap = overlap_fixture();
        let plane = SlopedUnderside::from_tilt_angles(
            8.0,
            0.0,
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 100.0, y: 60.0 },
            0.0,
        )
        .unwrap();
        // The drop line sits 6 mm below parting wherever the tilt allows.
        assert_eq!(overlap_skirt_lower_z(0.0, &overlap), -6.0);
        // At the shallow front the surface rides above the drop line, so the
        // edge clips to 1 mm above the surface instead of entering the tilt.
        assert_close(
            clipped_skirt_edge_z_at(Vec2 { x: 50.0, y: 0.0 }, &plane, 0.0, &overlap),
            1.0,
        );
        // Past the tilt the surface plus edge clearance drops below the drop
        // line, so the deep rear edge follows the drop line exactly.
        assert_close(
            clipped_skirt_edge_z_at(Vec2 { x: 50.0, y: 60.0 }, &plane, 0.0, &overlap),
            -6.0,
        );
        assert!(plane.height_at(Vec2 { x: 50.0, y: 60.0 }) + 1.0 < -6.0);
    }

    #[test]
    fn pocket_skirt_web_blocks_only_near_wall_pockets() {
        let overlap = overlap_fixture();
        let shell = [Contour {
            points: crate::test_support::rect_points(0.0, 0.0, 60.0, 40.0),
            hole: false,
        }];
        let interior = crate::test_support::rect_points(10.0, 10.0, 20.0, 20.0);
        assert!(pocket_clears_overlap_skirt(&interior, &shell, &overlap));
        let near_wall = crate::test_support::rect_points(0.2, 10.0, 2.0, 20.0);
        assert!(!pocket_clears_overlap_skirt(&near_wall, &shell, &overlap));
        // Zero edge clearance and empty pockets always pass; holes are
        // interior cutouts, not seat walls.
        let mut flush = overlap;
        flush.edge_clearance_mm = 0.0;
        assert!(pocket_clears_overlap_skirt(&near_wall, &shell, &flush));
        assert!(pocket_clears_overlap_skirt(&[], &shell, &overlap));
        let mut holed = shell.to_vec();
        holed.push(Contour {
            points: crate::test_support::rect_points(9.0, 9.0, 21.0, 21.0),
            hole: true,
        });
        assert!(pocket_clears_overlap_skirt(&interior, &holed, &overlap));
    }

    #[test]
    fn shell_underside_matches_resolve_without_battery_or_diagnostics() {
        // The silent shell resolution is bit-identical to the full sculpting
        // resolution without a battery limit, with or without a chin clamp.
        let shell = [Contour {
            points: crate::test_support::rect_points(0.0, 0.0, 60.0, 40.0),
            hole: false,
        }];
        for chin in [None, Some(12.0), Some(2.0)] {
            let mut cfg = rigid_configuration("board");
            cfg.exterior_profile.typing_angle_deg = 6.0;
            cfg.exterior_profile.tenting_angle_deg = 4.0;
            cfg.exterior_profile.front_chin_height_mm = chin;
            let datums =
                EnclosureDatums::solve(crate::mechanical::datums::DatumSolveInput::new(&cfg, -3.0));
            let mut diags = Vec::new();
            let resolved = ResolvedUnderside::resolve(
                &cfg,
                &datums,
                &shell,
                datums.bottom_z,
                datums.floor_z,
                None,
                "bottom",
                &mut diags,
            )
            .expect("tilted resolve");
            let shelled = resolve_shell_underside(
                &cfg.exterior_profile,
                &shell,
                datums.bottom_z,
                datums.floor_z,
                datums.enclosure_top_for_config(&cfg),
            )
            .expect("tilted shell underside");
            assert_eq!(shelled, resolved, "chin {chin:?}");
        }
        // Flat profiles and degenerate contours fall back to the flat exterior.
        let mut flat = rigid_configuration("board");
        assert!(resolve_shell_underside(&flat.exterior_profile, &shell, -4.0, -2.0, 8.0).is_none());
        flat.exterior_profile.typing_angle_deg = 6.0;
        assert!(resolve_shell_underside(&flat.exterior_profile, &[], -4.0, -2.0, 8.0).is_none());
        let holed = [Contour {
            points: crate::test_support::rect_points(0.0, 0.0, 60.0, 40.0),
            hole: true,
        }];
        assert!(resolve_shell_underside(&flat.exterior_profile, &holed, -4.0, -2.0, 8.0).is_none());
        // The chin clamp caps the front 1.0 mm below the floor; absent or
        // invalid chins pass the nominal base through.
        let mut profile = ExteriorProfileSpec::default();
        assert_eq!(chin_clamped_front_z(&profile, 8.0, -4.0, -2.0), -4.0);
        profile.front_chin_height_mm = Some(12.0);
        assert_eq!(chin_clamped_front_z(&profile, 8.0, -4.0, -2.0), -4.0);
        profile.front_chin_height_mm = Some(2.0);
        assert_eq!(chin_clamped_front_z(&profile, 8.0, -4.0, -2.0), -3.0);
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            profile.front_chin_height_mm = Some(bad);
            assert_eq!(
                chin_clamped_front_z(&profile, 8.0, -4.0, -2.0),
                -4.0,
                "chin {bad}"
            );
        }
    }

    #[test]
    fn shell_underside_tracks_opposite_tenting_corners() {
        // Tenting sign flips the deepest corner across the shell: the resolved
        // deepest exterior follows the low side so the skirt limit never pins
        // the wrong (high) corner.
        let shell = [Contour {
            points: crate::test_support::rect_points(0.0, 0.0, 60.0, 40.0),
            hole: false,
        }];
        let resolve_tent = |tenting: f64| {
            let profile = ExteriorProfileSpec {
                typing_angle_deg: 5.0,
                tenting_angle_deg: tenting,
                ..ExteriorProfileSpec::default()
            };
            resolve_shell_underside(&profile, &shell, -4.0, -2.0, 8.0).expect("tilted shell")
        };
        let right = resolve_tent(8.0);
        let left = resolve_tent(-8.0);
        // Symmetric shell: equal depth, mirrored low corners and normals.
        assert_close(right.z_deepest, left.z_deepest);
        assert_close(right.plane.normal.x, -left.plane.normal.x);
        assert_close(
            right.plane.height_at(Vec2 { x: 60.0, y: 40.0 }),
            right.z_deepest,
        );
        assert_close(
            left.plane.height_at(Vec2 { x: 0.0, y: 40.0 }),
            left.z_deepest,
        );
        assert!(right.plane.height_at(Vec2 { x: 0.0, y: 40.0 }) > right.z_deepest + 1.0);
        assert!(left.plane.height_at(Vec2 { x: 60.0, y: 40.0 }) > left.z_deepest + 1.0);
        // The skirt limit rides the low corner on both sides.
        for resolved in [&right, &left] {
            assert_close(
                resolved.z_deepest + overlap_fixture().edge_clearance_mm,
                resolved.plane.min_height_over_contours(&shell)
                    + overlap_fixture().edge_clearance_mm,
            );
        }
    }
}
