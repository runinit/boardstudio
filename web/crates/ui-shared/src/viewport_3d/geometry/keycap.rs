use boardstudio_model::model::keycap_roof;
use boardstudio_model::model::{KeycapMount, KeycapProfile, Vec2};

#[derive(Clone, Copy)]
pub(in crate::viewport_3d) struct PrismPlacement {
    pub(in crate::viewport_3d) center: Vec2,
    pub(in crate::viewport_3d) rotation_deg: f64,
    pub(in crate::viewport_3d) reference: Option<(Vec2, f64, f32)>,
}

impl PrismPlacement {
    pub(in crate::viewport_3d) fn apply(self, lx: f32, ly: f32, z: f32) -> [f32; 3] {
        let (sin, cos) = (self.rotation_deg as f32).to_radians().sin_cos();
        let x = self.center.x as f32 + lx * cos - ly * sin;
        let y = self.center.y as f32 + lx * sin + ly * cos;
        let Some((at, rotation, elevation)) = self.reference else {
            return [x, y, z];
        };
        let (sin, cos) = (rotation as f32).to_radians().sin_cos();
        [
            at.x as f32 + x * cos - y * sin,
            at.y as f32 + x * sin + y * cos,
            z + elevation,
        ]
    }

    /// Transform a local-space direction (e.g. a smooth surface normal) by the
    /// same Z rotations as `apply`.
    pub(super) fn apply_normal(self, nx: f32, ny: f32, nz: f32) -> [f32; 3] {
        let (sin, cos) = (self.rotation_deg as f32).to_radians().sin_cos();
        let x = nx * cos - ny * sin;
        let y = nx * sin + ny * cos;
        let Some((_, rotation, _)) = self.reference else {
            return [x, y, nz];
        };
        let (sin, cos) = (rotation as f32).to_radians().sin_cos();
        [x * cos - y * sin, x * sin + y * cos, nz]
    }
}

fn push_quad_flat(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    p0: [f32; 3],
    p1: [f32; 3],
    p2: [f32; 3],
    p3: [f32; 3],
) {
    let n = flat_normal(p0, p1, p2);
    for p in [p0, p1, p2, p0, p2, p3] {
        positions.extend_from_slice(&p);
        normals.extend_from_slice(&n);
    }
}

