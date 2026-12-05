use super::*;
use crate::contact_shadow::{SHADOW_FALLOFF_CAP, ShadowFootprint, ShadowRaster, finish_shadow};
use three_d::{Interpolation, Texture2D, Wrapping};

const SHADOW_SIZE: usize = 128;
// Small meshes are cheaper to rasterize directly than to queue for a coverage proof.
const MIN_COVERAGE_TRIANGLES: usize = 128;
const GRID_MINOR_MM: f32 = 19.05;
const GRID_MAJOR_MM: f32 = GRID_MINOR_MM * 5.0;

pub(super) struct GroundStage {
    mesh: Gm<Mesh, GroundMaterial>,
    center: Option<Vec3>,
    plane_key: Option<u64>,
    shadow_key: Option<u64>,
    shadow_rect: [f32; 4],
    /// Scratch coverage buffers reused across shadow rebuilds.
    shadow_grid: Vec<f32>,
    shadow_scratch: Vec<f32>,
    #[cfg(test)]
    pub(super) shadow_rebuilds: u32,
}

struct GroundMaterial {
    grid_center: Vec2,
    grid_radius: f32,
    minor_color: Vec4,
    major_color: Vec4,
    shadow_color: Vec4,
    shadow_bounds: Vec4,
    shadow_strength: f32,
    shadow_visible: bool,
    shadow_map: Texture2D,
}

impl Material for GroundMaterial {
    fn fragment_shader_source(&self, _lights: &[&dyn Light]) -> String {
        r#"
in vec3 pos;
uniform vec2 gridCenter;
uniform float gridRadius;
uniform vec4 minorColor;
uniform vec4 majorColor;
uniform vec4 shadowColor;
uniform vec4 shadowBounds;
uniform float shadowStrength;
uniform sampler2D shadowMap;

layout (location = 0) out vec4 outColor;

float gridLine(vec2 worldXy, float stepSize) {
    vec2 uv = worldXy / stepSize;
    vec2 deriv = max(fwidth(uv), vec2(1e-4));
    vec2 cell = abs(fract(uv - 0.5) - 0.5) / deriv;
    float line = 1.0 - min(min(cell.x, cell.y), 1.0);
    float lod = 1.0 - smoothstep(0.18, 0.55, max(deriv.x, deriv.y));
    return line * lod;
}

void main() {
    float radial = length(pos.xy - gridCenter) / max(gridRadius, 1.0);
    float fade = 1.0 - smoothstep(0.42, 0.96, radial);

    float minor = gridLine(pos.xy, 19.05) * minorColor.a * fade;
    float major = gridLine(pos.xy, 95.25) * majorColor.a * fade;

    vec3 gridRgb = mix(minorColor.rgb, majorColor.rgb, step(0.001, major));
    float gridA = max(minor, major);

    float shadowA = 0.0;
    vec2 suv = (pos.xy - shadowBounds.xy) * shadowBounds.zw;
    if (shadowStrength > 0.0 && suv.x > 0.0 && suv.x < 1.0 && suv.y > 0.0 && suv.y < 1.0) {
        shadowA = texture(shadowMap, suv).r * shadowStrength;
    }

    // Composite soft contact shadow over the drafting grid.
    float outA = shadowA + gridA * (1.0 - shadowA);
    if (outA < 0.002) discard;
    vec3 outRgb = (shadowColor.rgb * shadowA + gridRgb * gridA * (1.0 - shadowA)) / outA;
    outColor = vec4(outRgb, outA);
}
"#
        .to_owned()
    }

    fn id(&self) -> EffectMaterialId {
        GROUND_MATERIAL_ID
    }

    fn use_uniforms(&self, program: &Program, _viewer: &dyn Viewer, _lights: &[&dyn Light]) {
        program.use_uniform("gridCenter", self.grid_center);
        program.use_uniform("gridRadius", self.grid_radius);
        program.use_uniform("minorColor", self.minor_color);
        program.use_uniform("majorColor", self.major_color);
        program.use_uniform("shadowColor", self.shadow_color);
        program.use_uniform("shadowBounds", self.shadow_bounds);
        program.use_uniform(
            "shadowStrength",
            if self.shadow_visible {
                self.shadow_strength
            } else {
                0.0
            },
        );
        program.use_texture("shadowMap", &self.shadow_map);
    }

    fn render_states(&self) -> RenderStates {
        RenderStates {
            write_mask: three_d::WriteMask::COLOR,
            depth_test: three_d::DepthTest::LessOrEqual,
            blend: SOURCE_OVER_BLEND,
            cull: Cull::None,
        }
    }

