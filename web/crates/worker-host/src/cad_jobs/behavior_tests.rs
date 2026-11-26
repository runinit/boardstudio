use super::*;

const TRIANGLE: [f64; 9] = [0., 0., 0., 1., 0., 0., 0., 1., 0.];

#[test]
fn step_entity_ids_are_canonical_unsigned_integers() {
    for valid in ["0", "7", "10", "18446744073709551615"] {
        assert!(valid_step_entity_id(valid), "{valid}");
    }
    for invalid in ["", "007", "-1", "1.5", "12a", "18446744073709551616"] {
        assert!(!valid_step_entity_id(invalid), "{invalid}");
    }
}

#[test]
fn collision_buffers_need_finite_positions_and_one_tag_per_triangle() {
    let tags = [0_u32];
    assert!(validate_collision_mesh_pair_buffers([(&TRIANGLE, &tags), (&TRIANGLE, &tags)]).is_ok());
    let mut non_finite = TRIANGLE;
    non_finite[4] = f64::INFINITY;
    let two_tags = [0_u32, 1];
    for bad in [
        [(&non_finite[..], &tags[..]), (&TRIANGLE[..], &tags[..])],
        [(&TRIANGLE[..], &tags[..]), (&TRIANGLE[..], &two_tags[..])],
        [(&TRIANGLE[..], &tags[..]), (&[][..], &[][..])],
    ] {
        assert!(validate_collision_mesh_pair_buffers(bad).is_err());
    }
}

fn pair(left: u32, right: u32) -> CadTrianglePairProvenance {
    CadTrianglePairProvenance {
        left: boardstudio_contracts::TriangleProvenance {
            triangle_index: left,
            face_occurrence_index: left,
        },
        right: boardstudio_contracts::TriangleProvenance {
            triangle_index: right,
            face_occurrence_index: right,
        },
    }
}

#[test]
fn collision_observations_must_be_finite_and_name_triangles_inside_the_checked_meshes() {
    use boardstudio_contracts::ClosestPointsWitness;
    let meshes = CadCollisionMeshPair {
        left_positions_mm_f64: TRIANGLE.to_vec(),
        left_triangle_face_occurrence_indices: vec![0],
        right_positions_mm_f64: TRIANGLE.to_vec(),
        right_triangle_face_occurrence_indices: vec![0],
    };
    let separated = |distance: f64, triangles: CadTrianglePairProvenance| {
        CadCollisionObservation::SurfaceSeparated {
            surface_distance_mm: distance,
            closest_points: ClosestPointsWitness {
                triangles,
                point1_mm: [0.; 3],
                point2_mm: [1.; 3],
            },
        }
    };
    let ok = |observation| validate_collision_observation(Some(&meshes), &observation).is_ok();
    assert!(ok(separated(2.0, pair(0, 0))));
    assert!(!ok(separated(-1.0, pair(0, 0))));
    assert!(!ok(separated(f64::NAN, pair(0, 0))));
    assert!(
        !ok(separated(2.0, pair(1, 0))),
        "left triangle outside the mesh"
    );
    assert!(validate_collision_observation(None, &separated(2.0, pair(9, 9))).is_ok());
    assert!(!ok(CadCollisionObservation::Uncertain {
        reason: " ".into(),
        partial_intersection: false,
    }));
    assert!(ok(CadCollisionObservation::Uncertain {
        reason: "budget".into(),
        partial_intersection: true,
    }));
    assert!(!ok(CadCollisionObservation::SurfaceIntersecting {
        intersection_triangles: pair(0, 3),
        contact_witness: None,
    }));
}
