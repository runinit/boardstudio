use super::*;

#[wasm_bindgen_test::wasm_bindgen_test]
fn fit_refreshes_display_only_when_clearing_focus() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    renderer.camera_rig.bounds_center = Vec3::new(1.0, 2.0, 3.0);
    for focused in [false, true] {
        renderer.camera_rig.yaw = -1.0;
        renderer.lighting.ambient.intensity = 0.99;
        if focused {
            renderer.scene.focused_ids.push("previous-focus".into());
        }

        renderer.fit();

        assert_eq!(
            renderer.camera_rig.target,
            renderer.camera_rig.bounds_center
        );
        assert_eq!(renderer.camera_rig.yaw, 0.78);
        assert!(renderer.scene.focused_ids.is_empty());
        assert_eq!(
            renderer.lighting.ambient.intensity,
            if focused { 0.36 } else { 0.99 }
        );
    }
}

mod lane_d1a_tests {
    use super::*;
    use js_sys::{Array, Float32Array, Object, Reflect};
    use wasm_bindgen_test::*;

    fn test_renderer() -> Renderer {
        let canvas = web_sys::window()
            .unwrap()
            .document()
            .unwrap()
            .create_element("canvas")
            .unwrap()
            .dyn_into::<HtmlCanvasElement>()
            .unwrap();
        let mut renderer = Renderer::new(canvas).unwrap();
        renderer.resize(320, 240);
        renderer
    }

    fn obj<const N: usize>(entries: [(&str, JsValue); N]) -> Object {
        let map = Object::new();
        for (k, v) in entries {
            Reflect::set(&map, &k.into(), &v).unwrap();
        }
        map
    }

    fn arr(items: impl IntoIterator<Item = JsValue>) -> Array {
        items.into_iter().collect()
    }

