use super::*;
use boardstudio_cad::ExactModel;
use boardstudio_contracts::{
    BodyOp, CaseBody, CaseFeature, CaseOpening, ExactRing, Gasket, MechanicalShape, Mount,
    PreparedCaseIR, PreparedCaseRegion, RingSegment, Vec2, Vec3,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

pub(super) struct CachedBody {
    geometry: PreparedCaseIR,
    geometry_hash: u64,
    scope: String,
    key_bytes: usize,
    pub(super) model: Option<Rc<ExactModel>>,
    pub(super) mesh: Option<Rc<MeshData>>,
    complexity: (usize, usize),
}

/// FNV-1a hasher over canonical geometry words. Every field is fed as
/// fixed-size words on the stack, so hashing never allocates.
struct GeometryHasher(u64);

impl GeometryHasher {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }

    fn word(&mut self, word: u64) {
        self.0 ^= word;
        self.0 = self.0.wrapping_mul(0x100000001b3);
    }

    fn tag(&mut self, discriminant: u64) {
        self.word(discriminant);
    }

    fn len(&mut self, len: usize) {
        self.word(len as u64);
    }

    fn flag(&mut self, value: bool) {
        self.word(u64::from(value));
    }

    fn num(&mut self, value: f64) {
        // Structural equality treats signed zero identically in every geometry field.
        self.word(if value == 0. { 0. } else { value }.to_bits());
    }

    fn opt_num(&mut self, value: Option<f64>) {
        match value {
            None => self.word(0),
            Some(value) => {
                self.word(1);
                self.num(value);
            }
        }
    }

    fn text(&mut self, value: &str) {
        let bytes = value.as_bytes();
        self.word(bytes.len() as u64);
        for chunk in bytes.chunks(8) {
            let mut word = 0u64;
            for (i, &byte) in chunk.iter().enumerate() {
                word |= (byte as u64) << (8 * i);
            }
            self.word(word);
        }
    }

    fn vec2(&mut self, point: &Vec2) {
        self.num(point.x);
        self.num(point.y);
    }

    fn vec3(&mut self, point: &Vec3) {
        self.num(point.x);
        self.num(point.y);
        self.num(point.z);
    }

    fn ring_segment(&mut self, segment: &RingSegment) {
        match segment {
            RingSegment::Line { end } => {
                self.tag(0);
                self.vec2(end);
            }
            RingSegment::Arc { end, center, ccw } => {
                self.tag(1);
                self.vec2(end);
                self.vec2(center);
                self.flag(*ccw);
            }
        }
    }

    fn exact_ring(&mut self, ring: &ExactRing) {
        self.vec2(&ring.start);
        self.len(ring.segments.len());
        for segment in &ring.segments {
            self.ring_segment(segment);
        }
    }

    fn feature_semantic(&mut self, semantic: &boardstudio_contracts::FeatureSemantic) {
        use boardstudio_contracts::FeatureSemantic::*;
        self.tag(match semantic {
            HeatSetInsert => 0,
            HeatSetInsertLead => 1,
            TappedHole => 2,
            Counterbore => 3,
            Countersink => 4,
            HexNutPocket => 5,
            AlignmentLip => 6,
            AcousticCavity => 7,
            WeightPocket => 8,
            DaughterboardBay => 9,
            PortCutout => 10,
            GasketSeat => 11,
            ReliefSlot => 12,
            CrossBore => 13,
            ExteriorChamfer => 14,
            TypingWedge => 15,
            DisplayWindow => 16,
            AccessHole => 17,
        });
    }

    fn opt_semantic(&mut self, semantic: &Option<boardstudio_contracts::FeatureSemantic>) {
        match semantic {
            None => self.word(0),
            Some(semantic) => {
                self.word(1);
                self.feature_semantic(semantic);
            }
        }
    }

    fn body_op(&mut self, op: &BodyOp) {
        match op {
            BodyOp::Extrude {
                id,
                outer,
                holes,
                z_min,
                z_max,
                semantic,
            } => {
                self.tag(0);
                self.text(id);
                self.exact_ring(outer);
                self.len(holes.len());
                for hole in holes {
                    self.exact_ring(hole);
                }
                self.num(*z_min);
                self.num(*z_max);
                self.opt_semantic(semantic);
            }
            BodyOp::UnionPrism {
                id,
                ring,
                z_min,
                z_max,
                allow_exterior,
                semantic,
            } => {
                self.tag(1);
                self.text(id);
                self.exact_ring(ring);
                self.num(*z_min);
                self.num(*z_max);
                self.flag(*allow_exterior);
                self.opt_semantic(semantic);
            }
            BodyOp::SubtractPrism {
                id,
                ring,
                z_min,
                z_max,
                semantic,
            } => {
                self.tag(2);
                self.text(id);
                self.exact_ring(ring);
                self.num(*z_min);
                self.num(*z_max);
                self.opt_semantic(semantic);
            }
            BodyOp::UnionCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                semantic,
            } => {
                self.tag(3);
                self.text(id);
                self.vec2(at);
                self.num(*radius);
                self.num(*z_min);
                self.num(*z_max);
                self.opt_semantic(semantic);
            }
            BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                z_min,
                z_max,
                semantic,
            } => {
                self.tag(4);
                self.text(id);
                self.vec2(at);
                self.num(*radius);
                self.num(*z_min);
                self.num(*z_max);
                self.opt_semantic(semantic);
            }
            BodyOp::SubtractCone {
                id,
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                semantic,
            } => {
                self.tag(5);
                self.text(id);
                self.vec2(at);
                self.num(*r_bottom);
                self.num(*r_top);
                self.num(*z_min);
                self.num(*z_max);
                self.opt_semantic(semantic);
            }
            BodyOp::StepRabbet {
                id,
                ring,
                z_min,
                z_max,
                inset,
                semantic,
            } => {
                self.tag(6);
                self.text(id);
                self.exact_ring(ring);
                self.num(*z_min);
                self.num(*z_max);
                self.num(*inset);
                self.opt_semantic(semantic);
            }
            BodyOp::ClipPlane {
                id,
                origin,
                normal,
                semantic,
            } => {
                self.tag(7);
                self.text(id);
                self.vec3(origin);
                self.vec3(normal);
                self.opt_semantic(semantic);
            }
            BodyOp::CrossBore {
                id,
                origin,
                axis,
                radius,
                depth,
                semantic,
            } => {
                self.tag(8);
                self.text(id);
                self.vec3(origin);
                self.vec3(axis);
                self.num(*radius);
                self.num(*depth);
                self.opt_semantic(semantic);
            }
        }
    }

    fn case_feature(&mut self, feature: &CaseFeature) {
        match feature {
            CaseFeature::SupportPrism {
                id,
                points,
                z,
                height,
            } => {
                self.tag(0);
                self.text(id);
                self.len(points.len());
                for point in points {
                    self.vec2(point);
                }
                self.num(*z);
                self.num(*height);
            }
            CaseFeature::RoundSeat {
                id,
                at,
                z,
                height,
                diameter,
            } => {
                self.tag(1);
                self.text(id);
                self.vec2(at);
                self.num(*z);
                self.num(*height);
                self.num(*diameter);
            }
            CaseFeature::ConicalSeat {
                id,
                at,
                z,
                height,
                diameter,
                end_diameter,
            } => {
                self.tag(2);
                self.text(id);
                self.vec2(at);
                self.num(*z);
                self.num(*height);
                self.num(*diameter);
                self.num(*end_diameter);
            }
        }
    }

    fn case_opening(&mut self, opening: &CaseOpening) {
        self.len(opening.points.len());
        for point in &opening.points {
            self.vec2(point);
        }
        self.num(opening.z);
        self.num(opening.height);
    }

    fn mount(&mut self, mount: &Mount) {
        self.text(&mount.id);
        self.vec2(&mount.at);
        self.tag(match mount.kind {
            boardstudio_contracts::MountKind::Hole => 0,
            boardstudio_contracts::MountKind::Boss => 1,
        });
        self.num(mount.hole_diameter);
        self.opt_num(mount.boss_diameter);
        self.opt_num(mount.height);
    }

    fn gasket(&mut self, gasket: &Gasket) {
        self.num(gasket.inset);
        self.num(gasket.width);
        self.num(gasket.depth);
    }

    fn mechanical_shape(&mut self, shape: &MechanicalShape) {
        match shape {
            MechanicalShape::Line { start, end, width } => {
                self.tag(0);
                self.vec2(start);
                self.vec2(end);
                self.opt_num(*width);
            }
            MechanicalShape::Arc {
                start,
                mid,
                end,
                angle_degrees,
                width,
            } => {
                self.tag(1);
                self.vec2(start);
                match mid {
                    None => self.word(0),
                    Some(mid) => {
                        self.word(1);
                        self.vec2(mid);
                    }
                }
                self.vec2(end);
                self.opt_num(*angle_degrees);
                self.opt_num(*width);
            }
            MechanicalShape::Circle { center, end, width } => {
                self.tag(2);
                self.vec2(center);
                self.vec2(end);
                self.opt_num(*width);
            }
            MechanicalShape::Rectangle { start, end, width } => {
                self.tag(3);
                self.vec2(start);
                self.vec2(end);
                self.opt_num(*width);
            }
            MechanicalShape::Polygon { points, width } => {
                self.tag(4);
                self.len(points.len());
                for point in points {
                    self.vec2(point);
                }
                self.opt_num(*width);
            }
            MechanicalShape::Drill {
                at,
                size,
                offset,
                rotation_degrees,
                shape,
                plated,
            } => {
                self.tag(5);
                self.vec2(at);
                self.vec2(size);
                self.vec2(offset);
                self.num(*rotation_degrees);
                self.tag(match shape {
                    boardstudio_contracts::MechanicalDrillShape::Circle => 0,
                    boardstudio_contracts::MechanicalDrillShape::Oval => 1,
                });
                match plated {
                    None => self.word(0),
                    Some(plated) => {
                        self.word(1);
                        self.flag(*plated);
                    }
                }
            }
        }
    }

    fn pcb_source(&mut self, source: &boardstudio_contracts::CasePcbSource) {
        self.len(source.contours.len());
        for contour in &source.contours {
            self.text(&contour.id);
            match &contour.outer_id {
                None => self.word(0),
                Some(id) => {
                    self.word(1);
                    self.text(id);
                }
            }
            self.len(contour.primitives.len());
            for primitive in &contour.primitives {
                self.text(&primitive.source_id);
                self.word(u64::from(primitive.segment_index));
                self.mechanical_shape(&primitive.geometry);
                match &primitive.curve_support {
                    None => self.word(0),
                    Some(support) => {
                        self.word(1);
                        self.vec2(&support.center);
                        self.num(support.radius_mm);
                        self.vec2(&support.start_direction);
                        self.num(support.sweep_radians);
                    }
                }
            }
        }
        self.len(source.slots.len());
        for slot in &source.slots {
            self.text(&slot.id);
            self.mechanical_shape(&slot.geometry);
        }
    }

    fn points(&mut self, points: &[Vec2]) {
        self.len(points.len());
        for point in points {
            self.vec2(point);
        }
    }

    fn prepared_gasket(&mut self, gasket: &boardstudio_contracts::PreparedGasketRegion) {
        self.points(&gasket.outer);
        self.len(gasket.holes.len());
        for hole in &gasket.holes {
            self.points(hole);
        }
    }

    fn prepared_region(&mut self, region: &PreparedCaseRegion) {
        self.points(&region.outer);
        self.len(region.holes.len());
        for hole in &region.holes {
            self.points(hole);
        }
        self.len(region.cavities.len());
        for cavity in &region.cavities {
            self.points(cavity);
        }
        self.len(region.gaskets.len());
        for gasket in &region.gaskets {
            self.prepared_gasket(gasket);
        }
        self.len(region.mounts.len());
        for mount in &region.mounts {
            self.mount(mount);
        }
    }

    fn case_body(&mut self, body: &CaseBody) {
        // Exhaustive destructure: a new `CaseBody` field fails to compile
        // here until it is classified as hashed geometry or skipped
        // identity below, instead of being silently ignored.
        let CaseBody {
            role: _,
            explosion_group: _,
            pose: _,
            ops: _,
            allow_multi_shell: _,
            feature_semantics: _,
            features: _,
            openings: _,
            id: _,
            name: _,
            board_id: _,
            kind: _,
            thickness: _,
            clearance: _,
            material_id: _,
            z: _,
            wall_height: _,
            wall_thickness: _,
            cavity_corner_radius: _,
            mounts: _,
            pcb_source: _,
            gasket: _,
        } = body;
        // Skip caller-visible identity: id/name/board_id/material_id.
        match body.role {
            None => self.word(0),
            Some(role) => {
                self.word(1);
                self.tag(match role {
                    boardstudio_contracts::BodyRole::Plate => 0,
                    boardstudio_contracts::BodyRole::TopCase => 1,
                    boardstudio_contracts::BodyRole::BottomCase => 2,
                    boardstudio_contracts::BodyRole::MidLayer => 3,
                    boardstudio_contracts::BodyRole::Weight => 4,
                    boardstudio_contracts::BodyRole::SidePanel => 5,
                    boardstudio_contracts::BodyRole::Badge => 6,
                    boardstudio_contracts::BodyRole::PortInsert => 7,
                    boardstudio_contracts::BodyRole::Foam => 8,
                    boardstudio_contracts::BodyRole::GasketElement => 9,
                    boardstudio_contracts::BodyRole::Spacer => 10,
                });
            }
        }
        match body.explosion_group {
            None => self.word(0),
            Some(group) => {
                self.word(1);
                self.tag(match group {
                    boardstudio_contracts::ExplosionGroup::TopShell => 0,
                    boardstudio_contracts::ExplosionGroup::UpperGasket => 1,
                    boardstudio_contracts::ExplosionGroup::Plate => 2,
                    boardstudio_contracts::ExplosionGroup::Pcb => 3,
                    boardstudio_contracts::ExplosionGroup::LowerGasket => 4,
                    boardstudio_contracts::ExplosionGroup::BottomShell => 5,
                });
            }
        }
        self.vec3(&body.pose.origin);
        self.vec3(&body.pose.x_axis);
        self.vec3(&body.pose.y_axis);
        self.vec3(&body.pose.z_axis);
        self.len(body.ops.len());
        for op in &body.ops {
            self.body_op(op);
        }
        self.flag(body.allow_multi_shell);
        self.len(body.feature_semantics.len());
        for (id, semantic) in &body.feature_semantics {
            self.text(id);
            self.feature_semantic(semantic);
        }
        match &body.features {
            None => self.word(0),
            Some(features) => {
                self.word(1);
                self.len(features.len());
                for feature in features {
                    self.case_feature(feature);
                }
            }
        }
        match &body.openings {
            None => self.word(0),
            Some(openings) => {
                self.word(1);
                self.len(openings.len());
                for opening in openings {
                    self.case_opening(opening);
                }
            }
        }
        self.tag(match body.kind {
            boardstudio_contracts::CaseKind::Plate => 0,
            boardstudio_contracts::CaseKind::Tray => 1,
            boardstudio_contracts::CaseKind::Lid => 2,
        });
        self.num(body.thickness);
        self.num(body.clearance);
        self.opt_num(body.z);
        self.opt_num(body.wall_height);
        self.opt_num(body.wall_thickness);
        self.opt_num(body.cavity_corner_radius);
        match &body.mounts {
            None => self.word(0),
            Some(mounts) => {
                self.word(1);
                self.len(mounts.len());
                for mount in mounts {
                    self.mount(mount);
                }
            }
        }
        match &body.pcb_source {
            None => self.word(0),
            Some(source) => {
                self.word(1);
                self.pcb_source(source);
            }
        }
        match &body.gasket {
            None => self.word(0),
            Some(gasket) => {
                self.word(1);
                self.gasket(gasket);
            }
        }
    }
}