    fn material_type(&self) -> MaterialType {
        MaterialType::Transparent
    }
}

impl GroundStage {
    pub(super) fn new(context: &three_d::core::Context) -> Self {
        let material = GroundMaterial {
            grid_center: Vec2::new(0.0, 0.0),
            grid_radius: 260.0,
            minor_color: light_minor_color(),
            major_color: light_major_color(),
            shadow_color: light_shadow_color(),
            shadow_bounds: Vec4::new(-1.0, -1.0, 0.5, 0.5),
            shadow_strength: 0.13,
            shadow_visible: true,
            shadow_map: Texture2D::new_empty::<u8>(
                context,
                SHADOW_SIZE as u32,
                SHADOW_SIZE as u32,
                Interpolation::Linear,
                Interpolation::Linear,
                None,
                Wrapping::ClampToEdge,
                Wrapping::ClampToEdge,
            ),
        };
        Self {
            mesh: Gm::new(Mesh::new(context, &CpuMesh::square()), material),
            center: None,
            plane_key: None,
            shadow_key: None,
            shadow_rect: [-1.0, -1.0, 2.0, 2.0],
            shadow_grid: vec![0.0; SHADOW_SIZE * SHADOW_SIZE],
            shadow_scratch: vec![0.0; SHADOW_SIZE * SHADOW_SIZE],
            #[cfg(test)]
            shadow_rebuilds: 0,
        }
    }

    pub(super) fn apply_theme(&mut self, theme: &str, view: &str, explode_amount: Option<f32>) {
        let dark = theme == "dark";
        self.mesh.material.minor_color = if dark {
            dark_minor_color()
        } else {
            light_minor_color()
        };
        self.mesh.material.major_color = if dark {
            dark_major_color()
        } else {
            light_major_color()
        };
        self.mesh.material.shadow_color = if dark {
            dark_shadow_color()
        } else {
            light_shadow_color()
        };
        let base_strength = if dark { 0.48 } else { 0.26 };
        let explode_scale = if view == "exploded" {
            1.0 / (1.0 + explode_amount.unwrap_or(1.0).max(0.0) * 0.7)
        } else {
            1.0
        };
        self.mesh.material.shadow_strength = base_strength * explode_scale;
    }

    pub(super) fn has_scene_shadow(&self) -> bool {
        self.center.is_some() || self.shadow_key.is_some()
    }

    /// Clear synthetic warm-up ground placement and cache keys while retaining
    /// the compiled ground shader program and mesh.
    pub(super) fn clear_scene(&mut self) {
        self.center = None;
        self.plane_key = None;
        self.shadow_key = None;
        self.mesh.material.shadow_visible = false;
    }

    #[cfg(test)]
    pub(super) fn shadow_grid(&self) -> &[f32] {
        &self.shadow_grid
    }

    #[cfg(test)]
    pub(super) fn shadow_rect(&self) -> [f32; 4] {
        self.shadow_rect
    }

    pub(super) fn set_shadow_visible(&mut self, visible: bool) {
        self.mesh.material.shadow_visible = visible;
    }

