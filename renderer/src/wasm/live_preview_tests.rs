use super::*;
use js_sys::{Array, Function};
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn retained_models_preserve_order_and_reject_a_missing_or_changed_base() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    let scene = Function::new_with_args(
        "step, retain",
        "const scale = {x:1, y:1, z:1};
        const ids = step ? ['moving', 'stable'] : ['stable', 'moving'];
        return {
            revision: step+1, keepCamera: true,
            board: { thickness: 1.6, contours: [{ points: [
                {x:-4,y:-4}, {x:4+step,y:-4}, {x:4+step,y:4}, {x:-4,y:4}
            ] }], models: ids.map(id => ({
                id, reference: 'shared-reference', scale,
                pose: {at: {x: id === 'moving' ? step : 1, y: 0}}
            })) },
            models: ids.map(id => id === retain ? {id, retain: true} : {
                id,
                mesh: {
                    positions: new Float32Array([-1,-1,0, 1,-1,0, 0,1,0]),
                    normals: new Float32Array([0,0,1, 0,0,1, 0,0,1])
                },
                lines: new Float32Array([-1,-1,0, 1,-1,0])
            })
        };",
    );
    let packet = |step: i32, retain: &str| {
        scene
            .call2(&JsValue::NULL, &step.into(), &retain.into())
            .unwrap()
    };
    assert!(
        !renderer
            .set_scene_with_retained_models(packet(1, "stable"), 0.0)
            .unwrap()
    );
    assert!(renderer.set_scene(packet(0, "")).unwrap());
    let stable_slot = renderer
        .objects
        .iter()
        .position(|object| object.groups.iter().any(|group| group == "stable"))
        .unwrap();
    let triangles = renderer.objects[stable_slot].triangles().as_ptr();
    renderer.objects[stable_slot].pose = Mat4::from_translation(Vec3::unit_z());

    for (base, retained) in [(0.0, "stable"), (1.0, "moving")] {
        assert!(
            !renderer
                .set_scene_with_retained_models(packet(1, retained), base)
                .unwrap()
        );
        assert_eq!(renderer.revision, 1);
        assert_eq!(
            renderer.objects[stable_slot].triangles().as_ptr(),
            triangles
        );
        assert_eq!(renderer.objects[stable_slot].pose.w.z, 1.0);
    }
    assert!(!renderer.set_scene(packet(1, "stable")).unwrap());
    assert!(
        renderer
            .set_scene_with_retained_models(packet(1, "stable"), 1.0)
            .unwrap()
    );
    let models: Vec<_> = renderer
        .objects
        .iter()
        .filter(|object| object.groups.first().is_some_and(|group| group == "Models"))
        .collect();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].groups[1], "moving");
    let retained = models[1];
    assert_eq!(retained.groups[1], "stable");
    assert_eq!(retained.triangles().as_ptr(), triangles);
    assert_eq!(retained.pose, Mat4::identity());
    assert!(retained.lines.is_some());

    let snapshot = |renderer: &Renderer| {
        renderer
            .objects
            .iter()
            .map(|object| {
                (
                    object.id.clone(),
                    object.groups.clone(),
                    object.triangles().to_vec(),
                    object.local_aabb,
                )
            })
            .collect::<Vec<_>>()
    };
    let partial = snapshot(&renderer);
    assert!(renderer.set_scene(packet(1, "")).unwrap());
    assert_eq!(partial, snapshot(&renderer));
}

