use super::*;
use super::ring::*;
    use super::*;

    fn brute_force_region(
        exterior: &[[f64; 2]],
        holes: &[Vec<[f64; 2]>],
    ) -> Option<super::super::NormalizedProfileRegion> {
        fn edges(points: &[Pt]) -> impl Iterator<Item = (&Pt, &Pt)> {
            points.iter().zip(points.iter().cycle().skip(1))
        }

        fn hit((a, b): (&Pt, &Pt), (c, d): (&Pt, &Pt)) -> bool {
            let (ax, ay) = a.rat();
            let (bx, by) = b.rat();
            let (cx, cy) = c.rat();
            let (dx, dy) = d.rat();
            if ax.max(bx) < cx.min(dx)
                || cx.max(dx) < ax.min(bx)
                || ay.max(by) < cy.min(dy)
                || cy.max(dy) < ay.min(by)
            {
                return false;
            }
            let straddles = |a, b, c, d| {
                let first = orient(a, b, c).cmp(&Rat::zero());
                first != orient(a, b, d).cmp(&Rat::zero()) || first == Ordering::Equal
            };
            straddles(a, b, c, d) && straddles(c, d, a, b)
        }

        fn ring(source: &[[f64; 2]]) -> Option<Vec<Pt>> {
            if source.iter().flatten().any(|v| !v.is_finite()) {
                return None;
            }
            let mut vertices = source.to_vec();
            vertices.dedup();
            if vertices.first() == vertices.last() {
                vertices.pop();
            }
            if vertices.len() < 3 {
                return None;
            }
            let mut points: Vec<_> = vertices.into_iter().map(Pt::from_finite).collect();
            match area2(&points).cmp(&Rat::zero()) {
                Ordering::Equal => return None,
                Ordering::Less => points.reverse(),
                Ordering::Greater => {}
            }
            let n = points.len();
            for (i, (a, b)) in edges(&points).enumerate() {
                let prev = &points[(i + n - 1) % n];
                if orient(prev, a, b).is_zero() && dot_at(prev, a, b) > Rat::zero() {
                    return None;
                }
                for (j, other) in edges(&points).enumerate().skip(i + 2) {
                    if (i != 0 || j != n - 1) && hit((a, b), other) {
                        return None;
                    }
                }
            }
            Some(points)
        }

        fn strictly_inside(p: &Pt, points: &[Pt]) -> bool {
            let (_, py) = p.rat();
            edges(points).fold(false, |inside, (a, b)| {
                let (_, ay) = a.rat();
                let (_, by) = b.rat();
                inside
                    ^ ((ay <= py && py < by && orient(a, b, p) > Rat::zero())
                        || (by <= py && py < ay && orient(a, b, p) < Rat::zero()))
            })
        }

        fn intersects(a: &[Pt], b: &[Pt]) -> bool {
            edges(a).any(|edge| edges(b).any(|other| hit(edge, other)))
        }

        let exterior = ring(exterior)?;
        let mut accepted: Vec<Vec<Pt>> = Vec::new();
        for source in holes {
            let hole = ring(source)?;
            if intersects(&exterior, &hole) || !strictly_inside(&hole[0], &exterior) {
                return None;
            }
            for other in &accepted {
                if intersects(other, &hole)
                    || strictly_inside(&hole[0], other)
                    || strictly_inside(&other[0], &hole)
                {
                    return None;
                }
            }
            accepted.push(hole);
        }
        Some((
            input_vertices(&exterior),
            accepted
                .into_iter()
                .map(|mut hole| {
                    hole.reverse();
                    input_vertices(&hole)
                })
                .collect(),
        ))
    }

    #[test]
    fn swept_profile_normalization_matches_brute_force_rational_oracle() {
        let rect = |x, y, w, h| vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        let plate = rect(0., 0., 41., 33.);
        let grid = (0..8)
            .flat_map(|row| {
                (0..10).map(move |col| rect(1. + 4. * col as f64, 1. + 4. * row as f64, 2., 2.))
            })
            .collect();
        let cases = [
            ("80-hole plate", plate.clone(), grid, true),
            (
                "exact adjacent and closing duplicates",
                vec![
                    [0., 0.],
                    [2., 0.],
                    [2., 0.],
                    [2., 2.],
                    [0., 2.],
                    [0., 0.],
                    [0., 0.],
                ],
                vec![vec![[1., 1.], [1., 1.], [1.5, 1.], [1., 1.5], [1., 1.]]],
                true,
            ),
            (
                "touching AABBs, separated triangles",
                plate.clone(),
                vec![
                    vec![[2., 2.], [4., 2.], [2., 4.]],
                    vec![[4., 4.], [6., 4.], [4., 6.]],
                ],
                true,
            ),
            (
                "single-vertex hole contact",
                plate.clone(),
                vec![rect(2., 2., 2., 2.), rect(4., 4., 2., 2.)],
                false,
            ),
            (
                "hole vertex touches exterior",
                plate.clone(),
                vec![vec![[0., 0.], [3., 1.], [1., 3.]]],
                false,
            ),
            (
                "nested holes",
                plate.clone(),
                vec![rect(2., 2., 6., 6.), rect(4., 4., 1., 1.)],
                false,
            ),
            (
                "collinear backtracking",
                vec![[0., 0.], [4., 0.], [2., 0.], [4., 4.], [0., 4.]],
                vec![],
                false,
            ),
            (
                "self-crossing with nonzero area",
                vec![[0., 0.], [4., 4.], [0., 3.], [3., 0.]],
                vec![],
                false,
            ),
            (
                "overflow-sized area",
                rect(-1e200, -1e200, 2e200, 2e200),
                vec![rect(-1., -1., 2., 2.)],
                true,
            ),
            (
                "underflow-sized area",
                rect(0., 0., 1e-200, 1e-200),
                vec![rect(1e-201, 1e-201, 2e-201, 2e-201)],
                true,
            ),
            (
                "translated 1e-8 sliver",
                rect(1e6, 1e6, 1e-8, 1.).into_iter().rev().collect(),
                vec![],
                true,
            ),
            (
                "1025 vertices",
                regular_test_ring(1025),
                vec![rect(-0.1, -0.1, 0.2, 0.2)],
                true,
            ),
        ];
        for (label, exterior, holes, valid) in cases {
            let expected = brute_force_region(&exterior, &holes);
            assert_eq!(expected.is_some(), valid, "{label}");
            let actual = normalize_case_profile_region(&exterior, &holes);
            assert_eq!(actual.ok(), expected, "{label}");
        }
    }

    #[test]
    fn orientation_filter_matches_exact_sign_near_cancellation_and_at_extreme_scales() {
        let mut state = 42_u64;
        let mut sample = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((state >> 11) as f64) * 2f64.powi(-53) - 0.5
        };
        for scale in [1e-300, 1e-150, 1e-8, 1.0, 1e150, 1e200] {
            for _ in 0..48 {
                let [ax, ay, bx, by, t, offset] = std::array::from_fn(|_| sample());
                let a = Pt::from_finite([scale * ax, scale * ay]);
                let b = Pt::from_finite([scale * bx, scale * by]);
                let c = Pt::from_finite([
                    scale * (ax + t * (bx - ax)),
                    scale * (ay + t * (by - ay) + offset * f64::EPSILON),
                ]);
                assert_eq!(
                    orient_sign(&a, &b, &c),
                    orient(&a, &b, &c).cmp(&Rat::zero())
                );
            }
        }
    }

    #[test]
    fn area2_sign_matches_exact_area2_across_normal_collinear_large_offset_and_zero_rings() {
        let ccw = [[0., 0.], [3., 0.], [0., 2.]];
        let [a, b, c] = ccw;
        let offset = 1e8;
        let near = offset + 1e-7;
        let cases: &[&[[f64; 2]]] = &[
            &ccw,
            &[a, c, b],
            &[[0., 0.], [1., 1.], [2., 2.]],
            &[[0., 0.]; 3],
            &[[0., 0.], [1., 0.], [1., 1e-12]],
            &[[offset, offset], [near, offset], [offset, near]],
        ];
        for ring in cases {
            let points: Vec<_> = ring.iter().copied().map(Pt::from_finite).collect();
            assert_eq!(
                area2_sign(&points),
                area2(&points).cmp(&Rat::zero()),
                "{ring:?}"
            );
        }
    }

    #[test]
    fn subnormal_orientation_and_area_fall_back_to_exact_rational() {
        let half_min = f64::MIN_POSITIVE / 2.;
        let smallest = f64::from_bits(1);
        for (x, y) in [(half_min, half_min), (smallest, smallest), (smallest, 1.)] {
            let points = [[0., 0.], [x, 0.], [0., y]].map(Pt::from_finite);
            let [a, b, c] = &points;
            assert_eq!(orient_sign_fast(a, b, c), None);
            let exact_orientation = orient(a, b, c).cmp(&Rat::zero());
            let exact_area = area2(&points).cmp(&Rat::zero());
            assert_eq!(exact_orientation, Ordering::Greater);
            assert_eq!(orient_sign(a, b, c), exact_orientation);
            assert_eq!(area2_sign(&points), exact_area);
        }
    }

    #[test]
    fn direct_ring_validation_rejects_unsafe_boundary_inputs() {
        assert!(validate_poly(&[[0.0, 0.0], [1.0, 0.0]]).is_err());
        assert!(validate_poly(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, 0.0]]).is_ok());
        assert!(validate_poly(&[[0.0, 0.0], [f64::INFINITY, 0.0], [0.0, 1.0]]).is_err());
        assert!(validate_poly(&[[0.0, 0.0], [1_000_001.0, 0.0], [0.0, 1.0]]).is_ok());
        assert!(validate_poly(&[[0.0, 0.0], [1.0e200, 0.0], [1.0e200, 1.0], [0.0, 1.0]]).is_ok());
        let more_than_v4_limit = regular_test_ring(1025);
        let validated = validate_poly(&more_than_v4_limit).unwrap();
        assert!(
            validated
                .points
                .iter()
                .all(|point| point.exact.get().is_none())
        );
    }

    fn regular_test_ring(count: usize) -> Vec<[f64; 2]> {
        (0..count)
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / count as f64;
                [angle.cos(), angle.sin()]
            })
            .collect()
    }

    #[test]
    fn dot_filter_matches_exact_dot_near_cancellation_and_at_extreme_scales() {
        let mut state = 42_u64;
        let mut sample = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((state >> 11) as f64) * 2f64.powi(-53) - 0.5
        };
        for scale in [1e-300, 1e-150, 1e-8, 1.0, 1e150, 1e200] {
            for _ in 0..48 {
                let [px, py, hx, hy, nx, ny] = std::array::from_fn(|_| scale * sample());
                let prev = Pt::from_finite([px, py]);
                let here = Pt::from_finite([hx, hy]);
                let next = Pt::from_finite([nx, ny]);
                let exact = dot_at(&prev, &here, &next).cmp(&Rat::zero());
                if let Some(fast) = dot_sign_fast([px, py], [hx, hy], [nx, ny]) {
                    assert_eq!(fast, exact, "{px} {py} {hx} {hy} {nx} {ny}");
                }
            }
        }
        // Axis-aligned reversals are exactly collinear; continuations are exact too.
        assert_eq!(
            dot_sign_fast([0.0, 0.0], [1.0, 0.0], [0.0, 0.0]),
            Some(Ordering::Greater)
        );
        assert_eq!(
            dot_sign_fast([0.0, 0.0], [1.0, 0.0], [2.0, 0.0]),
            Some(Ordering::Less)
        );
        assert_eq!(
            dot_sign_fast([0.0, 0.0], [0.0, 1.0], [0.0, 2.0]),
            Some(Ordering::Less)
        );
    }

    #[test]
    fn axis_aligned_orient_fast_path_reports_collinear_without_rational() {
        let a = Pt::from_finite([0.0, 1.0]);
        let b = Pt::from_finite([2.0, 1.0]);
        let c = Pt::from_finite([5.0, 1.0]);
        assert_eq!(orient_sign_fast(&a, &b, &c), Some(Ordering::Equal));
        let d = Pt::from_finite([1.0, 0.0]);
        let e = Pt::from_finite([1.0, 2.0]);
        let f = Pt::from_finite([1.0, 5.0]);
        assert_eq!(orient_sign_fast(&d, &e, &f), Some(Ordering::Equal));
        assert!(a.exact.get().is_none());
        assert!(b.exact.get().is_none());
    }

    #[test]
    fn ring_predicate_matches_validate_poly_on_adversarial_rings() {
        let cases: &[&[[f64; 2]]] = &[
            &[[0., 0.], [4., 0.], [4., 4.], [2., 0.], [0., 4.]],
            &[[0., 0.], [4., 0.], [4., 4.], [2., 0.], [1., 0.], [0., 4.]],
            &[[0., 0.], [4., 0.], [2., 0.], [2., 4.]],
            &[[0., 0.], [2., 0.], [4., 0.], [4., 4.], [0., 4.]],
            &[[0., 0.], [2., 0.], [2., 2.], [0., 2.]],
            &[[0., 0.], [0., 0.], [2., 0.], [2., 2.], [0., 2.], [0., 0.]],
            &[[0., 0.], [4., 0.], [4., 1.], [2., 1.], [2., 0.], [0., 1.]],
            &[[0., 0.], [4., 0.], [4., 4.], [2., 1e-12], [0., 4.]],
            &[[0., 0.], [1e-200, 0.], [0., 1e-200]],
            &[[0., 0.], [1e200, 0.], [0., 1e200]],
        ];
        for ring in cases {
            let expected = normalized_points(ring).is_ok_and(|points| points.len() >= 3)
                && validate_poly(ring).is_err();
            assert_eq!(ring_has_self_intersection(ring), expected, "{ring:?}");
        }
        assert!(ring_has_self_intersection(&[
            [0., 0.],
            [2., 0.],
            [0., f64::NAN]
        ]));
        assert!(!ring_has_self_intersection(&[[0., 0.], [1., 0.]]));
    }
