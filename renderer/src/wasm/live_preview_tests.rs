use super::*;
use js_sys::{Array, Function};
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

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
        assert_eq!(item.edges.geometry.transformation().w.y, y);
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
    let uploaded_ptr = renderer.proxies[0].triangles.as_ptr();

    // Resending the identical mesh reuses the GPU upload (poses/tints only).
    let packet = frame(&[PROXY], 6.);
    with_proxies(&packet, &[proxy_entry(PROXY, &positions, &normals)]);
    with_highlights(&packet, &[(PROXY, [1., 0., 0., 1.])]);
    renderer.set_live_preview(packet.into()).unwrap();
    assert_eq!(
        renderer.proxies[0].triangles.as_ptr(),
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
