/// Maximum viewport dimension that uses 2x2 supersampling. HiDPI viewports
/// above this threshold already have high native pixel density and rely on
/// WebGL2 hardware MSAA directly.
const MAX_SSAA_WIDTH: u32 = 1800;
const MAX_SSAA_HEIGHT: u32 = 1400;

#[derive(Clone, Copy)]
struct SupersampleSize {
    active: [u32; 2],
    allocated: [u32; 2],
}

impl SupersampleSize {
    fn new(active: [u32; 2], previous: [u32; 2], max_texture_size: u32) -> Option<Self> {
        let limits = [MAX_SSAA_WIDTH, MAX_SSAA_HEIGHT].map(|limit| limit.min(max_texture_size / 2));
        if !(0..2).all(|axis| (2..=limits[axis]).contains(&active[axis])) {
            return None;
        }
        let grow = |axis: usize| {
            let requested = active[axis];
            if requested <= previous[axis] {
                previous[axis]
            } else {
                // Headroom avoids allocating on each small step of a drag resize.
                (requested + requested / 8).min(limits[axis])
            }
        };
        Some(Self {
            active,
            allocated: [grow(0), grow(1)],
        })
    }

    fn resize(&mut self, active: [u32; 2]) -> bool {
        if !(0..2).all(|axis| (2..=self.allocated[axis]).contains(&active[axis])) {
            return false;
        }
        self.active = active;
        true
    }

    fn uv_scale(self) -> [f32; 2] {
        let [width, height] = self.active;
        let [alloc_width, alloc_height] = self.allocated;
        [
            width as f32 / alloc_width as f32,
            height as f32 / alloc_height as f32,
        ]
    }
}

#[cfg(target_arch = "wasm32")]
use super::*;
#[cfg(target_arch = "wasm32")]
use three_d::context::{self, HasContext};

/// Offscreen 2x2 supersampling target and fullscreen downsample blit.
#[cfg(target_arch = "wasm32")]
pub(super) struct SupersamplePass {
    target: RenderTarget<'static>,
    color: Attachment,
    _depth: Attachment,
    blit_mesh: Mesh,
    size: SupersampleSize,
}

#[cfg(target_arch = "wasm32")]
struct Attachment {
    context: three_d::core::Context,
    texture: context::Texture,
}