/// Canonical u64 geometry identity: normalizes `-0.0` to `+0.0` and skips the
/// caller-visible identity (`revision`/`id`/`name`/`board_id`/`material_id`).
/// Allocation-free so warm-hit lookups never touch the allocator.
pub(super) fn geometry_hash(ir: &PreparedCaseIR) -> u64 {
    // Exhaustive: a new `PreparedCaseIR` field must be hashed or skipped here.
    let PreparedCaseIR {
        revision: _,
        body: _,
        regions: _,
    } = ir;
    let mut hasher = GeometryHasher::new();
    hasher.case_body(&ir.body);
    hasher.len(ir.regions.len());
    for region in &ir.regions {
        hasher.prepared_region(region);
    }
    hasher.0
}

fn same_body(a: &CaseBody, b: &CaseBody) -> bool {
    // Exhaustive destructure of both sides: a new `CaseBody` field fails to
    // compile until it is compared here or explicitly bound to `_` as
    // caller-visible identity (id/name/board_id/material_id).
    let CaseBody {
        role: a_role,
        explosion_group: a_explosion_group,
        pose: a_pose,
        ops: a_ops,
        allow_multi_shell: a_allow_multi_shell,
        feature_semantics: a_feature_semantics,
        features: a_features,
        openings: a_openings,
        id: _,
        name: _,
        board_id: _,
        kind: a_kind,
        thickness: a_thickness,
        clearance: a_clearance,
        material_id: _,
        z: a_z,
        wall_height: a_wall_height,
        wall_thickness: a_wall_thickness,
        cavity_corner_radius: a_cavity_corner_radius,
        mounts: a_mounts,
        pcb_source: a_pcb_source,
        gasket: a_gasket,
    } = a;
    let CaseBody {
        role: b_role,
        explosion_group: b_explosion_group,
        pose: b_pose,
        ops: b_ops,
        allow_multi_shell: b_allow_multi_shell,
        feature_semantics: b_feature_semantics,
        features: b_features,
        openings: b_openings,
        id: _,
        name: _,
        board_id: _,
        kind: b_kind,
        thickness: b_thickness,
        clearance: b_clearance,
        material_id: _,
        z: b_z,
        wall_height: b_wall_height,
        wall_thickness: b_wall_thickness,
        cavity_corner_radius: b_cavity_corner_radius,
        mounts: b_mounts,
        pcb_source: b_pcb_source,
        gasket: b_gasket,
    } = b;
    a_role == b_role
        && a_explosion_group == b_explosion_group
        && a_pose == b_pose
        && a_ops == b_ops
        && a_allow_multi_shell == b_allow_multi_shell
        && a_feature_semantics == b_feature_semantics
        && a_features == b_features
        && a_openings == b_openings
        && a_kind == b_kind
        && a_thickness == b_thickness
        && a_clearance == b_clearance
        && a_z == b_z
        && a_wall_height == b_wall_height
        && a_wall_thickness == b_wall_thickness
        && a_cavity_corner_radius == b_cavity_corner_radius
        && a_mounts == b_mounts
        && a_pcb_source == b_pcb_source
        && a_gasket == b_gasket
}

