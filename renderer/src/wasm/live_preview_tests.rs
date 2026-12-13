use super::*;
use js_sys::Array;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

const UNIT_TRI: [f32; 9] = [-1., -1., 0., 1., -1., 0., 0., 1., 0.];
const UNIT_NORMALS: [f32; 9] = [0., 0., 1., 0., 0., 1., 0., 0., 1.];
const UNIT_LINE: [f32; 6] = [-1., -1., 0., 1., -1., 0.];

fn new_renderer() -> Renderer {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    Renderer::new(canvas).unwrap()
}

fn js_set(target: &Object, key: &str, value: &JsValue) {
    Reflect::set(target, &key.into(), value).unwrap();
}

fn js_obj<const N: usize>(entries: [(&str, JsValue); N]) -> Object {
    let obj = Object::new();
    for (key, value) in entries {
        js_set(&obj, key, &value);
    }
    obj
}

fn js_arr(items: impl IntoIterator<Item = JsValue>) -> Array {
    items.into_iter().collect()
}

fn js_point(x: f64, y: f64) -> JsValue {
    js_obj([("x", x.into()), ("y", y.into())]).into()
}

fn js_vec3(x: f64, y: f64, z: f64) -> JsValue {
    js_obj([("x", x.into()), ("y", y.into()), ("z", z.into())]).into()
}

fn js_contour(points: &[(f64, f64)]) -> JsValue {
    let list = js_arr(points.iter().map(|&(x, y)| js_point(x, y)));
    js_obj([("points", list.into())]).into()
}

fn js_rect_board(thickness: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> Object {
    let contour = js_contour(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    js_obj([
        ("thickness", thickness.into()),
        ("contours", js_arr([contour]).into()),
    ])
}

fn js_mesh(positions: &[f32], normals: Option<&[f32]>) -> JsValue {
    let mesh = js_obj([("positions", Float32Array::from(positions).into())]);
    if let Some(normals) = normals {
        js_set(&mesh, "normals", &Float32Array::from(normals).into());
    }
    mesh.into()
}

fn js_mesh_entry(
    id: &str,
    positions: &[f32],
    normals: Option<&[f32]>,
    lines: Option<&[f32]>,
) -> Object {
    let entry = js_obj([
        ("id", JsValue::from_str(id)),
        ("mesh", js_mesh(positions, normals)),
    ]);
    if let Some(lines) = lines {
        js_set(&entry, "lines", &Float32Array::from(lines).into());
    }
    entry
}

fn js_stack(layers: &[(&str, f64, f64)]) -> JsValue {
    js_arr(layers.iter().map(|&(id, z, thickness)| {
        js_obj([
            ("id", JsValue::from_str(id)),
            ("z", z.into()),
            ("thickness", thickness.into()),
        ])
        .into()
    }))
    .into()
}

fn js_translation_matrices(count: usize, dx: f32, dy: f32, dz: f32) -> Vec<f32> {
    [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., dx, dy, dz, 1.,
    ]
    .repeat(count)
}

fn js_frame(ids: &[&str], matrices: &[f32]) -> Object {
    let names = js_arr(ids.iter().map(|id| JsValue::from_str(id)));
    js_obj([
        ("ids", names.into()),
        ("matrices", Float32Array::from(matrices).into()),
    ])
}

fn with_highlights(packet: &Object, entries: &[(&str, &[f32])]) {
    let list = js_arr(entries.iter().map(|&(id, color)| {
        js_obj([
            ("id", JsValue::from_str(id)),
            ("color", Float32Array::from(color).into()),
        ])
        .into()
    }));
    js_set(packet, "highlights", &list.into());
}

fn two_switch_scene(revision: u32) -> JsValue {
    let bodies = js_arr(["left/sw", "right/sw"].iter().enumerate().map(|(i, id)| {
        let x = (i as f32) * 8. - 5.;
        js_mesh_entry(
            id,
            &[x - 1., -1., 3., x + 1., -1., 3., x, 1., 3.],
            None,
            Some(&[x - 1., -1., 3., x + 1., -1., 3.]),
        )
        .into()
    }));
    js_obj([
        ("revision", revision.into()),
        ("keepCamera", JsValue::TRUE),
        ("board", js_rect_board(1.6, -12., -5., 12., 5.).into()),
        ("bodies", bodies.into()),
    ])
    .into()
}

fn setup_two_switch_renderer() -> Renderer {
    let mut renderer = new_renderer();
    assert!(renderer.set_scene(two_switch_scene(1)).unwrap());
    renderer.resize(400, 240);
    renderer.fit();
    renderer.view("top");
    renderer
}

fn pick_at(renderer: &Renderer, x: f32, y: f32) -> String {
    let point = renderer.project_points(&[x, y, 3.]).to_vec();
    assert_eq!(point[2], 1.);
    renderer.pick(point[0], point[1]).unwrap()
}

#[wasm_bindgen_test]
fn retained_models_preserve_order_and_reject_a_missing_or_changed_base() {
    let mut renderer = new_renderer();
    let packet = |step: i32, retain: &str| -> JsValue {
        let ids = if step != 0 {
            ["moving", "stable"]
        } else {
            ["stable", "moving"]
        };
        let board = js_rect_board(1.6, -4., -4., 4. + f64::from(step), 4.);
        let board_models = js_arr(ids.iter().map(|&id| {
            let at = js_point(if id == "moving" { f64::from(step) } else { 1. }, 0.);
            js_obj([
                ("id", JsValue::from_str(id)),
                ("reference", JsValue::from_str("shared-reference")),
                ("scale", js_vec3(1., 1., 1.)),
                ("pose", js_obj([("at", at)]).into()),
            ])
            .into()
        }));
        js_set(&board, "models", &board_models.into());
        let models = js_arr(ids.iter().map(|&id| {
            if id == retain {
                js_obj([("id", JsValue::from_str(id)), ("retain", JsValue::TRUE)]).into()
            } else {
                js_obj([
                    ("id", JsValue::from_str(id)),
                    ("mesh", js_mesh(&UNIT_TRI, Some(&UNIT_NORMALS))),
                    ("lines", Float32Array::from(UNIT_LINE.as_slice()).into()),
                ])
                .into()
            }
        }));
        js_obj([
            ("revision", (step + 1).into()),
            ("keepCamera", JsValue::TRUE),
            ("board", board.into()),
            ("models", models.into()),
        ])
        .into()
    };
    assert!(
        !renderer
            .set_scene_with_retained_models(packet(1, "stable"), 0.0)
            .unwrap()
    );
    assert!(renderer.set_scene(packet(0, "")).unwrap());
    let stable_slot = renderer
        .scene
        .objects
        .iter()
        .position(|object| object.groups.iter().any(|group| group == "stable"))
        .unwrap();
    let triangles = renderer.scene.objects[stable_slot].triangles().as_ptr();
    renderer.scene.objects[stable_slot].pose = Mat4::from_translation(Vec3::unit_z());

    for (base, retained) in [(0.0, "stable"), (1.0, "moving")] {
        assert!(
            !renderer
                .set_scene_with_retained_models(packet(1, retained), base)
                .unwrap()
        );
        assert_eq!(renderer.scene.revision, 1);
        assert_eq!(
            renderer.scene.objects[stable_slot].triangles().as_ptr(),
            triangles
        );
        assert_eq!(renderer.scene.objects[stable_slot].pose.w.z, 1.0);
    }
    assert!(!renderer.set_scene(packet(1, "stable")).unwrap());
    assert!(
        renderer
            .set_scene_with_retained_models(packet(1, "stable"), 1.0)
            .unwrap()
    );
    let models: Vec<_> = renderer
        .scene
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
            .scene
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
    let mut renderer = new_renderer();
    let bottom = js_mesh_entry("bottom", &UNIT_TRI, None, None);
    js_set(
        &bottom,
        "explosionGroup",
        &JsValue::from_str("bottom-shell"),
    );
    let scene: JsValue = js_obj([
        ("revision", 1.into()),
        ("keepCamera", JsValue::TRUE),
        ("board", js_rect_board(1.6, -4., -4., 4., 4.).into()),
        (
            "mechanicalStack",
            js_stack(&[("top-case", 5., 2.), ("bottom", 0., 2.)]),
        ),
        ("bodies", js_arr([bottom.into()]).into()),
    ])
    .into();
    assert!(renderer.set_scene(scene).unwrap());

    let submit = |renderer: &mut Renderer, group: &str| {
        let packet = js_frame(
            &["mount", "gasket"],
            &js_translation_matrices(2, 0., 0., 3.),
        );
        let mount = js_mesh_entry("mount", &UNIT_TRI, None, Some(&UNIT_LINE));
        js_set(&mount, "explosionLayer", &JsValue::from_str("bottom"));
        js_set(&mount, "explosionGroup", &JsValue::from_str("bottom-shell"));
        let gasket = js_mesh_entry("gasket", &UNIT_TRI, None, Some(&UNIT_LINE));
        js_set(&gasket, "explosionGroup", &JsValue::from_str(group));
        js_set(
            &packet,
            "proxies",
            &js_arr([mount.into(), gasket.into()]).into(),
        );
        renderer.set_live_preview(packet.into()).unwrap();
    };
    let set_view = |renderer: &mut Renderer, view: &str, amount: f64| {
        let state = js_obj([
            ("view", JsValue::from_str(view)),
            ("explodeAmount", amount.into()),
        ]);
        renderer.set_state(state.into()).unwrap();
    };
    let assert_lifts = |renderer: &Renderer, mount: f32, gasket: f32| {
        assert_eq!(renderer.live_preview.proxies.len(), 2);
        for (proxy, lift) in renderer.live_preview.proxies.iter().zip([mount, gasket]) {
            assert_eq!(proxy.object.geometry.transformation().w.z, 3.0 + lift);
            assert_eq!(
                proxy.lines.as_ref().unwrap().geometry.transformation.w.z,
                3.0 + lift
            );
        }
        let body = renderer
            .scene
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
    let mut renderer = setup_two_switch_renderer();

    let frame = |ids: &[&str]| -> JsValue {
        js_frame(ids, &js_translation_matrices(ids.len(), 0., 4., 0.)).into()
    };
    let assert_pose = |renderer: &Renderer, id, y| {
        let item = renderer.scene.objects.iter().find(|o| o.id == id).unwrap();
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
    assert_eq!(pick_at(&renderer, -5., 4.), "left/sw");
    assert_eq!(pick_at(&renderer, -5., 0.), "pcb");

    for (x, y) in [(f64::NAN, 0.), (0., f64::INFINITY)] {
        let packet = js_frame(&[], &[]);
        let outline = js_obj([
            (
                "contours",
                js_arr([js_contour(&[(x, y), (1., 0.), (0., 1.)])]).into(),
            ),
            ("keepHoles", JsValue::TRUE),
        ]);
        js_set(&packet, "boardOutline", &outline.into());
        assert!(renderer.set_live_preview(packet.into()).is_err());
        assert_pose(&renderer, "left/sw", 4.);
        assert_eq!(pick_at(&renderer, -5., 4.), "left/sw");
    }

    renderer.set_live_preview(frame(&["right/sw"])).unwrap();
    assert_pose(&renderer, "left/sw", 0.);
    assert_pose(&renderer, "right/sw", 4.);
    assert_eq!(pick_at(&renderer, -5., 0.), "left/sw");
    assert_eq!(pick_at(&renderer, 3., 4.), "right/sw");

    renderer.set_live_preview(JsValue::NULL).unwrap();
    assert_pose(&renderer, "right/sw", 0.);
    assert_eq!(pick_at(&renderer, 3., 0.), "right/sw");

    renderer.set_live_preview(frame(&["left/sw"])).unwrap();
    assert!(renderer.set_scene(two_switch_scene(2)).unwrap()); // Same meshes and ids exercise accept_scene's reuse path.
    assert_pose(&renderer, "left/sw", 0.);
    assert_eq!(pick_at(&renderer, -5., 0.), "left/sw");

    renderer.set_live_preview(frame(&["left/sw"])).unwrap();
    renderer.reset_view();
    assert_pose(&renderer, "left/sw", 0.);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn live_preview_proxies_pose_tint_and_clear_without_touching_picks() {
    let mut renderer = setup_two_switch_renderer();

    let frame =
        |ids: &[&str], y: f32| js_frame(ids, &js_translation_matrices(ids.len(), 0., y, 0.));
    let with_proxies = |packet: &Object, proxies: &[JsValue]| {
        js_set(packet, "proxies", &js_arr(proxies.iter().cloned()).into());
    };
    let albedo_of = |renderer: &Renderer, id: &str| {
        renderer
            .scene
            .objects
            .iter()
            .find(|o| o.id == id)
            .unwrap()
            .object
            .material
            .physical
            .albedo
    };
    let proxy_pose_y = |renderer: &Renderer| renderer.live_preview.proxies[0].pose.w.y;
    let proxy_albedo = |renderer: &Renderer| {
        renderer.live_preview.proxies[0]
            .object
            .material
            .physical
            .albedo
    };

    const PROXY: &str = "live-proxy:mount:m1";
    let positions = [-1., -1., 3., 1., -1., 3., 0., 1., 3.];
    let normals = UNIT_NORMALS;
    let red = Srgba::new(255, 0, 0, 255);
    let amber = Srgba::new(255, 166, 0, 255);
    let base_left = albedo_of(&renderer, "left/sw");
    let base_right = albedo_of(&renderer, "right/sw");
    let valid_proxy = || js_mesh_entry(PROXY, &positions, Some(&normals), None).into();

    // Upload + pose + tint in one frame.
    let packet = frame(&[PROXY, "left/sw"], 4.);
    with_proxies(&packet, &[valid_proxy()]);
    with_highlights(
        &packet,
        &[(PROXY, &[1., 0., 0., 1.]), ("left/sw", &[1., 0.65, 0., 1.])],
    );
    renderer.set_live_preview(packet.into()).unwrap();
    assert_eq!(renderer.live_preview.proxies.len(), 1);
    assert_eq!(proxy_pose_y(&renderer), 4.);
    assert_eq!(proxy_albedo(&renderer), red);
    assert_eq!(albedo_of(&renderer, "left/sw"), amber);
    assert_eq!(albedo_of(&renderer, "right/sw"), base_right);
    assert_eq!(pick_at(&renderer, 0., 4.), "pcb", "proxies never pick");
    assert_eq!(pick_at(&renderer, -5., 4.), "left/sw");

    // Absolute layer height is independent of scene bounds and percentage.
    // Placement dimming must leave both proxy and obstruction tints intact.
    for z in [-3.25, 7.5] {
        renderer
            .set_state(
                js_obj([
                    ("view", "section".into()),
                    ("sectionPlane", "XY".into()),
                    ("sectionZMm", z.into()),
                    ("sectionPosition", 20.into()),
                    ("dimNonSelected", true.into()),
                ])
                .into(),
            )
            .unwrap();
        assert_eq!(renderer.scene.section_clip, Some(Vec4::new(0., 0., 1., z)));
        assert_ne!(albedo_of(&renderer, "right/sw"), base_right);
        assert_eq!(proxy_albedo(&renderer), red);
        assert_eq!(albedo_of(&renderer, "left/sw"), amber);
    }
    renderer.set_state(js_obj([]).into()).unwrap();
    assert_eq!(albedo_of(&renderer, "right/sw"), base_right);
    assert!(renderer.scene.section_clip.is_none());

    // Pose-only frame: proxies retain, highlights clear, unnamed scene resets.
    renderer
        .set_live_preview(frame(&[PROXY], 6.).into())
        .unwrap();
    assert_eq!(
        renderer.live_preview.proxies.len(),
        1,
        "absent proxies retain the upload"
    );
    assert_eq!(proxy_pose_y(&renderer), 6.);
    assert_ne!(proxy_albedo(&renderer), red);
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);
    assert!(renderer.live_preview.live_highlights.is_empty());
    let uploaded_ptr = renderer.live_preview.proxies[0].triangles().as_ptr();

    // Resending the identical mesh reuses the GPU upload (poses/tints only).
    let packet = frame(&[PROXY], 6.);
    with_proxies(&packet, &[valid_proxy()]);
    with_highlights(&packet, &[(PROXY, &[1., 0., 0., 1.])]);
    renderer.set_live_preview(packet.into()).unwrap();
    assert_eq!(
        renderer.live_preview.proxies[0].triangles().as_ptr(),
        uploaded_ptr,
        "unchanged proxy mesh uploads once"
    );
    assert_eq!(proxy_albedo(&renderer), red);

    // Every invalid frame is rejected with the last good state retained.
    let mut invalid_packets: Vec<JsValue> = [
        js_mesh_entry(
            PROXY,
            &[f32::NAN, -1., 3., 1., -1., 3., 0., 1., 3.],
            Some(&normals),
            None,
        ),
        js_mesh_entry(PROXY, &positions, Some(&[0., 0., 1.]), None),
        js_mesh_entry(PROXY, &positions[..6], Some(&normals[..6]), None),
        js_mesh_entry("", &positions, Some(&normals), None),
    ]
    .into_iter()
    .map(|entry| {
        let p = frame(&[PROXY], 1.);
        with_proxies(&p, &[entry.into()]);
        p.into()
    })
    .collect();
    for color in [&[1., 0., 0.][..], &[f32::INFINITY, 0., 0., 1.]] {
        let p = frame(&[PROXY], 1.);
        with_highlights(&p, &[(PROXY, color)]);
        invalid_packets.push(p.into());
    }
    let nan_matrix = frame(&[PROXY], 1.);
    js_set(
        &nan_matrix,
        "matrices",
        &Float32Array::from([f32::NAN; 16].as_slice()).into(),
    );
    invalid_packets.push(nan_matrix.into());
    for invalid in invalid_packets {
        assert!(renderer.set_live_preview(invalid).is_err());
        assert_eq!(renderer.live_preview.proxies.len(), 1);
        assert_eq!(proxy_pose_y(&renderer), 6.);
        assert_eq!(proxy_albedo(&renderer), red);
    }

    // An explicit empty proxy set clears proxies; scene poses still apply.
    let packet = frame(&["left/sw"], 4.);
    with_proxies(&packet, &[]);
    renderer.set_live_preview(packet.into()).unwrap();
    assert!(renderer.live_preview.proxies.is_empty());

    // `null`, `setScene` and `resetView` each clear poses+tints+proxies.
    let upload = |renderer: &mut Renderer| {
        let packet = frame(&[PROXY, "left/sw"], 4.);
        with_proxies(&packet, &[valid_proxy()]);
        with_highlights(&packet, &[(PROXY, &[1., 0., 0., 1.])]);
        renderer.set_live_preview(packet.into()).unwrap();
        assert_eq!(renderer.live_preview.proxies.len(), 1);
    };
    upload(&mut renderer);
    renderer.set_live_preview(JsValue::NULL).unwrap();
    assert!(
        renderer.live_preview.proxies.is_empty()
            && renderer.live_preview.live_highlights.is_empty()
    );
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);

    upload(&mut renderer);
    assert!(renderer.set_scene(two_switch_scene(2)).unwrap());
    assert!(
        renderer.live_preview.proxies.is_empty()
            && renderer.live_preview.live_highlights.is_empty()
    );
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);

    upload(&mut renderer);
    renderer.reset_view();
    assert!(
        renderer.live_preview.proxies.is_empty()
            && renderer.live_preview.live_highlights.is_empty()
    );
    assert_eq!(albedo_of(&renderer, "left/sw"), base_left);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn lazy_edges_shadow_skips_and_handle_updates_preserve_rendering_invariants() {
    let mut renderer = new_renderer();
    let plate = js_mesh_entry(
        "plate",
        &[
            -6., -3., 4., 6., -3., 4., 6., 3., 4., -6., -3., 4., 6., 3., 4., -6., 3., 4.,
        ],
        None,
        None,
    );
    let cad = js_mesh_entry(
        "cad-body",
        &[-2., -2., 6., 2., -2., 6., 0., 2., 6.],
        None,
        Some(&[-2., -2., 6., 2., -2., 6.]),
    );
    let scene: JsValue = js_obj([
        ("revision", 1.into()),
        ("keepCamera", JsValue::FALSE),
        (
            "mechanicalStack",
            js_stack(&[("plate", 4., 1.5), ("pcb", 0., 1.6)]),
        ),
        ("board", js_rect_board(1.6, -12., -5., 12., 5.).into()),
        ("bodies", js_arr([plate.into(), cad.into()]).into()),
    ])
    .into();
    let set_state =
        |renderer: &mut Renderer, mode: &str, view: &str, explode: f64, hidden: &[&str]| {
            let hidden_js = js_arr(hidden.iter().map(|h| JsValue::from_str(h)));
            let state = js_obj([
                ("mode", JsValue::from_str(mode)),
                ("view", JsValue::from_str(view)),
                ("explodeAmount", explode.into()),
                ("hidden", hidden_js.into()),
                ("sectionPlane", JsValue::from_str("YZ")),
                ("sectionPosition", 0.into()),
            ]);
            renderer.set_state(state.into()).unwrap();
        };

    renderer.resize(400, 240);
    set_state(&mut renderer, "shaded", "assembled", 1.0, &[]);
    assert!(renderer.set_scene(scene).unwrap());

    // Shaded mode skips feature_edges for meshes without explicit CAD lines.
    let plate = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert!(plate.edges.is_none());
    assert!(plate.edges_pending);
    assert!(plate.local_aabb.is_some());
    let cad = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "cad-body")
        .unwrap();
    assert!(cad.edges.is_none());
    assert!(!cad.edges_pending);
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 1);
    assert!(renderer.scene.section_clip.is_none());

    // Switching to hybrid builds edges lazily once and caches them across mode switches.
    set_state(&mut renderer, "hybrid", "assembled", 1.0, &[]);
    let plate = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert!(plate.edges.is_some());
    assert!(!plate.edges_pending);
    let cad = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "cad-body")
        .unwrap();
    assert!(cad.edges.is_none());
    set_state(&mut renderer, "shaded", "assembled", 1.0, &[]);
    set_state(&mut renderer, "wireframe", "assembled", 1.0, &[]);
    let plate = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert!(plate.edges.is_some());
    assert!(!plate.edges_pending);

    // Exploded slider ticks must not rebuild contact shadow.
    set_state(&mut renderer, "shaded", "exploded", 0.5, &[]);
    set_state(&mut renderer, "shaded", "exploded", 1.0, &[]);
    set_state(&mut renderer, "shaded", "exploded", 1.5, &[]);
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 1);

    // Section view computes section_clip and skips contact shadow rebuilds even when layers change.
    set_state(&mut renderer, "shaded", "section", 1.0, &["cad-body"]);
    assert!(renderer.scene.section_clip.is_some());
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 1);

    // Leaving section view clears section_clip and rebuilds contact shadow for the changed casters.
    set_state(&mut renderer, "shaded", "assembled", 1.0, &["cad-body"]);
    assert!(renderer.scene.section_clip.is_none());
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 2);

    // setHandles updates handles in isolation without rebuilding shadows, and handles keep pick priority.
    renderer.view("top");
    let handle = js_obj([
        ("id", JsValue::from_str("gasket-handle:h1")),
        ("at", js_point(0., 0.)),
        ("tangent", js_point(1., 0.)),
        ("normal", js_point(0., 1.)),
        ("length", 4.into()),
        ("z", 0.5.into()),
        ("invalid", JsValue::TRUE),
    ]);
    assert_eq!(
        renderer
            .set_handles(js_arr([handle.into()]).into())
            .unwrap(),
        1
    );
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 2);
    assert_eq!(
        renderer.scene.handles[0].object.material.physical.albedo,
        Srgba::new(230, 31, 26, 255)
    );
    let center = renderer.project_points(&[0.0, 0.0, 4.0]).to_vec();
    assert_eq!(center[2], 1.0);
    assert_eq!(
        renderer.pick(center[0], center[1]).as_deref(),
        Some("gasket-handle:h1")
    );
    renderer
        .set_state(
            js_obj([
                ("view", "section".into()),
                ("sectionPlane", "XY".into()),
                ("sectionZMm", (-2.).into()),
                ("dimNonSelected", true.into()),
            ])
            .into(),
        )
        .unwrap();
    assert!(renderer.scene.handles[0].object.material.section.is_none());
    assert_eq!(
        renderer.scene.handles[0].object.material.physical.albedo,
        Srgba::new(230, 31, 26, 255)
    );
    assert_eq!(
        renderer.pick(center[0], center[1]).as_deref(),
        Some("gasket-handle:h1")
    );
    renderer.dispose();
}

