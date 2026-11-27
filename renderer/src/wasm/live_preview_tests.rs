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