#[wasm_bindgen_test]
fn live_proxies_follow_explosion_state_and_refresh_reused_meshes() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    let scene = Function::new_no_args(
        "return {
            revision: 1, keepCamera: true,
            board: { thickness: 1.6, contours: [{ points: [
                {x:-4,y:-4}, {x:4,y:-4}, {x:4,y:4}, {x:-4,y:4}
            ] }] },
            mechanicalStack: [
                { id: 'top-case', z: 5, thickness: 2 },
                { id: 'bottom', z: 0, thickness: 2 }
            ],
            bodies: [{
                id: 'bottom', explosionGroup: 'bottom-shell',
                mesh: { positions: new Float32Array([-1,-1,0, 1,-1,0, 0,1,0]) }
            }]
        };",
    );
    assert!(
        renderer
            .set_scene(scene.call0(&JsValue::NULL).unwrap())
            .unwrap()
    );
    let frame = Function::new_with_args(
        "group",
        "return {
            ids: ['mount', 'gasket'],
            matrices: new Float32Array([
                1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,3,1,
                1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,3,1
            ]),
            proxies: [
                { id: 'mount', explosionLayer: 'bottom', explosionGroup: 'bottom-shell' },
                { id: 'gasket', explosionGroup: group }
            ].map(proxy => ({
                ...proxy,
                mesh: { positions: new Float32Array([-1,-1,0, 1,-1,0, 0,1,0]) },
                lines: new Float32Array([-1,-1,0, 1,-1,0])
            }))
        };",
    );
    let submit = |renderer: &mut Renderer, group: &str| {
        renderer
            .set_live_preview(frame.call1(&JsValue::NULL, &group.into()).unwrap())
            .unwrap();
    };
    let state = Function::new_with_args("view,explodeAmount", "return {view, explodeAmount};");
    let set_view = |renderer: &mut Renderer, view: &str, amount: f64| {
        renderer
            .set_state(
                state
                    .call2(&JsValue::NULL, &view.into(), &amount.into())
                    .unwrap(),
            )
            .unwrap();
    };
    let assert_lifts = |renderer: &Renderer, mount: f32, gasket: f32| {
        assert_eq!(renderer.proxies.len(), 2);
        for (proxy, lift) in renderer.proxies.iter().zip([mount, gasket]) {
            assert_eq!(proxy.object.geometry.transformation().w.z, 3.0 + lift);
            assert_eq!(
                proxy.lines.as_ref().unwrap().geometry.transformation.w.z,
                3.0 + lift
            );
        }
        let body = renderer
            .objects
            .iter()
            .find(|object| object.id == "bottom")
            .unwrap();
        assert_eq!(body.object.geometry.transformation().w.z, mount);
    };

    submit(&mut renderer, "lower-gasket");
    set_view(&mut renderer, "assembled", 2.0);
    assert_lifts(&renderer, 0.0, 0.0);
    for (amount, mount, gasket) in [(0.5, -6.0, -24.0), (2.0, -24.0, -96.0)] {
        set_view(&mut renderer, "exploded", amount);
        assert_lifts(&renderer, mount, gasket);
    }
    // Identical geometry exercises the cache hit, but the new layer offset
    // still takes effect with the current explode amount.
    submit(&mut renderer, "upper-gasket");
    assert_lifts(&renderer, -24.0, -24.0);
    set_view(&mut renderer, "assembled", 2.0);
    assert_lifts(&renderer, 0.0, 0.0);
}