#[wasm_bindgen_test]
fn body_identity_upload_matches_the_matrix_path() {
    let mesh = || MeshInput {
        template_id: None,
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
    let mut renderer = new_renderer();
    let tri = [0., 0., 2., 4., 0., 2., 0., 4., 2.];
    let stack = js_stack(&[("pcb", 0., 1.6), ("plate", 3., 1.)]);
    let board = js_rect_board(1.6, 0., 0., 10., 10.);
    let board_model = js_obj([
        ("id", JsValue::from_str("socket")),
        ("reference", JsValue::from_str("U1")),
        ("scale", js_vec3(1., 1., 1.)),
    ]);
    js_set(&board, "models", &js_arr([board_model.into()]).into());

    let scene: JsValue = js_obj([
        ("revision", 10.into()),
        ("kind", JsValue::from_str("assembly")),
        ("view", JsValue::from_str("assembled")),
        ("mechanicalStack", stack),
        ("board", board.into()),
        (
            "models",
            js_arr([js_mesh_entry("socket", &tri, None, None).into()]).into(),
        ),
        (
            "bodies",
            js_arr([
                js_mesh_entry("plate", &tri, None, None).into(),
                js_mesh_entry(
                    "old",
                    &[-60., 0., 2., -56., 0., 2., -60., 4., 2.],
                    None,
                    None,
                )
                .into(),
            ])
            .into(),
        ),
    ])
    .into();

    let patch_packet = |revision: u32, upsert_bodies: Array| -> JsValue {
        js_obj([
            ("revision", revision.into()),
            ("upsertBodies", upsert_bodies.into()),
        ])
        .into()
    };
    let with_lines = patch_packet(
        12,
        js_arr([js_mesh_entry("plate", &tri, None, Some(&[0., 0., 2., 4., 0., 2.])).into()]),
    );
    let without_lines = patch_packet(
        13,
        js_arr([js_mesh_entry("plate", &tri, None, None).into()]),
    );
    let color_plate = js_mesh_entry("plate", &tri, None, None);
    js_set(&color_plate, "color", &JsValue::from_str("#123456"));
    let color_only = patch_packet(14, js_arr([color_plate.into()]));
    let stale: JsValue = js_obj([
        ("revision", 9.into()),
        ("removeIds", js_arr([JsValue::from_str("plate")]).into()),
    ])
    .into();
    let bad_body = js_obj([
        ("id", JsValue::from_str("bad")),
        (
            "mesh",
            js_obj([(
                "positions",
                js_arr([1.0.into(), 2.0.into(), 3.0.into()]).into(),
            )])
            .into(),
        ),
    ]);
    let invalid: JsValue = js_obj([
        ("revision", 11.into()),
        ("removeIds", js_arr([JsValue::from_str("old")]).into()),
        (
            "upsertBodies",
            js_arr([
                js_mesh_entry("new", &tri, None, None).into(),
                bad_body.into(),
            ])
            .into(),
        ),
    ])
    .into();
    let patch: JsValue = js_obj([
        ("revision", 11.into()),
        ("view", JsValue::from_str("assembled")),
        (
            "removeIds",
            js_arr(["old", "pcb", "U1"].map(JsValue::from_str)).into(),
        ),
        (
            "mechanicalStack",
            js_stack(&[("pcb", 0., 1.6), ("plate", 3., 1.), ("top", 7., 2.)]),
        ),
        (
            "upsertBodies",
            js_arr([
                js_mesh_entry("plate", &tri, None, None).into(),
                js_mesh_entry(
                    "new",
                    &[100., 0., 2., 104., 0., 2., 100., 4., 2.],
                    None,
                    None,
                )
                .into(),
            ])
            .into(),
        ),
    ])
    .into();

    assert!(renderer.set_scene(scene).unwrap());
    renderer.view("top");
    renderer.scene.state.mode = "hybrid".into();
    renderer.apply_state();
    assert!(
        renderer
            .scene
            .objects
            .iter()
            .filter(|item| ["pcb", "U1", "plate"].contains(&item.id.as_str()))
            .all(|item| item.edges.is_some() && !item.edges_pending)
    );
    renderer.scene.state.mode = "shaded".into();
    let camera = (
        renderer.camera_rig.yaw,
        renderer.camera_rig.pitch,
        renderer.camera_rig.target,
        renderer.camera_rig.distance,
    );
    let retained_min_x = renderer
        .scene
        .objects
        .iter()
        .filter(|item| item.id != "old")
        .filter_map(|item| item.local_aabb.map(|(low, _)| low.x))
        .fold(f32::INFINITY, f32::min);

    assert!(!renderer.patch_bodies(stale).unwrap());
    assert!(renderer.patch_bodies(invalid).is_err());
    assert_eq!(renderer.scene.revision, 10);
    assert!(renderer.scene.objects.iter().any(|item| item.id == "old"));
    assert!(!renderer.scene.objects.iter().any(|item| item.id == "new"));

    assert!(renderer.patch_bodies(patch).unwrap());
    let object = |id| renderer.scene.objects.iter().find(|item| item.id == id);
    assert!(object("old").is_none());
    assert_eq!(object("new").unwrap().local_aabb.unwrap().1.x, 104.0);
    assert_eq!(
        renderer.camera_rig.bounds_center.x,
        (retained_min_x + 104.0) / 2.0
    );
    for (id, explode) in [("pcb", -24.0), ("U1", -24.0), ("plate", -12.0)] {
        let item = object(id).unwrap();
        // Edges are generated only in hybrid mode and survive on reused uploads.
        assert!(item.edges.is_some());
        assert_eq!(item.explode, explode);
    }
    assert_eq!(
        camera,
        (
            renderer.camera_rig.yaw,
            renderer.camera_rig.pitch,
            renderer.camera_rig.target,
            renderer.camera_rig.distance
        )
    );
    renderer.scene.state.mode = "hybrid".into();
    renderer.apply_state();
    assert!(renderer.patch_bodies(with_lines).unwrap());
    let plate = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert!(plate.lines.is_some() && plate.edges.is_none());
    assert!(renderer.patch_bodies(without_lines).unwrap());
    let plate = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert!(plate.lines.is_none() && plate.edges.is_some());
    let triangles = plate.triangles().as_ptr();
    assert!(renderer.patch_bodies(color_only).unwrap());
    let plate = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert_eq!(plate.triangles().as_ptr(), triangles);
    assert_eq!(plate.base_color, Srgba::new(0x12, 0x34, 0x56, 255));
    renderer.dispose();
}

#[wasm_bindgen_test]
fn pcb_z_shift_patch_moves_models_and_module_bodies_with_the_board() {
    let mut renderer = new_renderer();
    let tri = [0., 0., 0., 2., 0., 0., 0., 2., 1.];
    let stack = &[("pcb", 0., 1.6), ("plate", 3., 1.)];
    let make_scene = |revision: u32, layers: &[(&str, f64, f64)], bodies: Array| -> JsValue {
        let board = js_rect_board(1.6, 0., 0., 10., 10.);
        let pose = js_obj([("at", js_point(2., 3.)), ("rotation", 90.into())]);
        let board_model = js_obj([
            ("id", JsValue::from_str("socket")),
            ("reference", JsValue::from_str("U1")),
            ("scale", js_vec3(1., 1., 1.)),
            ("pose", pose.into()),
        ]);
        js_set(&board, "models", &js_arr([board_model.into()]).into());
        let mcu = js_obj([
            ("id", JsValue::from_str("mcu")),
            ("z", 1.6.into()),
            ("thickness", 1.into()),
            (
                "contours",
                js_arr([js_contour(&[(4., 4.), (8., 4.), (8., 8.), (4., 8.)])]).into(),
            ),
        ]);
        js_obj([
            ("revision", revision.into()),
            ("kind", JsValue::from_str("assembly")),
            ("view", JsValue::from_str("assembled")),
            ("keepCamera", JsValue::TRUE),
            ("mechanicalStack", js_stack(layers)),
            ("bodies", bodies.into()),
            ("board", board.into()),
            (
                "models",
                js_arr([
                    js_mesh_entry("socket", &tri, None, Some(&[0., 0., 0., 2., 0., 0.])).into(),
                ])
                .into(),
            ),
            ("moduleBodies", js_arr([mcu.into()]).into()),
        ])
        .into()
    };
    let empty = make_scene(1, &[], js_arr([]));
    let patch: JsValue = js_obj([
        ("revision", 2.into()),
        ("view", JsValue::from_str("assembled")),
        ("mechanicalStack", js_stack(stack)),
        (
            "upsertBodies",
            js_arr([js_mesh_entry("plate", &tri, None, None).into()]).into(),
        ),
    ])
    .into();
    let full = make_scene(
        3,
        stack,
        js_arr([js_mesh_entry("plate", &tri, None, None).into()]),
    );

    let placed = ["pcb", "pcb-selection", "U1", "mcu"];
    // First rendered vertex of each board-placed object, in world space.
    let world_vertices = |renderer: &Renderer| {
        placed
            .iter()
            .map(|id| {
                let item = renderer.scene.objects.iter().find(|o| o.id == *id).unwrap();
                assert!(item.pcb_placed, "{id}");
                (item.world_transform() * item.triangles()[0][0].extend(1.)).truncate()
            })
            .collect::<Vec<_>>()
    };
    assert!(renderer.set_scene(empty).unwrap());
    renderer.scene.state.mode = "hybrid".into();
    renderer.apply_state();
    let before = world_vertices(&renderer);

    assert!(renderer.patch_bodies(patch).unwrap());
    let patched = world_vertices(&renderer);
    for ((id, before), after) in placed.iter().zip(&before).zip(&patched) {
        assert_eq!((after.x, after.y), (before.x, before.y), "{id}");
        assert!(
            (after.z - (before.z - 1.6)).abs() < 1e-5,
            "{id}: {before:?} -> {after:?}"
        );
    }
    for item in renderer.scene.objects.iter().filter(|o| o.pcb_placed) {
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
            .scene
            .objects
            .iter()
            .find(|o| o.id == "U1")
            .is_some_and(|o| o.edges.is_none() && o.lines.is_some())
    );
    assert!(
        renderer
            .scene
            .objects
            .iter()
            .find(|o| o.id == "mcu")
            .is_some_and(|o| o.edges.is_some())
    );

    // The patched placement equals a full rebuild with the populated stack.
    assert!(renderer.set_scene(full).unwrap());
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
    let surface = js_obj([
        (
            "points",
            js_arr([
                js_obj([("x", 12.0.into())]).into(),
                js_obj([("y", 4.0.into())]).into(),
            ])
            .into(),
        ),
        ("layer", JsValue::from_str("F.Cu")),
    ]);
    let holes = js_arr([
        js_arr([js_point(5.0, 6.0)]).into(),
        js_arr([]).into(),
        js_arr([js_point(-7.0, 8.0)]).into(),
    ]);
    let packet: JsValue = js_obj([(
        "board",
        js_obj([
            (
                "contours",
                js_arr([js_contour(&[(1.25, -0.0), (-3.0, 4.0)])]).into(),
            ),
            ("surfaces", js_arr([surface.into()]).into()),
            ("holes", holes.into()),
        ])
        .into(),
    )])
    .into();
    let input: SceneInput = serde_wasm_bindgen::from_value(packet).unwrap();
    let board = input.board.unwrap();
    assert_eq!(board.contours[0].points, [[1.25, -0.0], [-3.0, 4.0]]);
    assert_eq!(
        board.contours[0].points[0][1].to_bits(),
        (-0.0_f32).to_bits()
    );
    assert_eq!(board.surfaces[0].points, [[12.0, 0.0], [0.0, 4.0]]);
    assert_eq!(board.holes, [vec![[5.0, 6.0]], vec![], vec![[-7.0, 8.0]]]);

    let malformed_point = js_obj([("x", JsValue::from_str("12")), ("y", 4.0.into())]);
    let malformed: JsValue = js_obj([(
        "board",
        js_obj([(
            "surfaces",
            js_arr([js_obj([("points", js_arr([malformed_point.into()]).into())]).into()]).into(),
        )])
        .into(),
    )])
    .into();
    assert!(serde_wasm_bindgen::from_value::<SceneInput>(malformed).is_err());
}

#[wasm_bindgen_test]
fn pcb_board_cache_ignores_theme_while_updating_selection_color() {
    let make_board = || BoardInput {
        thickness: 1.6,
        contours: vec![ContourInput {
            points: vec![[0.0, 0.0], [20.0, 0.0], [20.0, 12.0], [0.0, 12.0]],
            hole: false,
        }],
        ..Default::default()
    };
    let board = make_board();
    assert_eq!(
        scene::board_local_fingerprint(&board, "pcb", "light"),
        scene::board_local_fingerprint(&board, "pcb", "dark"),
        "pcb board_local_fingerprint must ignore theme"
    );
    assert_ne!(
        scene::board_local_fingerprint(&board, "layout", "light"),
        scene::board_local_fingerprint(&board, "layout", "dark"),
        "layout board_local_fingerprint must include theme"
    );

    let light_scene = scene::build_scene(SceneInput {
        revision: 1,
        theme: "light".into(),
        board_style: "pcb".into(),
        board: Some(make_board()),
        ..Default::default()
    })
    .unwrap();
    let cache_len_after_light = scene::board_mesh_cache_len();

    let dark_scene = scene::build_scene(SceneInput {
        revision: 2,
        theme: "dark".into(),
        board_style: "pcb".into(),
        board: Some(make_board()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        scene::board_mesh_cache_len(),
        cache_len_after_light,
        "toggling theme in pcb style must hit BOARD_MESH_CACHE without rebuilding"
    );

    let light_pcb = light_scene
        .objects
        .iter()
        .find(|o| o.id == "pcb")
        .expect("light pcb");
    let dark_pcb = dark_scene
        .objects
        .iter()
        .find(|o| o.id == "pcb")
        .expect("dark pcb");
    assert!(
        Rc::ptr_eq(
            light_pcb.raw_mesh.as_ref().expect("light pcb raw_mesh"),
            dark_pcb.raw_mesh.as_ref().expect("dark pcb raw_mesh"),
        ),
        "cached board_body raw_mesh Rc must be reused across theme toggle"
    );

    let light_sel = light_scene
        .objects
        .iter()
        .find(|o| o.id == "pcb-selection")
        .expect("light pcb-selection");
    let dark_sel = dark_scene
        .objects
        .iter()
        .find(|o| o.id == "pcb-selection")
        .expect("dark pcb-selection");
    assert_eq!(
        light_sel.color,
        scene::srgba(scene::board_selection_color("light"))
    );
    assert_eq!(
        dark_sel.color,
        scene::srgba(scene::board_selection_color("dark"))
    );
    assert_ne!(light_sel.color, dark_sel.color);
    assert!(
        light_sel.cached_fingerprint != dark_sel.cached_fingerprint,
        "selection stroke cached_fingerprint must reflect updated theme color"
    );
}

#[wasm_bindgen_test]
fn prebuilt_board_matches_surface_scene_and_replays_on_a_new_renderer() {
    use boardstudio_board_mesh::{
        BoardContourInput, BoardGeometryInput, BoardMeshKey, BoardSurfaceInput,
        board_input_fingerprint, build_board_local_geometry, encode_board_local_geometry,
    };
    let outline = [[0., 0.], [24., 0.], [24., 12.], [0., 12.]];
    let hole = [[3., 3.], [5., 3.], [5., 5.], [3., 5.]].to_vec();
    let ink = [[8., 3.], [20., 3.]];
    let input = BoardGeometryInput {
        thickness: 1.6,
        contours: &[BoardContourInput {
            points: &outline,
            hole: false,
        }],
        holes: std::slice::from_ref(&hole),
        surfaces: &[BoardSurfaceInput {
            layer: "F.SilkS",
            points: &ink,
            width: 0.18,
            filled: false,
            text: "",
            rotation: 0.0,
            text_size: 0.0,
        }],
    };
    let geometry = build_board_local_geometry(&input, "pcb", "light").unwrap();
    let key = "prebuilt-board-scene-parity";
    let binary = encode_board_local_geometry(
        BoardMeshKey {
            key: key.into(),
            fingerprint: board_input_fingerprint(&input, "pcb", "light"),
        },
        &geometry,
    )
    .unwrap();
    let buffer = js_sys::Uint8Array::from(binary.as_slice()).buffer();
    let scene = |board| {
        js_obj([
            ("revision", 1.into()),
            ("boardStyle", "pcb".into()),
            ("theme", "light".into()),
            ("board", board),
        ])
    };
    let surfaces = js_rect_board(1.6, 0., 0., 24., 12.);
    let ring = |points: &[[f32; 2]]| Float32Array::from(points.as_flattened()).into();
    js_set(&surfaces, "holes", &js_arr([ring(&hole)]).into());
    js_set(
        &surfaces,
        "surfaces",
        &js_arr([js_obj([
            ("layer", "F.SilkS".into()),
            ("width", 0.18.into()),
            ("points", ring(&ink)),
        ])
        .into()])
        .into(),
    );
    let prebuilt = js_rect_board(1.6, 0., 0., 24., 12.);
    js_set(
        &prebuilt,
        "prebuilt",
        &js_obj([("key", key.into()), ("buffer", buffer.clone().into())]).into(),
    );
    let saved = scene(prebuilt.into());
    let mut legacy = new_renderer();
    assert!(legacy.set_scene(scene(surfaces.into()).into()).unwrap());
    let mut worker = new_renderer();
    assert!(worker.set_scene(saved.clone().into()).unwrap());
    let objects = |renderer: &Renderer| {
        renderer
            .scene
            .objects
            .iter()
            .map(|object| {
                (
                    object.id.clone(),
                    object.groups.clone(),
                    (
                        object.fingerprint.geometry,
                        object.fingerprint.attributes,
                        object.fingerprint.material,
                    ),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(objects(&worker), objects(&legacy));
    assert_eq!(&*worker.scene.board_base.as_ref().unwrap().holes, &[hole]);
    let body =
        |object: &&RenderObject| object.id == "pcb" && is_board_body(&object.id, &object.groups);
    let board = worker.scene.objects.iter().find(body).unwrap();
    let Some(edges) = &board.precomputed_edges else {
        panic!("worker board should retain the uploaded edge segments");
    };
    assert_eq!(edges.starts.len(), geometry.feature_edge_starts.len());
    assert_eq!(edges.ends.len(), geometry.feature_edge_ends.len());
    let starts = edges.starts.clone();
    let ends = edges.ends.clone();
    worker
        .set_state(js_obj([("mode", "wireframe".into())]).into())
        .unwrap();
    assert!(
        worker
            .scene
            .objects
            .iter()
            .find(body)
            .unwrap()
            .edges
            .is_some()
    );
    let expected = objects(&worker);
    drop(worker);

    let mut restored = new_renderer();
    assert!(restored.set_scene(saved.into()).unwrap());
    assert_eq!(objects(&restored), expected);
    let board = restored.scene.objects.iter().find(body).unwrap();
    let Some(restored_edges) = &board.precomputed_edges else {
        panic!("restored board should reuse the cached edge segments");
    };
    assert!(Rc::ptr_eq(&starts, &restored_edges.starts));
    assert!(Rc::ptr_eq(&ends, &restored_edges.ends));
    assert_eq!(buffer.byte_length() as usize, binary.len());
}

#[wasm_bindgen_test]
fn slim_mesh_flat_normal_detection_requires_bit_identical_vectors() {
    use super::gpu_mesh::flat_normal;
    let up = Vec3::new(0.0, 0.0, 1.0);
    assert_eq!(flat_normal(&[up, up, up]), Some(up));
    assert_eq!(flat_normal(&[up, Vec3::new(0.0, 0.0, -1.0)]), None);
    assert_eq!(
        flat_normal(&[up, Vec3::new(0.0, 0.0, 1.0 + f32::EPSILON)]),
        None
    );
    assert_eq!(flat_normal(&[]), None);
}

#[wasm_bindgen_test]
fn shadow_triangles_skip_wall_quads_but_keep_every_horizontal_triangle() {
    // A square cap (two triangles) with one wall quad below its first edge.
    let positions = vec![
        Vec3::new(0., 0., 1.),
        Vec3::new(4., 0., 1.),
        Vec3::new(4., 4., 1.),
        Vec3::new(0., 4., 1.),
        Vec3::new(0., 0., 0.),
        Vec3::new(4., 0., 0.),
    ];
    let mesh = CpuMesh {
        positions: Positions::F32(positions),
        indices: Indices::U32(vec![0, 1, 2, 0, 2, 3, 0, 4, 5, 0, 5, 1]),
        ..CpuMesh::default()
    };
    let kept = mesh_triangles_without_walls(&mesh);
    let full = mesh_triangles(&mesh);
    assert_eq!(full.len(), 4);
    assert_eq!(kept, full[..2]);
}

#[wasm_bindgen_test]
fn legend_atlas_preserves_top_down_orientation_across_atlas_rows() {
    let (width, height) = (160_u32, 160_u32);
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    canvas.set_width(width);
    canvas.set_height(height);
    let mut renderer = Renderer::new(canvas).unwrap();
    renderer.resize(width, height);

    // 2x2 cells of 8x8 pixels in top-down canvas order (matching getImageData):
    // - Cell 0 (row 0, col 0; canvas y in 0..8): opaque white in TOP half (rows 1..4).
    // - Cell 2 (row 1, col 0; canvas y in 8..16): opaque white in BOTTOM half (rows 12..15).
    let (atlas_w, atlas_h, cell) = (16_usize, 16_usize, 8_usize);
    let mut rgba = vec![0_u8; atlas_w * atlas_h * 4];
    for y in 1..4 {
        for x in 1..7 {
            let i = (y * atlas_w + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }
    for y in 12..15 {
        for x in 1..7 {
            let i = (y * atlas_w + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }

    let quad = |x0: f32, x1: f32, z: f32| -> [f32; 18] {
        [
            x0, -4., z, x1, -4., z, x1, 4., z, x0, -4., z, x1, 4., z, x0, 4., z,
        ]
    };
    let quad_normals = [0., 0., 1.].repeat(6);
    let body = |id: &str, x0: f32, x1: f32| {
        let entry = js_mesh_entry(id, &quad(x0, x1, 2.0), Some(&quad_normals), None);
        js_set(&entry, "color", &"#f8fafc".into());
        entry.into()
    };

    // Two decal quads 0.05 mm above the roofs. Top edge (+Y = +4) has v = 0,
    // bottom edge (-Y = -4) has v = 1 (matching geometry/legend.rs).
    let decal_positions: [f32; 24] = [
        -10., -4., 2.05, -2., -4., 2.05, -2., 4., 2.05, -10., 4., 2.05, // cap-top (cell 0)
        2., -4., 2.05, 10., -4., 2.05, 10., 4., 2.05, 2., 4., 2.05, // cap-bot (cell 2)
    ];
    let decal_uvs: [f32; 32] = [
        0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 0., 0., 0., 0., 0., 0., // cell 0 (row 0)
        0., 1., 0., 0.5, 1., 1., 0., 0.5, 1., 0., 0., 0.5, 0., 0., 0., 0.5, // cell 2 (row 1)
    ];
    let decal_colors: Vec<f32> = [1., 0., 0., 1.].repeat(8);
    let decal_indices: [u32; 12] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];

    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        ("board", js_rect_board(1.6, -14., -8., 14., 8.).into()),
        (
            "bodies",
            js_arr([
                body("keycap-prism:cap-top", -10., -2.),
                body("keycap-prism:cap-bot", 2., 10.),
            ])
            .into(),
        ),
        (
            "legendAtlas",
            js_obj([
                ("width", (atlas_w as u32).into()),
                ("height", (atlas_h as u32).into()),
                ("cell", (cell as u32).into()),
                ("pixels", js_sys::Uint8Array::from(rgba.as_slice()).into()),
            ])
            .into(),
        ),
        (
            "legendDecals",
            js_obj([
                ("positions", Float32Array::from(&decal_positions[..]).into()),
                ("uvs", Float32Array::from(&decal_uvs[..]).into()),
                ("colors", Float32Array::from(decal_colors.as_slice()).into()),
                (
                    "indices",
                    js_sys::Uint32Array::from(&decal_indices[..]).into(),
                ),
                (
                    "owners",
                    js_arr([
                        js_obj([
                            ("id", "keycap-prism:cap-top".into()),
                            ("vertexCount", 4.into()),
                        ])
                        .into(),
                        js_obj([
                            ("id", "keycap-prism:cap-bot".into()),
                            ("vertexCount", 4.into()),
                        ])
                        .into(),
                    ])
                    .into(),
                ),
            ])
            .into(),
        ),
    ]);

    assert!(renderer.set_scene(scene.into()).unwrap());
    renderer.view("top");
    renderer.render().unwrap();

    let pixels = RenderTarget::screen(&renderer.gpu.context, width, height).read_color::<[u8; 4]>();
    let non_zero = pixels.iter().filter(|p| p[3] > 0).count();
    let sample = |world_x: f32, world_y: f32| -> ([u8; 4], (usize, usize)) {
        let projected = renderer.project_points(&[world_x, world_y, 2.05]);
        assert_eq!(projected.get_index(2), 1.0, "sample point must be visible");
        let px = (projected.get_index(0).round() as i32).clamp(0, width as i32 - 1) as usize;
        let py = (projected.get_index(1).round() as i32).clamp(0, height as i32 - 1) as usize;
        (pixels[py * width as usize + px], (px, py))
    };
    let is_red_ink = |[r, g, b, _]: [u8; 4]| r > 180 && g < 80 && b < 80;

    // cap-top uses cell 0 (inked in top half -> +Y): top red, bottom clean.
    let (p_top, xy_top) = sample(-6.0, 2.0);
    assert!(
        is_red_ink(p_top),
        "cell 0 top half should have red ink: {p_top:?} at {xy_top:?} (non_zero={non_zero}, objects={}, legends={})",
        renderer.scene.objects.len(),
        renderer.scene.legends.is_some(),
    );
    let (p_bot, xy_bot) = sample(-6.0, -2.0);
    assert!(
        !is_red_ink(p_bot),
        "cell 0 bottom half should stay clean: {p_bot:?} at {xy_bot:?}"
    );
    // cap-bot uses cell 2 (row 1, inked in bottom half -> -Y): bottom red, top clean.
    let (p2_top, xy2_top) = sample(6.0, 2.0);
    assert!(
        !is_red_ink(p2_top),
        "cell 2 top half should stay clean: {p2_top:?} at {xy2_top:?}"
    );
    let (p2_bot, xy2_bot) = sample(6.0, -2.0);
    assert!(
        is_red_ink(p2_bot),
        "cell 2 bottom half should have red ink: {p2_bot:?} at {xy2_bot:?}"
    );
}

#[wasm_bindgen_test]
fn invalid_legend_input_does_not_reject_scene_or_body_patch() {
    let mut renderer = new_renderer();
    let bad_atlas = js_obj([
        ("width", 16.into()),
        ("height", 16.into()),
        ("cell", 8.into()),
        ("pixels", js_sys::Uint8Array::new_with_length(4).into()),
    ]);
    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        ("legendAtlas", bad_atlas.clone().into()),
        ("legendDecals", js_obj([]).into()),
    ]);
    assert!(renderer.set_scene(scene.into()).unwrap());
    assert!(renderer.scene.legends.is_none());

    let patch = js_obj([
        ("revision", 2.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        ("legendAtlas", bad_atlas.into()),
        ("legendDecals", js_obj([]).into()),
    ]);
    assert!(renderer.patch_bodies(patch.into()).unwrap());
    assert!(renderer.scene.legends.is_none());
}

#[wasm_bindgen_test]
fn cold_mount_coalesces_empty_set_state_and_noop_updates_without_shadow_rebuilds() {
    let mut renderer = new_renderer();
    renderer.resize(400, 240);

    // Pre-scene setState updates lights/state without building edges or contact shadows.
    let state = js_obj([
        ("theme", "dark".into()),
        ("mode", "shaded".into()),
        ("view", "assembled".into()),
        ("explodeAmount", 1.0.into()),
    ]);
    renderer.set_state(state.clone().into()).unwrap();
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 0);
    assert_eq!(renderer.lighting.ambient.intensity, 0.28);

    // Empty setHandles short-circuits cleanly.
    assert_eq!(renderer.set_handles(js_arr([]).into()).unwrap(), 0);
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 0);

    // Mounting a scene with 12 keycaps + 12 switches batches them and runs 1 shadow rebuild.
    let mut bodies = Vec::new();
    for idx in 0..12 {
        let x = (idx % 4) as f32 * 10.0 - 15.0;
        let y = (idx / 4) as f32 * 10.0 - 10.0;
        let tri = [x - 2., y - 2., 3., x + 2., y - 2., 3., x, y + 2., 3.];
        let cap = js_mesh_entry(
            &format!("keycap-prism:k{idx}"),
            &tri,
            Some(&UNIT_NORMALS),
            None,
        );
        js_set(&cap, "color", &"#f8fafc".into());
        bodies.push(cap.into());
        let sw_tri = [x - 2., y - 2., 2., x + 2., y - 2., 2., x, y + 2., 2.];
        let sw = js_mesh_entry(&format!("k{idx}"), &sw_tri, Some(&UNIT_NORMALS), None);
        js_set(&sw, "name", &format!("SW{idx}").into());
        js_set(&sw, "color", &"#8c98a8".into());
        bodies.push(sw.into());
    }
    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "dark".into()),
        ("view", "assembled".into()),
        (
            "mechanicalStack",
            js_stack(&[("pcb", 0., 1.6), ("plate", 3., 1.)]),
        ),
        ("board", js_rect_board(1.6, -24., -18., 24., 18.).into()),
        ("bodies", js_arr(bodies).into()),
    ]);
    assert!(renderer.set_scene(scene.into()).unwrap());
    assert_eq!(renderer.scene.batches.len(), 2);
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 1);

    // Identical setState is a complete no-op.
    renderer.set_state(state.into()).unwrap();
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 1);

    // A no-op body patch (same revision increment, no upserts/removals) skips shadow rebuild.
    let noop_patch = js_obj([
        ("revision", 2.into()),
        ("theme", "dark".into()),
        ("view", "assembled".into()),
        (
            "mechanicalStack",
            js_stack(&[("pcb", 0., 1.6), ("plate", 3., 1.)]),
        ),
    ]);
    assert!(renderer.patch_bodies(noop_patch.into()).unwrap());
    assert_eq!(renderer.lighting.ground.shadow_rebuilds, 1);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn batched_keycaps_and_switches_preserve_pick_live_preview_explode_section_edges_and_legends() {
    let (width, height) = (320_u32, 240_u32);
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    canvas.set_width(width);
    canvas.set_height(height);
    let mut renderer = Renderer::new(canvas).unwrap();
    renderer.resize(width, height);

    // 16 keys: 8 light keycaps + 8 dark keycaps + 16 switch housings.
    let quad = |cx: f32, cy: f32, z: f32, half: f32| -> [f32; 18] {
        [
            cx - half,
            cy - half,
            z,
            cx + half,
            cy - half,
            z,
            cx + half,
            cy + half,
            z,
            cx - half,
            cy - half,
            z,
            cx + half,
            cy + half,
            z,
            cx - half,
            cy + half,
            z,
        ]
    };
    let quad_normals = [0., 0., 1.].repeat(6);
    let key_center = |idx: usize| -> (f32, f32) {
        (
            (idx % 4) as f32 * 10.0 - 15.0,
            (idx / 4) as f32 * 10.0 - 15.0,
        )
    };
    let mut bodies = Vec::new();
    for idx in 0..16 {
        let (cx, cy) = key_center(idx);
        let cap_color = if idx < 8 { "#f8fafc" } else { "#334155" };
        let cap = js_mesh_entry(
            &format!("keycap-prism:k{idx}"),
            &quad(cx, cy, 4.0, 3.5),
            Some(&quad_normals),
            None,
        );
        js_set(&cap, "color", &cap_color.into());
        bodies.push(cap.into());

        let sw = js_mesh_entry(
            &format!("k{idx}"),
            &quad(cx, cy, 2.5, 3.5),
            Some(&quad_normals),
            None,
        );
        js_set(&sw, "name", &format!("SW{idx}").into());
        js_set(&sw, "color", &"#8c98a8".into());
        bodies.push(sw.into());
    }

    // Add a legend decal on k0 (solid white 8x8 atlas cell with red ink).
    let rgba = vec![255_u8; 8 * 8 * 4];
    let (k0x, k0y) = key_center(0);
    let decal_positions: [f32; 12] = [
        k0x - 3.,
        k0y - 3.,
        4.05,
        k0x + 3.,
        k0y - 3.,
        4.05,
        k0x + 3.,
        k0y + 3.,
        4.05,
        k0x - 3.,
        k0y + 3.,
        4.05,
    ];
    let decal_uvs: [f32; 16] = [
        0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 0., 0., 0., 0., 0., 0.,
    ];
    let decal_colors: Vec<f32> = [1., 0., 0., 1.].repeat(4);
    let decal_indices: [u32; 6] = [0, 1, 2, 0, 2, 3];

    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        (
            "mechanicalStack",
            js_stack(&[("pcb", 0., 1.6), ("plate", 3., 1.)]),
        ),
        ("board", js_rect_board(1.6, -24., -24., 24., 24.).into()),
        ("bodies", js_arr(bodies).into()),
        (
            "legendAtlas",
            js_obj([
                ("width", 8.into()),
                ("height", 8.into()),
                ("cell", 8.into()),
                ("pixels", js_sys::Uint8Array::from(rgba.as_slice()).into()),
            ])
            .into(),
        ),
        (
            "legendDecals",
            js_obj([
                ("positions", Float32Array::from(&decal_positions[..]).into()),
                ("uvs", Float32Array::from(&decal_uvs[..]).into()),
                ("colors", Float32Array::from(decal_colors.as_slice()).into()),
                (
                    "indices",
                    js_sys::Uint32Array::from(&decal_indices[..]).into(),
                ),
                (
                    "owners",
                    js_arr([
                        js_obj([("id", "keycap-prism:k0".into()), ("vertexCount", 4.into())])
                            .into(),
                    ])
                    .into(),
                ),
            ])
            .into(),
        ),
    ]);

    assert!(renderer.set_scene(scene.into()).unwrap());
    // 2 keycap color batches + 1 switch batch = 3 batches (vs 32 individual objects).
    assert_eq!(renderer.scene.batches.len(), 3);
    assert!(
        renderer.scene.objects.len() <= 2,
        "only board/selection should remain unbatched: {}",
        renderer.scene.objects.len()
    );
    renderer.view("top");

    let pick_world = |renderer: &Renderer, x: f32, y: f32, z: f32| {
        let p = renderer.project_points(&[x, y, z]).to_vec();
        assert_eq!(p[2], 1.0);
        renderer.pick(p[0], p[1])
    };
    let (k15x, k15y) = key_center(15);
    assert_eq!(
        pick_world(&renderer, k0x, k0y, 4.0).as_deref(),
        Some("keycap-prism:k0")
    );
    assert_eq!(
        pick_world(&renderer, k15x, k15y, 4.0).as_deref(),
        Some("keycap-prism:k15")
    );

    // Live preview drag + highlight excludes only the moved/tinted keys from batches.
    let frame = js_frame(
        &["keycap-prism:k0"],
        &js_translation_matrices(1, 0., 20., 0.),
    );
    with_highlights(&frame, &[("keycap-prism:k5", &[1., 0., 0., 1.])]);
    renderer.set_live_preview(frame.into()).unwrap();
    let cap_batch_0 = &renderer.scene.batches[0];
    assert_eq!(cap_batch_0.overrides.len(), 2);
    assert_eq!(
        pick_world(&renderer, k0x, k0y, 4.0).as_deref(),
        Some("k0"),
        "moved keycap clears its old spot so switch below picks"
    );
    assert_eq!(
        pick_world(&renderer, k0x, k0y + 20.0, 4.0).as_deref(),
        Some("keycap-prism:k0")
    );

    // Legend follows the dragged keycap live.
    renderer.render().unwrap();
    let pixels = RenderTarget::screen(&renderer.gpu.context, width, height).read_color::<[u8; 4]>();
    let moved_px = renderer.project_points(&[k0x, k0y + 20.0, 4.05]).to_vec();
    assert_eq!(moved_px[2], 1.0);
    let px = (moved_px[0].round() as i32).clamp(0, width as i32 - 1) as usize;
    let py = (moved_px[1].round() as i32).clamp(0, height as i32 - 1) as usize;
    let sample = pixels[py * width as usize + px];
    assert!(
        sample[0] > 180 && sample[1] < 80 && sample[2] < 80,
        "dragged keycap legend should draw red ink at moved pose, got {sample:?}"
    );

    // Clearing live preview drops overrides and restores batch pick.
    renderer.set_live_preview(JsValue::NULL).unwrap();
    assert!(
        renderer
            .scene
            .batches
            .iter()
            .all(|b| b.overrides.is_empty())
    );
    assert_eq!(
        pick_world(&renderer, k0x, k0y, 4.0).as_deref(),
        Some("keycap-prism:k0")
    );

    // Selection on a single batched keycap promotes only that key; group selection keeps 0 overrides.
    renderer
        .set_state(js_obj([("selectedIds", js_arr(["keycap-prism:k3".into()]).into())]).into())
        .unwrap();
    assert_eq!(renderer.scene.batches[0].overrides.len(), 1);
    renderer
        .set_state(js_obj([("selectedIds", js_arr(["Keycaps".into()]).into())]).into())
        .unwrap();
    assert!(
        renderer
            .scene
            .batches
            .iter()
            .all(|b| b.overrides.is_empty())
    );

    // Hiding a single keycap masks it out of the batch without creating an override.
    renderer
        .set_state(js_obj([("hidden", js_arr(["keycap-prism:k0".into()]).into())]).into())
        .unwrap();
    assert!(renderer.scene.batches[0].overrides.is_empty());
    assert_eq!(pick_world(&renderer, k0x, k0y, 4.0).as_deref(), Some("k0"));

    // Hiding the Keycaps group hides keycap batches cleanly and reveals switches.
    renderer
        .set_state(js_obj([("hidden", js_arr(["Keycaps".into()]).into())]).into())
        .unwrap();
    assert_eq!(
        pick_world(&renderer, k15x, k15y, 2.5).as_deref(),
        Some("k15")
    );

    // Hybrid mode builds edges on switch batches while skipping keycap batches; wireframe builds both.
    renderer
        .set_state(js_obj([("mode", "hybrid".into())]).into())
        .unwrap();
    let sw_batch = renderer
        .scene
        .batches
        .iter()
        .find(|b| !b.is_keycap)
        .unwrap();
    assert!(sw_batch.render_object.edges.is_some());
    assert!(
        renderer
            .scene
            .batches
            .iter()
            .filter(|b| b.is_keycap)
            .all(|b| b.render_object.edges.is_none())
    );
    renderer
        .set_state(js_obj([("mode", "wireframe".into())]).into())
        .unwrap();
    assert!(
        renderer
            .scene
            .batches
            .iter()
            .filter(|b| b.is_keycap)
            .all(|b| b.render_object.edges.is_some())
    );

    // Exploded view offsets keycap batches by 12.0 * amount and updates pick.
    renderer
        .set_state(
            js_obj([
                ("mode", "shaded".into()),
                ("view", "exploded".into()),
                ("explodeAmount", 1.0.into()),
            ])
            .into(),
        )
        .unwrap();
    let cap_batch = renderer.scene.batches.iter().find(|b| b.is_keycap).unwrap();
    assert_eq!(
        cap_batch.render_object.object.geometry.transformation().w.z,
        12.0
    );
    assert_eq!(
        pick_world(&renderer, k0x, k0y, 16.0).as_deref(),
        Some("keycap-prism:k0")
    );

    // Section view clips batched keycaps past the section plane.
    renderer
        .set_state(
            js_obj([
                ("view", "section".into()),
                ("sectionPlane", "YZ".into()),
                ("sectionPosition", 0.into()),
            ])
            .into(),
        )
        .unwrap();
    assert!(renderer.scene.section_clip.is_some());
    // k15 is at x = +15 (> 0), so YZ clip at x = 0 clips it.
    assert_ne!(
        pick_world(&renderer, k15x, k15y, 4.0).as_deref(),
        Some("keycap-prism:k15")
    );
    // k0 is at x = -15 (< 0), so it stays pickable.
    assert_eq!(
        pick_world(&renderer, k0x, k0y, 4.0).as_deref(),
        Some("keycap-prism:k0")
    );

    // focusObjects resolves and frames a batched keycap.
    assert!(
        renderer
            .focus_objects(js_arr(["keycap-prism:k4".into()]).into())
            .unwrap()
    );
    assert_eq!(renderer.scene.focused_ids, ["keycap-prism:k4"]);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn batched_loaded_models_support_retained_reuse_lines_and_pcb_z_shift() {
    let mut renderer = new_renderer();
    renderer.resize(400, 240);
    let make_scene = |revision: u32, retain_all_except: Option<usize>, move_x: f64| -> JsValue {
        let board = js_rect_board(1.6, -24., -24., 24., 24.);
        let board_models = js_arr((0..8).map(|i| {
            let x = if retain_all_except == Some(i) {
                move_x
            } else {
                (i as f64) * 5.0 - 17.5
            };
            let pose = js_obj([("at", js_point(x, 0.)), ("rotation", 0.into())]);
            js_obj([
                ("id", JsValue::from_str(&format!("sw:{i}"))),
                ("reference", JsValue::from_str(&format!("SW{i}"))),
                ("scale", js_vec3(1., 1., 1.)),
                ("pose", pose.into()),
            ])
            .into()
        }));
        js_set(&board, "models", &board_models.into());
        let models = js_arr((0..8).map(|i| {
            let id = format!("sw:{i}");
            if retain_all_except.is_some() && retain_all_except != Some(i) {
                js_obj([("id", id.into()), ("retain", JsValue::TRUE)]).into()
            } else {
                js_obj([
                    ("id", id.into()),
                    ("mesh", js_mesh(&UNIT_TRI, Some(&UNIT_NORMALS))),
                    ("lines", Float32Array::from(UNIT_LINE.as_slice()).into()),
                ])
                .into()
            }
        }));
        js_obj([
            ("revision", revision.into()),
            ("keepCamera", JsValue::TRUE),
            ("board", board.into()),
            ("models", models.into()),
        ])
        .into()
    };

    assert!(renderer.set_scene(make_scene(1, None, 0.)).unwrap());
    assert_eq!(renderer.scene.batches.len(), 1);
    assert!(renderer.scene.batches[0].render_object.lines.is_some());
    renderer.view("top");

    // Retain all 8 switches while moving none: entire batch GPU upload is reused.
    let tris_ptr = renderer.scene.batches[0].render_object.triangles().as_ptr();
    assert!(
        renderer
            .set_scene_with_retained_models(make_scene(2, Some(usize::MAX), 0.), 1.0)
            .unwrap()
    );
    assert_eq!(renderer.scene.batches.len(), 1);
    assert_eq!(
        renderer.scene.batches[0].render_object.triangles().as_ptr(),
        tris_ptr
    );

    // Retain 7 switches and move SW0 to x=19.0.
    assert!(
        renderer
            .set_scene_with_retained_models(make_scene(3, Some(0), 19.0), 2.0)
            .unwrap()
    );
    assert_eq!(renderer.scene.batches.len(), 1);
    let p = renderer.project_points(&[19.0, 0.0, 1.6]).to_vec();
    assert_eq!(p[2], 1.0);
    assert_eq!(renderer.pick(p[0], p[1]).as_deref(), Some("SW0"));

    // pcb_z_shift patch shifts pcb_placed batches by -1.6.
    let z_before = renderer.scene.batches[0].base_transform.w.z;
    let patch = js_obj([
        ("revision", 4.into()),
        ("view", "assembled".into()),
        (
            "mechanicalStack",
            js_stack(&[("pcb", 0., 1.6), ("plate", 3., 1.)]),
        ),
    ]);
    assert!(renderer.patch_bodies(patch.into()).unwrap());
    assert!((renderer.scene.batches[0].base_transform.w.z - (z_before - 1.6)).abs() < 1e-5);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn batched_review_invariants_cover_section_pick_ties_reset_view_and_empty_scene() {
    let mut renderer = new_renderer();
    renderer.resize(320, 240);

    let quad = |x0: f32, x1: f32, z: f32| -> [f32; 18] {
        [
            x0, -2., z, x1, -2., z, x1, 2., z, x0, -2., z, x1, 2., z, x0, 2., z,
        ]
    };
    let quad_normals = [0., 0., 1.].repeat(6);
    // 5 batched keycaps; cap0 and cap1 coincide at the exact same quad to test equal-depth pick ties.
    let bodies = js_arr(
        [
            ("keycap-prism:cap0", 0., 4.),
            ("keycap-prism:cap1", 0., 4.),
            ("keycap-prism:cap2", 10., 14.),
            ("keycap-prism:cap3", 20., 24.),
            ("keycap-prism:cap4", 100., 104.),
        ]
        .into_iter()
        .map(|(id, x0, x1)| {
            let entry = js_mesh_entry(id, &quad(x0, x1, 4.0), Some(&quad_normals), None);
            js_set(&entry, "color", &"#e2e8f0".into());
            entry.into()
        }),
    );
    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        ("board", js_rect_board(1.6, -2., -4., 26., 4.).into()),
        ("bodies", bodies.into()),
    ]);
    assert!(renderer.set_scene(scene.into()).unwrap());
    assert_eq!(renderer.scene.batches.len(), 1);
    renderer.view("top");

    // H3: cap0 (order before cap1) wins an equal-depth pick both before and after
    // cap1 is promoted to a live-highlight override.
    let p = renderer.project_points(&[2.0, 0.0, 4.0]).to_vec();
    assert_eq!(
        renderer.pick(p[0], p[1]).as_deref(),
        Some("keycap-prism:cap0")
    );
    let frame = js_frame(&[], &[]);
    with_highlights(&frame, &[("keycap-prism:cap1", &[1., 0., 0., 1.])]);
    renderer.set_live_preview(frame.into()).unwrap();
    assert_eq!(
        renderer.pick(p[0], p[1]).as_deref(),
        Some("keycap-prism:cap0")
    );
    renderer.set_live_preview(JsValue::NULL).unwrap();

    // H2: selecting one batched member via selectedLayer promotes only that member;
    // empty selectedLayer + hiding one member leaves the remaining members batched.
    renderer
        .set_state(js_obj([("selectedLayer", "keycap-prism:cap2".into())]).into())
        .unwrap();
    assert_eq!(renderer.scene.batches[0].overrides.len(), 1);
    assert!(
        renderer.scene.batches[0]
            .overrides
            .values()
            .any(|o| o.id == "keycap-prism:cap2")
    );
    renderer
        .set_state(js_obj([("hidden", js_arr(["keycap-prism:cap4".into()]).into())]).into())
        .unwrap();
    assert!(renderer.scene.batches[0].overrides.is_empty());

    // H1: section plane computes bounds from currently visible batch members,
    // not the previous batch AABB when hiding the outermost member (cap4 at x=100..104).
    renderer
        .set_state(
            js_obj([
                ("view", "section".into()),
                ("sectionPlane", "YZ".into()),
                ("sectionPosition", 0.5.into()),
            ])
            .into(),
        )
        .unwrap();
    let clip_with_cap4 = renderer.scene.section_clip.unwrap().w;
    renderer
        .set_state(
            js_obj([
                ("view", "section".into()),
                ("sectionPlane", "YZ".into()),
                ("sectionPosition", 0.5.into()),
                ("hidden", js_arr(["keycap-prism:cap4".into()]).into()),
            ])
            .into(),
        )
        .unwrap();
    let clip_without_cap4 = renderer.scene.section_clip.unwrap().w;
    assert!(
        clip_without_cap4 < clip_with_cap4 - 20.0,
        "section clip should move immediately when outermost batched member hides: with={clip_with_cap4}, without={clip_without_cap4}"
    );

    // M4: resetView followed by setState({}) refreshes deferred state instead of short-circuiting.
    renderer.reset_view();
    renderer.set_state(js_obj([]).into()).unwrap();
    assert!(renderer.scene.section_clip.is_none());
    assert!(renderer.scene.batches[0].members.iter().all(|m| m.visible));

    // M2: transitioning from a populated scene to an empty scene clears ground shadow state.
    assert!(renderer.lighting.ground.has_scene_shadow());
    let empty_scene = js_obj([("revision", 2.into()), ("theme", "light".into())]);
    assert!(renderer.set_scene(empty_scene.into()).unwrap());
    assert!(!renderer.lighting.ground.has_scene_shadow());
    renderer.dispose();
}