/// Zero-clone structural equality: the same geometry the stripped
/// `geometry_key` clone compares, without cloning the caller input.
pub(super) fn same_geometry(a: &PreparedCaseIR, b: &PreparedCaseIR) -> bool {
    // Exhaustive: a new `PreparedCaseIR` field must be compared or skipped here.
    let PreparedCaseIR {
        revision: _,
        body: _,
        regions: _,
    } = a;
    same_body(&a.body, &b.body) && a.regions == b.regions
}

fn heap_vec<T>(vec: &Vec<T>) -> usize {
    vec.capacity().saturating_mul(size_of::<T>())
}

fn heap_string(string: &String) -> usize {
    string.capacity()
}

fn ring_bytes(ring: &ExactRing) -> usize {
    heap_vec(&ring.segments)
}

fn op_bytes(op: &BodyOp) -> usize {
    match op {
        BodyOp::Extrude {
            id, outer, holes, ..
        } => {
            heap_string(id)
                + ring_bytes(outer)
                + heap_vec(holes)
                + holes.iter().map(ring_bytes).sum::<usize>()
        }
        BodyOp::UnionPrism { id, ring, .. }
        | BodyOp::SubtractPrism { id, ring, .. }
        | BodyOp::StepRabbet { id, ring, .. } => heap_string(id) + ring_bytes(ring),
        BodyOp::UnionCylinder { id, .. }
        | BodyOp::SubtractCylinder { id, .. }
        | BodyOp::SubtractCone { id, .. }
        | BodyOp::ClipPlane { id, .. }
        | BodyOp::CrossBore { id, .. } => heap_string(id),
    }
}

