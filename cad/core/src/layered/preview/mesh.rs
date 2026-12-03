//! Level vertex partitioning and band cap/wall triangulation for layered previews.
use super::super::{region, tessellation::triangulate_planar_rings};
use super::ring::{
    JOIN_EPS, PREVIEW_POS_EPS, PreviewRegion, PreviewRing, Profile, RingGeometry, Triangle,
    distance_squared, same_cone, same_profile,
};
use crate::mesh::Point3;
use spade::Point2;
use std::{collections::HashMap, rc::Rc};

pub(super) struct Band {
    pub(super) low: f64,
    pub(super) high: f64,
    pub(super) lower: Rc<Profile>,
    pub(super) upper: Rc<Profile>,
}

type Partitions = Vec<Vec<(f64, Point2<f64>)>>;

struct Level {
    z: f64,
    up: Rc<Profile>,
    down: Rc<Profile>,
    partitions: HashMap<*const RingGeometry, Partitions>,
}

impl Level {
    fn new(z: f64, below: &Rc<Profile>, above: &Rc<Profile>) -> Option<Self> {
        let empty = Rc::new(vec![]);
        let (up, down) = if Rc::ptr_eq(below, above) || same_profile(below, above) {
            (Rc::clone(&empty), empty)
        } else if below.is_empty() || above.is_empty() {
            (Rc::clone(below), Rc::clone(above))
        } else {
            (
                Rc::new(region::subtract_profile(below, above).ok()?),
                Rc::new(region::subtract_profile(above, below).ok()?),
            )
        };
        let mut rings: HashMap<_, &PreviewRing> = HashMap::new();
        for profile in [below, above, &up, &down] {
            for ring in profile.iter().flat_map(PreviewRegion::rings) {
                rings.insert(ring.ptr_key(), ring);
            }
        }
        let mut points = vec![];
        for ring in rings.values() {
            for segment in ring.samples()? {
                points.push(segment.ends[0]);
                points.extend_from_slice(&segment.interior);
            }
        }
        points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        // Canonical XY coordinates are shared by both cap and wall consumers.
        // Keep the first member of each near-duplicate cluster in X order.
        let mut unique = Vec::<Point2<f64>>::with_capacity(points.len());
        for point in points {
            let first = unique.partition_point(|v| v.x < point.x - PREVIEW_POS_EPS);
            if !unique[first..]
                .iter()
                .any(|&v| distance_squared(v, point) <= PREVIEW_POS_EPS.powi(2))
            {
                unique.push(point);
            }
        }
        let near = |point: Point2<f64>| {
            let start = unique.partition_point(|p| p.x < point.x - PREVIEW_POS_EPS);
            unique[start..]
                .iter()
                .take_while(|p| p.x <= point.x + PREVIEW_POS_EPS)
                .copied()
                .find(|&p| distance_squared(point, p) <= PREVIEW_POS_EPS.powi(2))
        };
        let mut partitions = HashMap::with_capacity(rings.len());
        for (key, ring) in rings {
            let samples = ring.samples()?;
            let mut sections = Vec::with_capacity(samples.len());
            for segment in samples {
                let [left, bottom, right, top] = segment.bounds;
                let start = unique.partition_point(|p| p.x < left - JOIN_EPS);
                let [a, b] = segment.ends;
                let a = near(a)?;
                let b = near(b)?;
                if a == b {
                    return None;
                }
                let mut points = vec![(0., a), (1., b)];
                points.extend(
                    unique[start..]
                        .iter()
                        .take_while(|p| p.x <= right + JOIN_EPS)
                        .filter(|p| {
                            p.y >= bottom - JOIN_EPS
                                && p.y <= top + JOIN_EPS
                                && **p != a
                                && **p != b
                        })
                        .filter_map(|&p| segment.interior_fraction(p).map(|t| (t, p))),
                );
                points.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                if points.windows(2).any(|p| p[0].0 == p[1].0) {
                    return None;
                }
                sections.push(points);
            }
            partitions.insert(key, sections);
        }
        Some(Self {
            z,
            up,
            down,
            partitions,
        })
    }