    pub(super) fn update<'a>(
        &mut self,
        objects: impl Iterator<Item = &'a RenderObject> + Clone,
        plane_key: u64,
        contact_key: u64,
        rebuild_contact_shadow: bool,
    ) {
        if self.plane_key != Some(plane_key) {
            self.plane_key = Some(plane_key);
            let (min, max) = bounds_of(objects.clone().flat_map(|object| {
                // sync_transform already combined the exploded offset and live pose.
                let transform = object.object.geometry.transformation();
                object.local_aabb.into_iter().flat_map(move |(low, high)| {
                    aabb_corners(low, high)
                        .into_iter()
                        .map(move |corner| (transform * corner.extend(1.0)).truncate())
                })
            }));
            if !min.x.is_finite() {
                self.center = None;
                self.shadow_key = None;
                return;
            }
            let center_x = (min.x + max.x) * 0.5;
            let center_y = (min.y + max.y) * 0.5;
            let span_x = (max.x - min.x).max(1.0);
            let span_y = (max.y - min.y).max(1.0);
            let radius = (span_x.hypot(span_y) * 0.5).max(40.0);
            let grid_radius = (radius * 3.4).max(GRID_MAJOR_MM * 2.8);
            let center = Vec3::new(center_x, center_y, min.z - 1.2);
            self.center = Some(center);

            self.mesh
                .geometry
                .set_transformation(Mat4::from_translation(center) * Mat4::from_scale(grid_radius));
            self.mesh.material.grid_center = center.truncate();
            self.mesh.material.grid_radius = grid_radius;

            let pad = (span_x.max(span_y) * 0.22).max(24.0);
            let smin_x = min.x - pad;
            let smin_y = min.y - pad;
            let sspan_x = span_x + pad * 2.0;
            let sspan_y = span_y + pad * 2.0;
            self.shadow_rect = [smin_x, smin_y, sspan_x, sspan_y];
            self.mesh.material.shadow_bounds =
                Vec4::new(smin_x, smin_y, 1.0 / sspan_x, 1.0 / sspan_y);
        }

        if !rebuild_contact_shadow || self.center.is_none() || self.shadow_key == Some(contact_key)
        {
            return;
        }
        self.shadow_key = Some(contact_key);
        let posed = objects.filter_map(|object| {
            let (low, high) = object.local_aabb?;
            let pose = object.world_transform();
            let bounds = if pose == Mat4::identity() {
                (low, high)
            } else {
                bounds_of(
                    aabb_corners(low, high).map(|corner| (pose * corner.extend(1.0)).truncate()),
                )
            };
            Some((object, bounds))
        });
        let (pose_min, _) = bounds_of(posed.clone().map(|(_, (low, _))| low));
        if !pose_min.x.is_finite() {
            return;
        }
        let [x, y, width, height] = self.shadow_rect;
        let cap = pose_min.z + SHADOW_FALLOFF_CAP;
        {
            let _raster_span = PerfSpan::new("bs:shadow_raster");
            self.shadow_grid.fill(0.);
            let raster = ShadowRaster::new(pose_min.z, self.shadow_rect, SHADOW_SIZE);
            // Seed coverage with cheap casters and retained footprints. Queue only
            // dense misses, so same-bounds rebuilds and small scenes avoid sorting.
            let mut dense_misses = Vec::new();
            for (object, bounds) in posed.filter(|(_, (low, high))| {
                low.z <= cap
                    && high.x >= x
                    && low.x < x + width
                    && high.y >= y
                    && low.y < y + height
            }) {
                let pose = object.world_transform();
                // Translation-only poses (board-placed models under `pcb_transform`)
                // keep the retained-footprint and coverage-proof fast path.
                if super::scene::is_pure_translation(pose) {
                    let offset = pose.w.truncate();
                    let mut footprint = object.shadow_footprint.borrow_mut();
                    if let Some(entry) = footprint
                        .as_ref()
                        .filter(|entry| entry.matches(raster, offset))
                    {
                        raster.merge_footprint(&mut self.shadow_grid, bounds, entry);
                        continue;
                    }
                    if object.raw_triangle_count() > MIN_COVERAGE_TRIANGLES
                        && object.finite_shadow_vertices
                    {
                        dense_misses.push((object, offset, bounds));
                        continue;
                    }
                    accumulate_translation_object(
                        &raster,
                        &mut self.shadow_grid,
                        &mut self.shadow_scratch,
                        object,
                        offset,
                        bounds,
                        &mut footprint,
                    );
                } else {
                    match &object.triangles {
                        RenderTriangles::Ready(triangles) => {
                            raster.accumulate(
                                &mut self.shadow_grid,
                                triangles.iter().map(|triangle| {
                                    triangle.map(|p| (pose * p.extend(1.0)).truncate())
                                }),
                            );
                        }
                        RenderTriangles::PickOnly(mesh, _) => {
                            let mut writer = raster.writer(&mut self.shadow_grid);
                            mesh.for_each_triangle(|triangle| {
                                writer.push(triangle.map(|p| (pose * p.extend(1.0)).truncate()));
                            });
                        }
                    }
                }
            }
            dense_misses.sort_unstable_by(|a, b| a.2.0.z.total_cmp(&b.2.0.z));
            for (object, offset, bounds) in dense_misses {
                if raster.covered(
                    &self.shadow_grid,
                    bounds,
                    object.shadow_triangle_count_hint(),
                ) {
                    continue;
                }
                if let Some(caps) = object.shadow_caps.filter(|_| object.finite_shadow_vertices)
                    && let RenderTriangles::PickOnly(mesh, _) = &object.triangles
                    && let Some(mask) =
                        raster.board_cap_uncovered_mask(&self.shadow_grid, bounds, caps, offset)
                {
                    accumulate_board_caps_pick(
                        &raster,
                        &mut self.shadow_grid,
                        mesh,
                        caps,
                        offset,
                        Some(&mask),
                    );
                    continue;
                }
                accumulate_translation_object(
                    &raster,
                    &mut self.shadow_grid,
                    &mut self.shadow_scratch,
                    object,
                    offset,
                    bounds,
                    &mut object.shadow_footprint.borrow_mut(),
                );
            }
            let pixels =
                finish_shadow(&mut self.shadow_grid, &mut self.shadow_scratch, SHADOW_SIZE);
            self.mesh.material.shadow_map.fill(&pixels);
        }
        #[cfg(test)]
        {
            self.shadow_rebuilds += 1;
        }
    }

    pub(super) fn render(&self, target: &RenderTarget<'_>, camera: &Camera, fov_y_degrees: f32) {
        let Some(center) = self.center else {
            return;
        };
        // The grid draws first without writing depth. Extend only its far
        // plane beyond the fade circle, preserving the solids' depth precision.
        let far = (camera.position() - center).magnitude() + self.mesh.material.grid_radius;
        let mut ground_camera = camera.clone();
        ground_camera.set_perspective_projection(
            three_d::degrees(fov_y_degrees),
            camera.z_near(),
            far.max(camera.z_far()),
        );
        target.render(&ground_camera, [&self.mesh], &[]);
    }
}