#[cfg(target_arch = "wasm32")]
impl Attachment {
    fn new(
        context: &three_d::core::Context,
        width: u32,
        height: u32,
        format: u32,
        filter: u32,
    ) -> Option<Self> {
        // Allocate through the low-level API because three-d's texture constructors
        // panic if WebGL cannot create the texture object.
        unsafe {
            let texture = context.create_texture().ok()?;
            context.bind_texture(context::TEXTURE_2D, Some(texture));
            for (parameter, value) in [
                (context::TEXTURE_MIN_FILTER, filter),
                (context::TEXTURE_MAG_FILTER, filter),
                (context::TEXTURE_WRAP_S, context::CLAMP_TO_EDGE),
                (context::TEXTURE_WRAP_T, context::CLAMP_TO_EDGE),
            ] {
                context.tex_parameter_i32(context::TEXTURE_2D, parameter, value as i32);
            }
            context.tex_storage_2d(context::TEXTURE_2D, 1, format, width as i32, height as i32);
            Some(Self {
                context: context.clone(),
                texture,
            })
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for Attachment {
    fn drop(&mut self) {
        unsafe { self.context.delete_texture(self.texture) };
    }
}

#[cfg(target_arch = "wasm32")]
struct DownsampleMaterial<'a> {
    color: &'a Attachment,
    uv_scale: Vec2,
    inv_aspect: f32,
}

#[cfg(target_arch = "wasm32")]
impl Material for DownsampleMaterial<'_> {
    fn fragment_shader_source(&self, _lights: &[&dyn Light]) -> String {
        DOWNSAMPLE_FRAGMENT.to_owned()
    }
    fn id(&self) -> EffectMaterialId {
        SUPERSAMPLE_MATERIAL_ID
    }

    fn use_uniforms(&self, program: &Program, _viewer: &dyn Viewer, _lights: &[&dyn Light]) {
        program.use_uniform("colorMap", 0);
        unsafe {
            self.color.context.active_texture(context::TEXTURE0);
            self.color
                .context
                .bind_texture(context::TEXTURE_2D, Some(self.color.texture));
        }
        program.use_uniform("invAspect", self.inv_aspect);
        program.use_uniform("uvScale", self.uv_scale);
    }

    fn render_states(&self) -> RenderStates {
        RenderStates {
            write_mask: three_d::WriteMask::COLOR,
            depth_test: three_d::DepthTest::Always,
            blend: Blend::Disabled,
            cull: Cull::None,
        }
    }

    fn material_type(&self) -> MaterialType {
        MaterialType::Opaque
    }
}

#[cfg(target_arch = "wasm32")]
const DOWNSAMPLE_FRAGMENT: &str = r#"
in vec3 pos;
uniform sampler2D colorMap;
uniform float invAspect;
uniform vec2 uvScale;

layout (location = 0) out vec4 outColor;

void main() {
// Derive UV directly from world-space quad coordinates so WebGL's bottom-up
// framebuffer orientation is preserved without three-d's image UV Y-flip.
vec2 uv = (vec2(pos.x * invAspect, pos.y) * 0.5 + 0.5) * uvScale;
vec2 halfTexel = 0.5 / vec2(textureSize(colorMap, 0));
uv = clamp(uv, halfTexel, uvScale - halfTexel);
// Each screen pixel center lands between four source texel centers.
// Linear filtering averages their premultiplied RGBA in a single sample.
outColor = texture(colorMap, uv);
}
"#;

#[cfg(target_arch = "wasm32")]
fn drain_gl_errors(gl: &WebGl2RenderingContext) -> bool {
    let mut had_error = false;
    while gl.get_error() != WebGl2RenderingContext::NO_ERROR {
        had_error = true;
    }
    had_error
}

#[cfg(target_arch = "wasm32")]
impl SupersamplePass {
    pub(super) fn allocated_size(&self) -> [u32; 2] {
        self.size.allocated
    }

    pub(super) fn new(
        context: &three_d::core::Context,
        gl: &WebGl2RenderingContext,
        width: u32,
        height: u32,
        previous_allocated: [u32; 2],
        max_texture_size: u32,
    ) -> Option<Self> {
        let _span = PerfSpan::new("bs:supersample_new");
        let size = SupersampleSize::new([width, height], previous_allocated, max_texture_size)?;
        if gl.is_context_lost() {
            return None;
        }
        let [ss_w, ss_h] = size.allocated.map(|axis| axis * 2);
        drain_gl_errors(gl);
        let color = Attachment::new(context, ss_w, ss_h, context::RGBA8, context::LINEAR);
        if drain_gl_errors(gl) {
            return None;
        }
        let color = color?;
        let depth = Attachment::new(
            context,
            ss_w,
            ss_h,
            context::DEPTH_COMPONENT32F,
            context::NEAREST,
        );
        if drain_gl_errors(gl) {
            return None;
        }
        let depth = depth?;
        let framebuffer = unsafe { context.create_framebuffer() };
        if framebuffer.is_err() {
            drain_gl_errors(gl);
        }
        let framebuffer = framebuffer.ok()?;
        let target = RenderTarget::from_framebuffer(context, ss_w, ss_h, framebuffer);
        let complete = unsafe {
            context.bind_framebuffer(context::DRAW_FRAMEBUFFER, Some(framebuffer));
            for (attachment, texture) in [
                (context::COLOR_ATTACHMENT0, color.texture),
                (context::DEPTH_ATTACHMENT, depth.texture),
            ] {
                context.framebuffer_texture_2d(
                    context::DRAW_FRAMEBUFFER,
                    attachment,
                    context::TEXTURE_2D,
                    Some(texture),
                    0,
                );
            }
            let status = context.check_framebuffer_status(context::DRAW_FRAMEBUFFER);
            context.bind_framebuffer(context::DRAW_FRAMEBUFFER, None);
            status == context::FRAMEBUFFER_COMPLETE
        };
        if drain_gl_errors(gl) || !complete || gl.is_context_lost() {
            return None;
        }
        let mut pass = Self {
            target,
            color,
            _depth: depth,
            blit_mesh: Mesh::new(context, &CpuMesh::square()),
            size,
        };
        pass.update_blit_transform();
        Some(pass)
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) -> bool {
        if !self.size.resize([width, height]) {
            return false;
        }
        self.update_blit_transform();
        true
    }