    fn rect_board(thickness: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> JsValue {
        let pts = arr([(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .into_iter()
            .map(|(x, y)| obj([("x", x.into()), ("y", y.into())]).into()));
        obj([
            ("thickness", thickness.into()),
            (
                "contours",
                arr([obj([("points", pts.into())]).into()]).into(),
            ),
        ])
        .into()
    }

    fn box_body(id: &str, color: &str, min: [f32; 3], max: [f32; 3]) -> JsValue {
        let ([x0, y0, z0], [x1, y1, z1]) = (min, max);
        // Two horizontal quads (bottom -Z, top +Z) plus front/back quads enough for solid bounds/picks.
        #[rustfmt::skip]
        let pos: [f32; 36] = [
            // Top face (+Z)
            x0, y0, z1,  x1, y0, z1,  x1, y1, z1,
            x0, y0, z1,  x1, y1, z1,  x0, y1, z1,
            // Bottom face (+Z normal kept simple for ray/pick coverage)
            x0, y0, z0,  x1, y1, z0,  x1, y0, z0,
            x0, y0, z0,  x0, y1, z0,  x1, y1, z0,
        ];
        #[rustfmt::skip]
        let norm: [f32; 36] = [
            0., 0., 1.,  0., 0., 1.,  0., 0., 1.,
            0., 0., 1.,  0., 0., 1.,  0., 0., 1.,
            0., 0., -1., 0., 0., -1., 0., 0., -1.,
            0., 0., -1., 0., 0., -1., 0., 0., -1.,
        ];
        let mesh = obj([
            ("positions", Float32Array::from(pos.as_slice()).into()),
            ("normals", Float32Array::from(norm.as_slice()).into()),
        ]);
        obj([
            ("id", id.into()),
            ("name", id.into()),
            ("color", color.into()),
            ("mesh", mesh.into()),
        ])
        .into()
    }

    #[wasm_bindgen_test]
    fn two_half_scene_applies_transforms_and_toggles_companion_visibility() {
        let mut renderer = test_renderer();
        let half_transform: [f32; 16] = [
            1., 0., 0., 0., //
            0., 1., 0., 0., //
            0., 0., 1., 0., //
            120., 15., 0., 1.,
        ];
        let mirrored_transform: [f32; 16] = [
            -1., 0., 0., 0., //
            0., 1., 0., 0., //
            0., 0., 1., 0., //
            -80., 0., 0., 1.,
        ];

        let primary_body = box_body("top-shell", "#4a6572", [-20., -15., 0.], [20., 15., 6.]);
        let right_body = box_body("top-shell", "#4a6572", [-20., -15., 0.], [20., 15., 6.]);
        let flipped_body = box_body("top-shell", "#4a6572", [-10., -10., 0.], [10., 10., 4.]);

        let right_half = obj([
            ("halfId", "right".into()),
            (
                "transform",
                Float32Array::from(half_transform.as_slice()).into(),
            ),
            ("board", rect_board(1.6, -20., -15., 20., 15.)),
            ("bodies", arr([right_body]).into()),
        ]);
        let mirrored_half = obj([
            ("halfId", "mirror".into()),
            ("mirrored", JsValue::TRUE),
            (
                "transform",
                Float32Array::from(mirrored_transform.as_slice()).into(),
            ),
            ("board", rect_board(1.6, -10., -10., 10., 10.)),
            ("bodies", arr([flipped_body]).into()),
        ]);
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -20., -15., 20., 15.)),
            ("bodies", arr([primary_body]).into()),
            (
                "halves",
                arr([right_half.into(), mirrored_half.into()]).into(),
            ),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());

        let right_shell = renderer
            .scene
            .objects
            .iter()
            .find(|o| o.id == "half:right:top-shell")
            .expect("companion shell must use half-scoped identity");
        let transformed_pt =
            (right_shell.world_transform() * Vec3::new(0., 0., 0.).extend(1.)).truncate();
        assert!((transformed_pt.x - 120.0).abs() < 1e-4);
        assert!((transformed_pt.y - 15.0).abs() < 1e-4);

        // Mirrored half with negative-det transform flips winding so outward Z+ normal stays positive.
        let mirrored_shell = renderer
            .scene
            .objects
            .iter()
            .find(|o| o.id == "half:mirror:top-shell")
            .expect("mirrored half shell present");
        let tri = mirrored_shell.triangles()[0];
        let edge1 = (mirrored_shell.world_transform() * (tri[1] - tri[0]).extend(0.)).truncate();
        let edge2 = (mirrored_shell.world_transform() * (tri[2] - tri[0]).extend(0.)).truncate();
        assert!(
            edge1.cross(edge2).z > 0.0,
            "reflected winding must remain outward-CCW in world space"
        );

        // Toggling showCompanionHalf hides companion halves while preserving primary board/shell.
        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("showCompanionHalf", JsValue::FALSE),
                ])
                .into(),
            )
            .unwrap();
        assert!(
            renderer
                .scene
                .objects
                .iter()
                .find(|o| o.id == "top-shell")
                .unwrap()
                .visible
        );
        assert!(
            !renderer
                .scene
                .objects
                .iter()
                .find(|o| o.id == "half:right:top-shell")
                .unwrap()
                .visible
        );
        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("showCompanionHalf", JsValue::TRUE),
                ])
                .into(),
            )
            .unwrap();
        assert!(
            renderer
                .scene
                .objects
                .iter()
                .find(|o| o.id == "half:right:top-shell")
                .unwrap()
                .visible
        );
        renderer.render().unwrap();
    }

    #[wasm_bindgen_test]
    fn translucent_assembly_keeps_hardware_opaque_cleans_shadows_and_orders_batches() {
        let mut renderer = test_renderer();
        let mut bodies = vec![
            box_body("bottom-shell", "#556677", [-40., -20., -4.], [40., 20., 0.]),
            box_body("plate", "#778899", [-38., -18., 3.], [38., 18., 4.5]),
            // Enclosing skirt makes AABB center Z=4.0 coincide near plate center Z=3.75!
            box_body("top-shell", "#99aabb", [-42., -22., -2.], [42., 22., 10.]),
            // Opaque hardware parts: controller, connector, port insert.
            box_body("U1", "#22aa55", [-10., -5., -2.], [10., 5., 1.]),
            box_body("J1", "#ddaa22", [20., -4., -2.], [30., 4., 1.]),
            box_body("port-insert:usb", "#cc6633", [36., -4., 0.], [42., 4., 4.]),
        ];
        // Four switches share material/stack so batching merges them into ONE MeshBatch!
        for (i, (x, y)) in [(-25., 0.), (-10., 5.), (5., -5.), (22., 0.)]
            .into_iter()
            .enumerate()
        {
            bodies.push(box_body(
                &format!("SW{}", i + 1),
                "#334455",
                [x - 3., y - 3., 4.5],
                [x + 3., y + 3., 9.5],
            ));
        }

        let roles = obj([
            ("bottom-shell", "bottom-shell".into()),
            ("plate", "plate".into()),
            ("top-shell", "top-shell".into()),
            ("U1", "controller".into()),
            ("J1", "connector".into()),
            ("port-insert:usb", "port".into()),
            ("SW1", "switch".into()),
            ("SW2", "switch".into()),
            ("SW3", "switch".into()),
            ("SW4", "switch".into()),
        ]);
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -38., -18., 38., 18.)),
            ("bodies", arr(bodies).into()),
            ("assemblyRoles", roles.into()),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());
        assert_eq!(
            renderer.scene.batches.len(),
            1,
            "four matching switches must batch into one MeshBatch"
        );

        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("translucentAssembly", JsValue::TRUE),
                ])
                .into(),
            )
            .unwrap();

        fn obj_by_id<'a>(r: &'a Renderer, id: &str) -> &'a RenderObject {
            r.scene
                .objects
                .iter()
                .find(|o| o.id == id)
                .unwrap_or_else(|| panic!("missing object {id}"))
        }
        for id in ["bottom-shell", "pcb", "plate", "top-shell"] {
            let item = obj_by_id(&renderer, id);
            assert!(
                item.object.material.physical.is_transparent,
                "{id} must be translucent"
            );
            assert!(
                item.object.material.physical.albedo.a < 255,
                "{id} alpha < 255"
            );
            assert_eq!(
                item.object.material.physical.render_states.write_mask,
                three_d::WriteMask::COLOR
            );
        }
        assert!(
            renderer.scene.batches[0]
                .render_object
                .object
                .material
                .physical
                .is_transparent,
            "batched switches must render translucently"
        );
        for id in ["U1", "J1", "port-insert:usb"] {
            let item = obj_by_id(&renderer, id);
            assert!(
                !item.object.material.physical.is_transparent,
                "{id} must stay opaque"
            );
            assert_eq!(
                item.object.material.physical.albedo.a, 255,
                "{id} alpha == 255"
            );
            assert_eq!(
                item.object.material.physical.render_states.write_mask,
                three_d::WriteMask::COLOR_AND_DEPTH
            );
        }

        // Verify translucent depth ordering from top-down vs bottom-up camera views.
        let top_cam = Vec3::new(0., -40., 120.);
        let top_dir = (Vec3::new(0., 0., 0.) - top_cam).normalize();
        assert_eq!(
            render::cmp_translucent_order(
                top_cam,
                top_dir,
                "assembled",
                None,
                &renderer.scene.assembly_roles,
                obj_by_id(&renderer, "bottom-shell"),
                obj_by_id(&renderer, "top-shell"),
            ),
            std::cmp::Ordering::Less,
            "bottom-shell must draw before enclosing top-shell when viewed from above"
        );
        assert_eq!(
            render::cmp_translucent_order(
                top_cam,
                top_dir,
                "assembled",
                None,
                &renderer.scene.assembly_roles,
                obj_by_id(&renderer, "plate"),
                obj_by_id(&renderer, "top-shell"),
            ),
            std::cmp::Ordering::Less,
            "enclosed plate must draw before enclosing top-shell when viewed from above"
        );
        let bot_cam = Vec3::new(0., -40., -120.);
        let bot_dir = (Vec3::new(0., 0., 0.) - bot_cam).normalize();
        assert_eq!(
            render::cmp_translucent_order(
                bot_cam,
                bot_dir,
                "assembled",
                None,
                &renderer.scene.assembly_roles,
                obj_by_id(&renderer, "top-shell"),
                obj_by_id(&renderer, "bottom-shell"),
            ),
            std::cmp::Ordering::Less,
            "top-shell must draw before bottom-shell when viewed from below"
        );

        // Render updates batched translucent member order cleanly, and round-trips to opaque.
        renderer.render().unwrap();
        assert!(renderer.scene.batches[0].render_object.visible);

        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("translucentAssembly", JsValue::FALSE),
                ])
                .into(),
            )
            .unwrap();
        assert!(
            !obj_by_id(&renderer, "top-shell")
                .object
                .material
                .physical
                .is_transparent
        );
        assert!(
            !renderer.scene.batches[0]
                .render_object
                .object
                .material
                .physical
                .is_transparent
        );
        assert_eq!(
            obj_by_id(&renderer, "top-shell")
                .object
                .material
                .physical
                .render_states
                .write_mask,
            three_d::WriteMask::COLOR_AND_DEPTH
        );
    }

    #[wasm_bindgen_test]
    fn edit_handles_win_picking_over_translucent_and_proxy_geometry() {
        let mut renderer = test_renderer();
        // Translucent top shell sits ABOVE handle (`z = +8` vs handle `z = +1`).
        let shell = box_body("top-shell", "#667788", [-30., -20., 7.], [30., 20., 9.]);
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -30., -20., 30., 20.)),
            ("bodies", arr([shell]).into()),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());
        renderer
            .set_state(
                obj([
                    ("view", "assembled".into()),
                    ("mode", "hybrid".into()),
                    ("translucentAssembly", JsValue::TRUE),
                ])
                .into(),
            )
            .unwrap();
        renderer.view("top");

        // Closer proxy sitting directly in front of the handle (`z = +11..+13`).
        let proxy = box_body(
            "live-proxy:mount:m1",
            "#ffaa00",
            [-8., -8., 11.],
            [8., 8., 13.],
        );
        let live_frame = obj([
            ("ids", arr([]).into()),
            ("matrices", Float32Array::new_with_length(0).into()),
            ("proxies", arr([proxy]).into()),
        ]);
        renderer.set_live_preview(live_frame.into()).unwrap();

        let handle = obj([
            ("id", "mount:m1".into()),
            ("at", obj([("x", 0.0.into()), ("y", 0.0.into())]).into()),
            (
                "tangent",
                obj([("x", 1.0.into()), ("y", 0.0.into())]).into(),
            ),
            ("normal", obj([("x", 0.0.into()), ("y", 1.0.into())]).into()),
            ("length", 6.0.into()),
            ("z", 1.0.into()),
        ]);
        renderer.set_handles(arr([handle.into()]).into()).unwrap();
        renderer.render().unwrap();

        let projected = renderer.project_points(&[0.0, 0.0, 1.0]).to_vec();
        assert_eq!(projected[2], 1.0);
        assert_eq!(
            renderer.pick(projected[0], projected[1]).as_deref(),
            Some("mount:m1"),
            "edit handle must win picking over nearer translucent shell and proxy geometry"
        );

        // Removing the handle leaves the proxy non-pickable (hits shell instead of proxy).
        renderer.set_handles(arr([]).into()).unwrap();
        assert_eq!(
            renderer.pick(projected[0], projected[1]).as_deref(),
            Some("top-shell"),
            "proxies must never intercept picks when no handle is under the cursor"
        );
    }

    #[wasm_bindgen_test]
    fn renderer_camera_pose_snapshot_and_restore_round_trips() {
        let mut renderer = test_renderer();
        let scene = obj([
            ("revision", 1.into()),
            ("theme", "dark".into()),
            ("view", "assembled".into()),
            ("board", rect_board(1.6, -30., -20., 30., 20.)),
        ]);
        assert!(renderer.set_scene(scene.into()).unwrap());

        renderer.view("pose:14.5,-6.25,1.75,0.42,0.68,175.0,34.0");
        let snapshot = renderer.camera_pose();
        assert_eq!(snapshot.len(), 7);

        renderer.view("top");
        renderer.zoom(0.65);
        assert_ne!(renderer.camera_pose(), snapshot);

        renderer.view(&format!(
            "pose:{},{},{},{},{},{},{}",
            snapshot[0],
            snapshot[1],
            snapshot[2],
            snapshot[3],
            snapshot[4],
            snapshot[5],
            snapshot[6]
        ));
        let restored = renderer.camera_pose();
        for (idx, (&a, &b)) in snapshot.iter().zip(&restored).enumerate() {
            assert!((a - b).abs() < 1e-4, "pose component {idx}: {a} != {b}");
        }
    }
}