#[wasm_bindgen_test]
fn live_preview_updates_uploaded_meshes_and_resets_missing_and_reused_objects() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    let scene = Function::new_with_args(
        "revision",
        "return {
            revision, keepCamera: true,
            board: { thickness: 1.6, contours: [{ points: [
                {x:-12,y:-5}, {x:12,y:-5}, {x:12,y:5}, {x:-12,y:5}
            ] }] },
            bodies: ['left/sw', 'right/sw'].map((id, i) => {
                const x = i * 8 - 5;
                return { id,
                    mesh: { positions: new Float32Array([x-1,-1,3, x+1,-1,3, x,1,3]) },
                    lines: new Float32Array([x-1,-1,3, x+1,-1,3])
                };
            })
        };",
    );
    let submit = |renderer: &mut Renderer, revision: u32| {
        assert!(
            renderer
                .set_scene(scene.call1(&JsValue::NULL, &revision.into()).unwrap())
                .unwrap()
        );
    };
    submit(&mut renderer, 1);
    renderer.resize(400, 240);
    renderer.fit();
    renderer.view("top");

    let pick = |renderer: &Renderer, x, y| {
        let point = renderer.project_points(&[x, y, 3.]).to_vec();
        assert_eq!(point[2], 1.);
        renderer.pick(point[0], point[1]).unwrap()
    };
    let frame = |ids: &[&str]| {
        let packet = Object::new();
        let names: Array = ids.iter().map(|id| JsValue::from_str(id)).collect();
        let matrix = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 4., 0., 1.,
        ];
        let matrices = matrix.repeat(ids.len());
        Reflect::set(&packet, &"ids".into(), &names).unwrap();
        Reflect::set(
            &packet,
            &"matrices".into(),
            &Float32Array::from(matrices.as_slice()),
        )
        .unwrap();
        JsValue::from(packet)
    };

    let assert_pose = |renderer: &Renderer, id, y| {
        let item = renderer.objects.iter().find(|o| o.id == id).unwrap();
        assert_eq!(item.pose.w.y, y);
        assert_eq!(item.object.geometry.transformation().w.y, y);
        if let Some(edges) = &item.edges {
            assert_eq!(edges.geometry.transformation().w.y, y);
        }
        assert_eq!(item.lines.as_ref().unwrap().geometry.transformation.w.y, y);
    };

    renderer
        .set_live_preview(frame(&["left/sw", "right/sw"]))
        .unwrap();
    assert_pose(&renderer, "left/sw", 4.);
    assert_eq!(pick(&renderer, -5., 4.), "left/sw");
    assert_eq!(pick(&renderer, -5., 0.), "pcb");

    let invalid_outline = Function::new_with_args(
        "packet,x,y",
        "packet.boardOutline = { contours: [{points: [{x,y}, {x:1,y:0}, {x:0,y:1}]}], keepHoles: true };
         return packet;",
    );
    for (x, y) in [(f64::NAN, 0.), (0., f64::INFINITY)] {
        let invalid = invalid_outline
            .call3(&JsValue::NULL, &frame(&[]), &x.into(), &y.into())
            .unwrap();
        assert!(renderer.set_live_preview(invalid).is_err());
        assert_pose(&renderer, "left/sw", 4.);
        assert_eq!(pick(&renderer, -5., 4.), "left/sw");
    }

    renderer.set_live_preview(frame(&["right/sw"])).unwrap();
    assert_pose(&renderer, "left/sw", 0.);
    assert_pose(&renderer, "right/sw", 4.);
    assert_eq!(pick(&renderer, -5., 0.), "left/sw");
    assert_eq!(pick(&renderer, 3., 4.), "right/sw");

    renderer.set_live_preview(JsValue::NULL).unwrap();
    assert_pose(&renderer, "right/sw", 0.);
    assert_eq!(pick(&renderer, 3., 0.), "right/sw");

    renderer.set_live_preview(frame(&["left/sw"])).unwrap();
    submit(&mut renderer, 2); // Same meshes and ids exercise accept_scene's reuse path.
    assert_pose(&renderer, "left/sw", 0.);
    assert_eq!(pick(&renderer, -5., 0.), "left/sw");

    renderer.set_live_preview(frame(&["left/sw"])).unwrap();
    renderer.reset_view();
    assert_pose(&renderer, "left/sw", 0.);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn live_preview_proxies_pose_tint_and_clear_without_touching_picks() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    let scene = Function::new_with_args(
        "revision",
        "return {
            revision, keepCamera: true,
            board: { thickness: 1.6, contours: [{ points: [
                {x:-12,y:-5}, {x:12,y:-5}, {x:12,y:5}, {x:-12,y:5}
            ] }] },
            bodies: ['left/sw', 'right/sw'].map((id, i) => {
                const x = i * 8 - 5;
                return { id,
                    mesh: { positions: new Float32Array([x-1,-1,3, x+1,-1,3, x,1,3]) },
                    lines: new Float32Array([x-1,-1,3, x+1,-1,3])
                };
            })
        };",
    );
    let submit = |renderer: &mut Renderer, revision: u32| {
        assert!(
            renderer
                .set_scene(scene.call1(&JsValue::NULL, &revision.into()).unwrap())
                .unwrap()
        );
    };
    submit(&mut renderer, 1);
    renderer.resize(400, 240);
    renderer.fit();
    renderer.view("top");

    let pick = |renderer: &Renderer, x, y| {
        let point = renderer.project_points(&[x, y, 3.]).to_vec();
        assert_eq!(point[2], 1.);
        renderer.pick(point[0], point[1]).unwrap()
    };
    let frame = |ids: &[&str], y: f32| {
        let packet = Object::new();
        let names: Array = ids.iter().map(|id| JsValue::from_str(id)).collect();
        let matrix = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., y, 0., 1.,
        ];
        let matrices = matrix.repeat(ids.len());
        Reflect::set(&packet, &"ids".into(), &names).unwrap();
        Reflect::set(
            &packet,
            &"matrices".into(),
            &Float32Array::from(matrices.as_slice()),
        )
        .unwrap();
        packet
    };
    let proxy_entry = |id: &str, positions: &[f32], normals: &[f32]| {
        let mesh = Object::new();
        Reflect::set(&mesh, &"positions".into(), &Float32Array::from(positions)).unwrap();
        Reflect::set(&mesh, &"normals".into(), &Float32Array::from(normals)).unwrap();
        let entry = Object::new();
        Reflect::set(&entry, &"id".into(), &JsValue::from_str(id)).unwrap();
        Reflect::set(&entry, &"mesh".into(), &mesh).unwrap();
        JsValue::from(entry)
    };
    let with_proxies = |packet: &Object, proxies: &[JsValue]| {
        let list: Array = proxies.iter().cloned().collect();
        Reflect::set(packet, &"proxies".into(), &list).unwrap();
    };
    let with_highlights = |packet: &Object, entries: &[(&str, [f32; 4])]| {
        let list: Array = entries
            .iter()
            .map(|(id, color)| {
                let entry = Object::new();
                Reflect::set(&entry, &"id".into(), &JsValue::from_str(id)).unwrap();
                Reflect::set(
                    &entry,
                    &"color".into(),
                    &Float32Array::from(color.as_slice()),
                )
                .unwrap();
                JsValue::from(entry)
            })
            .collect();
        Reflect::set(packet, &"highlights".into(), &list).unwrap();
    };
    let albedo_of = |renderer: &Renderer, id: &str| {
        renderer
            .objects
            .iter()
            .find(|o| o.id == id)
            .unwrap()
            .object
            .material
            .physical
            .albedo
    };
    let proxy_pose_y = |renderer: &Renderer| renderer.proxies[0].pose.w.y;
    let proxy_albedo = |renderer: &Renderer| renderer.proxies[0].object.material.physical.albedo;

    const PROXY: &str = "live-proxy:mount:m1";
    let positions = [-1., -1., 3., 1., -1., 3., 0., 1., 3.];
    let normals = [0., 0., 1., 0., 0., 1., 0., 0., 1.];
    let red = Srgba::new(255, 0, 0, 255);
    let amber = Srgba::new(255, 166, 0, 255);
    let base_left = albedo_of(&renderer, "left/sw");
    let base_right = albedo_of(&renderer, "right/sw");

    // Upload + pose + tint in one frame.
    let packet = frame(&[PROXY, "left/sw"], 4.);
    with_proxies(&packet, &[proxy_entry(PROXY, &positions, &normals)]);
    with_highlights(
        &packet,
        &[(PROXY, [1., 0., 0., 1.]), ("left/sw", [1., 0.65, 0., 1.])],
    );
    renderer.set_live_preview(packet.into()).unwrap();
    assert_eq!(renderer.proxies.len(), 1);
    assert_eq!(proxy_pose_y(&renderer), 4.);
    assert_eq!(proxy_albedo(&renderer), red);
    assert_eq!(albedo_of(&renderer, "left/sw"), amber);
    assert_eq!(albedo_of(&renderer, "right/sw"), base_right);
    assert_eq!(pick(&renderer, 0., 4.), "pcb", "proxies never pick");
    assert_eq!(pick(&renderer, -5., 4.), "left/sw");

    // Pose-only frame: proxies retain, highlights clear, unnamed scene resets.
    renderer
        .set_live_preview(frame(&[PROXY], 6.).into())
        .unwrap();
    assert_eq!(
        renderer.proxies.len(),
        1,
        "absent proxies retain the upload"
    );
    assert_eq!(proxy_pose_y(&renderer), 6.);
    assert_ne!(proxy_albedo(&renderer), red);
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);
    assert!(renderer.live_highlights.is_empty());
    let uploaded_ptr = renderer.proxies[0].triangles().as_ptr();

    // Resending the identical mesh reuses the GPU upload (poses/tints only).
    let packet = frame(&[PROXY], 6.);
    with_proxies(&packet, &[proxy_entry(PROXY, &positions, &normals)]);
    with_highlights(&packet, &[(PROXY, [1., 0., 0., 1.])]);
    renderer.set_live_preview(packet.into()).unwrap();
    assert_eq!(
        renderer.proxies[0].triangles().as_ptr(),
        uploaded_ptr,
        "unchanged proxy mesh uploads once"
    );
    assert_eq!(proxy_albedo(&renderer), red);

    // Every invalid frame is rejected with the last good state retained.
    let mut invalid_packets: Vec<JsValue> = Vec::new();
    let bad_vertex = frame(&[PROXY], 1.);
    with_proxies(
        &bad_vertex,
        &[proxy_entry(
            PROXY,
            &[f32::NAN, -1., 3., 1., -1., 3., 0., 1., 3.],
            &normals,
        )],
    );
    invalid_packets.push(bad_vertex.into());
    let bad_normals = frame(&[PROXY], 1.);
    with_proxies(
        &bad_normals,
        &[proxy_entry(PROXY, &positions, &[0., 0., 1.])],
    );
    invalid_packets.push(bad_normals.into());
    let bad_triangles = frame(&[PROXY], 1.);
    with_proxies(
        &bad_triangles,
        &[proxy_entry(PROXY, &positions[..6], &normals[..6])],
    );
    invalid_packets.push(bad_triangles.into());
    let empty_id = frame(&[PROXY], 1.);
    with_proxies(&empty_id, &[proxy_entry("", &positions, &normals)]);
    invalid_packets.push(empty_id.into());
    let short_tint = frame(&[PROXY], 1.);
    {
        let entry = Object::new();
        Reflect::set(&entry, &"id".into(), &JsValue::from_str(PROXY)).unwrap();
        Reflect::set(
            &entry,
            &"color".into(),
            &Float32Array::from([1., 0., 0.].as_slice()),
        )
        .unwrap();
        Reflect::set(
            &short_tint,
            &"highlights".into(),
            &Array::of1(&JsValue::from(entry)),
        )
        .unwrap();
    }
    invalid_packets.push(short_tint.into());
    let nan_tint = frame(&[PROXY], 1.);
    with_highlights(&nan_tint, &[(PROXY, [f32::INFINITY, 0., 0., 1.])]);
    invalid_packets.push(nan_tint.into());
    let nan_matrix = frame(&[PROXY], 1.);
    Reflect::set(
        &nan_matrix,
        &"matrices".into(),
        &Float32Array::from([f32::NAN; 16].as_slice()),
    )
    .unwrap();
    invalid_packets.push(nan_matrix.into());
    for invalid in invalid_packets {
        assert!(renderer.set_live_preview(invalid).is_err());
        assert_eq!(renderer.proxies.len(), 1);
        assert_eq!(proxy_pose_y(&renderer), 6.);
        assert_eq!(proxy_albedo(&renderer), red);
    }

    // An explicit empty proxy set clears proxies; scene poses still apply.
    let packet = frame(&["left/sw"], 4.);
    with_proxies(&packet, &[]);
    renderer.set_live_preview(packet.into()).unwrap();
    assert!(renderer.proxies.is_empty());

    // `null`, `setScene` and `resetView` each clear poses+tints+proxies.
    let upload = |renderer: &mut Renderer| {
        let packet = frame(&[PROXY, "left/sw"], 4.);
        with_proxies(&packet, &[proxy_entry(PROXY, &positions, &normals)]);
        with_highlights(&packet, &[(PROXY, [1., 0., 0., 1.])]);
        renderer.set_live_preview(packet.into()).unwrap();
        assert_eq!(renderer.proxies.len(), 1);
    };
    upload(&mut renderer);
    renderer.set_live_preview(JsValue::NULL).unwrap();
    assert!(renderer.proxies.is_empty() && renderer.live_highlights.is_empty());
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);

    upload(&mut renderer);
    submit(&mut renderer, 2);
    assert!(renderer.proxies.is_empty() && renderer.live_highlights.is_empty());
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);

    upload(&mut renderer);
    renderer.reset_view();
    assert!(renderer.proxies.is_empty() && renderer.live_highlights.is_empty());
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn lazy_edges_shadow_skips_and_handle_updates_preserve_rendering_invariants() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    let scene = Function::new_no_args(
        "return {
            revision: 1, keepCamera: false,
            mechanicalStack: [
                { id: 'plate', z: 4, thickness: 1.5 },
                { id: 'pcb', z: 0, thickness: 1.6 }
            ],
            board: { thickness: 1.6, contours: [{ points: [
                {x:-12,y:-5}, {x:12,y:-5}, {x:12,y:5}, {x:-12,y:5}
            ] }] },
            bodies: [
                {
                    id: 'plate',
                    mesh: { positions: new Float32Array([-6,-3,4, 6,-3,4, 6,3,4, -6,-3,4, 6,3,4, -6,3,4]) }
                },
                {
                    id: 'cad-body',
                    mesh: { positions: new Float32Array([-2,-2,6, 2,-2,6, 0,2,6]) },
                    lines: new Float32Array([-2,-2,6, 2,-2,6])
                }
            ]
        };",
    );
    let make_state = Function::new_with_args(
        "mode, view, explodeAmount, hidden",
        "return { mode, view, explodeAmount, hidden, sectionPlane: 'YZ', sectionPosition: 0 };",
    );
    let set_state =
        |renderer: &mut Renderer, mode: &str, view: &str, explode: f64, hidden: &[&str]| {
            let hidden_js: Array = hidden.iter().map(|h| JsValue::from_str(h)).collect();
            let state = make_state
                .call4(
                    &JsValue::NULL,
                    &JsValue::from_str(mode),
                    &JsValue::from_str(view),
                    &explode.into(),
                    &hidden_js,
                )
                .unwrap();
            renderer.set_state(state).unwrap();
        };

    renderer.resize(400, 240);
    set_state(&mut renderer, "shaded", "assembled", 1.0, &[]);
    assert!(
        renderer
            .set_scene(scene.call0(&JsValue::NULL).unwrap())
            .unwrap()
    );

    // Shaded mode skips feature_edges for meshes without explicit CAD lines.
    let plate = renderer.objects.iter().find(|o| o.id == "plate").unwrap();
    assert!(plate.edges.is_none());
    assert!(plate.edges_pending);
    assert!(plate.local_aabb.is_some());
    let cad = renderer
        .objects
        .iter()
        .find(|o| o.id == "cad-body")
        .unwrap();
    assert!(cad.edges.is_none());
    assert!(!cad.edges_pending);
    assert_eq!(renderer.ground.shadow_rebuilds, 1);
    assert!(renderer.section_clip.is_none());

    // Switching to hybrid builds edges lazily once and caches them across mode switches.
    set_state(&mut renderer, "hybrid", "assembled", 1.0, &[]);
    let plate = renderer.objects.iter().find(|o| o.id == "plate").unwrap();
    assert!(plate.edges.is_some());
    assert!(!plate.edges_pending);
    let cad = renderer
        .objects
        .iter()
        .find(|o| o.id == "cad-body")
        .unwrap();
    assert!(cad.edges.is_none());
    set_state(&mut renderer, "shaded", "assembled", 1.0, &[]);
    set_state(&mut renderer, "wireframe", "assembled", 1.0, &[]);
    let plate = renderer.objects.iter().find(|o| o.id == "plate").unwrap();
    assert!(plate.edges.is_some());
    assert!(!plate.edges_pending);

    // Exploded slider ticks must not rebuild contact shadow.
    set_state(&mut renderer, "shaded", "exploded", 0.5, &[]);
    set_state(&mut renderer, "shaded", "exploded", 1.0, &[]);
    set_state(&mut renderer, "shaded", "exploded", 1.5, &[]);
    assert_eq!(renderer.ground.shadow_rebuilds, 1);

    // Section view computes section_clip and skips contact shadow rebuilds even when layers change.
    set_state(&mut renderer, "shaded", "section", 1.0, &["cad-body"]);
    assert!(renderer.section_clip.is_some());
    assert_eq!(renderer.ground.shadow_rebuilds, 1);

    // Leaving section view clears section_clip and rebuilds contact shadow for the changed casters.
    set_state(&mut renderer, "shaded", "assembled", 1.0, &["cad-body"]);
    assert!(renderer.section_clip.is_none());
    assert_eq!(renderer.ground.shadow_rebuilds, 2);

    // setHandles updates handles in isolation without rebuilding shadows, and handles keep pick priority.
    renderer.view("top");
    let handles = Function::new_no_args(
        "return [{
            id: 'gasket-handle:h1',
            at: { x: 0, y: 0 },
            tangent: { x: 1, y: 0 },
            normal: { x: 0, y: 1 },
            length: 4,
            z: 0.5,
            invalid: true
        }];",
    );
    assert_eq!(
        renderer
            .set_handles(handles.call0(&JsValue::NULL).unwrap())
            .unwrap(),
        1
    );
    assert_eq!(renderer.ground.shadow_rebuilds, 2);
    assert_eq!(
        renderer.handles[0].object.material.physical.albedo,
        Srgba::new(230, 31, 26, 255)
    );
    let center = renderer.project_points(&[0.0, 0.0, 4.0]).to_vec();
    assert_eq!(center[2], 1.0);
    assert_eq!(
        renderer.pick(center[0], center[1]).as_deref(),
        Some("gasket-handle:h1")
    );
    renderer.dispose();
}

