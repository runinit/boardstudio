use super::*;
use three_d::context::{self, HasContext};

/// Maximum viewport dimension that uses 2x2 supersampling. HiDPI viewports
/// above this threshold already have high native pixel density and rely on
/// WebGL2 hardware MSAA directly.
const MAX_SSAA_WIDTH: u32 = 1800;
const MAX_SSAA_HEIGHT: u32 = 1400;

/// Offscreen 2x2 supersampling target and fullscreen downsample blit.
pub(super) struct SupersamplePass {
    target: RenderTarget<'static>,
    color: Attachment,
    _depth: Attachment,
    blit_mesh: Mesh,
    width: u32,
    height: u32,
}

struct Attachment {
    context: three_d::core::Context,
    texture: context::Texture,
}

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

impl Drop for Attachment {
    fn drop(&mut self) {
        unsafe { self.context.delete_texture(self.texture) };
    }
}

struct DownsampleMaterial<'a> {
    color: &'a Attachment,
    inv_aspect: f32,
}

impl Material for DownsampleMaterial<'_> {
    fn fragment_shader_source(&self, _lights: &[&dyn Light]) -> String {
        r#"
in vec3 pos;
uniform sampler2D colorMap;
uniform float invAspect;

layout (location = 0) out vec4 outColor;

void main() {
    // Derive UV directly from world-space quad coordinates so WebGL's bottom-up
    // framebuffer orientation is preserved without three-d's image UV Y-flip.
    vec2 uv = vec2(pos.x * invAspect, pos.y) * 0.5 + 0.5;
    // Each screen pixel center lands between four source texel centers.
    // Linear filtering averages their premultiplied RGBA in a single sample.
    outColor = texture(colorMap, uv);
}
"#
        .to_owned()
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

fn drain_gl_errors(gl: &WebGl2RenderingContext) -> bool {
    let mut had_error = false;
    while gl.get_error() != WebGl2RenderingContext::NO_ERROR {
        had_error = true;
    }
    had_error
}

impl SupersamplePass {
    pub(super) fn new(
        context: &three_d::core::Context,
        gl: &WebGl2RenderingContext,
        width: u32,
        height: u32,
    ) -> Option<Self> {
        let _span = PerfSpan::new("bs:supersample_new");
        if !(2..=MAX_SSAA_WIDTH).contains(&width)
            || !(2..=MAX_SSAA_HEIGHT).contains(&height)
            || gl.is_context_lost()
        {
            return None;
        }
        let ss_w = width * 2;
        let ss_h = height * 2;
        let max_texture_size = gl
            .get_parameter(WebGl2RenderingContext::MAX_TEXTURE_SIZE)
            .ok()?
            .as_f64()?;
        if f64::from(ss_w.max(ss_h)) > max_texture_size {
            return None;
        }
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
        let mut blit_mesh = Mesh::new(context, &CpuMesh::square());
        let aspect = width as f32 / height as f32;
        blit_mesh.set_transformation(Mat4::from_nonuniform_scale(aspect, 1.0, 1.0));
        Some(Self {
            target,
            color,
            _depth: depth,
            blit_mesh,
            width,
            height,
        })
    }

    pub(super) fn viewport(&self) -> Viewport {
        Viewport::new_at_origo(self.width * 2, self.height * 2)
    }

    pub(super) fn render_target(&self) -> &RenderTarget<'_> {
        &self.target
    }

    pub(super) fn blit_to_screen(&self, context: &three_d::core::Context) {
        let screen = RenderTarget::screen(context, self.width, self.height);
        let ortho = Camera::new_orthographic(
            Viewport::new_at_origo(self.width, self.height),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            2.0,
            0.1,
            10.0,
        );
        let material = DownsampleMaterial {
            color: &self.color,
            inv_aspect: self.height as f32 / self.width as f32,
        };
        let gm = Gm::new(&self.blit_mesh, material);
        screen.render(&ortho, [&gm], &[]);
    }
}
