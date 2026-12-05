//! A single colour pass over all keycap roofs. The batch has no scene objects,
//! so it cannot enter pick, bounds, edge, or shadow passes.

use super::*;
use js_sys::{Uint8Array, Uint32Array};
use std::{collections::HashMap, ops::Range};
use three_d::{ElementBuffer, Interpolation, Mipmap, Texture2D, Wrapping};

const VERTEX_SHADER: &str = "
uniform mat4 u_view_projection;
in vec3 position;
in vec4 atlas_uv;
in vec4 color;
out vec3 v_position;
out vec2 v_uv;
flat out vec2 v_cell;
out vec4 v_color;

void main() {
    v_position = position;
    v_uv = atlas_uv.xy;
    v_cell = atlas_uv.zw;
    v_color = color;
    gl_Position = u_view_projection * vec4(position, 1.0);
}
";

const FRAGMENT_SHADER: &str = "
uniform sampler2D u_atlas;
uniform vec2 u_cell_size;
uniform int u_clip_enabled;
uniform vec4 u_clip_plane;
in vec3 v_position;
in vec2 v_uv;
flat in vec2 v_cell;
in vec4 v_color;
out vec4 out_color;

void main() {
    if (u_clip_enabled == 1 && dot(v_position, u_clip_plane.xyz) > u_clip_plane.w) discard;
    if (any(lessThan(v_uv, vec2(0.0))) || any(greaterThan(v_uv, vec2(1.0)))) discard;
    vec2 st = v_cell + v_uv * u_cell_size;
    // Texture2D::fill reverses rows before texSubImage2D, so top-down canvas
    // row 0 lands at t = 1.0 and lower rows descend toward t = 0.0.
    st.y = 1.0 - st.y;
    float alpha = texture(u_atlas, st).a * v_color.a;
    if (alpha <= (1.0 / 255.0)) discard;
    out_color = vec4(v_color.rgb, alpha);
}
";

