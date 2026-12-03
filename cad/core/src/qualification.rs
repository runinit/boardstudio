//! Sealed evidence over one actual final emission. Reports and descriptors are
//! read-only values; only preparation can create an evidence owner.
mod api;
mod final_trace;
mod generated_qualification;
pub(crate) mod types;
pub use api::{
    prepare_baked_vendor_preview, prepare_generated_analysis, prepare_vendor_analysis,
    verify_analysis_pair,
};
pub use types::*;

#[cfg(test)]
mod tests {
    use super::*;
    const IDENTITY: [f64; 16] = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    fn fixture() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../wasm/tests/fixtures/generated-analysis-contract.json"
        ))
        .unwrap()
    }
    fn plate() -> PreparedAnalysisMesh {
        let body = serde_json::from_value(fixture()["preparedBody"].clone()).unwrap();
        prepare_generated_analysis(&crate::layered::build_layered_case(&body).unwrap(), None)
            .unwrap()
    }
    fn assert_cap_refusal(owner: &PreparedAnalysisMesh, limits: Limits, reason: &str) {
        let mut raised = IDENTITY;
        raised[14] = 3.;
        let report = verify_analysis_pair(owner, owner, [IDENTITY, raised], limits);
        assert!(report.world_positions().iter().all(|view| !view.is_empty()));
        assert!(
            matches!(&report.mesh_distance, MeshDistance::Unknown { .. }),
            "{:?}",
            report.mesh_distance
        );
        assert!(
            report
                .source_bounds
                .iter()
                .all(|bound| matches!(bound, WorldSourceBound::Unknown { .. })),
            "{:?}",
            report.source_bounds
        );
        assert!(
            matches!(&report.containment, Containment::Unknown { .. }),
            "{:?}",
            report.containment
        );
        assert!(
            matches!(&report.mesh_distance, MeshDistance::Unknown { reasons } if reasons == &[reason])
        );
        assert!(report.source_bounds.iter().all(
            |bound| matches!(bound, WorldSourceBound::Unknown { reasons } if reasons == &[reason])
        ));
        assert!(
            matches!(&report.contact_region, ContactRegion::Unknown { reasons } if reasons == &[reason])
        );
        assert!(
            matches!(&report.containment, Containment::Unknown { reasons } if reasons == &[reason])
        );
        assert_eq!(report.query_counters(), [0, 0]);
    }
    #[test]
    fn cap_preflight_refuses_triangle_budget_before_exact_work() {
        let limits = Limits {
            max_triangles: 1,
            ..Limits::default()
        };
        assert_cap_refusal(&plate(), limits, "triangle cap");
        let vendor = crate::step::import_step(
            include_bytes!("../tests/fixtures/touching-unit-boxes.step").to_vec(),
        )
        .unwrap();
        let unsupported = prepare_vendor_analysis(&vendor).unwrap();
        assert!(matches!(
            unsupported.source_qualification(),
            SourceQualification::Unknown { .. }
        ));
        assert_cap_refusal(&unsupported, limits, "triangle cap");
    }
    #[test]
    fn cap_preflight_refuses_exponent_budget_before_exact_work() {
        assert_cap_refusal(
            &plate(),
            Limits {
                maximum_exponent: 0,
                ..Limits::default()
            },
            "exponent cap",
        );
    }

    #[test]
    fn real_preparations_bind_shared_activation_plate_vendor_and_mixed_pairs() {
        let plate = plate();
        assert_eq!(plate.source_qualification().total_bound_mm(), Some(0.));
        let PreparedAnalysisView::Generated(view) = plate.export_view() else {
            unreachable!()
        };
        assert_eq!(
            view.face_occurrences.len(),
            view.emission.source_faces.len()
        );
        assert!(plate.retained_storage_bytes().unwrap() > view.emission.positions_mm_f64.len() * 8);
        let mut raised = IDENTITY;
        raised[14] = 3.;
        let pair = verify_analysis_pair(&plate, &plate, [IDENTITY, raised], Limits::default());
        match pair.mesh_distance {
            MeshDistance::Bounded {
                lower_mm, upper_mm, ..
            } => assert!(lower_mm <= 1. && upper_mm >= 1. && upper_mm - lower_mm <= 1e-10),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            pair.containment,
            Containment::RuledOut {
                evidence: ContainmentExclusion::Slab { axis: 2, .. }
            }
        ));
        assert!(matches!(pair.contact_region, ContactRegion::Boxes { .. }));
        let vendor = crate::step::import_step(
            include_bytes!(
                "../../../ergogen/library/vendor/infused-kim/3d_models/SMD_0805_Capacitor.step"
            )
            .to_vec(),
        )
        .unwrap();
        let prepared = prepare_vendor_analysis(&vendor).unwrap();
        let PreparedAnalysisView::Vendor(view) = prepared.export_view() else {
            unreachable!()
        };
        assert_eq!(view.source_faces.len(), 30);
        assert_eq!(
            view.positions_mm_f64
                .iter()
                .flatten()
                .map(|x| x.to_bits())
                .collect::<Vec<_>>(),
            vendor
                .preview_positions_f64()
                .iter()
                .flatten()
                .map(|x| x.to_bits())
                .collect::<Vec<_>>()
        );
        assert_eq!(view.face_occurrences, vendor.face_occurrences());
        assert_eq!(prepared.analysis_mesh().settings.target_deflection_mm, None);
        let Some(total) = prepared.source_qualification().total_bound_mm() else {
            panic!("{:?}", prepared.source_qualification())
        };
        assert!((0.01..0.01000001).contains(&total));
        let delta =
            &fixture()["qualificationV2"]["sourcePlacement"]["privateSuppliedWorldTranslationMm"];
        let mut translated = IDENTITY;
        for i in 0..3 {
            translated[12 + i] = delta[i].as_f64().unwrap();
        }
        let pair = verify_analysis_pair(
            &prepared,
            &prepared,
            [translated, IDENTITY],
            Limits::default(),
        );
        assert!(
            matches!(pair.mesh_distance, MeshDistance::Bounded { .. }),
            "{:?}",
            pair.mesh_distance
        );
        assert!(
            matches!(
                pair.containment,
                Containment::RuledOut {
                    evidence: ContainmentExclusion::Slab { .. }
                }
            ),
            "{:?}",
            pair.containment
        );
        let limits = Limits {
            max_exact_pairs: 1,
            ..Limits::default()
        };
        let refused = verify_analysis_pair(&prepared, &prepared, [translated, IDENTITY], limits);
        assert!(
            matches!(refused.mesh_distance, MeshDistance::Unknown { .. }),
            "{:?}",
            refused.mesh_distance
        );
        let mixed = verify_analysis_pair(&prepared, &plate, [IDENTITY, raised], Limits::default());
        assert!(matches!(
            mixed.source_bounds,
            [
                WorldSourceBound::Bounded { .. },
                WorldSourceBound::Bounded { .. }
            ]
        ));
    }
}