#[wasm_bindgen_test]
fn template_batching_fingerprints_and_per_template_edges_match_inline_and_direct_extraction() {
    // 3D wedge/L-prism with non-coplanar faces so crease edges exist and differ from non-uniform scale.
    #[rustfmt::skip]
    let wedge_positions: Vec<f32> = vec![
        // Bottom (z=0)
        0., 0., 0.,  2., 0., 0.,  2., 1., 0.,
        0., 0., 0.,  2., 1., 0.,  0., 1., 0.,
        // Sloped roof (z=1 at y=0, z=0.4 at y=1) -> ~31 deg crease with vertical walls
        0., 0., 1.,  2., 1., 0.4,  2., 0., 1.,
        0., 0., 1.,  0., 1., 0.4,  2., 1., 0.4,
        // Front wall (y=0)
        0., 0., 0.,  0., 0., 1.,  2., 0., 1.,
        0., 0., 0.,  2., 0., 1.,  2., 0., 0.,
        // Back wall (y=1)
        0., 1., 0.,  2., 1., 0.,  2., 1., 0.4,
        0., 1., 0.,  2., 1., 0.4,  0., 1., 0.4,
        // Left wall (x=0)
        0., 0., 0.,  0., 1., 0.,  0., 1., 0.4,
        0., 0., 0.,  0., 1., 0.4,  0., 0., 1.,
        // Right wall (x=2)
        2., 0., 0.,  2., 0., 1.,  2., 1., 0.4,
        2., 0., 0.,  2., 1., 0.4,  2., 1., 0.,
    ];
    let tri_count = wedge_positions.len() / 9;
    let wedge_normals = {
        let mut n = Vec::with_capacity(wedge_positions.len());
        for tri in wedge_positions.as_chunks::<3>().0.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(Vec3::from);
            let face_n = (b - a).cross(c - a).normalize();
            n.extend_from_slice(&[face_n.x, face_n.y, face_n.z].repeat(3));
        }
        n
    };

    // Canonicalize undirected segment endpoints to integer-quantized tuples for set comparison.
    let canonical_edge_set = |segments: &[[[f32; 3]; 2]]| -> Vec<([i32; 3], [i32; 3])> {
        let q = |p: [f32; 3]| {
            [
                (p[0] * 1000.0).round() as i32,
                (p[1] * 1000.0).round() as i32,
                (p[2] * 1000.0).round() as i32,
            ]
        };
        let mut out: Vec<_> = segments
            .iter()
            .map(|&[a, b]| {
                let (qa, qb) = (q(a), q(b));
                if qa <= qb { (qa, qb) } else { (qb, qa) }
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    };

    // 1. Direct per-template edge-set parity across rigid, mirrored (-1), uniform scale, and non-uniform fallback.
    let tpl = Rc::new(SceneMeshTemplate {
        geometry_hash: 0x1234_5678_9abc_def0,
        attributes_hash: 0x0fed_cba9_8765_4321,
        positions: wedge_positions
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .map(Vec3::from)
            .collect(),
        normals: wedge_normals
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .map(Vec3::from)
            .collect(),
        colors: None,
        lines: Vec::new(),
        has_explicit_normals: true,
        finite_vertices: true,
        local_edges: std::cell::OnceCell::new(),
        gpu_cache: TemplateGpuCache::default(),
    });
    assert_eq!(tpl.positions.len(), tri_count * 3);

    let cases: [(&str, Mat4, bool); 5] = [
        (
            "translation",
            Mat4::from_translation(Vec3::new(10., -5., 2.)),
            true,
        ),
        (
            "rotation_3d",
            Mat4::from_translation(Vec3::new(3., 4., 1.))
                * Mat4::from_angle_z(three_d::degrees(37.0))
                * Mat4::from_angle_x(three_d::degrees(22.0)),
            true,
        ),
        (
            "mirrored_negative_scale",
            Mat4::from_translation(Vec3::new(-4., 2., 0.))
                * Mat4::from_nonuniform_scale(-1.0, 1.0, 1.0),
            true,
        ),
        (
            "uniform_scale_negative",
            Mat4::from_translation(Vec3::new(0., 0., 3.)) * Mat4::from_scale(-2.0),
            true,
        ),
        (
            "nonuniform_scale_fallback",
            Mat4::from_nonuniform_scale(2.0, 1.0, 0.25),
            false,
        ),
    ];

    for (label, transform, expected_angle_preserving) in cases {
        assert_eq!(
            render::is_rigid_or_uniform_scale(transform),
            expected_angle_preserving,
            "{label}"
        );
        let transformed_tris: Vec<[Vec3; 3]> = tpl
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| tri.map(|p| (transform * p.extend(1.0)).truncate()))
            .collect();
        let direct = edge_segments_from_triangles(&transformed_tris);
        if expected_angle_preserving {
            let from_template: Vec<[[f32; 3]; 2]> = tpl
                .local_edges()
                .iter()
                .map(|&[a, b]| {
                    let ta = (transform * Vec3::from(a).extend(1.0)).truncate();
                    let tb = (transform * Vec3::from(b).extend(1.0)).truncate();
                    [[ta.x, ta.y, ta.z], [tb.x, tb.y, tb.z]]
                })
                .collect();
            assert_eq!(
                canonical_edge_set(&from_template),
                canonical_edge_set(&direct),
                "per-template edge set mismatch for {label}"
            );
        }
    }

    // 2. Fingerprinting distinguishes transforms and geometry hashes.
    let make_tpl_obj = |hash: u64, transform: Mat4| {
        let mut obj = scene::empty_object_for_batch_restore();
        let cols: [[f32; 4]; 4] = transform.into();
        let tpl_clone = SceneMeshTemplate {
            geometry_hash: hash,
            attributes_hash: tpl.attributes_hash,
            positions: tpl.positions.clone(),
            normals: tpl.normals.clone(),
            colors: tpl.colors.clone(),
            lines: tpl.lines.clone(),
            has_explicit_normals: tpl.has_explicit_normals,
            finite_vertices: tpl.finite_vertices,
            local_edges: std::cell::OnceCell::new(),
            gpu_cache: TemplateGpuCache::default(),
        };
        obj.template = Some(TemplateInstance {
            template: Rc::new(tpl_clone),
            transform,
            transform_bits: cols.map(|c| c.map(f32::to_bits)),
            has_instance_lines: false,
        });
        obj
    };
    let fp_a = mesh_fingerprint(&make_tpl_obj(
        111,
        Mat4::from_translation(Vec3::new(1., 0., 0.)),
    ));
    let fp_b = mesh_fingerprint(&make_tpl_obj(
        111,
        Mat4::from_translation(Vec3::new(2., 0., 0.)),
    ));
    let fp_c = mesh_fingerprint(&make_tpl_obj(
        222,
        Mat4::from_translation(Vec3::new(1., 0., 0.)),
    ));
    assert_ne!(fp_a.geometry, fp_b.geometry);
    assert_ne!(fp_a.geometry, fp_c.geometry);

    // 3. Full scene packet with `meshTemplates` matches inline-mesh batching and shares `Rc` triangles.
    let build_scene_pkt = |use_templates: bool| -> JsValue {
        let board = js_rect_board(1.6, -30., -30., 30., 30.);
        let board_models = js_arr((0..8).map(|i| {
            let x = (i as f64) * 5.0 - 17.5;
            let rot = (i as f64) * 45.0;
            let sx = if i % 2 == 0 { 1.0 } else { -1.0 };
            js_obj([
                ("id", JsValue::from_str(&format!("sw:{i}"))),
                ("reference", JsValue::from_str(&format!("SW{i}"))),
                ("scale", js_vec3(sx, 1.0, 1.0)),
                (
                    "pose",
                    js_obj([("at", js_point(x, 0.)), ("rotation", rot.into())]).into(),
                ),
            ])
            .into()
        }));
        js_set(&board, "models", &board_models.into());
        let models = js_arr((0..8).map(|i| {
            let id = format!("sw:{i}");
            let mesh = if use_templates {
                js_obj([("templateId", 0.into())]).into()
            } else {
                js_mesh(&wedge_positions, Some(&wedge_normals))
            };
            js_obj([("id", id.into()), ("mesh", mesh)]).into()
        }));
        let scene = js_obj([
            ("revision", 1.into()),
            ("mode", "hybrid".into()),
            ("board", board.into()),
            ("models", models.into()),
        ]);
        if use_templates {
            let tpl_js = js_obj([
                ("id", 0.into()),
                ("geometryHash", JsValue::from(0xfeed_beef_u64)),
                (
                    "positions",
                    Float32Array::from(wedge_positions.as_slice()).into(),
                ),
                (
                    "normals",
                    Float32Array::from(wedge_normals.as_slice()).into(),
                ),
            ]);
            js_set(&scene, "meshTemplates", &js_arr([tpl_js.into()]).into());
        }
        scene.into()
    };

    let mut templated = new_renderer();
    templated.resize(320, 240);
    assert!(templated.set_scene(build_scene_pkt(true)).unwrap());
    templated
        .set_state(js_obj([("mode", "hybrid".into())]).into())
        .unwrap();

    let mut inline = new_renderer();
    inline.resize(320, 240);
    assert!(inline.set_scene(build_scene_pkt(false)).unwrap());
    inline
        .set_state(js_obj([("mode", "hybrid".into())]).into())
        .unwrap();

    assert_eq!(templated.scene.batches.len(), 1);
    assert_eq!(inline.scene.batches.len(), 1);
    assert_eq!(
        templated.scene.batches[0].all_triangles.len(),
        inline.scene.batches[0].all_triangles.len()
    );
    // O(1) Rc sharing: RenderTriangles::Ready points directly to MeshBatch::all_triangles.
    assert_eq!(
        templated.scene.batches[0]
            .render_object
            .triangles()
            .as_ptr(),
        templated.scene.batches[0].all_triangles.as_ptr()
    );
    assert_eq!(
        templated.scene.batches[0].render_object.local_aabb,
        inline.scene.batches[0].render_object.local_aabb
    );
    assert!(templated.scene.batches[0].render_object.edges.is_some());
    assert_eq!(
        canonical_edge_set(
            templated.scene.batches[0]
                .all_edge_segments
                .as_deref()
                .unwrap()
        ),
        canonical_edge_set(
            inline.scene.batches[0]
                .all_edge_segments
                .as_deref()
                .unwrap()
        )
    );
    templated.dispose();
    inline.dispose();
}