    fn update_blit_transform(&mut self) {
        let [width, height] = self.size.active;
        let aspect = width as f32 / height as f32;
        self.blit_mesh
            .set_transformation(Mat4::from_nonuniform_scale(aspect, 1.0, 1.0));
    }

    pub(super) fn is_active(&self, width: u32, height: u32) -> bool {
        self.size.active == [width, height]
    }

    pub(super) fn viewport(&self) -> Viewport {
        let [width, height] = self.size.active;
        Viewport::new_at_origo(width * 2, height * 2)
    }

    pub(super) fn render_target(&self) -> &RenderTarget<'_> {
        &self.target
    }

    pub(super) fn blit_to_screen(&self, context: &three_d::core::Context) {
        let [width, height] = self.size.active;
        let screen = RenderTarget::screen(context, width, height);
        let ortho = Camera::new_orthographic(
            Viewport::new_at_origo(width, height),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            2.0,
            0.1,
            10.0,
        );
        let material = DownsampleMaterial {
            color: &self.color,
            inv_aspect: height as f32 / width as f32,
            uv_scale: Vec2::from(self.size.uv_scale()),
        };
        let gm = Gm::new(&self.blit_mesh, material);
        screen.render(&ortho, [&gm], &[]);
    }

    pub(super) fn prewarm(context: &three_d::core::Context, square: &Mesh) -> Result<(), JsValue> {
        cache_material_program(context, square.id(), SUPERSAMPLE_MATERIAL_ID, &[], || {
            (
                square.vertex_shader_source(),
                DOWNSAMPLE_FRAGMENT.to_owned(),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supersample_shrink_and_regrow_reuse_backing_and_scale_uvs() {
        let mut size = SupersampleSize::new([800, 600], [0, 0], 4096).unwrap();
        assert_eq!(size.allocated, [900, 675]);
        assert!(size.resize([450, 540]));
        assert_eq!(size.uv_scale(), [0.5, 0.8]);
        assert!(size.resize([900, 675]));
        assert_eq!(size.uv_scale(), [1.0, 1.0]);
        assert!(!size.resize([901, 675]));
        assert!(!size.resize([1, 675]));
        assert_eq!(size.active, [900, 675]);

        let grown = SupersampleSize::new([901, 300], size.allocated, 4096).unwrap();
        assert_eq!(grown.allocated, [1013, 675]);
    }

    #[test]
    fn supersample_allocation_obeys_viewport_and_gpu_limits() {
        let size = SupersampleSize::new([1799, 1399], [0, 0], 4096).unwrap();
        assert_eq!(size.allocated, [MAX_SSAA_WIDTH, MAX_SSAA_HEIGHT]);
        let size = SupersampleSize::new([1023, 1024], [0, 0], 2048).unwrap();
        assert_eq!(size.allocated, [1024, 1024]);
        for (active, limit) in [
            ([1, 600], 4096),
            ([1801, 600], 4096),
            ([800, 1401], 4096),
            ([1025, 1024], 2048),
            ([800, 800], 0),
        ] {
            assert!(SupersampleSize::new(active, [0, 0], limit).is_none());
        }
    }
}