fn points_bytes(points: &[Vec2]) -> usize {
    size_of_val(points)
}

/// Zero-allocation storage estimate summing heap capacities of rings, holes,
/// features, openings, ops, and strings.
pub(super) fn estimated_ir_bytes(ir: &PreparedCaseIR) -> usize {
    let body = &ir.body;
    let mut bytes = heap_string(&body.id)
        + heap_string(&body.name)
        + heap_string(&body.board_id)
        + body.material_id.as_ref().map_or(0, heap_string)
        + heap_vec(&body.ops)
        + body.ops.iter().map(op_bytes).sum::<usize>()
        + body.feature_semantics.len() * 64
        + body
            .feature_semantics
            .keys()
            .map(heap_string)
            .sum::<usize>();
    if let Some(features) = &body.features {
        bytes = bytes.saturating_add(heap_vec(features));
        for feature in features {
            bytes = bytes.saturating_add(match feature {
                CaseFeature::SupportPrism { id, points, .. } => heap_string(id) + heap_vec(points),
                CaseFeature::RoundSeat { id, .. } | CaseFeature::ConicalSeat { id, .. } => {
                    heap_string(id)
                }
            });
        }
    }
    if let Some(openings) = &body.openings {
        bytes = bytes.saturating_add(heap_vec(openings));
        for opening in openings {
            bytes = bytes.saturating_add(heap_vec(&opening.points));
        }
    }
    if let Some(mounts) = &body.mounts {
        bytes = bytes.saturating_add(heap_vec(mounts));
        for mount in mounts {
            bytes = bytes.saturating_add(heap_string(&mount.id));
        }
    }
    if let Some(source) = &body.pcb_source {
        bytes = bytes.saturating_add(heap_vec(&source.contours) + heap_vec(&source.slots));
        for contour in &source.contours {
            bytes = bytes.saturating_add(
                heap_string(&contour.id)
                    + contour.outer_id.as_ref().map_or(0, heap_string)
                    + heap_vec(&contour.primitives),
            );
            for primitive in &contour.primitives {
                bytes = bytes.saturating_add(heap_string(&primitive.source_id));
                if let MechanicalShape::Polygon { points, .. } = &primitive.geometry {
                    bytes = bytes.saturating_add(heap_vec(points));
                }
            }
        }
        for slot in &source.slots {
            bytes = bytes.saturating_add(heap_string(&slot.id));
            if let MechanicalShape::Polygon { points, .. } = &slot.geometry {
                bytes = bytes.saturating_add(heap_vec(points));
            }
        }
    }
    bytes = bytes.saturating_add(heap_vec(&ir.regions));
    for region in &ir.regions {
        bytes = bytes.saturating_add(
            heap_vec(&region.outer)
                + heap_vec(&region.holes)
                + heap_vec(&region.cavities)
                + heap_vec(&region.gaskets)
                + heap_vec(&region.mounts),
        );
        for hole in region.holes.iter().chain(&region.cavities) {
            bytes = bytes.saturating_add(points_bytes(hole));
        }
        for gasket in &region.gaskets {
            bytes = bytes.saturating_add(
                heap_vec(&gasket.outer)
                    + heap_vec(&gasket.holes)
                    + gasket
                        .holes
                        .iter()
                        .map(|hole| points_bytes(hole))
                        .sum::<usize>(),
            );
        }
        for mount in &region.mounts {
            bytes = bytes.saturating_add(heap_string(&mount.id));
        }
    }
    bytes
}

