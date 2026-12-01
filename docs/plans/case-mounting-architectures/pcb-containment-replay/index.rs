use super::{segments_cross, triangle_fully_inside};

const LEAF: usize = 8;
pub(super) const MIN_INDEXED_EDGES: usize = 16;
const TOLERANCE_SQ: f32 = 0.00001_f32 * 0.00001_f32;

pub(super) fn eligible(points: &[[f32; 2]]) -> bool {
    points.len() >= MIN_INDEXED_EDGES
}

pub(super) fn edge_bytes(len: usize) -> usize {
    len * size_of::<Edge>()
}

#[derive(Clone, Copy)]
struct Edge {
    a: [f32; 2],
    b: [f32; 2],
    bounds: [f32; 4],
}

impl Edge {
    fn new(a: [f32; 2], b: [f32; 2]) -> Option<Self> {
        // The rounded projection can end at a + (b - a), which can differ from b.
        let end = [a[0] + (b[0] - a[0]), a[1] + (b[1] - a[1])];
        if !a.into_iter().chain(b).chain(end).all(f32::is_finite) {
            return None;
        }
        Some(Self {
            a,
            b,
            bounds: [
                a[0].min(b[0]).min(end[0]),
                a[1].min(b[1]).min(end[1]),
                a[0].max(b[0]).max(end[0]),
                a[1].max(b[1]).max(end[1]),
            ],
        })
    }

    fn ray_crosses(self, [x, y]: [f32; 2]) -> bool {
        let Self { a, b, .. } = self;
        (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0]
    }