#[wasm_bindgen_test]
fn unbatched_template_instances_share_gpu_mesh_edges_and_triangles() {
    // 2 rigid instances + 1 mirrored instance (< MIN_BATCH_MEMBERS = 4 so none batch).
    // Closed tetrahedron with crisp feature edges.
    let v = [
        [0.0_f32, 0.0, 0.0],
        [4.0, 0.0, 0.0],
        [0.0, 4.0, 0.0],
        [0.0, 0.0, 6.0],
    ];
    let tris = [
        [v[0], v[2], v[1]],
        [v[0], v[1], v[3]],
        [v[1], v[2], v[3]],
        [v[2], v[0], v[3]],
    ];
    let mut positions = Vec::with_capacity(tris.len() * 9);
    let mut normals = Vec::with_capacity(tris.len() * 9);
    for [a, b, c] in tris {
        let ab = Vec3::new(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
        let ac = Vec3::new(c[0] - a[0], c[1] - a[1], c[2] - a[2]);
        let n = ab.cross(ac).normalize();
        for p in [a, b, c] {
            positions.extend_from_slice(&p);
            normals.extend_from_slice(&[n.x, n.y, n.z]);
        }
    }
    let board = js_rect_board(1.6, -40., -30., 40., 30.);
    let board_models = js_arr([
        js_obj([
            ("id", "sw:0".into()),
            ("reference", "SW0".into()),
            ("scale", js_vec3(1.0, 1.0, 1.0)),
            (
                "pose",
                js_obj([("at", js_point(-15., 0.)), ("rotation", 0.0.into())]).into(),
            ),
        ])
        .into(),
        js_obj([
            ("id", "sw:1".into()),
            ("reference", "SW1".into()),
            ("scale", js_vec3(1.0, 1.0, 1.0)),
            (
                "pose",
                js_obj([("at", js_point(15., 5.)), ("rotation", 90.0.into())]).into(),
            ),
        ])
        .into(),
        js_obj([
            ("id", "sw:2".into()),
            ("reference", "SW2".into()),
            ("scale", js_vec3(-1.0, 1.0, 1.0)),
            (
                "pose",
                js_obj([("at", js_point(0., -10.)), ("rotation", 0.0.into())]).into(),
            ),
        ])
        .into(),
    ]);
    js_set(&board, "models", &board_models.into());
    let models = js_arr(["sw:0", "sw:1", "sw:2"].map(|id| {
        js_obj([
            ("id", id.into()),
            ("mesh", js_obj([("templateId", 0.into())]).into()),
        ])
        .into()
    }));
    let tpl_js = js_obj([
        ("id", 0.into()),
        ("geometryHash", JsValue::from(0xabcd_ef01_u64)),
        ("positions", Float32Array::from(positions.as_slice()).into()),
        ("normals", Float32Array::from(normals.as_slice()).into()),
    ]);
    let scene = js_obj([
        ("revision", 1.into()),
        ("mode", "hybrid".into()),
        ("board", board.into()),
        ("models", models.into()),
        ("meshTemplates", js_arr([tpl_js.into()]).into()),
    ]);

    let mut renderer = new_renderer();
    renderer.resize(320, 240);
    assert!(renderer.set_scene(scene.into()).unwrap());
    renderer
        .set_state(js_obj([("mode", "hybrid".into())]).into())
        .unwrap();

    assert!(renderer.scene.batches.is_empty());
    let obj = |id: &str| {
        renderer
            .scene
            .objects
            .iter()
            .find(|o| o.id == id)
            .expect(id)
    };
    let sw0 = obj("SW0");
    let sw1 = obj("SW1");
    let sw2 = obj("SW2");

    // Rigid positive instances share GPU mesh, GPU edges, and CPU triangles.
    assert!(
        sw0.object
            .geometry
            .shares_gpu_data_with(&sw1.object.geometry)
    );
    assert_eq!(sw0.triangles().as_ptr(), sw1.triangles().as_ptr());
    let e0 = sw0.edges.as_ref().expect("sw0 edges");
    let e1 = sw1.edges.as_ref().expect("sw1 edges");
    assert!(e0.geometry.shares_gpu_data_with(&e1.geometry));
    assert_ne!(sw0.world_transform(), sw1.world_transform());
    assert!((sw0.world_transform().w.x - (-15.0)).abs() < 1e-4);
    assert!((sw1.world_transform().w.x - 15.0).abs() < 1e-4);
    assert_eq!(sw0.object.geometry.transformation(), sw0.world_transform());
    assert_eq!(e0.geometry.transformation(), sw0.world_transform());

    // Negative-determinant mirrored instance keeps safe fallback identity template_transform.
    assert_eq!(sw2.template_transform, Mat4::identity());
    assert!(
        !sw0.object
            .geometry
            .shares_gpu_data_with(&sw2.object.geometry)
    );

    renderer.dispose();
}

#[wasm_bindgen_test]
fn covered_pick_only_board_stays_unexpanded_and_contact_shadow_matches_unfiltered() {
    // Board at z=0..1.6 with >128 triangles (courtesy of many square cutouts), completely covered
    // by a wider solid bottom slab at z=-2..0, plus a batch of 6 switches above the board with
    // vertical walls and triangles above SHADOW_FALLOFF_CAP.
    let mut holes = Vec::new();
    for i in 0..256 {
        let x = -16.0 + (i % 16) as f32 * 2.0;
        let y = -12.0 + (i / 16) as f32 * 1.5;
        holes.push(
            js_arr([
                js_point(x as f64, y as f64),
                js_point((x + 0.6) as f64, y as f64),
                js_point((x + 0.6) as f64, (y + 0.6) as f64),
                js_point(x as f64, (y + 0.6) as f64),
            ])
            .into(),
        );
    }
    let board = js_rect_board(1.6, -20., -15., 20., 15.);
    js_set(&board, "holes", &js_arr(holes).into());

    // Wide solid bottom slab covering [-25..25, -20..20] at z=-3.0 (below pcb's z=-1.6..0.0).
    let bottom_tris: [f32; 18] = [
        -25., -20., -3., 25., -20., -3., 25., 20., -3., -25., -20., -3., 25., 20., -3., -25., 20.,
        -3.,
    ];
    let bottom_norms = [0., 0., 1.].repeat(6);
    let mut bodies = vec![js_mesh_entry("bottom", &bottom_tris, Some(&bottom_norms), None).into()];
    // 6 batched keycaps with horizontal cap at z=2.0, vertical wall, and triangle above z_cap.
    let high_z = 40.0_f32;
    let mut cap_tris = Vec::new();
    for i in 0..6 {
        let x = -12.0 + (i as f32) * 4.5;
        let tris = [
            // Horizontal cap
            x,
            -2.,
            2.,
            x + 3.,
            -2.,
            2.,
            x + 3.,
            2.,
            2.,
            x,
            -2.,
            2.,
            x + 3.,
            2.,
            2.,
            x,
            2.,
            2.,
            // Vertical wall sharing XY
            x,
            -2.,
            0.,
            x,
            -2.,
            2.,
            x + 3.,
            -2.,
            2.,
            // Above SHADOW_FALLOFF_CAP
            x,
            -2.,
            high_z,
            x + 3.,
            -2.,
            high_z,
            x,
            2.,
            high_z,
        ];
        cap_tris.push(tris);
        let entry = js_mesh_entry(&format!("keycap-prism:k{i}"), &tris, None, None);
        js_set(&entry, "color", &"#e2e8f0".into());
        bodies.push(entry.into());
    }

    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        (
            "mechanicalStack",
            js_stack(&[("bottom", -2.0, 1.0), ("pcb", 0.0, 1.6)]),
        ),
        ("board", board.into()),
        ("bodies", js_arr(bodies).into()),
    ]);

    let mut renderer = new_renderer();
    renderer.resize(320, 240);
    assert!(renderer.set_scene(scene.into()).unwrap());

    // Board body is PickOnly; because bottom covered it, its PickOnly triangles were never expanded!
    let pcb = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "pcb" && is_board_body(&o.id, &o.groups))
        .expect("pcb body");
    assert!(pcb.raw_triangle_count() > 128);
    if let RenderTriangles::PickOnly(_, cell) = &pcb.triangles {
        assert!(
            cell.get().is_none(),
            "covered PickOnly board triangles must stay unexpanded during contact shadow pass"
        );
    }
    assert!(
        pcb.shadow_footprint.borrow().is_none(),
        "covered PickOnly board must not build a shadow_footprint"
    );

    // Compare ground.shadow_grid() bit-for-bit against unfiltered rasterization of all casters.
    let rect = renderer.lighting.ground.shadow_rect();
    let expected_raster = crate::contact_shadow::ShadowRaster::new(-3.0, rect, 128);
    let mut expected_grid = vec![0.0_f32; 128 * 128];
    for obj in renderer
        .visible_objects()
        .filter(|o| o.id != "pcb-selection" && !is_print_layer(&o.groups))
    {
        let pose = obj.world_transform();
        expected_raster.accumulate(
            &mut expected_grid,
            obj.triangles()
                .iter()
                .map(|t| t.map(|p| (pose * p.extend(1.0)).truncate())),
        );
    }
    let _expected_pixels = crate::contact_shadow::finish_shadow(
        &mut expected_grid,
        &mut vec![0.0_f32; 128 * 128],
        128,
    );
    assert!(
        renderer
            .lighting
            .ground
            .shadow_grid()
            .iter()
            .map(|v| v.to_bits())
            .eq(expected_grid.iter().map(|v| v.to_bits())),
        "ground shadow_grid must be bit-identical to unfiltered raster"
    );
    renderer.dispose();
}