struct CacheState {
    entries: VecDeque<Rc<CachedBody>>,
    totals: [usize; 3],
}

fn add_cost(total: &mut [usize; 3], cost: [usize; 3]) {
    for (slot, add) in total.iter_mut().zip(cost) {
        *slot = slot.saturating_add(add);
    }
}

fn sub_cost(total: &mut [usize; 3], cost: [usize; 3]) {
    for (slot, sub) in total.iter_mut().zip(cost) {
        *slot = slot.saturating_sub(sub);
    }
}

impl CachedBody {
    pub(super) fn exact_model(&self) -> Result<&ExactModel, String> {
        self.model
            .as_deref()
            .ok_or_else(|| "CAD cache entry has no exact model".into())
    }

    fn cost(&self) -> [usize; 3] {
        let mesh_bytes = self.mesh.as_ref().map_or(0, |mesh| {
            mesh.positions
                .capacity()
                .saturating_add(mesh.normals.capacity())
                .saturating_mul(4)
        });
        [
            self.complexity.0,
            self.complexity.1,
            self.key_bytes.saturating_add(mesh_bytes),
        ]
    }
}

fn exceeds_budget([solids, topology, bytes]: [usize; 3]) -> bool {
    solids > CACHE_SOLIDS || topology > CACHE_TOPOLOGY || bytes > CACHE_BYTES
}