#[wasm_bindgen_test]
fn body_identity_upload_matches_the_matrix_path() {
    let mesh = || MeshInput {
        positions: vec![0., 0., 1., 2., 0., 1., 0., 2., 1.],
        normals: [0., 0., 1.].repeat(3),
        colors: None,
        geometry_hash: None,
    };
    let make_body = || BodyInput {
        id: "bottom".into(),
        mesh: mesh(),
        lines: Some(vec![0., 0., 1., 2., 0., 1.]),
        ..BodyInput::default()
    };
    let stack = [
        StackLayerInput {
            id: "bottom".into(),
            z: 0.0,
            thickness: 1.0,
        },
        StackLayerInput {
            id: "pcb".into(),
            z: 2.0,
            thickness: 1.0,
        },
    ];
    let assembled = scene::build_body_object(make_body(), "dark", "assembled", "", &[], &stack)
        .unwrap()
        .unwrap();
    let exploded = scene::build_body_object(make_body(), "dark", "exploded", "", &[], &stack)
        .unwrap()
        .unwrap();
    let bits = |point: &Vec3| [point.x, point.y, point.z].map(f32::to_bits);
    for (assembled, exploded) in mesh_positions(&assembled.mesh)
        .iter()
        .chain(&assembled.lines)
        .zip(mesh_positions(&exploded.mesh).iter().chain(&exploded.lines))
    {
        assert_eq!(bits(assembled), bits(&(*exploded + Vec3::new(0., 0., 12.))));
    }
    assert_eq!(
        assembled
            .mesh
            .normals
            .as_ref()
            .unwrap()
            .iter()
            .map(bits)
            .collect::<Vec<_>>(),
        exploded
            .mesh
            .normals
            .as_ref()
            .unwrap()
            .iter()
            .map(bits)
            .collect::<Vec<_>>(),
    );
}