#[wasm_bindgen_test]
fn warm_programs_covers_no_shadow_live_preview_section_and_wireframe_without_recompile() {
    let mut renderer = new_renderer();
    renderer.resize(160, 120);
    renderer.warm_programs().unwrap();
    let warmed_count = renderer.gpu.context.programs.read().unwrap().len();
    assert!(warmed_count > 0);

    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        ("mode", "hybrid".into()),
        ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
        (
            "bodies",
            js_arr([js_mesh_entry(
                "plate",
                &[-4., -4., 3., 4., -4., 3., 0., 4., 3.],
                Some(&UNIT_NORMALS),
                None,
            )
            .into()])
            .into(),
        ),
    ]);
    assert!(renderer.set_scene(scene.into()).unwrap());
    renderer.render().unwrap();
    let after_shadowed = renderer.gpu.context.programs.read().unwrap().len();
    assert_eq!(
        after_shadowed, warmed_count,
        "shadowed render compiled extra program"
    );

    // Live preview clears the directional shadow map; no new program should compile.
    let frame = js_frame(&["plate"], &js_translation_matrices(1, 1., 0., 0.));
    renderer.set_live_preview(frame.into()).unwrap();
    renderer.render().unwrap();
    assert_eq!(
        renderer.gpu.context.programs.read().unwrap().len(),
        after_shadowed,
        "live preview must reuse pre-warmed no-shadow programs"
    );
    renderer.set_live_preview(JsValue::NULL).unwrap();

    // Section view & wireframe mode also run without directional shadow maps.
    renderer
        .set_state(js_obj([("view", "section".into()), ("sectionPlane", "YZ".into())]).into())
        .unwrap();
    renderer.render().unwrap();
    assert_eq!(
        renderer.gpu.context.programs.read().unwrap().len(),
        after_shadowed,
        "section view must reuse pre-warmed no-shadow programs"
    );

    renderer
        .set_state(js_obj([("view", "assembled".into()), ("mode", "wireframe".into())]).into())
        .unwrap();
    renderer.render().unwrap();
    assert_eq!(
        renderer.gpu.context.programs.read().unwrap().len(),
        after_shadowed,
        "wireframe mode must reuse pre-warmed no-shadow programs"
    );
    renderer.dispose();
}

#[wasm_bindgen_test]
fn pick_leaves_aabb_missed_and_occluded_pick_only_objects_unexpanded() {
    let mut renderer = new_renderer();
    renderer.resize(320, 240);

    // PCB with silkscreen surface (PickOnly print layer) + board body (PickOnly) + foreground "top" slab
    // covering the left half [-12..0, -6..6] at z=6.0.
    let board = js_rect_board(1.6, -12., -6., 12., 6.);
    let silk = js_obj([
        ("layer", "F.SilkS".into()),
        ("width", 0.2.into()),
        (
            "points",
            Float32Array::from([-10.0_f32, 0.0, 10.0, 0.0].as_slice()).into(),
        ),
    ]);
    js_set(&board, "surfaces", &js_arr([silk.into()]).into());
    let top_tris: [f32; 18] = [
        -12., -6., 6., 0., -6., 6., 0., 6., 6., -12., -6., 6., 0., 6., 6., -12., 6., 6.,
    ];
    let scene = js_obj([
        ("revision", 1.into()),
        ("keepCamera", JsValue::FALSE),
        ("board", board.into()),
        (
            "bodies",
            js_arr([js_mesh_entry("top", &top_tris, None, None).into()]).into(),
        ),
    ]);
    assert!(renderer.set_scene(scene.into()).unwrap());
    renderer.view("top");

    let assert_pick_only_unexpanded = |renderer: &Renderer, msg: &str| {
        for obj in renderer.scene.objects.iter().filter(|o| o.id == "pcb") {
            if let RenderTriangles::PickOnly(_, cell) = &obj.triangles {
                assert!(cell.get().is_none(), "{msg}");
            }
            assert!(obj.pick_chunks.get().is_none(), "{msg}");
        }
    };

    // 1. Ray completely misses all AABBs (far off-board).
    let off_board = renderer.project_points(&[50.0, 50.0, 0.0]).to_vec();
    assert_eq!(renderer.pick(off_board[0], off_board[1]), None);
    assert_pick_only_unexpanded(
        &renderer,
        "AABB-missed PickOnly objects must stay unexpanded",
    );

    // 2. Ray hits foreground "top" at (-6, 0, 6), occluding PCB and print layers behind it.
    let on_top = renderer.project_points(&[-6.0, 0.0, 6.0]).to_vec();
    assert_eq!(renderer.pick(on_top[0], on_top[1]).as_deref(), Some("top"));
    assert_pick_only_unexpanded(&renderer, "occluded PickOnly objects must stay unexpanded");

    // 3. Ray hits exposed PCB at (+6, 3, 1.6).
    let on_pcb = renderer.project_points(&[6.0, 3.0, 1.6]).to_vec();
    assert_eq!(renderer.pick(on_pcb[0], on_pcb[1]).as_deref(), Some("pcb"));
    renderer.dispose();
}

