/// Maximum viewport dimension that uses 2x2 supersampling. HiDPI viewports
/// above this threshold render directly to the native canvas.
const MAX_SSAA_WIDTH: u32 = 1800;
const MAX_SSAA_HEIGHT: u32 = 1400;

/// Whether the 2x2 supersample pass may run for this frame. Coarse-pointer
/// hosts disable it outright; active camera gestures skip it so drag frames
/// render straight to the native MSAA screen framebuffer.
pub(crate) fn supersample_allowed(enabled: bool, interactive: bool) -> bool {
    enabled && !interactive
}

#[derive(Clone, Copy)]
pub(crate) struct SupersampleSize {
    pub(crate) active: [u32; 2],
    pub(crate) allocated: [u32; 2],
}

impl SupersampleSize {
    fn fits(active: [u32; 2], limits: [u32; 2]) -> bool {
        (0..2).all(|axis| (2..=limits[axis]).contains(&active[axis]))
    }

    pub(crate) fn new(active: [u32; 2], previous: [u32; 2], max_texture_size: u32) -> Option<Self> {
        let limits = [MAX_SSAA_WIDTH, MAX_SSAA_HEIGHT].map(|limit| limit.min(max_texture_size / 2));
        if !Self::fits(active, limits) {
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

    pub(crate) fn resize(&mut self, active: [u32; 2]) -> bool {
        if !Self::fits(active, self.allocated) {
            return false;
        }
        self.active = active;
        true
    }

    pub(crate) fn uv_scale(self) -> [f32; 2] {
        let [width, height] = self.active;
        let [alloc_width, alloc_height] = self.allocated;
        [
            width as f32 / alloc_width as f32,
            height as f32 / alloc_height as f32,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supersample_is_gated_by_enabled_and_interactive_flags() {
        // Defaults: enabled and idle -> SSAA runs.
        assert!(supersample_allowed(true, false));
        // Disabled on coarse-pointer/older hosts -> never.
        assert!(!supersample_allowed(false, false));
        assert!(!supersample_allowed(false, true));
        // Active camera drag -> always skip the offscreen pass.
        assert!(!supersample_allowed(true, true));
    }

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
        let mut size = SupersampleSize::new([1799, 1399], [0, 0], 4096).unwrap();
        assert_eq!(size.allocated, [MAX_SSAA_WIDTH, MAX_SSAA_HEIGHT]);
        assert!(!size.resize([MAX_SSAA_WIDTH + 1, MAX_SSAA_HEIGHT]));
        assert!(!size.resize([MAX_SSAA_WIDTH, MAX_SSAA_HEIGHT + 1]));
        assert_eq!(size.active, [1799, 1399]);
        assert!(size.resize([MAX_SSAA_WIDTH, MAX_SSAA_HEIGHT]));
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