const CACHE_ENTRIES: usize = 64;
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_SOLIDS: usize = 256;
const CACHE_TOPOLOGY: usize = 65_536;
const CACHE_ENTRY_TOPOLOGY: usize = 32_768;
thread_local! {
    static CACHE: RefCell<CacheState> = const {
        RefCell::new(CacheState {
            entries: VecDeque::new(),
            totals: [0; 3],
        })
    };
}

fn geometry_key(ir: &PreparedCaseIR) -> PreparedCaseIR {
    let mut geometry = ir.clone();
    geometry.revision = 0;
    geometry.body.id = String::new();
    geometry.body.name = String::new();
    geometry.body.board_id = String::new();
    geometry.body.material_id = None;
    // Structural equality treats signed zero identically in every geometry field.
    geometry
}

fn remember(entry: Rc<CachedBody>) {
    if entry.complexity.1 > CACHE_ENTRY_TOPOLOGY || exceeds_budget(entry.cost()) {
        return;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache
            .entries
            .iter()
            .position(|old| old.scope == entry.scope && old.geometry == entry.geometry)
        {
            if entry.model.is_none() && cache.entries[index].model.is_some() {
                return;
            }
            if let Some(old) = cache.entries.remove(index) {
                sub_cost(&mut cache.totals, old.cost());
            }
        }
        add_cost(&mut cache.totals, entry.cost());
        cache.entries.push_back(entry);
        while cache.entries.len() > CACHE_ENTRIES || exceeds_budget(cache.totals) {
            if let Some(old) = cache.entries.pop_front() {
                sub_cost(&mut cache.totals, old.cost());
            } else {
                break;
            }
        }
    });
}