    fn near(self, point: [f32; 2]) -> bool {
        let Self { a, b, .. } = self;
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let length_squared = dx * dx + dy * dy;
        if length_squared <= f32::EPSILON {
            let ox = point[0] - a[0];
            let oy = point[1] - a[1];
            return ox * ox + oy * oy <= TOLERANCE_SQ;
        }
        let t =
            (((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / length_squared).clamp(0.0, 1.0);
        let ox = point[0] - (a[0] + t * dx);
        let oy = point[1] - (a[1] + t * dy);
        ox * ox + oy * oy <= TOLERANCE_SQ
    }
}

struct Node {
    bounds: [f32; 4],
    start: usize,
    count: usize,
    right: usize,
}

pub(super) struct EdgeIndex {
    edges: Vec<Edge>,
    nodes: Vec<Node>,
}

impl EdgeIndex {
    pub(super) fn new(points: &[[f32; 2]]) -> Option<Self> {
        if !eligible(points) {
            return None;
        }
        let mut edges = Vec::with_capacity(points.len());
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
            edges.push(Edge::new(a, b)?);
        }
        let max_leaves = edges.len().div_ceil(LEAF).next_power_of_two();
        let mut nodes = Vec::with_capacity(2 * max_leaves - 1);
        Self::build(&mut edges, &mut nodes, 0);
        Some(Self { edges, nodes })
    }

    fn build(edges: &mut [Edge], nodes: &mut Vec<Node>, start: usize) -> usize {
        let bounds = edges
            .iter()
            .map(|edge| edge.bounds)
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
            .unwrap();
        let index = nodes.len();
        nodes.push(Node {
            bounds,
            start,
            count: edges.len(),
            right: 0,
        });
        if edges.len() > LEAF {
            let axis = usize::from(bounds[3] - bounds[1] > bounds[2] - bounds[0]);
            let midpoint = |edge: &Edge| edge.bounds[axis] * 0.5 + edge.bounds[axis + 2] * 0.5;
            let middle = edges.len() / 2;
            edges.select_nth_unstable_by(middle, |a, b| midpoint(a).total_cmp(&midpoint(b)));
            let (left, right) = edges.split_at_mut(middle);
            Self::build(left, nodes, start);
            nodes[index].right = Self::build(right, nodes, start + middle);
        }
        index
    }

    pub(super) fn payload_bytes(&self) -> usize {
        self.edges.capacity() * size_of::<Edge>() + self.nodes.capacity() * size_of::<Node>()
    }

    pub(super) fn contains(&self, polygon: &[[f32; 2]; 3], outline: &[[f32; 2]]) -> bool {
        let [a, b, c] = *polygon;
        let sides = [Side::new(a, b), Side::new(b, c), Side::new(c, a)];
        if !polygon.iter().flatten().copied().all(f32::is_finite)
            || !sides
                .iter()
                .all(|side| side.dx.is_finite() && side.dy.is_finite())
        {
            crate::count!(fallback);
            return triangle_fully_inside(polygon, outline);
        }
        for &p in polygon {
            if !(self.ray(p) || self.near(p)) {
                return false;
            }
        }
        crate::count!(cross_queries);
        !self.any_cross(0, &sides, 0b111)
    }

    fn ray(&self, p: [f32; 2]) -> bool {
        crate::count!(ray_queries);
        let mut inside = false;
        self.visit(0, &|b| b[1] <= p[1] && p[1] < b[3], &mut |edge| {
            crate::count!(ray_candidates);
            inside ^= edge.ray_crosses(p);
            false
        });
        inside
    }

    fn near(&self, p: [f32; 2]) -> bool {
        crate::count!(near_queries);
        self.visit(
            0,
            &|b| {
                let dx = p[0] - p[0].clamp(b[0], b[2]);
                let dy = p[1] - p[1].clamp(b[1], b[3]);
                dx * dx + dy * dy <= TOLERANCE_SQ
            },
            &mut |edge| {
                crate::count!(near_candidates);
                edge.near(p)
            },
        )
    }

    fn visit(
        &self,
        i: usize,
        node_passes: &impl Fn([f32; 4]) -> bool,
        edge_passes: &mut impl FnMut(Edge) -> bool,
    ) -> bool {
        let node = &self.nodes[i];
        crate::count!(point_nodes);
        if !node_passes(node.bounds) {
            return false;
        }
        if node.right == 0 {
            return self.edges[node.start..node.start + node.count]
                .iter()
                .copied()
                .any(edge_passes);
        }
        self.visit(i + 1, node_passes, edge_passes)
            || self.visit(node.right, node_passes, edge_passes)
    }

    fn any_cross(&self, i: usize, sides: &[Side; 3], mask: u8) -> bool {
        let node = &self.nodes[i];
        crate::count!(cross_nodes);
        let mut active = mask;
        for (j, side) in sides.iter().enumerate() {
            if active & (1 << j) != 0 && !side.may_straddle(node.bounds) {
                active &= !(1 << j);
            }
        }
        if active == 0 {
            return false;
        }
        if node.right != 0 {
            return self.any_cross(i + 1, sides, active)
                || self.any_cross(node.right, sides, active);
        }
        self.edges[node.start..node.start + node.count]
            .iter()
            .any(|edge| {
                sides.iter().enumerate().any(|(j, side)| {
                    if active & (1 << j) == 0 {
                        return false;
                    }
                    crate::count!(cross_candidates);
                    segments_cross(edge.a, edge.b, side.a, side.b)
                })
            })
    }
}

struct Side {
    a: [f32; 2],
    b: [f32; 2],
    dx: f32,
    dy: f32,
}

impl Side {
    fn new(a: [f32; 2], b: [f32; 2]) -> Self {
        Self {
            a,
            b,
            dx: b[0] - a[0],
            dy: b[1] - a[1],
        }
    }

    fn may_straddle(&self, b: [f32; 4]) -> bool {
        // Bound the rounded cross(c,d,endpoint) in the original operation order.
        // Same-side endpoints cannot pass the strict product < 0 test, even when
        // cross products underflow. An indeterminate bound keeps the candidate.
        let term = |v: f32, origin: f32, lo: f32, hi: f32| {
            let a = v * (lo - origin);
            let b = v * (hi - origin);
            if v.is_sign_negative() { [b, a] } else { [a, b] }
        };
        let [y_lo, y_hi] = term(self.dx, self.a[1], b[1], b[3]);
        let [x_lo, x_hi] = term(self.dy, self.a[0], b[0], b[2]);
        !((y_lo - x_hi) >= 0.0 || (y_hi - x_lo) <= 0.0)
    }
}

pub(super) fn verify() -> (usize, usize) {
    use super::{polygon_contains, polygon_near_edge};

    fn subdivide(corners: &[[f32; 2]], splits: usize) -> Vec<[f32; 2]> {
        let mut ring = Vec::new();
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            for i in 0..splits {
                let t = i as f32 / splits as f32;
                ring.push(std::array::from_fn(|axis| {
                    a[axis] + t * (b[axis] - a[axis])
                }));
            }
        }
        ring
    }