fn accumulate_board_caps_pick(
    raster: &ShadowRaster,
    target: &mut [f32],
    mesh: &PickMesh,
    caps: crate::contact_shadow::BoardShadowCaps,
    offset: Vec3,
    mask: Option<&[u128; 128]>,
) {
    match mesh {
        PickMesh::Cpu(cpu) => raster.accumulate_board_caps_masked(target, cpu, caps, offset, mask),
        PickMesh::Raw(raw) => raster.accumulate_board_caps_raw(
            target,
            &raw.positions,
            raw.indices.as_deref(),
            caps,
            offset,
            mask,
        ),
    }
}

fn accumulate_translation_object(
    raster: &ShadowRaster,
    grid: &mut [f32],
    scratch: &mut [f32],
    object: &RenderObject,
    offset: Vec3,
    bounds: (Vec3, Vec3),
    footprint: &mut Option<ShadowFootprint>,
) {
    match &object.triangles {
        RenderTriangles::Ready(triangles) => {
            raster.accumulate_mesh(grid, scratch, triangles, offset, bounds, footprint);
        }
        RenderTriangles::PickOnly(mesh, _) => {
            if let Some(caps) = object.shadow_caps.filter(|_| object.finite_shadow_vertices) {
                raster.accumulate_mesh_iter(
                    grid,
                    scratch,
                    (caps.cap_indices / 3) * 2,
                    bounds,
                    offset,
                    footprint,
                    |r, target| accumulate_board_caps_pick(r, target, mesh, caps, offset, None),
                );
            } else {
                raster.accumulate_mesh_iter(
                    grid,
                    scratch,
                    mesh.triangle_count(),
                    bounds,
                    offset,
                    footprint,
                    |r, target| match mesh {
                        PickMesh::Cpu(cpu) => r.accumulate_cpu_mesh(target, cpu, offset),
                        PickMesh::Raw(raw) => r.accumulate_raw_mesh(
                            target,
                            &raw.positions,
                            raw.indices.as_deref(),
                            offset,
                        ),
                    },
                );
            }
        }
    }
}

fn light_minor_color() -> Vec4 {
    // OpenDesign `--grid-small` / subtle slate drafting lines on `#E9EEF2`.
    Vec4::new(0.68, 0.74, 0.80, 0.42)
}

fn light_major_color() -> Vec4 {
    // OpenDesign `--grid-large: #b0c0cd`
    Vec4::new(0.58, 0.66, 0.73, 0.56)
}

fn light_shadow_color() -> Vec4 {
    // Cool slate contact shadow matching OpenDesign `--shadow` rgb(24, 35, 49)
    Vec4::new(0.094, 0.137, 0.192, 1.0)
}

fn dark_minor_color() -> Vec4 {
    Vec4::new(0.28, 0.33, 0.40, 0.42)
}

fn dark_major_color() -> Vec4 {
    Vec4::new(0.38, 0.44, 0.53, 0.58)
}

fn dark_shadow_color() -> Vec4 {
    Vec4::new(0.01, 0.02, 0.04, 1.0)
}