#[wasm_bindgen_test]
fn body_patch_is_atomic_and_retains_base_uploads_and_camera() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    let packet = Function::new_no_args(
        "const mesh = { positions: new Float32Array([0,0,2, 4,0,2, 0,4,2]) };
         const stack = [{id:'pcb',z:0,thickness:1.6},{id:'plate',z:3,thickness:1}];
         return {
            scene: {
                revision: 10, kind: 'assembly', view: 'assembled',
                mechanicalStack: stack, board: {
                    thickness: 1.6,
                    contours: [{points:[{x:0,y:0},{x:10,y:0},{x:10,y:10},{x:0,y:10}]}],
                    models: [{id:'socket',reference:'U1',scale:{x:1,y:1,z:1}}],
                },
                models: [{id:'socket',mesh}],
                bodies: [{id:'plate',mesh},{id:'old',mesh:{
                    positions: new Float32Array([-60,0,2, -56,0,2, -60,4,2]),
                }}],
            },
            withLines: {revision: 12, upsertBodies: [{id:'plate', mesh,
                lines:new Float32Array([0,0,2, 4,0,2])}]},
            withoutLines: {revision: 13, upsertBodies: [{id:'plate', mesh}]},
            colorOnly: {revision: 14, upsertBodies: [{id:'plate', mesh, color:'#123456'}]},
            stale: {revision: 9, removeIds: ['plate']},
            invalid: {
                revision: 11, removeIds: ['old'],
                upsertBodies: [{id:'new',mesh},{id:'bad',mesh:{positions:[1,2,3]}}],
            },
            patch: {
                revision: 11, view:'assembled', removeIds: ['old','pcb','U1'],
                mechanicalStack: [...stack, {id:'top',z:7,thickness:2}],
                upsertBodies: [{id:'plate',mesh}, {id:'new',mesh:{
                    positions: new Float32Array([100,0,2, 104,0,2, 100,4,2]),
                }}],
            },
         };",
    )
    .call0(&JsValue::NULL)
    .unwrap();
    let get = |field: &str| Reflect::get(&packet, &field.into()).unwrap();
    assert!(renderer.set_scene(get("scene")).unwrap());
    renderer.view("top");
    renderer.state.mode = "hybrid".into();
    renderer.apply_state();
    assert!(
        renderer
            .objects
            .iter()
            .filter(|item| ["pcb", "U1", "plate"].contains(&item.id.as_str()))
            .all(|item| item.edges.is_some() && !item.edges_pending)
    );
    renderer.state.mode = "shaded".into();
    let camera = (
        renderer.yaw,
        renderer.pitch,
        renderer.target,
        renderer.distance,
    );
    let retained_min_x = renderer
        .objects
        .iter()
        .filter(|item| item.id != "old")
        .filter_map(|item| item.local_aabb.map(|(low, _)| low.x))
        .fold(f32::INFINITY, f32::min);

    assert!(!renderer.patch_bodies(get("stale")).unwrap());
    assert!(renderer.patch_bodies(get("invalid")).is_err());
    assert_eq!(renderer.revision, 10);
    assert!(renderer.objects.iter().any(|item| item.id == "old"));
    assert!(!renderer.objects.iter().any(|item| item.id == "new"));

    assert!(renderer.patch_bodies(get("patch")).unwrap());
    let object = |id| renderer.objects.iter().find(|item| item.id == id);
    assert!(object("old").is_none());
    assert_eq!(object("new").unwrap().local_aabb.unwrap().1.x, 104.0);
    assert_eq!(renderer.bounds_center.x, (retained_min_x + 104.0) / 2.0);
    for (id, explode) in [("pcb", -24.0), ("U1", -24.0), ("plate", -12.0)] {
        let item = object(id).unwrap();
        // Edges are generated only in hybrid mode and survive on reused uploads.
        assert!(item.edges.is_some());
        assert_eq!(item.explode, explode);
    }
    assert_eq!(
        camera,
        (
            renderer.yaw,
            renderer.pitch,
            renderer.target,
            renderer.distance
        )
    );
    renderer.state.mode = "hybrid".into();
    renderer.apply_state();
    assert!(renderer.patch_bodies(get("withLines")).unwrap());
    let plate = renderer.objects.iter().find(|o| o.id == "plate").unwrap();
    assert!(plate.lines.is_some() && plate.edges.is_none());
    assert!(renderer.patch_bodies(get("withoutLines")).unwrap());
    let plate = renderer.objects.iter().find(|o| o.id == "plate").unwrap();
    assert!(plate.lines.is_none() && plate.edges.is_some());
    let triangles = plate.triangles().as_ptr();
    assert!(renderer.patch_bodies(get("colorOnly")).unwrap());
    let plate = renderer.objects.iter().find(|o| o.id == "plate").unwrap();
    assert_eq!(plate.triangles().as_ptr(), triangles);
    assert_eq!(plate.base_color, Srgba::new(0x12, 0x34, 0x56, 255));
    renderer.dispose();
}

