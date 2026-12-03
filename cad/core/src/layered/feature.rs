use super::contours::ring::{CircleSource, Ring, Source, validate};
use super::region;
use super::validation::{check_ring_coordinates, check_values};

pub(super) type Profile = region::Profile<Ring>;

#[derive(Clone)]
pub(super) struct Feature {
    pub(super) id: String,
    pub(super) ring: Ring,
    pub(super) low: f64,
    pub(super) high: f64,
    pub(super) add: bool,
    pub(super) cone: Option<([f64; 2], f64, f64)>,
    pub(super) profile: Option<Profile>,
}

impl Feature {
    pub(super) fn radius_at(&self, z: f64) -> f64 {
        self.cone.map_or(0., |(_, r0, r1)| {
            if z == self.high {
                r1
            } else {
                r0 + (r1 - r0) * (z - self.low) / (self.high - self.low)
            }
        })
    }

    pub(super) fn at(&self, z: f64) -> Ring {
        match self.cone {
            Some((center, _, _)) => circle(center, self.radius_at(z), &self.id),
            None => self.ring.clone(),
        }
    }
}

pub(super) fn circle(center: [f64; 2], radius: f64, id: &str) -> Ring {
    let mut ring = Ring::new_closed();
    ring.add(center[0] + radius, center[1], 1.0);
    ring.add(center[0] - radius, center[1], 1.0);
    ring.fill_sources(Some(Source::Circle(CircleSource {
        id: id.into(),
        center,
        radius,
    })));
    ring
}

pub(super) fn feature(
    id: String,
    ring: Ring,
    low: f64,
    height: f64,
    add: bool,
) -> Result<Feature, String> {
    let context = format!("Feature '{id}' at z={low}");
    check_values(&context, [low, height, low + height])?;
    check_ring_coordinates(&context, &ring)?;
    if height <= 0. || low + height <= low {
        return Err(format!("Feature '{id}' has invalid height or elevation"));
    }
    validate(&ring).map_err(|e| format!("Feature '{id}': {e}"))?;
    Ok(Feature {
        id,
        ring,
        low,
        high: low + height,
        add,
        cone: None,
        profile: None,
    })
}

pub(super) fn circular_feature(
    id: String,
    center: [f64; 2],
    radius: f64,
    low: f64,
    height: f64,
    add: bool,
) -> Result<Feature, String> {
    let ring = circle(center, radius, &id);
    feature(id, ring, low, height, add)
}