#[wasm_bindgen_test]
fn material_only_update_on_unbatched_vertex_colored_template_keeps_white_albedo() {
    let mut renderer = new_renderer();
    renderer.resize(320, 240);

    let positions: [f32; 9] = [0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 4.0, 0.0];
    let normals: [f32; 9] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
    let colors: [f32; 9] = [0.9, 0.1, 0.1, 0.1, 0.9, 0.1, 0.1, 0.1, 0.9];
    let template = js_obj([
        ("id", 0.into()),
        ("geometryHash", 42_u32.into()),
        ("positions", Float32Array::from(&positions[..]).into()),
        ("normals", Float32Array::from(&normals[..]).into()),
        ("colors", Float32Array::from(&colors[..]).into()),
    ]);
    let make_scene = |color_a: &str, color_b: &str| {
        js_obj([
            ("revision", 1.into()),
            ("keepCamera", JsValue::TRUE),
            ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
            ("meshTemplates", js_arr([template.clone().into()]).into()),
            (
                "bodies",
                js_arr([
                    js_obj([
                        ("id", "part-a".into()),
                        ("color", color_a.into()),
                        ("mesh", js_obj([("templateId", 0.into())]).into()),
                    ])
                    .into(),
                    js_obj([
                        ("id", "part-b".into()),
                        ("color", color_b.into()),
                        ("mesh", js_obj([("templateId", 0.into())]).into()),
                    ])
                    .into(),
                ])
                .into(),
            ),
        ])
    };

    // Distinct colors keep both templated bodies unbatched alongside the board.
    assert!(
        renderer
            .set_scene(make_scene("#ff0000", "#00ff00").into())
            .unwrap()
    );
    let part_a_initial = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "part-a")
        .unwrap();
    assert_eq!(part_a_initial.base_color, Srgba::WHITE);

    // Material-only update reuses the uploaded GPU mesh without materializing
    // `item.mesh.colors`; vertex-colored templates must retain white albedo.
    assert!(
        renderer
            .set_scene(make_scene("#112233", "#00ff00").into())
            .unwrap()
    );
    let part_a = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "part-a")
        .unwrap();
    assert_eq!(part_a.base_color, Srgba::WHITE);
    assert_eq!(part_a.object.material.physical.albedo, Srgba::WHITE);
    renderer.dispose();
}

#[wasm_bindgen_test]
fn reset_warm_scene_clears_synthetic_ground_state() {
    let mut renderer = new_renderer();
    renderer.resize(320, 240);
    renderer.warm_programs().unwrap();
    assert!(
        !renderer.lighting.ground.has_scene_shadow(),
        "warm_programs reset must clear synthetic ground placement and shadow keys"
    );
    renderer.dispose();
}

#[wasm_bindgen_test]
fn body_input_precomputed_edges_skip_triangle_extraction_transform_in_exploded_and_validate() {
    let mut renderer = new_renderer();
    renderer.resize(320, 240);

    let plate_tris: [f32; 18] = [
        -5., -5., 1., 5., -5., 1., 5., 5., 1., -5., -5., 1., 5., 5., 1., -5., 5., 1.,
    ];
    let plate_norms = [0., 0., 1.].repeat(6);
    let edge_starts: [f32; 6] = [-5., -5., 1., 5., -5., 1.];
    let edge_ends: [f32; 6] = [5., -5., 1., 5., 5., 1.];

    let plate = js_mesh_entry("plate", &plate_tris, Some(&plate_norms), None);
    js_set(
        &plate,
        "edgeStarts",
        &Float32Array::from(&edge_starts[..]).into(),
    );
    js_set(
        &plate,
        "edgeEnds",
        &Float32Array::from(&edge_ends[..]).into(),
    );

    // An edge extending outside the mesh AABB must expand the EdgeInstances AABB.
    let extended_starts: [f32; 3] = [-5., -5., 1.];
    let extended_ends: [f32; 3] = [25., 5., 1.];
    let extended_body = js_mesh_entry("extended", &plate_tris, Some(&plate_norms), None);
    js_set(
        &extended_body,
        "edgeStarts",
        &Float32Array::from(&extended_starts[..]).into(),
    );
    js_set(
        &extended_body,
        "edgeEnds",
        &Float32Array::from(&extended_ends[..]).into(),
    );

    // A body with both CAD `lines` and empty `edgeStarts`/`edgeEnds` keeps `edges_pending = false`.
    let lined = js_mesh_entry("top-case", &plate_tris, Some(&plate_norms), None);
    js_set(
        &lined,
        "lines",
        &Float32Array::from(&edge_starts[..]).into(),
    );
    js_set(&lined, "edgeStarts", &Float32Array::from(&[][..]).into());
    js_set(&lined, "edgeEnds", &Float32Array::from(&[][..]).into());

    // A body with empty `edgeStarts`/`edgeEnds` and no `lines` skips fallback triangle extraction.
    let empty_edges_body = js_mesh_entry("foam", &plate_tris, Some(&plate_norms), None);
    js_set(
        &empty_edges_body,
        "edgeStarts",
        &Float32Array::from(&[][..]).into(),
    );
    js_set(
        &empty_edges_body,
        "edgeEnds",
        &Float32Array::from(&[][..]).into(),
    );

    let board = js_rect_board(1.6, -10., -10., 10., 10.);
    let make_stack = || {
        js_stack(&[
            ("pcb", 0.0, 1.6),
            ("plate", 2.0, 1.5),
            ("top-case", 4.0, 2.0),
        ])
    };
    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "exploded".into()),
        ("mechanicalStack", make_stack()),
        ("board", board.into()),
        (
            "bodies",
            js_arr([
                plate.into(),
                extended_body.into(),
                lined.into(),
                empty_edges_body.into(),
            ])
            .into(),
        ),
    ]);
    renderer
        .set_state(
            js_obj([
                ("theme", "light".into()),
                ("view", "exploded".into()),
                ("mode", "wireframe".into()),
            ])
            .into(),
        )
        .unwrap();
    assert!(renderer.set_scene(scene.into()).unwrap());

    let plate_obj = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    if let RenderTriangles::PickOnly(_, cell) = &plate_obj.triangles {
        assert!(
            cell.get().is_none(),
            "BodyInput with edgeStarts/edgeEnds must stay PickOnly and unexpanded"
        );
    } else {
        panic!("BodyInput with edgeStarts/edgeEnds must use RenderTriangles::PickOnly");
    }
    assert!(
        plate_obj.edges.is_some(),
        "wireframe mode must upload EdgeInstances from precomputed split buffers"
    );
    let expected_z_offset = explode_offset(stack_index_with_ranks(
        &precompute_stack_ranks(&[
            StackLayerInput {
                id: "pcb".into(),
                z: 0.0,
                thickness: 1.6,
            },
            StackLayerInput {
                id: "plate".into(),
                z: 2.0,
                thickness: 1.5,
            },
            StackLayerInput {
                id: "top-case".into(),
                z: 4.0,
                thickness: 2.0,
            },
        ]),
        "plate",
    ));
    let edges = plate_obj.precomputed_edges.as_ref().unwrap();
    assert_eq!(edges.starts.len(), 2);
    assert_eq!(edges.starts[0], [-5.0, -5.0, 1.0 + expected_z_offset]);
    assert_eq!(edges.ends[1], [5.0, 5.0, 1.0 + expected_z_offset]);

    let extended_obj = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "extended")
        .unwrap();
    let extended_aabb = extended_obj.edges.as_ref().unwrap().geometry.aabb();
    assert!(
        extended_aabb.max().x >= 25.0,
        "external edge endpoint outside mesh AABB must not be clipped by mesh bounds: got {}",
        extended_aabb.max().x
    );

    let lined_obj = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "top-case")
        .unwrap();
    assert!(lined_obj.lines.is_some());
    assert!(lined_obj.edges.is_none());
    assert!(!lined_obj.edges_pending);

    let foam_obj = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "foam")
        .unwrap();
    assert!(foam_obj.edges.is_none());
    assert!(!foam_obj.edges_pending);
    if let RenderTriangles::PickOnly(_, cell) = &foam_obj.triangles {
        assert!(
            cell.get().is_none(),
            "empty edgeStarts/edgeEnds must not fall back to edge_segments_from_triangles"
        );
    }

    // Edge-only body patch (same mesh vertices, changed edges) must invalidate stale GPU edges,
    // including transitions to an empty edge pair and to omitted edges.
    let updated_plate = js_mesh_entry("plate", &plate_tris, Some(&plate_norms), None);
    js_set(
        &updated_plate,
        "edgeStarts",
        &Float32Array::from(&[0.0_f32, 0.0, 1.0][..]).into(),
    );
    js_set(
        &updated_plate,
        "edgeEnds",
        &Float32Array::from(&[15.0_f32, 0.0, 1.0][..]).into(),
    );
    let patch_changed = js_obj([
        ("revision", 2.into()),
        ("theme", "light".into()),
        ("view", "exploded".into()),
        ("mechanicalStack", make_stack()),
        ("upsertBodies", js_arr([updated_plate.into()]).into()),
    ]);
    assert!(renderer.patch_bodies(patch_changed.into()).unwrap());
    let plate_after_patch = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert_eq!(
        plate_after_patch
            .precomputed_edges
            .as_ref()
            .unwrap()
            .starts
            .len(),
        1
    );
    assert!(
        plate_after_patch
            .edges
            .as_ref()
            .unwrap()
            .geometry
            .aabb()
            .max()
            .x
            >= 15.0
    );

    let cleared_plate = js_mesh_entry("plate", &plate_tris, Some(&plate_norms), None);
    js_set(
        &cleared_plate,
        "edgeStarts",
        &Float32Array::from(&[][..]).into(),
    );
    js_set(
        &cleared_plate,
        "edgeEnds",
        &Float32Array::from(&[][..]).into(),
    );
    let patch_empty = js_obj([
        ("revision", 3.into()),
        ("theme", "light".into()),
        ("view", "exploded".into()),
        ("mechanicalStack", make_stack()),
        ("upsertBodies", js_arr([cleared_plate.into()]).into()),
    ]);
    assert!(renderer.patch_bodies(patch_empty.into()).unwrap());
    let plate_empty = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert!(
        plate_empty.edges.is_none(),
        "transitioning precomputed edges to empty must clear stale GPU EdgeInstances"
    );

    // Full-scene reuse with omitted edges must fall back to triangle extraction and rebuild edges.
    let omitted_plate = js_mesh_entry("plate", &plate_tris, Some(&plate_norms), None);
    let full_scene_omitted = js_obj([
        ("revision", 4.into()),
        ("theme", "light".into()),
        ("view", "exploded".into()),
        ("mechanicalStack", make_stack()),
        ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
        ("bodies", js_arr([omitted_plate.into()]).into()),
    ]);
    assert!(renderer.set_scene(full_scene_omitted.into()).unwrap());
    let plate_omitted = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "plate")
        .unwrap();
    assert!(plate_omitted.precomputed_edges.is_none());
    assert!(
        plate_omitted.edges.is_some(),
        "transitioning to omitted edges on full-scene reuse must rebuild GPU EdgeInstances"
    );

    // Invalid edge buffers must be rejected cleanly.
    let invalid_cases = [
        ("missing edgeEnds", Some(&edge_starts[..]), None),
        ("missing edgeStarts", None, Some(&edge_ends[..])),
        (
            "mismatched lengths",
            Some(&edge_starts[..]),
            Some(&[1.0_f32, 2.0, 3.0][..]),
        ),
        (
            "non-multiple of 3",
            Some(&[1.0_f32, 2.0][..]),
            Some(&[3.0_f32, 4.0][..]),
        ),
        (
            "non-finite float",
            Some(&[f32::NAN, 0.0, 0.0][..]),
            Some(&[1.0_f32, 0.0, 0.0][..]),
        ),
    ];
    for (idx, (label, starts, ends)) in invalid_cases.into_iter().enumerate() {
        let bad = js_mesh_entry("bad", &plate_tris, Some(&plate_norms), None);
        if let Some(s) = starts {
            js_set(&bad, "edgeStarts", &Float32Array::from(s).into());
        }
        if let Some(e) = ends {
            js_set(&bad, "edgeEnds", &Float32Array::from(e).into());
        }
        let bad_scene = js_obj([
            ("revision", (10 + idx as i32).into()),
            ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
            ("bodies", js_arr([bad.into()]).into()),
        ]);
        assert!(
            renderer.set_scene(bad_scene.into()).is_err(),
            "{label} should return Err"
        );
    }

    // A detached Float32Array backing buffer must return Err rather than decoding as empty.
    if let Ok(transfer) = js_sys::Function::new_with_args(
        "buf",
        "return typeof buf.transfer === 'function' ? (buf.transfer(), true) : false;",
    )
    .call1(&JsValue::NULL, &js_sys::ArrayBuffer::new(12))
        && transfer.as_bool() == Some(true)
    {
        let detached_arr = Float32Array::from(&[1.0_f32, 2.0, 3.0][..]);
        let _ = js_sys::Function::new_with_args("buf", "buf.transfer()")
            .call1(&JsValue::NULL, &detached_arr.buffer());
        let bad = js_mesh_entry("detached", &plate_tris, Some(&plate_norms), None);
        js_set(&bad, "edgeStarts", &detached_arr.into());
        js_set(&bad, "edgeEnds", &Float32Array::from(&[][..]).into());
        let bad_scene = js_obj([
            ("revision", 20.into()),
            ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
            ("bodies", js_arr([bad.into()]).into()),
        ]);
        assert!(
            renderer.set_scene(bad_scene.into()).is_err(),
            "detached Float32Array must be rejected"
        );
    }
    renderer.dispose();
}

#[wasm_bindgen_test]
fn uncovered_pcb_contact_shadow_with_caps_matches_full_raster_and_stays_unexpanded() {
    let mut holes = Vec::new();
    for i in 0..196 {
        let cx = -14.0 + (i % 14) as f64 * 2.0 + 0.25;
        let cy = -10.0 + (i / 14) as f64 * 1.5 + 0.25;
        let r = 0.25_f64;
        let ring: Vec<JsValue> = (0..12)
            .map(|k| {
                let angle = (k as f64) * std::f64::consts::TAU / 12.0;
                js_point(cx + r * angle.cos(), cy + r * angle.sin())
            })
            .collect();
        holes.push(js_arr(ring).into());
    }
    let board = js_rect_board(1.6, -18., -14., 18., 14.);
    js_set(&board, "holes", &js_arr(holes).into());

    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        ("mechanicalStack", js_stack(&[("pcb", 0.0, 1.6)])),
        ("board", board.into()),
    ]);

    let mut renderer = new_renderer();
    renderer.resize(320, 240);
    assert!(renderer.set_scene(scene.into()).unwrap());

    let pcb = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "pcb" && is_board_body(&o.id, &o.groups))
        .expect("pcb body");
    assert!(pcb.shadow_caps.is_some(), "pcb should carry shadow_caps");
    if let RenderTriangles::PickOnly(_, cell) = &pcb.triangles {
        assert!(
            cell.get().is_none(),
            "uncovered pcb PickOnly triangles must never allocate Vec<[Vec3; 3]>"
        );
    } else {
        panic!("pcb should be PickOnly");
    }
    assert!(
        pcb.shadow_footprint.borrow().is_some(),
        "uncovered dense pcb should cache a 128x128 ShadowFootprint"
    );

    let rect = renderer.lighting.ground.shadow_rect();
    let expected_raster = crate::contact_shadow::ShadowRaster::new(-1.6, rect, 128);
    let mut expected_grid = vec![0.0_f32; 128 * 128];
    let pose = pcb.world_transform();
    expected_raster.accumulate(
        &mut expected_grid,
        pcb.triangles()
            .iter()
            .map(|t| t.map(|p| (pose * p.extend(1.0)).truncate())),
    );
    let _expected_pixels = crate::contact_shadow::finish_shadow(
        &mut expected_grid,
        &mut vec![0.0_f32; 128 * 128],
        128,
    );
    assert!(
        renderer
            .lighting
            .ground
            .shadow_grid()
            .iter()
            .map(|v| v.to_bits())
            .eq(expected_grid.iter().map(|v| v.to_bits())),
        "ground shadow_grid with shadow_caps must be bit-identical to full-triangle rasterization"
    );
    renderer.dispose();
}

#[wasm_bindgen_test]
fn empty_stack_procedural_switch_housings_batch_and_preserve_pick_visibility_and_selection() {
    let (width, height) = (320_u32, 240_u32);
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    canvas.set_width(width);
    canvas.set_height(height);
    let mut renderer = Renderer::new(canvas).unwrap();
    renderer.resize(width, height);

    let quad = |cx: f32, cy: f32, z: f32, half: f32| -> [f32; 18] {
        [
            cx - half,
            cy - half,
            z,
            cx + half,
            cy - half,
            z,
            cx + half,
            cy + half,
            z,
            cx - half,
            cy - half,
            z,
            cx + half,
            cy + half,
            z,
            cx - half,
            cy + half,
            z,
        ]
    };
    let quad_normals = [0., 0., 1.].repeat(6);
    let center = |idx: usize| -> (f32, f32) {
        (
            (idx % 3) as f32 * 12.0 - 12.0,
            (idx / 3) as f32 * 12.0 - 12.0,
        )
    };
    let mut bodies = Vec::new();
    for idx in 0..9 {
        let (cx, cy) = center(idx);
        let sw = js_mesh_entry(
            &format!("sw{idx}"),
            &quad(cx, cy, 2.5, 3.5),
            Some(&quad_normals),
            None,
        );
        js_set(&sw, "color", &"#8c98a8".into());
        bodies.push(sw.into());
    }
    // Singleton unique-color body remains unbatched alongside the 9-switch batch.
    let unique = js_mesh_entry(
        "unique-sw",
        &quad(24., 0., 2.5, 3.0),
        Some(&quad_normals),
        None,
    );
    js_set(&unique, "color", &"#334155".into());
    bodies.push(unique.into());

    // Empty mechanicalStack (Layout 3D / Keycaps 3D).
    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("boardStyle", "layout".into()),
        ("view", "assembled".into()),
        ("board", js_rect_board(1.6, -24., -24., 32., 24.).into()),
        ("bodies", js_arr(bodies).into()),
    ]);
    assert!(renderer.set_scene(scene.into()).unwrap());
    assert_eq!(
        renderer.scene.batches.len(),
        1,
        "repeated procedural switch housings should batch into 1 MeshBatch even with empty mechanicalStack"
    );
    assert_eq!(renderer.scene.batches[0].members.len(), 9);
    assert!(
        !renderer.scene.batches[0]
            .render_object
            .groups
            .iter()
            .any(|g| g == "Models"),
        "empty-stack ComponentBody batch must not gain Models group"
    );
    assert!(
        renderer.scene.objects.iter().any(|o| o.id == "unique-sw"),
        "singleton body must stay unbatched"
    );

    renderer.view("top");
    let pick_world = |renderer: &Renderer, x: f32, y: f32, z: f32| {
        let p = renderer.project_points(&[x, y, z]).to_vec();
        assert_eq!(p[2], 1.0);
        renderer.pick(p[0], p[1])
    };
    let (c0x, c0y) = center(0);
    let (c4x, c4y) = center(4);
    assert_eq!(pick_world(&renderer, c0x, c0y, 2.5).as_deref(), Some("sw0"));
    assert_eq!(pick_world(&renderer, c4x, c4y, 2.5).as_deref(), Some("sw4"));

    // hidden: ["Models"] must NOT hide Layout 3D switch housings when stack is empty.
    renderer
        .set_state(js_obj([("hidden", js_arr(["Models".into()]).into())]).into())
        .unwrap();
    assert!(renderer.scene.batches[0].render_object.visible);
    assert_eq!(pick_world(&renderer, c0x, c0y, 2.5).as_deref(), Some("sw0"));

    // Selecting one batched switch tints only that override; selecting "Models" tints nothing.
    renderer
        .set_state(js_obj([("selectedIds", js_arr(["Models".into()]).into())]).into())
        .unwrap();
    assert!(renderer.scene.batches[0].overrides.is_empty());

    renderer
        .set_state(js_obj([("selectedIds", js_arr(["sw2".into()]).into())]).into())
        .unwrap();
    assert_eq!(renderer.scene.batches[0].overrides.len(), 1);
    let ov = renderer.scene.batches[0].overrides.values().next().unwrap();
    assert_eq!(ov.id, "sw2");
    assert_ne!(ov.object.material.physical.albedo, ov.base_color);
    assert_eq!(
        renderer.scene.batches[0]
            .render_object
            .object
            .material
            .physical
            .albedo,
        renderer.scene.batches[0].render_object.base_color
    );

    // Clear selection and verify live preview drag masking works on empty-stack ComponentBody batch.
    renderer
        .set_state(js_obj([("selectedIds", js_arr([]).into())]).into())
        .unwrap();
    let frame = js_frame(&["sw0"], &js_translation_matrices(1, 0., 25., 0.));
    renderer.set_live_preview(frame.into()).unwrap();
    assert_eq!(renderer.scene.batches[0].overrides.len(), 1);
    assert_ne!(pick_world(&renderer, c0x, c0y, 2.5).as_deref(), Some("sw0"));
    assert_eq!(
        pick_world(&renderer, c0x, c0y + 25.0, 2.5).as_deref(),
        Some("sw0")
    );
    renderer.set_live_preview(JsValue::NULL).unwrap();

    // patchBodies adding a non-empty mechanicalStack splits out a body that becomes a named stack layer
    // and refreshes groups for the rest cleanly.
    let patch = js_obj([
        ("revision", 2.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        (
            "mechanicalStack",
            js_stack(&[("pcb", 0., 1.6), ("sw0", 2.0, 1.0)]),
        ),
    ]);
    assert!(renderer.patch_bodies(patch.into()).unwrap());
    assert!(
        renderer.scene.objects.iter().any(|o| o.id == "sw0"),
        "member promoted to named stack layer must leave ComponentBody batch"
    );
    renderer.dispose();
}