#[derive(Deserialize)]
pub(super) struct LegendAtlasInput {
    width: u32,
    height: u32,
    cell: u32,
    #[serde(with = "serde_wasm_bindgen::preserve")]
    pixels: Uint8Array,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct LegendDecalsInput {
    #[serde(deserialize_with = "float_buffer")]
    positions: Vec<f32>,
    #[serde(deserialize_with = "float_buffer")]
    uvs: Vec<f32>,
    #[serde(deserialize_with = "float_buffer")]
    colors: Vec<f32>,
    #[serde(deserialize_with = "index_buffer")]
    indices: Vec<u32>,
    owners: Vec<OwnerInput>,
}

fn index_buffer<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<u32>, D::Error> {
    let indices: Uint32Array = serde_wasm_bindgen::preserve::deserialize(de)?;
    Ok(indices.to_vec())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OwnerInput {
    id: String,
    vertex_count: usize,
}

struct Owner {
    id: String,
    vertices: Range<usize>,
    transform: Option<Mat4>,
}

pub(super) struct LegendBatch {
    atlas: Texture2D,
    cell_size: Vec2,
    local: Vec<[f32; 3]>,
    world: Vec<Vec3>,
    positions: VertexBuffer<Vec3>,
    uvs: VertexBuffer<Vec4>,
    colors: VertexBuffer<Vec4>,
    indices: ElementBuffer<u32>,
    owners: Vec<Owner>,
    visible: bool,
}

impl LegendBatch {
    pub(super) fn program(context: &three_d::core::Context) -> Result<Program, JsValue> {
        Program::from_source(context, VERTEX_SHADER, FRAGMENT_SHADER)
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }

    pub(super) fn upload(
        context: &three_d::core::Context,
        atlas: Option<LegendAtlasInput>,
        decals: LegendDecalsInput,
    ) -> Result<Option<Self>, JsValue> {
        let invalid = || JsValue::from_str("Invalid keycap legend atlas or decal buffers");
        if decals.positions.is_empty() && atlas.is_none() {
            return Ok(None);
        }
        let atlas = atlas.ok_or_else(invalid)?;
        let LegendAtlasInput {
            width,
            height,
            cell,
            pixels,
        } = atlas;
        if width == 0
            || height == 0
            || width > 2048
            || height > 2048
            || cell == 0
            || !width.is_multiple_of(cell)
            || !height.is_multiple_of(cell)
            || pixels.length() != width * height * 4
        {
            return Err(invalid());
        }

        let (local, extra) = decals.positions.as_chunks::<3>();
        let (uvs, extra_uvs) = decals.uvs.as_chunks::<4>();
        let (colors, extra_colors) = decals.colors.as_chunks::<4>();
        let indices = decals.indices;
        if !extra.is_empty()
            || !extra_uvs.is_empty()
            || !extra_colors.is_empty()
            || uvs.len() != local.len()
            || colors.len() != local.len()
            || indices.is_empty()
            || !indices.len().is_multiple_of(3)
            || indices.iter().any(|&i| i as usize >= local.len())
            || local
                .as_flattened()
                .iter()
                .chain(&decals.uvs)
                .chain(&decals.colors)
                .any(|value| !value.is_finite())
        {
            return Err(invalid());
        }
        let mut start = 0_usize;
        let mut owners = Vec::with_capacity(decals.owners.len());
        for owner in decals.owners {
            let end = start
                .checked_add(owner.vertex_count)
                .filter(|end| *end <= local.len())
                .ok_or_else(invalid)?;
            owners.push(Owner {
                id: owner.id,
                vertices: start..end,
                transform: None,
            });
            start = end;
        }
        if start != local.len() {
            return Err(invalid());
        }
        // Cap mipmap depth so the per-cell transparent gutter (~cell/12) stays
        // >= 1 px at the coarsest mip level and adjacent cells cannot bleed.
        let mipmap = (cell >= 32).then_some(Mipmap {
            filter: Interpolation::Linear,
            max_levels: if cell >= 64 { 3 } else { 2 },
            max_ratio: 1,
        });
        let atlas = Texture2D::new_empty::<[u8; 4]>(
            context,
            width,
            height,
            Interpolation::Linear,
            Interpolation::Linear,
            mipmap,
            Wrapping::ClampToEdge,
            Wrapping::ClampToEdge,
        );
        atlas.fill(pixels.to_vec().as_chunks::<4>().0);
        let world = vec![Vec3::new(0., 0., 0.); local.len()];
        let positions = VertexBuffer::new_with_data(context, &world);
        Ok(Some(Self {
            atlas,
            cell_size: Vec2::new(cell as f32 / width as f32, cell as f32 / height as f32),
            local: local.to_vec(),
            world,
            positions,
            uvs: VertexBuffer::new_with_data(
                context,
                &uvs.iter().copied().map(Vec4::from).collect::<Vec<_>>(),
            ),
            colors: VertexBuffer::new_with_data(
                context,
                &colors.iter().copied().map(Vec4::from).collect::<Vec<_>>(),
            ),
            indices: ElementBuffer::new_with_data(context, &indices),
            owners,
            visible: false,
        }))
    }

    /// Reuse each owner's exact display transform, including its accepted
    /// placement, live pose and explode offset. Camera motion touches no buffers.
    pub(super) fn sync(&mut self, objects: &[RenderObject]) {
        let transforms: HashMap<_, _> = objects
            .iter()
            .filter(|object| object.visible && scene::is_keycap_body_id(&object.id))
            .map(|object| (object.id.as_str(), object.object.geometry.transformation()))
            .collect();
        let mut dirty = false;
        self.visible = false;
        for owner in &mut self.owners {
            let transform = transforms.get(owner.id.as_str()).copied();
            self.visible |= transform.is_some();
            if transform == owner.transform {
                continue;
            }
            owner.transform = transform;
            dirty = true;
            let world = &mut self.world[owner.vertices.clone()];
            if let Some(transform) = transform {
                for (point, &local) in world.iter_mut().zip(&self.local[owner.vertices.clone()]) {
                    *point = (transform * Vec3::from(local).extend(1.0)).truncate();
                }
            } else {
                // Collapse the hidden owner's triangles without rebuilding the
                // index buffer or splitting the blend pass into owner draws.
                world.fill(Vec3::new(0., 0., 0.));
            }
        }
        if dirty {
            self.positions.fill(&self.world);
        }
    }

    pub(super) fn render(
        &self,
        target: &RenderTarget<'_>,
        camera: &Camera,
        program: &Program,
        clip: Option<Vec4>,
    ) {
        if !self.visible {
            return;
        }
        let viewport = camera.viewport();
        let _ = target.write_partially(viewport.into(), || {
            program.use_uniform("u_view_projection", camera.projection() * camera.view());
            program.use_uniform("u_cell_size", self.cell_size);
            program.use_uniform("u_clip_enabled", i32::from(clip.is_some()));
            program.use_uniform(
                "u_clip_plane",
                clip.unwrap_or_else(|| Vec4::new(0., 0., 0., 0.)),
            );
            program.use_texture("u_atlas", &self.atlas);
            program.use_vertex_attribute("position", &self.positions);
            program.use_vertex_attribute("atlas_uv", &self.uvs);
            program.use_vertex_attribute("color", &self.colors);
            program.draw_elements(
                RenderStates {
                    depth_test: three_d::DepthTest::LessOrEqual,
                    write_mask: three_d::WriteMask::COLOR,
                    blend: SOURCE_OVER_BLEND,
                    cull: Cull::Back,
                },
                viewport,
                &self.indices,
            );
            Ok::<(), std::convert::Infallible>(())
        });
    }
}
