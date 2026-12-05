use super::writer::{List, Ref, StepResult, Writer};
use crate::layered::brep::{FxHashMap, Point3, Vector3};
use boardstudio_contracts::Pose3;
use std::{
    cell::RefCell,
    fmt::{self, Display},
};

impl Writer {
    pub(super) fn pose_placement(&mut self, pose: Pose3) -> StepResult<Ref> {
        let origin = pose.origin;
        let z = pose.z_axis;
        let x = pose.x_axis;
        self.placement(
            Point3::new(origin.x, origin.y, origin.z),
            Vector3::new(z.x, z.y, z.z),
            Vector3::new(x.x, x.y, x.z),
        )
    }

    pub(super) fn point(&mut self, p: Point3) -> StepResult<Ref> {
        if ![p.x, p.y, p.z].into_iter().all(f64::is_finite) {
            return Err("non-finite vertex or placement");
        }
        let values = List(&[Real(p.x), Real(p.y), Real(p.z)]);
        Ok(self.entity(format_args!("CARTESIAN_POINT('', {values})")))
    }

    fn direction(&mut self, v: Vector3) -> StepResult<Ref> {
        let length = vector_length(v);
        if !length.is_finite() || length == 0. {
            return Err("non-finite or zero direction");
        }
        let values = List(&[Real(v.x / length), Real(v.y / length), Real(v.z / length)]);
        Ok(self.entity(format_args!("DIRECTION('', {values})")))
    }

    pub(super) fn placement(
        &mut self,
        origin: Point3,
        normal: Vector3,
        reference: Vector3,
    ) -> StepResult<Ref> {
        let origin = self.point(origin)?;
        let normal = self.direction(normal)?;
        let reference = self.direction(reference)?;
        Ok(self.entity(format_args!(
            "AXIS2_PLACEMENT_3D('', {origin}, {normal}, {reference})"
        )))
    }

    pub(super) fn circle(
        &mut self,
        center: Point3,
        normal: Vector3,
        reference: Vector3,
        radius: f64,
    ) -> StepResult<Ref> {
        if !radius.is_finite() || radius <= 0. {
            return Err("non-finite or nonpositive circle radius");
        }
        // EDGE_CURVE vertices trim the positive parameter direction of the circle.
        let placement = self.placement(center, normal, reference)?;
        Ok(self.entity(format_args!("CIRCLE('', {placement}, {})", Real(radius))))
    }

    pub(super) fn ellipse(
        &mut self,
        center: Point3,
        normal: Vector3,
        major_axis: Vector3,
        major_radius: f64,
        minor_radius: f64,
    ) -> StepResult<Ref> {
        if !major_radius.is_finite()
            || major_radius <= 0.
            || !minor_radius.is_finite()
            || minor_radius <= 0.
        {
            return Err("non-finite or nonpositive ellipse radius");
        }
        let placement = self.placement(center, normal, major_axis)?;
        Ok(self.entity(format_args!(
            "ELLIPSE('', {placement}, {}, {})",
            Real(major_radius),
            Real(minor_radius)
        )))
    }

    pub(super) fn line(&mut self, start: Point3, end: Point3) -> StepResult<Ref> {
        let delta = end - start;
        let magnitude = vector_length(delta);
        let origin = self.point(start)?;
        let axis = self.direction(delta)?;
        let vector = self.entity(format_args!("VECTOR('', {axis}, {})", Real(magnitude)));
        Ok(self.entity(format_args!("LINE('', {origin}, {vector})")))
    }
}

/// Length of a 3D vector, with an exact fast path for axis-aligned grid edges.
///
/// `hypot` chains dominate STEP `DIRECTION`/`LINE` emission on rectilinear plates; an
/// axis-aligned length is just the nonzero component (bit-identical to `hypot` — pinned
/// by the byte-stable single-body STEP fixtures and stress export digests). NaN in any
/// slot falls through to `hypot` via the `== 0.` comparisons.
fn vector_length(v: Vector3) -> f64 {
    if v.y == 0. && v.z == 0. {
        v.x.abs()
    } else if v.x == 0. && v.z == 0. {
        v.y.abs()
    } else if v.x == 0. && v.y == 0. {
        v.z.abs()
    } else {
        v.x.hypot(v.y).hypot(v.z)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Real(pub(super) f64);

struct StackBuf {
    buf: [u8; 48],
    len: usize,
}

impl StackBuf {
    fn as_str(&self) -> Result<&str, fmt::Error> {
        std::str::from_utf8(&self.buf[..self.len]).map_err(|_| fmt::Error)
    }
}

fn write_step_real(f: &mut impl fmt::Write, real: &str) -> fmt::Result {
    if let Some((mantissa, exponent)) = real.split_once('e') {
        f.write_str(mantissa)?;
        if !mantissa.contains('.') {
            f.write_str(".")?;
        }
        f.write_str("E")?;
        f.write_str(exponent)
    } else {
        f.write_str(real)
    }
}

// Memoized STEP real formatting: rectilinear plates repeat a few hundred distinct
// coordinates across hundreds of thousands of entity fields. Pure-function memo, so
// output stays byte-identical; the bound caps residency on long-lived worker threads.
thread_local! {
    static REAL_CACHE: RefCell<FxHashMap<u64, String>> = RefCell::new(FxHashMap::default());
}

const REAL_CACHE_BOUND: usize = 8192;

fn format_step_real(value: f64) -> String {
    use fmt::Write as _;
    let mut stack = StackBuf {
        buf: [0; 48],
        len: 0,
    };
    let fallback;
    let text = if write!(&mut stack, "{value:?}").is_ok() {
        match stack.as_str() {
            Ok(text) => text,
            Err(_) => {
                fallback = format!("{value:?}");
                &fallback
            }
        }
    } else {
        fallback = format!("{value:?}");
        &fallback
    };
    let mut out = String::with_capacity(text.len() + 2);
    // `String` writes are infallible; normalization only adds '.'/'E'.
    let _ = write_step_real(&mut out, text);
    out
}

impl fmt::Write for StackBuf {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        let end = self.len + bytes.len();
        if end > self.buf.len() {
            return Err(fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

impl Display for Real {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        REAL_CACHE.with(|cache| {
            if let Ok(borrowed) = cache.try_borrow()
                && let Some(hit) = borrowed.get(&self.0.to_bits())
            {
                return f.write_str(hit);
            }
            let formatted = format_step_real(self.0);
            let result = f.write_str(&formatted);
            if let Ok(mut cache) = cache.try_borrow_mut() {
                if cache.len() > REAL_CACHE_BOUND {
                    cache.clear();
                }
                cache.insert(self.0.to_bits(), formatted);
            }
            result
        })
    }
}