#[wasm_bindgen_test]
fn packed_board_models_and_packed_template_bodies_and_models_interleave_and_validate() {
    let mut renderer = new_renderer();
    renderer.resize(320, 240);

    // Simple unit quad mesh template at z=0.
    let quad_pos: [f32; 18] = [
        -2., -2., 0., 2., -2., 0., 2., 2., 0., -2., -2., 0., 2., 2., 0., -2., 2., 0.,
    ];
    let quad_norm = [0., 0., 1.].repeat(6);

    // Combine 1 sparse board.model ("m_sparse") + 2 packedModels ("m_front", "m_back").
    let sparse_board_model = js_obj([
        ("id", "m_sparse".into()),
        ("reference", "D1".into()),
        ("path", "diode.wrl".into()),
        (
            "pose",
            js_obj([("at", js_point(0., 0.)), ("rotation", 0.into())]).into(),
        ),
        ("side", "front".into()),
        ("offset", js_vec3(0., 0., 1.)),
        ("rotation", js_vec3(0., 0., 0.)),
        ("scale", js_vec3(1., 1., 1.)),
    ]);
    #[rustfmt::skip]
    let packed_transforms: [f32; 24] = [
        // m_front at (0, 0) front z=1.6 + 1.0 = 2.6
        0., 0., 0.,  0., 0., 1.,  0., 0., 0.,  1., 1., 1.,
        // m_back at (10, 0) back z=0 - 1.0 = -1.0
        10., 0., 0.,  0., 0., 1.,  0., 0., 0.,  1., 1., 1.,
    ];
    let packed_board_models = js_obj([
        ("count", 2.into()),
        ("ids", "m_front\0m_back".into()),
        ("references", "SW1\0SW2".into()),
        ("pathTable", js_arr(["sw.wrl".into()]).into()),
        (
            "pathIndices",
            js_sys::Uint32Array::from(&[0_u32, 0_u32][..]).into(),
        ),
        ("sides", js_sys::Uint8Array::from(&[0_u8, 1_u8][..]).into()),
        (
            "transforms",
            Float32Array::from(&packed_transforms[..]).into(),
        ),
    ]);
    let board = js_rect_board(1.6, -20., -20., 20., 20.);
    js_set(
        &board,
        "models",
        &js_arr([sparse_board_model.into()]).into(),
    );
    js_set(&board, "packedModels", &packed_board_models.into());

    // Interleave packedTemplateModels (slots [0, 2]) with sparse model ("m_sparse" -> slot 1).
    // Both m_front (slot 0) and m_sparse (slot 1) sit at exact same world coords (0, 0, 2.6):
    // m_front must win equal-depth pick tie because slot 0 < slot 1!
    let sparse_loaded_model = js_obj([
        ("id", "m_sparse".into()),
        ("mesh", js_obj([("templateId", 7.into())]).into()),
    ]);
    let packed_template_models = js_obj([
        ("count", 2.into()),
        (
            "slots",
            js_sys::Uint32Array::from(&[0_u32, 2_u32][..]).into(),
        ),
        (
            "templateIds",
            js_sys::Uint32Array::from(&[7_u32, 7_u32][..]).into(),
        ),
        ("ids", "m_front\0m_back".into()),
        ("names", "\0".into()),
        ("colorTable", js_arr([]).into()),
        (
            "colorIndices",
            js_sys::Uint32Array::from(&[u32::MAX, u32::MAX][..]).into(),
        ),
        ("explosionGroupTable", js_arr([]).into()),
        (
            "explosionGroupIndices",
            js_sys::Uint32Array::from(&[u32::MAX, u32::MAX][..]).into(),
        ),
    ]);

    // Interleave packedTemplateBodies (slots [0, 2] at z=4) with sparse body ("b_sparse" -> slot 1 at z=4).
    // All 3 coincide at (x=-10, y=0, z=4) via template 7 shifted by... wait: use distinct sparse at slot 1
    // and packed at slots 0, 2 at exact same local quad so slot 0 ("b_first") wins over slot 1 ("b_sparse")
    // and slot 1 ("b_sparse") wins over slot 2 ("b_last") when slot 0 is hidden!
    let mut b_sparse_pos = quad_pos;
    for p in b_sparse_pos.as_chunks_mut::<3>().0 {
        p[0] -= 10.0;
        p[2] = 4.0;
    }
    let b_sparse = js_mesh_entry("b_sparse", &b_sparse_pos, Some(&quad_norm), None);
    js_set(&b_sparse, "color", &"#e2e8f0".into());

    let packed_body_pos = b_sparse_pos;
    let mesh_templates = js_arr([
        js_obj([
            ("id", 7.into()),
            ("positions", Float32Array::from(&quad_pos[..]).into()),
            ("normals", Float32Array::from(&quad_norm[..]).into()),
        ])
        .into(),
        js_obj([
            ("id", 8.into()),
            ("positions", Float32Array::from(&packed_body_pos[..]).into()),
            ("normals", Float32Array::from(&quad_norm[..]).into()),
        ])
        .into(),
    ]);
    let packed_template_bodies = js_obj([
        ("count", 2.into()),
        (
            "slots",
            js_sys::Uint32Array::from(&[0_u32, 2_u32][..]).into(),
        ),
        (
            "templateIds",
            js_sys::Uint32Array::from(&[8_u32, 8_u32][..]).into(),
        ),
        ("ids", "b_first\0b_last".into()),
        ("names", "First\0".into()),
        ("colorTable", js_arr(["#e2e8f0".into()]).into()),
        (
            "colorIndices",
            js_sys::Uint32Array::from(&[0_u32, u32::MAX][..]).into(),
        ),
        ("explosionGroupTable", js_arr(["g1".into()]).into()),
        (
            "explosionGroupIndices",
            js_sys::Uint32Array::from(&[u32::MAX, 0_u32][..]).into(),
        ),
    ]);

    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("view", "assembled".into()),
        ("board", board.into()),
        ("meshTemplates", mesh_templates.into()),
        ("models", js_arr([sparse_loaded_model.into()]).into()),
        ("packedTemplateModels", packed_template_models.into()),
        ("bodies", js_arr([b_sparse.into()]).into()),
        ("packedTemplateBodies", packed_template_bodies.into()),
    ]);
    assert!(renderer.set_scene(scene.into()).unwrap());
    renderer.view("top");

    let pick_world = |renderer: &Renderer, x: f32, y: f32, z: f32| {
        let p = renderer.project_points(&[x, y, z]).to_vec();
        assert_eq!(p[2], 1.0);
        renderer.pick(p[0], p[1])
    };
    // Model equal-depth tie: slot 0 ("SW1", m_front) beats slot 1 ("D1", m_sparse).
    assert_eq!(pick_world(&renderer, 0., 0., 2.6).as_deref(), Some("SW1"));
    // Body equal-depth tie: slot 0 ("b_first") beats slot 1 ("b_sparse").
    assert_eq!(
        pick_world(&renderer, -10., 0., 4.0).as_deref(),
        Some("b_first")
    );
    // Hiding b_first lets slot 1 ("b_sparse") beat slot 2 ("b_last").
    renderer
        .set_state(js_obj([("hidden", js_arr(["b_first".into()]).into())]).into())
        .unwrap();
    assert_eq!(
        pick_world(&renderer, -10., 0., 4.0).as_deref(),
        Some("b_sparse")
    );
    // Verify packed explosion_group ("g1") and empty color fallback were unpacked accurately.
    let b_last = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "b_last")
        .expect("b_last body");
    assert_eq!(
        b_last
            .body
            .as_ref()
            .and_then(|b| b.explosion_group.as_deref()),
        Some("g1")
    );
    let b_first = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "b_first")
        .expect("b_first body");
    assert_eq!(
        b_first.body.as_ref().map(|b| b.name.as_str()),
        Some("First")
    );

    // Empty packed (count == 0 with "") must succeed cleanly.
    let empty_packed_scene = js_obj([
        ("revision", 2.into()),
        (
            "board",
            {
                let b = js_rect_board(1.6, -10., -10., 10., 10.);
                js_set(
                    &b,
                    "packedModels",
                    &js_obj([
                        ("count", 0.into()),
                        ("ids", "".into()),
                        ("references", "".into()),
                        ("pathTable", js_arr([]).into()),
                        (
                            "pathIndices",
                            js_sys::Uint32Array::new_with_length(0).into(),
                        ),
                        ("sides", js_sys::Uint8Array::new_with_length(0).into()),
                        ("transforms", Float32Array::new_with_length(0).into()),
                    ])
                    .into(),
                );
                b
            }
            .into(),
        ),
        (
            "packedTemplateBodies",
            js_obj([
                ("count", 0.into()),
                ("slots", js_sys::Uint32Array::new_with_length(0).into()),
                (
                    "templateIds",
                    js_sys::Uint32Array::new_with_length(0).into(),
                ),
                ("ids", "".into()),
                ("names", "".into()),
                ("colorTable", js_arr([]).into()),
                (
                    "colorIndices",
                    js_sys::Uint32Array::new_with_length(0).into(),
                ),
                ("explosionGroupTable", js_arr([]).into()),
                (
                    "explosionGroupIndices",
                    js_sys::Uint32Array::new_with_length(0).into(),
                ),
            ])
            .into(),
        ),
    ]);
    assert!(renderer.set_scene(empty_packed_scene.into()).unwrap());

    // Strict validation rejections: bad pathIndex, bad side, bad colorIndex, non-increasing slots,
    // out-of-range slot, count=0 with non-empty ids, and mismatched segment count.
    let bad_path_scene = js_obj([
        ("revision", 3.into()),
        (
            "board",
            {
                let b = js_rect_board(1.6, -10., -10., 10., 10.);
                js_set(
                    &b,
                    "packedModels",
                    &js_obj([
                        ("count", 1.into()),
                        ("ids", "m0".into()),
                        ("references", "R0".into()),
                        ("pathTable", js_arr([]).into()),
                        (
                            "pathIndices",
                            js_sys::Uint32Array::from(&[0_u32][..]).into(),
                        ),
                        ("sides", js_sys::Uint8Array::from(&[0_u8][..]).into()),
                        ("transforms", Float32Array::from(&[0.0_f32; 12][..]).into()),
                    ])
                    .into(),
                );
                b
            }
            .into(),
        ),
    ]);
    assert!(renderer.set_scene(bad_path_scene.into()).is_err());

    let bad_side_scene = js_obj([
        ("revision", 3.into()),
        (
            "board",
            {
                let b = js_rect_board(1.6, -10., -10., 10., 10.);
                js_set(
                    &b,
                    "packedModels",
                    &js_obj([
                        ("count", 1.into()),
                        ("ids", "m0".into()),
                        ("references", "R0".into()),
                        ("pathTable", js_arr(["p.wrl".into()]).into()),
                        (
                            "pathIndices",
                            js_sys::Uint32Array::from(&[0_u32][..]).into(),
                        ),
                        ("sides", js_sys::Uint8Array::from(&[2_u8][..]).into()),
                        ("transforms", Float32Array::from(&[0.0_f32; 12][..]).into()),
                    ])
                    .into(),
                );
                b
            }
            .into(),
        ),
    ]);
    assert!(renderer.set_scene(bad_side_scene.into()).is_err());

    let make_bad_bodies_scene = |slots: &[u32], ids: &str, color_idx: u32| -> JsValue {
        js_obj([
            ("revision", 3.into()),
            ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
            (
                "packedTemplateBodies",
                js_obj([
                    ("count", (slots.len() as u32).into()),
                    ("slots", js_sys::Uint32Array::from(slots).into()),
                    (
                        "templateIds",
                        js_sys::Uint32Array::from(vec![7_u32; slots.len()].as_slice()).into(),
                    ),
                    ("ids", ids.into()),
                    (
                        "names",
                        (if slots.is_empty() {
                            "".to_owned()
                        } else {
                            "\0".repeat(slots.len() - 1)
                        })
                        .into(),
                    ),
                    ("colorTable", js_arr(["#ffffff".into()]).into()),
                    (
                        "colorIndices",
                        js_sys::Uint32Array::from(vec![color_idx; slots.len()].as_slice()).into(),
                    ),
                    ("explosionGroupTable", js_arr([]).into()),
                    (
                        "explosionGroupIndices",
                        js_sys::Uint32Array::from(vec![u32::MAX; slots.len()].as_slice()).into(),
                    ),
                ])
                .into(),
            ),
        ])
        .into()
    };
    assert!(
        renderer
            .set_scene(make_bad_bodies_scene(&[0, 0], "a\0b", u32::MAX))
            .is_err(),
        "non-increasing slots must fail"
    );
    assert!(
        renderer
            .set_scene(make_bad_bodies_scene(&[0, 5], "a\0b", u32::MAX))
            .is_err(),
        "out-of-range slot must fail"
    );
    assert!(
        renderer
            .set_scene(make_bad_bodies_scene(&[0], "a", 1))
            .is_err(),
        "out-of-range colorIndex must fail"
    );
    assert!(
        renderer
            .set_scene(make_bad_bodies_scene(&[], "nonempty", u32::MAX))
            .is_err(),
        "count=0 with non-empty ids must fail"
    );

    // Detached ArrayBuffer checks on Uint32Array and Uint8Array.
    if let Ok(transfer) = js_sys::Function::new_with_args(
        "buf",
        "return typeof buf.transfer === 'function' ? (buf.transfer(), true) : false;",
    )
    .call1(&JsValue::NULL, &js_sys::ArrayBuffer::new(4))
        && transfer.as_bool() == Some(true)
    {
        let detached_u32 = js_sys::Uint32Array::from(&[0_u32][..]);
        let _ = js_sys::Function::new_with_args("buf", "buf.transfer()")
            .call1(&JsValue::NULL, &detached_u32.buffer());
        let detached_slot_scene = js_obj([
            ("revision", 4.into()),
            ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
            (
                "packedTemplateBodies",
                js_obj([
                    ("count", 1.into()),
                    ("slots", detached_u32.into()),
                    (
                        "templateIds",
                        js_sys::Uint32Array::from(&[7_u32][..]).into(),
                    ),
                    ("ids", "a".into()),
                    ("names", "".into()),
                    ("colorTable", js_arr([]).into()),
                    (
                        "colorIndices",
                        js_sys::Uint32Array::from(&[u32::MAX][..]).into(),
                    ),
                    ("explosionGroupTable", js_arr([]).into()),
                    (
                        "explosionGroupIndices",
                        js_sys::Uint32Array::from(&[u32::MAX][..]).into(),
                    ),
                ])
                .into(),
            ),
        ]);
        assert!(
            renderer.set_scene(detached_slot_scene.into()).is_err(),
            "detached Uint32Array must be rejected"
        );

        let detached_u8 = js_sys::Uint8Array::from(&[0_u8][..]);
        let _ = js_sys::Function::new_with_args("buf", "buf.transfer()")
            .call1(&JsValue::NULL, &detached_u8.buffer());
        let detached_side_scene = js_obj([
            ("revision", 4.into()),
            (
                "board",
                {
                    let b = js_rect_board(1.6, -10., -10., 10., 10.);
                    js_set(
                        &b,
                        "packedModels",
                        &js_obj([
                            ("count", 1.into()),
                            ("ids", "m0".into()),
                            ("references", "R0".into()),
                            ("pathTable", js_arr(["p.wrl".into()]).into()),
                            (
                                "pathIndices",
                                js_sys::Uint32Array::from(&[0_u32][..]).into(),
                            ),
                            ("sides", detached_u8.into()),
                            ("transforms", Float32Array::from(&[0.0_f32; 12][..]).into()),
                        ])
                        .into(),
                    );
                    b
                }
                .into(),
            ),
        ]);
        assert!(
            renderer.set_scene(detached_side_scene.into()).is_err(),
            "detached Uint8Array must be rejected"
        );

        // count == 0 must still reject a detached ArrayBuffer (not just via length mismatch),
        // while accepting a live empty ArrayBuffer(0).
        let detached_empty = js_sys::Uint32Array::new_with_byte_offset_and_length(
            &js_sys::ArrayBuffer::new(0),
            0,
            0,
        );
        let _ = js_sys::Function::new_with_args("buf", "buf.transfer()")
            .call1(&JsValue::NULL, &detached_empty.buffer());
        let detached_zero_scene = js_obj([
            ("revision", 5.into()),
            ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
            (
                "packedTemplateBodies",
                js_obj([
                    ("count", 0.into()),
                    ("slots", detached_empty.into()),
                    (
                        "templateIds",
                        js_sys::Uint32Array::new_with_length(0).into(),
                    ),
                    ("ids", "".into()),
                    ("names", "".into()),
                    ("colorTable", js_arr([]).into()),
                    (
                        "colorIndices",
                        js_sys::Uint32Array::new_with_length(0).into(),
                    ),
                    ("explosionGroupTable", js_arr([]).into()),
                    (
                        "explosionGroupIndices",
                        js_sys::Uint32Array::new_with_length(0).into(),
                    ),
                ])
                .into(),
            ),
        ]);
        assert!(
            renderer.set_scene(detached_zero_scene.into()).is_err(),
            "detached zero-length Uint32Array must be rejected even when count == 0"
        );

        let live_zero_scene = js_obj([
            ("revision", 6.into()),
            ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
            (
                "packedTemplateBodies",
                js_obj([
                    ("count", 0.into()),
                    ("slots", js_sys::Uint32Array::new_with_length(0).into()),
                    (
                        "templateIds",
                        js_sys::Uint32Array::new_with_length(0).into(),
                    ),
                    ("ids", "".into()),
                    ("names", "".into()),
                    ("colorTable", js_arr([]).into()),
                    (
                        "colorIndices",
                        js_sys::Uint32Array::new_with_length(0).into(),
                    ),
                    ("explosionGroupTable", js_arr([]).into()),
                    (
                        "explosionGroupIndices",
                        js_sys::Uint32Array::new_with_length(0).into(),
                    ),
                ])
                .into(),
            ),
        ]);
        renderer
            .set_scene(live_zero_scene.into())
            .expect("live empty packedTemplateBodies with count == 0 must succeed");
    }

    // Unknown templateIds must be rejected even when the body is hidden or the
    // model has no matching board.models row.
    let hidden_bad_body = js_obj([
        ("revision", 7.into()),
        ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
        ("hidden", js_arr(["hidden-bad".into()]).into()),
        (
            "packedTemplateBodies",
            js_obj([
                ("count", 1.into()),
                ("slots", js_sys::Uint32Array::from(&[0_u32][..]).into()),
                (
                    "templateIds",
                    js_sys::Uint32Array::from(&[999_u32][..]).into(),
                ),
                ("ids", "hidden-bad".into()),
                ("names", "".into()),
                ("colorTable", js_arr([]).into()),
                (
                    "colorIndices",
                    js_sys::Uint32Array::from(&[u32::MAX][..]).into(),
                ),
                ("explosionGroupTable", js_arr([]).into()),
                (
                    "explosionGroupIndices",
                    js_sys::Uint32Array::from(&[u32::MAX][..]).into(),
                ),
            ])
            .into(),
        ),
    ]);
    assert!(
        renderer.set_scene(hidden_bad_body.into()).is_err(),
        "hidden packedTemplateBodies entry with unknown templateId must be rejected"
    );

    let unmatched_bad_model = js_obj([
        ("revision", 8.into()),
        ("board", js_rect_board(1.6, -10., -10., 10., 10.).into()),
        (
            "packedTemplateModels",
            js_obj([
                ("count", 1.into()),
                ("slots", js_sys::Uint32Array::from(&[0_u32][..]).into()),
                (
                    "templateIds",
                    js_sys::Uint32Array::from(&[999_u32][..]).into(),
                ),
                ("ids", "no-board-row".into()),
                ("names", "".into()),
                ("colorTable", js_arr([]).into()),
                (
                    "colorIndices",
                    js_sys::Uint32Array::from(&[u32::MAX][..]).into(),
                ),
                ("explosionGroupTable", js_arr([]).into()),
                (
                    "explosionGroupIndices",
                    js_sys::Uint32Array::from(&[u32::MAX][..]).into(),
                ),
            ])
            .into(),
        ),
    ]);
    assert!(
        renderer.set_scene(unmatched_bad_model.into()).is_err(),
        "unmatched packedTemplateModels entry with unknown templateId must be rejected"
    );

    renderer.dispose();
}