fn flat_normal(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3]) -> [f32; 3] {
    let ax = p1[0] - p0[0];
    let ay = p1[1] - p0[1];
    let az = p1[2] - p0[2];
    let bx = p2[0] - p0[0];
    let by = p2[1] - p0[1];
    let bz = p2[2] - p0[2];
    let nx = ay * bz - az * by;
    let ny = az * bx - ax * bz;
    let nz = ax * by - ay * bx;
    let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
    [nx / len, ny / len, nz / len]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ProceduralKeycapShape {
    pub(super) height: f32,
    pub(super) base_lift: f32,
    pub(super) tilt_deg: f32,
    top_inset: f32,
    bevel_inset: f32,
    pub(super) dish_depth: f32,
    spherical: bool,
}

pub(super) fn procedural_keycap_shape(
    profile: Option<KeycapProfile>,
    row: u8,
) -> ProceduralKeycapShape {
    let row_delta = f32::from(row) - 3.0;
    let row_abs = f32::from(row.abs_diff(3));
    // Keep procedural keycap seat heights (`base_lift`) and profile heights
    // aligned with `core::keycaps::spec::{mount_metrics, profile_geometry}` so
    // fallback keycaps sit cleanly above loaded switch STEP bodies instead of
    // being swallowed inside them.
    match profile {
        None => ProceduralKeycapShape {
            height: 8.0,
            base_lift: 8.4,
            tilt_deg: 0.0,
            top_inset: 2.4,
            bevel_inset: 1.2,
            dish_depth: 0.55,
            spherical: true,
        },
        Some(KeycapProfile::Cherry) => ProceduralKeycapShape {
            height: 8.0 + row_abs * 0.7,
            base_lift: 8.4,
            tilt_deg: row_delta * 3.0,
            top_inset: 3.0,
            bevel_inset: 1.0,
            dish_depth: 0.55,
            spherical: false,
        },
        Some(KeycapProfile::Oem) => ProceduralKeycapShape {
            height: 10.0 + row_abs * 0.8,
            base_lift: 8.4,
            tilt_deg: row_delta * 4.0,
            top_inset: 3.2,
            bevel_inset: 1.0,
            dish_depth: 0.65,
            spherical: false,
        },
        Some(KeycapProfile::Dcs) => ProceduralKeycapShape {
            height: 8.5 + row_abs * 0.6,
            base_lift: 8.4,
            tilt_deg: row_delta * 3.5,
            top_inset: 3.2,
            bevel_inset: 0.9,
            dish_depth: 0.60,
            spherical: false,
        },
        Some(KeycapProfile::Dsa) => ProceduralKeycapShape {
            height: 7.5,
            base_lift: 8.4,
            tilt_deg: 0.0,
            top_inset: 3.2,
            bevel_inset: 1.2,
            dish_depth: 0.65,
            spherical: true,
        },
        Some(KeycapProfile::Sa) => ProceduralKeycapShape {
            height: 12.0 + row_abs,
            base_lift: 8.4,
            tilt_deg: row_delta * 4.0,
            top_inset: 3.4,
            bevel_inset: 1.4,
            dish_depth: 0.70,
            spherical: true,
        },
        Some(KeycapProfile::HiPro) => ProceduralKeycapShape {
            height: 13.0 + row_abs,
            base_lift: 8.4,
            tilt_deg: row_delta * 4.0,
            top_inset: 3.6,
            bevel_inset: 1.4,
            dish_depth: 0.70,
            spherical: true,
        },
        Some(KeycapProfile::G20) => ProceduralKeycapShape {
            height: 6.5,
            base_lift: 8.4,
            tilt_deg: 0.0,
            top_inset: 1.0,
            bevel_inset: 0.7,
            dish_depth: 0.0,
            spherical: false,
        },
        Some(KeycapProfile::Choc) => ProceduralKeycapShape {
            height: 4.2,
            base_lift: 4.0,
            tilt_deg: 0.0,
            top_inset: 1.4,
            bevel_inset: 0.8,
            dish_depth: 0.40,
            spherical: true,
        },
    }
}

pub(super) fn procedural_keycap_shape_for_mount(
    profile: Option<KeycapProfile>,
    mount: Option<KeycapMount>,
    row: u8,
) -> ProceduralKeycapShape {
    let resolved_profile = match (profile, mount) {
        (None, Some(KeycapMount::ChocV1 | KeycapMount::ChocV2)) => Some(KeycapProfile::Choc),
        _ => profile,
    };
    let mut shape = procedural_keycap_shape(resolved_profile, row);
    if let Some(mount) = mount {
        shape.base_lift = match mount {
            KeycapMount::Mx => 8.4,
            KeycapMount::ChocV1 => 4.0,
            KeycapMount::ChocV2 => 5.0,
            KeycapMount::Alps => 8.0,
        };
    }
    shape
}

pub(super) const KEYCAP_TOP_GRID: usize = 3;

pub(super) struct KeycapTop {
    pub(super) half_width: f32,
    pub(super) half_depth: f32,
    z: f32,
    pub(super) dir: f32,
    slope: f32,
    dish_depth: f32,
    dish_radius: f32,
    spherical: bool,
}

impl KeycapTop {
    pub(super) fn grid_coordinate(index: usize) -> f32 {
        -1.0 + 2.0 * (index as f32 / KEYCAP_TOP_GRID as f32)
    }

    /// CAD's sagitta, measured radially for spherical profiles and across Y
    /// for cylinders. Beyond the dish rim the roof stays on the tilted plane.
    fn dish_gradient(&self, x: f32, y: f32) -> (f32, f32) {
        let dish_x = if self.spherical { x } else { 0.0 };
        let distance_squared = dish_x * dish_x + y * y;
        if self.dish_depth == 0.0 || distance_squared > self.half_depth * self.half_depth {
            return (0.0, 0.0);
        }
        let root = (self.dish_radius * self.dish_radius - distance_squared).sqrt();
        (dish_x / root, y / root)
    }

    pub(super) fn height(&self, u: f32, v: f32) -> f32 {
        let (x, y) = (u * self.half_width, v * self.half_depth);
        let sag = keycap_roof::dish_sag(
            self.half_depth.into(),
            self.dish_depth.into(),
            self.spherical,
            x.into(),
            y.into(),
        );
        self.z + self.dir * keycap_roof::surface_z(0.0, self.slope.into(), y.into(), sag) as f32
    }

    pub(super) fn vertex(
        &self,
        placement: PrismPlacement,
        u: f32,
        v: f32,
        z: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let (x, y) = (u * self.half_width, v * self.half_depth);
        let (dx, dish_dy) = self.dish_gradient(x, y);
        let dy = dish_dy + self.slope;
        let scale = 1.0 / (dx * dx + dy * dy + 1.0).sqrt();
        (
            placement.apply(x, y, z),
            placement.apply_normal(-dx * scale, -dy * scale, self.dir * scale),
        )
    }
}

/// Beveled and profile-shaped procedural keycap mesh,
/// with outward-facing normals on both front and back board sides.
pub(super) fn push_keycap_mesh(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    placement: PrismPlacement,
    base_size: (f32, f32),
    z_range: (f32, f32),
    shape: ProceduralKeycapShape,
) -> KeycapTop {
    let dir = if z_range.1 >= z_range.0 {
        1.0_f32
    } else {
        -1.0_f32
    };
    let height = (z_range.1 - z_range.0).abs();
    let z_base = z_range.0;
    let z_shoulder = z_base + dir * height * 0.84;
    let z_top = z_range.1;
    // CAD turns a back-side cap by 180° about its local X axis. The symmetric
    // dish is unchanged by the Y reflection, while the tilt reverses in Y.
    let slope = shape.tilt_deg.to_radians().tan() * dir;

    let (bw, bd) = base_size;
    let (sw, sd) = (
        (bw - shape.top_inset).max(4.4),
        (bd - shape.top_inset).max(4.4),
    );
    let (rw, rd) = (
        (sw - shape.bevel_inset).max(3.6),
        (sd - shape.bevel_inset).max(3.6),
    );

    let ring = |w: f32, d: f32, z: f32, tilt_scale: f32| {
        let (hw, hd) = (w * 0.5, d * 0.5);
        let z_front = z - dir * (hd * slope * tilt_scale);
        let z_back = z + dir * (hd * slope * tilt_scale);
        [
            placement.apply(-hw, -hd, z_front),
            placement.apply(hw, -hd, z_front),
            placement.apply(hw, hd, z_back),
            placement.apply(-hw, hd, z_back),
        ]
    };
    let r_base = ring(bw, bd, z_base, 0.0);
    let r_shoulder = ring(sw, sd, z_shoulder, 0.84);

    // Bottom cap (points away from keycap top: -dir Z).
    if dir > 0.0 {
        push_quad_flat(
            positions, normals, r_base[3], r_base[2], r_base[1], r_base[0],
        );
    } else {
        push_quad_flat(
            positions, normals, r_base[0], r_base[1], r_base[2], r_base[3],
        );
    }

    // Profile-shaped top dish (spherical, cylindrical, or flat) with smooth normals.
    let half_depth = rd * 0.5;
    let dish_depth = shape.dish_depth.min(height * 0.18);
    let top = KeycapTop {
        half_width: rw * 0.5,
        half_depth,
        z: z_top,
        dir,
        slope,
        dish_depth,
        dish_radius: if dish_depth > 0.0 {
            keycap_roof::dish_radius(half_depth.into(), dish_depth.into()) as f32
        } else {
            0.0
        },
        spherical: shape.spherical,
    };
    const GRID: usize = KEYCAP_TOP_GRID;
    let mut grid_pos = [[[0.0_f32; 3]; GRID + 1]; GRID + 1];
    let mut grid_nrm = [[[0.0_f32; 3]; GRID + 1]; GRID + 1];
    for iy in 0..=GRID {
        let v = KeycapTop::grid_coordinate(iy);
        for ix in 0..=GRID {
            let u = KeycapTop::grid_coordinate(ix);
            (grid_pos[iy][ix], grid_nrm[iy][ix]) = top.vertex(placement, u, v, top.height(u, v));
        }
    }
    // Use the roof's very same vertices at every bevel edge, including the
    // intermediate samples on curved edges of cylindrical dishes.
    let perimeter = [
        grid_pos[0],
        std::array::from_fn(|i| grid_pos[i][GRID]),
        std::array::from_fn(|i| grid_pos[GRID][GRID - i]),
        std::array::from_fn(|i| grid_pos[GRID - i][0]),
    ];
    for (edge, roof_edge) in perimeter.iter().enumerate() {
        let next = (edge + 1) % 4;
        let [a, b, c, d] = [
            r_base[edge],
            r_base[next],
            r_shoulder[next],
            r_shoulder[edge],
        ];
        if dir > 0.0 {
            push_quad_flat(positions, normals, a, b, c, d);
        } else {
            push_quad_flat(positions, normals, d, c, b, a);
        }
        let mut bevel_triangle = |b, c| {
            let (b, c) = if dir > 0.0 { (b, c) } else { (c, b) };
            let normal = flat_normal(d, b, c);
            for point in [d, b, c] {
                positions.extend(point);
                normals.extend(normal);
            }
        };
        bevel_triangle(c, roof_edge[GRID]);
        for segment in roof_edge.windows(2) {
            bevel_triangle(segment[1], segment[0]);
        }
    }
    for iy in 0..GRID {
        for ix in 0..GRID {
            let (p00, p10, p11, p01) = (
                grid_pos[iy][ix],
                grid_pos[iy][ix + 1],
                grid_pos[iy + 1][ix + 1],
                grid_pos[iy + 1][ix],
            );
            let (n00, n10, n11, n01) = (
                grid_nrm[iy][ix],
                grid_nrm[iy][ix + 1],
                grid_nrm[iy + 1][ix + 1],
                grid_nrm[iy + 1][ix],
            );
            let verts = if dir > 0.0 {
                [
                    (p00, n00),
                    (p10, n10),
                    (p11, n11),
                    (p00, n00),
                    (p11, n11),
                    (p01, n01),
                ]
            } else {
                [
                    (p00, n00),
                    (p01, n01),
                    (p11, n11),
                    (p00, n00),
                    (p11, n11),
                    (p10, n10),
                ]
            };
            for (p, n) in verts {
                positions.extend_from_slice(&p);
                normals.extend_from_slice(&n);
            }
        }
    }
    top
}

pub(super) fn push_tapered_prism(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    placement: PrismPlacement,
    near: (f32, f32),
    far: (f32, f32),
    z_range: (f32, f32),
) {
    // `near` sits at `z_range.0` (the board face). Back-side parts grow toward -Z,
    // so order the faces by Z to keep the quad winding outward under `Cull::Back`.
    let (bottom, top, (z0, z1)) = if z_range.0 <= z_range.1 {
        (near, far, z_range)
    } else {
        (far, near, (z_range.1, z_range.0))
    };
    let (bw, bd) = (bottom.0 * 0.5, bottom.1 * 0.5);
    let (tw, td) = (top.0 * 0.5, top.1 * 0.5);
    let xform = |lx: f32, ly: f32, z: f32| placement.apply(lx, ly, z);
    let c = [
        xform(-bw, -bd, z0),
        xform(bw, -bd, z0),
        xform(bw, bd, z0),
        xform(-bw, bd, z0),
        xform(-tw, -td, z1),
        xform(tw, -td, z1),
        xform(tw, td, z1),
        xform(-tw, td, z1),
    ];
    let quads = [
        [3, 2, 1, 0], // bottom
        [4, 5, 6, 7], // top
        [0, 1, 5, 4], // front (-y)
        [1, 2, 6, 5], // right (+x)
        [2, 3, 7, 6], // back (+y)
        [3, 0, 4, 7], // left (-x)
    ];
    for [i0, i1, i2, i3] in quads {
        push_quad_flat(positions, normals, c[i0], c[i1], c[i2], c[i3]);
    }
}

/// Theme-aware procedural keycap albedo (`--geometry-body: #f7f9fc` in light mode,
/// crisp soft white `#e4eaf2` in dark mode) for OpenDesign's tactile studio look.
pub(super) fn procedural_keycap_color(theme: &str) -> &'static str {
    if theme == "dark" {
        "#e4eaf2"
    } else {
        "#f7f9fc"
    }
}