#[wasm_bindgen_test]
fn pcb_z_shift_patch_moves_models_and_module_bodies_with_the_board() {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    let mut renderer = Renderer::new(canvas).unwrap();
    let packet = Function::new_no_args(
        "const mesh = { positions: new Float32Array([0,0,0, 2,0,0, 0,2,1]) };
         const stack = [{id:'pcb',z:0,thickness:1.6},{id:'plate',z:3,thickness:1}];
         const scene = (revision, mechanicalStack, bodies) => ({
            revision, kind: 'assembly', view: 'assembled', keepCamera: true,
            mechanicalStack, bodies,
            board: {
                thickness: 1.6,
                contours: [{points:[{x:0,y:0},{x:10,y:0},{x:10,y:10},{x:0,y:10}]}],
                models: [{id:'socket',reference:'U1',scale:{x:1,y:1,z:1},
                    pose:{at:{x:2,y:3},rotation:90}}],
            },
            models: [{id:'socket', mesh, lines: new Float32Array([0,0,0, 2,0,0])}],
            moduleBodies: [{id:'mcu', z: 1.6, thickness: 1,
                contours: [{points:[{x:4,y:4},{x:8,y:4},{x:8,y:8},{x:4,y:8}]}]}],
         });
         return {
            empty: scene(1, [], []),
            patch: {revision: 2, view: 'assembled', mechanicalStack: stack,
                upsertBodies: [{id:'plate', mesh}]},
            full: scene(3, stack, [{id:'plate', mesh}]),
         };",
    )
    .call0(&JsValue::NULL)
    .unwrap();
    let get = |field: &str| Reflect::get(&packet, &field.into()).unwrap();
    let placed = ["pcb", "pcb-selection", "U1", "mcu"];
    // First rendered vertex of each board-placed object, in world space.
    let world_vertices = |renderer: &Renderer| {
        placed
            .iter()
            .map(|id| {
                let item = renderer.objects.iter().find(|o| o.id == *id).unwrap();
                assert!(item.pcb_placed, "{id}");
                (item.world_transform() * item.triangles()[0][0].extend(1.)).truncate()
            })
            .collect::<Vec<_>>()
    };
    assert!(renderer.set_scene(get("empty")).unwrap());
    renderer.state.mode = "hybrid".into();
    renderer.apply_state();
    let before = world_vertices(&renderer);

    assert!(renderer.patch_bodies(get("patch")).unwrap());
    let patched = world_vertices(&renderer);
    for ((id, before), after) in placed.iter().zip(&before).zip(&patched) {
        assert_eq!((after.x, after.y), (before.x, before.y), "{id}");
        assert!(
            (after.z - (before.z - 1.6)).abs() < 1e-5,
            "{id}: {before:?} -> {after:?}"
        );
    }
    for item in renderer.objects.iter().filter(|o| o.pcb_placed) {
        // Edges, CAD lines and the mesh share the shifted placement.
        let transform = item.object.geometry.transformation();
        assert_eq!(transform.w.z, item.world_transform().w.z, "{}", item.id);
        if let Some(edges) = &item.edges {
            assert_eq!(edges.geometry.transformation(), transform, "{}", item.id);
        }
        if let Some(lines) = &item.lines {
            assert_eq!(lines.geometry.transformation, transform, "{}", item.id);
        }
    }
    assert!(
        renderer
            .objects
            .iter()
            .find(|o| o.id == "U1")
            .is_some_and(|o| o.edges.is_none() && o.lines.is_some())
    );
    assert!(
        renderer
            .objects
            .iter()
            .find(|o| o.id == "mcu")
            .is_some_and(|o| o.edges.is_some())
    );

    // The patched placement equals a full rebuild with the populated stack.
    assert!(renderer.set_scene(get("full")).unwrap());
    let rebuilt = world_vertices(&renderer);
    for ((id, patched), rebuilt) in placed.iter().zip(&patched).zip(&rebuilt) {
        assert!(
            (*patched - *rebuilt).magnitude() < 1e-5,
            "{id}: {patched:?} vs {rebuilt:?}"
        );
    }
    renderer.dispose();
}
#[wasm_bindgen_test]
fn scene_packet_preserves_point_arrays_defaults_and_numeric_validation() {
    let packet = Function::new_no_args(
        "return {board: {
            contours: [{points: [{x: 1.25, y: -0}, {x: -3, y: 4}]}],
            surfaces: [{points: [{x: 12}, {y: 4}], layer: 'F.Cu'}],
            holes: [[{x: 5, y: 6}], [], [{x: -7, y: 8}]]
        }};",
    )
    .call0(&JsValue::NULL)
    .unwrap();
    let input: SceneInput = serde_wasm_bindgen::from_value(packet).unwrap();
    let board = input.board.unwrap();
    assert_eq!(board.contours[0].points, [[1.25, -0.0], [-3.0, 4.0]]);
    assert_eq!(
        board.contours[0].points[0][1].to_bits(),
        (-0.0_f32).to_bits()
    );
    assert_eq!(board.surfaces[0].points, [[12.0, 0.0], [0.0, 4.0]]);
    assert_eq!(board.holes, [vec![[5.0, 6.0]], vec![], vec![[-7.0, 8.0]]]);

    let malformed =
        Function::new_no_args("return {board: {surfaces: [{points: [{x: '12', y: 4}]}]}};")
            .call0(&JsValue::NULL)
            .unwrap();
    assert!(serde_wasm_bindgen::from_value::<SceneInput>(malformed).is_err());
}