#[wasm_bindgen_test]
fn prebuilt_board_duplicate_print_layers_merge_raw_geometry_and_stay_pickable() {
    use boardstudio_board_mesh::{
        BoardBodyGeometry, BoardLocalGeometry, BoardMeshKey, BoardPrintLayerGeometry,
        encode_board_local_geometry,
    };

    let mut renderer = new_renderer();
    let layer_a = BoardPrintLayerGeometry {
        kind: "Copper".into(),
        layer: "F.Cu".into(),
        color: [200, 160, 60, 255],
        roughness: 0.35,
        metallic: 0.85,
        positions: vec![
            [-20.0, -5.0, 2.0],
            [-10.0, -5.0, 2.0],
            [-10.0, 5.0, 2.0],
            [-20.0, 5.0, 2.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        flat_normal: Some([0.0, 0.0, 1.0]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        aabb: Some([[-20.0, -5.0, 2.0], [-10.0, 5.0, 2.0]]),
    };
    let layer_b = BoardPrintLayerGeometry {
        kind: "Copper".into(),
        layer: "F.Cu".into(),
        color: [200, 160, 60, 255],
        roughness: 0.35,
        metallic: 0.85,
        positions: vec![
            [10.0, -5.0, 2.0],
            [20.0, -5.0, 2.0],
            [20.0, 5.0, 2.0],
            [10.0, 5.0, 2.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        flat_normal: Some([0.0, 0.0, 1.0]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        aabb: Some([[10.0, -5.0, 2.0], [20.0, 5.0, 2.0]]),
    };
    // Keep the board body small in the center [-2, 2] so picks at x = -15 and x = +15
    // can ONLY hit the two disjoint merged copper print layers.
    let geometry = BoardLocalGeometry {
        body: BoardBodyGeometry {
            positions: vec![
                [-2.0, -2.0, 1.6],
                [2.0, -2.0, 1.6],
                [2.0, 2.0, 1.6],
                [-2.0, 2.0, 1.6],
            ],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            colors: vec![[30, 90, 50, 255]; 4],
            indices: Some(vec![0, 1, 2, 0, 2, 3]),
            cap_index_count: 0,
            aabb: Some([[-2.0, -2.0, 1.6], [2.0, 2.0, 1.6]]),
        },
        print_layers: vec![layer_a, layer_b],
        selection_strokes: Vec::new(),
        feature_edge_starts: Vec::new(),
        feature_edge_ends: Vec::new(),
        holes: Vec::new(),
    };
    let key = "wave6-dup-print-layers";
    let packet = encode_board_local_geometry(
        BoardMeshKey {
            key: key.into(),
            fingerprint: 0x55AA_1234,
        },
        &geometry,
    )
    .expect("encode prebuilt board");
    let array = js_sys::Uint8Array::from(packet.as_slice());

    let board = js_rect_board(1.6, -25., -10., 25., 10.);
    js_set(
        &board,
        "prebuilt",
        &js_obj([("key", key.into()), ("buffer", array.buffer().into())]).into(),
    );
    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("boardStyle", "pcb".into()),
        ("view", "assembled".into()),
        ("board", board.into()),
    ]);
    renderer.set_scene(scene.into()).expect("set_scene");
    renderer
        .set_state(
            js_obj([
                ("mode", "hybrid".into()),
                ("view", "assembled".into()),
                ("theme", "light".into()),
            ])
            .into(),
        )
        .expect("set_state");

    // Both disjoint print layers must merge into one Copper F.Cu object holding all 4 triangles.
    let copper: Vec<_> = renderer
        .scene
        .objects
        .iter()
        .filter(|o| o.groups.iter().any(|g| g == "F.Cu"))
        .collect();
    assert_eq!(copper.len(), 1, "matching print layers must merge into one");
    let RenderTriangles::PickOnly(pick_mesh, _) = &copper[0].triangles else {
        panic!("expected PickOnly mesh on prebuilt print layer");
    };
    assert_eq!(
        pick_mesh.triangle_count(),
        4,
        "merged raw print layer must retain all 4 triangles from both disjoint layers"
    );

    renderer.resize(400, 240);
    renderer.fit();
    renderer.view("top");
    let pick_at_world = |x: f32, y: f32| {
        let pt = renderer.project_points(&[x, y, 2.0]).to_vec();
        assert_eq!(pt[2], 1.0);
        renderer.pick(pt[0], pt[1])
    };
    assert_eq!(
        pick_at_world(-15.0, 0.0).as_deref(),
        Some("pcb"),
        "first prebuilt print layer region must remain pickable"
    );
    assert_eq!(
        pick_at_world(15.0, 0.0).as_deref(),
        Some("pcb"),
        "second merged prebuilt print layer region must remain pickable"
    );
    assert!(
        pick_at_world(0.0, 8.0).is_none(),
        "empty space outside both print layers and small center body must not pick"
    );

    renderer.dispose();
}

#[wasm_bindgen_test]
fn partially_covered_prebuilt_board_caches_shadow_footprint_for_reuse() {
    use boardstudio_board_mesh::{
        BoardContourInput, BoardGeometryInput, BoardMeshKey, build_board_local_geometry,
        encode_board_local_geometry,
    };

    let mut renderer = new_renderer();
    // Build a dense board (> 5000 cap triangles so it enters dense_misses) with 12-sided holes.
    let outer = [[-40.0, -40.0], [40.0, -40.0], [40.0, 40.0], [-40.0, 40.0]];
    let mut holes_pts: Vec<Vec<[f32; 2]>> = Vec::new();
    for gx in 0..14 {
        for gy in 0..14 {
            let cx = -32.0 + gx as f32 * 5.0;
            let cy = -32.0 + gy as f32 * 5.0;
            let ring: Vec<[f32; 2]> = (0..18)
                .map(|k| {
                    let a = (k as f32) * std::f32::consts::TAU / 18.0;
                    [cx + 1.0 * a.cos(), cy + 1.0 * a.sin()]
                })
                .collect();
            holes_pts.push(ring);
        }
    }
    let mut contours = vec![BoardContourInput {
        hole: false,
        points: &outer,
    }];
    for hole in &holes_pts {
        contours.push(BoardContourInput {
            hole: true,
            points: hole,
        });
    }
    let input = BoardGeometryInput {
        contours: &contours,
        holes: &[],
        surfaces: &[],
        thickness: 1.6,
    };
    let geometry = build_board_local_geometry(&input, "pcb", "light").expect("build dense board");
    let key = "wave6-cached-shadow-board";
    let packet = encode_board_local_geometry(
        BoardMeshKey {
            key: key.into(),
            fingerprint: 0xBEEF_9999,
        },
        &geometry,
    )
    .expect("encode dense board");
    let array = js_sys::Uint8Array::from(packet.as_slice());

    let board = js_rect_board(1.6, -40., -40., 40., 40.);
    js_set(
        &board,
        "prebuilt",
        &js_obj([("key", key.into()), ("buffer", array.buffer().into())]).into(),
    );
    // Partial lower-Z quad covering x in [-40, 0] at z = -1.0 beneath the PCB.
    let slab_pos: [f32; 18] = [
        -40.0, -40.0, -1.0, 0.0, -40.0, -1.0, 0.0, 40.0, -1.0, -40.0, -40.0, -1.0, 0.0, 40.0, -1.0,
        -40.0, 40.0, -1.0,
    ];
    let slab_norm: [f32; 18] = [
        0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0,
    ];
    let slab = js_mesh_entry("bottom-partial", &slab_pos, Some(&slab_norm), None);
    let scene = js_obj([
        ("revision", 1.into()),
        ("theme", "light".into()),
        ("boardStyle", "pcb".into()),
        ("view", "assembled".into()),
        ("board", board.into()),
        ("bodies", js_arr([slab.into()]).into()),
    ]);
    renderer.set_scene(scene.into()).expect("set_scene");
    renderer
        .set_state(
            js_obj([
                ("mode", "hybrid".into()),
                ("view", "assembled".into()),
                ("theme", "light".into()),
            ])
            .into(),
        )
        .expect("set_state");
    renderer.render().expect("render");

    let pcb = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "pcb" && o.shadow_caps.is_some())
        .expect("prebuilt pcb with shadow_caps");
    assert!(
        pcb.shadow_footprint.borrow().is_some(),
        "partially covered prebuilt board must cache its ShadowFootprint so body patches reuse it"
    );

    renderer.dispose();
}

#[wasm_bindgen_test]
fn magnetic_rail_and_pocket_proxies_have_distinct_colors_pose_updates_and_explosion_groups() {
    let mut renderer = new_renderer();
    let top_case = js_mesh_entry(
        "top-case",
        &[6., -4., 4., 10., -4., 4., 8., 4., 4.],
        Some(&UNIT_NORMALS),
        None,
    );
    js_set(&top_case, "explosionGroup", &JsValue::from_str("top-shell"));
    let bottom = js_mesh_entry(
        "bottom",
        &[6., -4., -2., 10., -4., -2., 8., 4., -2.],
        Some(&UNIT_NORMALS),
        None,
    );
    js_set(
        &bottom,
        "explosionGroup",
        &JsValue::from_str("bottom-shell"),
    );
    let scene: JsValue = js_obj([
        ("revision", 1.into()),
        ("keepCamera", JsValue::FALSE),
        ("board", js_rect_board(1.6, -12., -5., 12., 5.).into()),
        (
            "mechanicalStack",
            js_stack(&[("top-case", 4., 2.), ("bottom", -2., 2.)]),
        ),
        ("bodies", js_arr([top_case.into(), bottom.into()]).into()),
    ])
    .into();
    assert!(renderer.set_scene(scene).unwrap());
    renderer.resize(400, 240);
    renderer.fit();
    renderer.view("top");

    const RAIL_LOWER: &str = "live-proxy:mag-rail:r1:lower";
    const RAIL_UPPER: &str = "live-proxy:mag-rail:r1:upper";
    const POCKET_LOWER: &str = "live-proxy:mag-pocket:m1:lower";
    const POCKET_UPPER: &str = "live-proxy:mag-pocket:m1:upper";
    let ids = [RAIL_LOWER, RAIL_UPPER, POCKET_LOWER, POCKET_UPPER];

    let make_proxy = |id: &str, z: f32, group: &str| -> JsValue {
        let positions = [-1., -1., z, 1., -1., z, 0., 1., z];
        let entry = js_mesh_entry(id, &positions, Some(&UNIT_NORMALS), None);
        js_set(&entry, "explosionGroup", &JsValue::from_str(group));
        entry.into()
    };
    let proxies = [
        make_proxy(RAIL_LOWER, 2.2, "bottom-shell"),
        make_proxy(RAIL_UPPER, 3.2, "top-shell"),
        make_proxy(POCKET_LOWER, 2.2, "bottom-shell"),
        make_proxy(POCKET_UPPER, 3.2, "top-shell"),
    ];

    let identity_matrices = js_translation_matrices(4, 0., 0., 0.);
    let packet = js_frame(&ids, &identity_matrices);
    js_set(&packet, "proxies", &js_arr(proxies.clone()).into());
    renderer.set_live_preview(packet.into()).unwrap();

    assert_eq!(renderer.live_preview.proxies.len(), 4);
    fn proxy_by_id<'a>(renderer: &'a Renderer, id: &str) -> &'a RenderObject {
        renderer
            .live_preview
            .proxies
            .iter()
            .find(|p| p.id == id)
            .expect("magnetic proxy present")
    }
    let rail_base = proxy_by_id(&renderer, RAIL_LOWER)
        .object
        .material
        .physical
        .albedo;
    let pocket_base = proxy_by_id(&renderer, POCKET_LOWER)
        .object
        .material
        .physical
        .albedo;
    let case_base = renderer
        .scene
        .objects
        .iter()
        .find(|o| o.id == "bottom")
        .unwrap()
        .object
        .material
        .physical
        .albedo;
    assert_eq!(
        rail_base,
        scene::srgba(scene::body_base_color("light", RAIL_LOWER))
    );
    assert_eq!(
        pocket_base,
        scene::srgba(scene::body_base_color("light", POCKET_LOWER))
    );
    assert_ne!(rail_base, case_base);
    assert_ne!(pocket_base, case_base);
    assert_ne!(rail_base, pocket_base);
    assert_eq!(
        proxy_by_id(&renderer, RAIL_UPPER)
            .object
            .material
            .physical
            .albedo,
        rail_base
    );
    assert_eq!(
        proxy_by_id(&renderer, POCKET_UPPER)
            .object
            .material
            .physical
            .albedo,
        pocket_base
    );
    assert_eq!(pick_at(&renderer, 0., 0.), "pcb", "proxies never pick");

    let ptrs_before: Vec<_> = ids
        .iter()
        .map(|id| proxy_by_id(&renderer, id).triangles().as_ptr())
        .collect();

    // GPU pose-only Rigid2d (rail rotation + translation) and Translation (pocket)
    // updates plus Red/Amber highlight states.
    let (sin, cos) = (std::f32::consts::FRAC_PI_2).sin_cos();
    let rigid_2d = [
        cos, sin, 0., 0., -sin, cos, 0., 0., 0., 0., 1., 0., 3.5, -1.5, 0., 1.,
    ];
    let translation = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., -2.5, 4.0, 0., 1.,
    ];
    let mut moved_matrices = Vec::with_capacity(64);
    moved_matrices.extend_from_slice(&rigid_2d);
    moved_matrices.extend_from_slice(&rigid_2d);
    moved_matrices.extend_from_slice(&translation);
    moved_matrices.extend_from_slice(&translation);

    let moved_packet = js_frame(&ids, &moved_matrices);
    js_set(&moved_packet, "proxies", &js_arr(proxies.clone()).into());
    with_highlights(
        &moved_packet,
        &[
            (RAIL_LOWER, &[1., 0., 0., 1.]),
            (RAIL_UPPER, &[1., 0., 0., 1.]),
            (POCKET_LOWER, &[1., 0.65, 0., 1.]),
            (POCKET_UPPER, &[1., 0.65, 0., 1.]),
        ],
    );
    renderer.set_live_preview(moved_packet.into()).unwrap();

    for (id, prev_ptr) in ids.iter().zip(&ptrs_before) {
        assert_eq!(
            proxy_by_id(&renderer, id).triangles().as_ptr(),
            *prev_ptr,
            "unchanged proxy mesh {id} must reuse GPU upload"
        );
    }
    assert!((proxy_by_id(&renderer, RAIL_LOWER).pose.w.x - 3.5).abs() < 1e-5);
    assert!((proxy_by_id(&renderer, RAIL_UPPER).pose.w.y + 1.5).abs() < 1e-5);
    assert!((proxy_by_id(&renderer, RAIL_LOWER).pose.x.y - sin).abs() < 1e-5);
    assert!((proxy_by_id(&renderer, POCKET_LOWER).pose.w.x + 2.5).abs() < 1e-5);
    assert!((proxy_by_id(&renderer, POCKET_UPPER).pose.w.y - 4.0).abs() < 1e-5);
    assert_eq!(
        proxy_by_id(&renderer, RAIL_LOWER)
            .object
            .material
            .physical
            .albedo,
        Srgba::new(255, 0, 0, 255)
    );
    assert_eq!(
        proxy_by_id(&renderer, POCKET_UPPER)
            .object
            .material
            .physical
            .albedo,
        Srgba::new(255, 166, 0, 255)
    );

    // Clearing highlights restores distinct base colors, and exploded view
    // separates bottom-shell (lower) from top-shell (upper) proxies.
    let pose_only = js_frame(&ids, &moved_matrices);
    renderer.set_live_preview(pose_only.into()).unwrap();
    assert_eq!(
        proxy_by_id(&renderer, RAIL_LOWER)
            .object
            .material
            .physical
            .albedo,
        rail_base
    );
    assert_eq!(
        proxy_by_id(&renderer, POCKET_LOWER)
            .object
            .material
            .physical
            .albedo,
        pocket_base
    );

    let set_view = |renderer: &mut Renderer, view: &str, amount: f64| {
        let state = js_obj([
            ("view", JsValue::from_str(view)),
            ("explodeAmount", amount.into()),
        ]);
        renderer.set_state(state.into()).unwrap();
    };
    set_view(&mut renderer, "exploded", 1.0);
    assert_eq!(
        proxy_by_id(&renderer, RAIL_LOWER)
            .object
            .geometry
            .transformation()
            .w
            .z,
        -60.0
    );
    assert_eq!(
        proxy_by_id(&renderer, POCKET_LOWER)
            .object
            .geometry
            .transformation()
            .w
            .z,
        -60.0
    );
    assert_eq!(
        proxy_by_id(&renderer, RAIL_UPPER)
            .object
            .geometry
            .transformation()
            .w
            .z,
        0.0
    );
    assert_eq!(
        proxy_by_id(&renderer, POCKET_UPPER)
            .object
            .geometry
            .transformation()
            .w
            .z,
        0.0
    );

    set_view(&mut renderer, "assembled", 1.0);
    for id in ids {
        assert_eq!(
            proxy_by_id(&renderer, id)
                .object
                .geometry
                .transformation()
                .w
                .z,
            0.0
        );
    }

    renderer.dispose();
}