    fn sections(&self, ring: &PreviewRing) -> &[Vec<(f64, Point2<f64>)>] {
        &self.partitions[&ring.ptr_key()]
    }

    fn caps(&self, triangles: &mut Vec<Triangle>) -> Option<()> {
        for (profile, up) in [(&self.up, true), (&self.down, false)] {
            for region in profile.iter() {
                let points = region
                    .rings()
                    .map(|ring| {
                        self.sections(ring)
                            .iter()
                            .flat_map(|edge| edge[..edge.len() - 1].iter().map(|&(_, point)| point))
                            .collect()
                    })
                    .collect();
                cap_triangles(points, |p| Point3::new(p.x, p.y, self.z), up, triangles)?;
            }
        }
        Some(())
    }
}

fn cap_triangles(
    rings: Vec<Vec<Point2<f64>>>,
    lift: impl Fn(Point2<f64>) -> Point3,
    up: bool,
    triangles: &mut Vec<Triangle>,
) -> Option<()> {
    let points: Vec<_> = rings.iter().flatten().copied().map(lift).collect();
    let faces = triangulate_planar_rings(rings).ok()?;
    if faces.is_empty() {
        return None;
    }
    for indices in faces {
        let mut triangle = indices.map(|i| points[i]);
        if !up {
            triangle.swap(1, 2);
        }
        triangles.push(triangle);
    }
    Some(())
}

pub(super) fn mesh_bands(bands: &[Band], triangles: &mut Vec<Triangle>) -> Option<()> {
    let empty = Rc::new(vec![]);
    let first = bands.first()?;
    let mut low = Level::new(first.low, &empty, &first.lower)?;
    low.caps(triangles)?;
    for (i, band) in bands.iter().enumerate() {
        let above = bands.get(i + 1).map_or(&empty, |band| &band.lower);
        let high = Level::new(band.high, &band.upper, above)?;
        high.caps(triangles)?;
        if band.lower.len() != band.upper.len() {
            return None;
        }
        for (lower, upper) in band.lower.iter().zip(band.upper.iter()) {
            if lower.holes().len() != upper.holes().len() {
                return None;
            }
            for ((a, b), hole) in lower
                .rings()
                .zip(upper.rings())
                .zip(std::iter::once(false).chain(std::iter::repeat(true)))
            {
                if !(a.same_path(b) || same_cone(a, b)) {
                    return None;
                }
                let lower = low.sections(a);
                let upper = high.sections(b);
                if lower.len() != upper.len() {
                    return None;
                }
                for (lower, upper) in lower.iter().zip(upper) {
                    wall(lower, upper, [low.z, high.z], hole, triangles);
                }
            }
        }
        low = high;
    }
    Some(())
}

fn wall(
    lower: &[(f64, Point2<f64>)],
    upper: &[(f64, Point2<f64>)],
    [low, high]: [f64; 2],
    hole: bool,
    triangles: &mut Vec<Triangle>,
) {
    let at = |p: Point2<f64>, z| Point3::new(p.x, p.y, z);
    let mut i = 0;
    let mut j = 0;
    // Walk both subdivisions in edge order. A junction on one level need
    // not introduce another vertex on the opposite level.
    while i + 1 < lower.len() || j + 1 < upper.len() {
        let a = at(lower[i].1, low);
        let b = at(upper[j].1, high);
        let mut triangle = if let Some(&(t, p)) = lower.get(i + 1)
            && upper.get(j + 1).is_none_or(|&(s, _)| t <= s + 1e-12)
        {
            i += 1;
            [a, at(p, low), b]
        } else {
            j += 1;
            [a, at(upper[j].1, high), b]
        };
        if hole {
            triangle.swap(1, 2);
        }
        triangles.push(triangle);
    }
}