pub(super) fn body(
    ir: &PreparedCaseIR,
    scope: &str,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    load(ir, Some(scope), want_mesh, false, progress)
}

pub(super) fn preview_mesh_only(
    ir: &PreparedCaseIR,
    scope: &str,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    load(ir, Some(scope), true, true, progress)
}

pub(super) fn analysis_body(ir: &PreparedCaseIR) -> Result<Rc<CachedBody>, String> {
    // Analysis can consume identical exact geometry warmed under any preview scope.
    load(ir, None, false, false, &mut |_| Ok(()))
}

fn manufacturing_model(
    ir: &PreparedCaseIR,
    missing: &'static str,
) -> Result<Rc<ExactModel>, String> {
    let hash = check_revision(ir)?;
    // A cold manufacturing export should not displace warm previews.
    let Some(cached) = lookup(hash, ir, None) else {
        return boardstudio_cad::build_case(ir).map(Rc::new);
    };
    if let Some(model) = &cached.model {
        return Ok(Rc::clone(model));
    }
    let geometry = geometry_key(ir);
    let entry = load_exact(ir, &cached.scope, geometry, None, false, &mut |_| Ok(()))?;
    entry.model.clone().ok_or_else(|| missing.into())
}

pub(super) fn stl_model(ir: &PreparedCaseIR) -> Result<Rc<ExactModel>, String> {
    manufacturing_model(ir, "STL export requires an exact model")
}

pub(super) fn step_model(ir: &PreparedCaseIR) -> Result<Rc<ExactModel>, String> {
    manufacturing_model(ir, "STEP export requires an exact model")
}

