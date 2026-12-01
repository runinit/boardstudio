use super::{
    CONTAINMENT_TOLERANCE, edge_crosses_ray, edge_near_point, segments_cross, triangle_fully_inside,
};

const LEAF: usize = 8;
const TOLERANCE_SQ: f32 = CONTAINMENT_TOLERANCE * CONTAINMENT_TOLERANCE;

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
        if points.len() < 3 {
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

    pub(super) fn contains(&self, polygon: &[[f32; 2]; 3], outline: &[[f32; 2]]) -> bool {
        let [a, b, c] = *polygon;
        let sides = [Side::new(a, b), Side::new(b, c), Side::new(c, a)];
        if !polygon.iter().flatten().copied().all(f32::is_finite)
            || !sides.iter().all(Side::is_finite)
        {
            return triangle_fully_inside(polygon, outline);
        }
        for &p in polygon {
            if !(self.ray(p) || self.near(p)) {
                return false;
            }
        }
        !self.any_cross(0, &sides, 0b111)
    }

    fn ray(&self, p: [f32; 2]) -> bool {
        let mut inside = false;
        // Each ray crossing toggles parity, independently of edge order.
        self.visit(0, &|b| b[1] <= p[1] && p[1] < b[3], &mut |edge| {
            inside ^= edge_crosses_ray(edge.a, edge.b, p);
            false
        });
        inside
    }

    fn near(&self, p: [f32; 2]) -> bool {
        self.visit(
            0,
            &|b| {
                // The edge bounds enclose every non-NaN rounded projection.
                let dx = p[0] - p[0].clamp(b[0], b[2]);
                let dy = p[1] - p[1].clamp(b[1], b[3]);
                dx * dx + dy * dy <= TOLERANCE_SQ
            },
            &mut |edge| edge_near_point(edge.a, edge.b, p, TOLERANCE_SQ),
        )
    }

    fn visit(
        &self,
        i: usize,
        node_passes: &impl Fn([f32; 4]) -> bool,
        edge_passes: &mut impl FnMut(Edge) -> bool,
    ) -> bool {
        let node = &self.nodes[i];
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
                    segments_cross(edge.a, edge.b, side.a, side.b)
                })
            })
    }
}

pub(super) struct Side {
    a: [f32; 2],
    b: [f32; 2],
    dx: f32,
    dy: f32,
}

impl Side {
    pub(super) fn new(a: [f32; 2], b: [f32; 2]) -> Self {
        Self {
            a,
            b,
            dx: b[0] - a[0],
            dy: b[1] - a[1],
        }
    }

    pub(super) fn is_finite(&self) -> bool {
        self.dx.is_finite() && self.dy.is_finite()
    }

    pub(super) fn may_straddle(&self, b: [f32; 4]) -> bool {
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

#[cfg(test)]
mod tests;