    let notch = subdivide(
        &[
            [0., 0.],
            [4., 0.],
            [4., 4.],
            [3., 4.],
            [3., 1.],
            [1., 1.],
            [1., 4.],
            [0., 4.],
        ],
        3,
    );
    let index = EdgeIndex::new(&notch).unwrap();
    let across = [[0.5, 3.], [3.5, 3.], [2., 0.5]];
    assert!(across.iter().all(|&p| polygon_contains(p, &notch)));
    assert!(!triangle_fully_inside(&across, &notch));
    assert!(!index.contains(&across, &notch));
    let corner = [4., 4.];
    assert!(!index.ray(corner));
    assert!(index.near(corner));
    assert!(index.contains(&[corner; 3], &notch));
    assert!(
        !Edge::new([0., 0.], [0.0002, 0.])
            .unwrap()
            .near([0.0002, 0.])
    );
    assert!(!segments_cross(
        [0., 0.],
        [2e-12, 2e-12],
        [0., 2e-12],
        [2e-12, 0.]
    ));
    let a = [1., 0.];
    let b = [-1e-7, 0.];
    let p: [f32; 2] = [-1.011e-5, 0.];
    assert!((p[0] - b[0]).powi(2) > TOLERANCE_SQ);
    assert!(Edge::new(a, b).unwrap().near(p));

    // Exercise the three broad phases independently so an early point
    // rejection cannot hide a bad crossing prune.
    let mut seed = 0x8d47_19f2u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut rings = 0;
    let mut triangles = 0;
    for i in 0..768 {
        let exponent = (i % 254) as u32 + 1;
        let unit = f32::from_bits(exponent << 23);
        let mut coordinate = || {
            let sign = next() & 0x8000_0000;
            let bits = next();
            if i % 3 == 0 {
                f32::from_bits(sign | (bits % 0x7f7f_ffff))
            } else {
                f32::from_bits(sign | (unit.to_bits() | (bits & 0x007f_ffff)))
            }
        };
        let mut point = || [coordinate(), coordinate()];
        let mut ring = (0..29).map(|_| point()).collect::<Vec<_>>();
        ring[8] = ring[7];
        ring[16] = ring[0];
        let Some(index) = EdgeIndex::new(&ring) else {
            continue;
        };
        rings += 1;
        for j in 0..24 {
            let p = match j % 4 {
                0 => ring[j],
                1 => [ring[j][0].next_up(), ring[j][1].next_down()],
                2 => [ring[j][0], point()[1]],
                _ => point(),
            };
            assert_eq!(index.ray(p), polygon_contains(p, &ring), "ray {i}/{j}");
            assert_eq!(
                index.near(p),
                polygon_near_edge(p, &ring, 0.00001),
                "near {i}/{j}"
            );
            let polygon = [p, point(), if j % 7 == 0 { p } else { ring[j / 3] }];
            let [a, b, c] = polygon;
            let sides = [Side::new(a, b), Side::new(b, c), Side::new(c, a)];
            if polygon.iter().flatten().copied().all(f32::is_finite)
                && sides.iter().all(|s| s.dx.is_finite() && s.dy.is_finite())
            {
                let baseline = ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .any(|(&u, &v)| sides.iter().any(|s| segments_cross(u, v, s.a, s.b)));
                assert_eq!(baseline, index.any_cross(0, &sides, 0b111), "cross {i}/{j}");
            }
            assert_eq!(
                triangle_fully_inside(&polygon, &ring),
                index.contains(&polygon, &ring),
                "triangle {i}/{j}",
            );
            triangles += 1;
        }
    }
    assert!(rings >= 750 && triangles >= 18000);

    let nonfinite = [[f32::NAN, 1.], [4., 4.], [4., 0.]];
    assert_eq!(
        index.contains(&nonfinite, &notch),
        triangle_fully_inside(&nonfinite, &notch)
    );
    let overflowing = [[-f32::MAX, 0.], [f32::MAX, 0.], [4., 0.]];
    assert_eq!(
        index.contains(&overflowing, &notch),
        triangle_fully_inside(&overflowing, &notch)
    );
    let mut outside_domain = notch;
    outside_domain[0][1] = f32::INFINITY;
    assert!(EdgeIndex::new(&outside_domain).is_none());
    (rings, triangles)
}