fn check_revision(ir: &PreparedCaseIR) -> Result<u64, String> {
    if ir.revision > MAX_REVISION {
        return Err("Invalid CAD revision".into());
    }
    Ok(geometry_hash(ir))
}

fn lookup(hash: u64, ir: &PreparedCaseIR, scope: Option<&str>) -> Option<Rc<CachedBody>> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = match scope {
            // The canonical hash filters first; only candidates pay for the
            // zero-clone structural comparison. Warm hits never clone the input.
            Some(scope) => cache.entries.iter().rposition(|entry| {
                entry.geometry_hash == hash
                    && entry.scope == scope
                    && same_geometry(&entry.geometry, ir)
            }),
            None => cache
                .entries
                .iter()
                .rposition(|entry| {
                    entry.geometry_hash == hash
                        && entry.model.is_some()
                        && same_geometry(&entry.geometry, ir)
                })
                .or_else(|| {
                    cache.entries.iter().rposition(|entry| {
                        entry.geometry_hash == hash && same_geometry(&entry.geometry, ir)
                    })
                }),
        }?;
        let entry = cache.entries.remove(index)?;
        cache.entries.push_back(Rc::clone(&entry));
        Some(entry)
    })
}

fn load(
    ir: &PreparedCaseIR,
    scope: Option<&str>,
    want_mesh: bool,
    allow_fast_preview: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    let hash = check_revision(ir)?;
    let cached = lookup(hash, ir, scope);
    if let Some(entry) = cached.as_ref().filter(|entry| {
        (allow_fast_preview || entry.model.is_some()) && (!want_mesh || entry.mesh.is_some())
    }) {
        return Ok(Rc::clone(entry));
    }
    let scope = scope
        .or_else(|| cached.as_ref().map(|entry| entry.scope.as_str()))
        .unwrap_or_default();
    if allow_fast_preview
        && cached.is_none()
        && let Some(mesh) = boardstudio_cad::preview_layered_mesh(ir)?
    {
        progress("tessellating")?;
        return Ok(store(geometry_key(ir), scope, None, Some(mesh)));
    }
    // Only cache misses clone the caller input into a stripped geometry key.
    load_exact(
        ir,
        scope,
        geometry_key(ir),
        cached.as_deref(),
        want_mesh,
        progress,
    )
}

fn load_exact(
    ir: &PreparedCaseIR,
    scope: &str,
    geometry: PreparedCaseIR,
    cached: Option<&CachedBody>,
    want_mesh: bool,
    progress: &mut impl FnMut(&'static str) -> Result<(), String>,
) -> Result<Rc<CachedBody>, String> {
    let model = if let Some(model) = cached.and_then(|entry| entry.model.as_ref()) {
        Rc::clone(model)
    } else {
        progress("building")?;
        Rc::new(boardstudio_cad::build_case(ir)?)
    };
    let mesh = if want_mesh {
        progress("tessellating")?;
        Some(
            boardstudio_cad::mesh_profile(&model)
                .map_err(|error| format!("Case body '{}': {error}", ir.body.id))?,
        )
    } else {
        None
    };
    // Rebuild display tessellation from the exact model even if a fast mesh was cached.
    Ok(store(geometry, scope, Some(model), mesh))
}

fn store(
    geometry: PreparedCaseIR,
    scope: &str,
    model: Option<Rc<ExactModel>>,
    mesh: Option<boardstudio_cad::MeshBuffers>,
) -> Rc<CachedBody> {
    // Charge the full scope and a conservative serialized estimate for the typed key.
    let key_bytes = scope.len().saturating_add(estimated_ir_bytes(&geometry));
    let geometry_hash = geometry_hash(&geometry);
    let complexity = model
        .as_ref()
        .map_or((0, 0), |model| model.cache_complexity());
    let mesh = mesh.map(|mesh| {
        Rc::new(MeshData {
            positions: mesh.positions,
            normals: mesh.normals,
        })
    });
    let entry = Rc::new(CachedBody {
        geometry,
        geometry_hash,
        scope: scope.to_owned(),
        key_bytes,
        model,
        mesh,
        complexity,
    });
    remember(Rc::clone(&entry));
    entry
}
