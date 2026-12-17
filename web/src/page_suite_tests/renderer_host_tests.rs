fn call(receiver: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    Reflect::get(receiver, &name.into())?
        .dyn_into::<Function>()?
        .apply(receiver, &args.iter().collect::<Array>())
}

use boardstudio_application::{Scope, SessionEpoch};
use boardstudio_core::model::{PcbModel, PcbPreview, Pose2, Side, Vec2, Vec3};
use boardstudio_web_host::dom::Element;
use boardstudio_web_host::renderer_host::{
    CanvasAttributes, CaseCanvasScene, CaseSceneBase, LivePreviewBuffers, RendererModule,
    RendererPageHost, SceneMeshBuffers, SceneMeshEntry, clear_warm_pool,
};
use gloo_timers::future::TimeoutFuture;
use js_sys::{Array, Float32Array, Function, Object, Reflect};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;
use web_sys::{Event, HtmlCanvasElement};

wasm_bindgen_test_configure!(run_in_browser);

struct Fixture {
    slot: web_sys::Element,
    module: JsValue,
    log: Array,
}

impl Fixture {
    fn new(fail: &str) -> Self {
        let document = web_sys::window().unwrap().document().unwrap();
        let slot = document.create_element("div").unwrap();
        slot.set_attribute("style", "width:80px;height:60px;display:block")
            .unwrap();
        document.body().unwrap().append_child(&slot).unwrap();
        let log = Array::new();
        let module = Function::new_with_args(
            "log, fail",
            "
            const methods = ['setScene', 'setState', 'setHandles', 'resize', 'fit',
                'render', 'dispose', 'free', 'orbit', 'zoom', 'view', 'pick',
                'pointOnPlane', 'focusObjects', 'resetView', 'resetTransientView', 'setLivePreview', 'cameraPose'];
            const control = { result: true, retained: undefined, next: 0, fail: '' };
            return {
                control,
                Renderer: function () {
                    const id = ++control.next;
                    if (control.retained !== undefined) {
                        this.setSceneWithRetainedModels = (...args) => {
                            log.push([id, 'setSceneWithRetainedModels', ...args]);
                            return control.retained;
                        };
                    }
                    for (const name of methods) {
                        this[name] = (...args) => {
                            log.push([id, name, ...args]);
                            if (name === fail || name === control.fail) throw new Error(name + ' failed');
                            if (name === 'setScene') return control.result;
                            if (name === 'pointOnPlane') return new Float32Array([1, 2, 3]);
                            if (name === 'pick') return 'body';
                            if (name === 'cameraPose') return new Float32Array([1, 2, 3, 1, 1, 90, 14]);
                            if (name === 'focusObjects') return true;
                        };
                    }
                }
            };
        ",
        )
        .call2(&JsValue::NULL, &log, &fail.into())
        .unwrap();
        Self { slot, module, log }
    }

    fn canvas(&self) -> HtmlCanvasElement {
        self.slot
            .query_selector("canvas")
            .unwrap()
            .unwrap()
            .unchecked_into()
    }

    fn mount(&self) -> Result<RendererPageHost, String> {
        RendererPageHost::acquire_pooled_with_meshes(
            &RendererModule::for_tests(self.module.clone()),
            Element::from(self.slot.clone()),
            CanvasAttributes {
                accessible_name: "Renderer host test",
                case_viewer: false,
            },
            boardstudio_web_host::renderer_host::PooledSceneRequest {
                input: serde_json::json!({}),
                meshes: &SceneMeshBuffers::default(),
                sequence: 1,
                scene_key: None,
                case_scene: None,
                initial_pose: None,
                initial_display_state: None,
            },
            Rc::new(|_| {}),
        )
    }

    fn calls(&self, instance: u32, method: &str) -> Vec<Array> {
        self.log
            .iter()
            .map(|entry| entry.unchecked_into::<Array>())
            .filter(|entry| {
                entry.get(0).as_f64() == Some(f64::from(instance))
                    && entry.get(1).as_string().as_deref() == Some(method)
            })
            .collect()
    }

    fn event(&self, name: &str) -> Event {
        let init = web_sys::EventInit::new();
        init.set_cancelable(true);
        let event = Event::new_with_event_init_dict(name, &init).unwrap();
        self.canvas().dispatch_event(&event).unwrap();
        event
    }

    fn state(&self) -> Option<String> {
        self.canvas().get_attribute("data-renderer-state")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.slot.remove();
    }
}

/// Owns the shared warm pool for one test: starts and ends it empty, so a parked
/// renderer never leaks into the next test even when an assertion fails.
struct WarmPool;

impl WarmPool {
    fn isolated() -> Self {
        clear_warm_pool();
        Self
    }
}

impl Drop for WarmPool {
    fn drop(&mut self) {
        clear_warm_pool();
    }
}

struct Slots(Vec<web_sys::Element>);

impl Slots {
    fn new(sizes: &[(u32, u32)]) -> Self {
        let document = web_sys::window().unwrap().document().unwrap();
        Self(
            sizes
                .iter()
                .map(|(width, height)| {
                    let slot = document.create_element("div").unwrap();
                    slot.set_attribute(
                        "style",
                        &format!("width:{width}px;height:{height}px;display:block"),
                    )
                    .unwrap();
                    document.body().unwrap().append_child(&slot).unwrap();
                    slot
                })
                .collect(),
        )
    }
}

impl Drop for Slots {
    fn drop(&mut self) {
        for slot in &self.0 {
            slot.remove();
        }
    }
}

fn acquire(
    module: &RendererModule,
    slot: &web_sys::Element,
    attrs: CanvasAttributes<'_>,
    scene_key: &str,
    pose: Option<&str>,
) -> RendererPageHost {
    RendererPageHost::acquire_pooled_with_meshes(
        module,
        Element::from(slot.clone()),
        attrs,
        boardstudio_web_host::renderer_host::PooledSceneRequest {
            input: serde_json::json!({}),
            meshes: &SceneMeshBuffers::default(),
            sequence: 1,
            scene_key: Some(scene_key.to_owned()),
            case_scene: None,
            initial_pose: pose,
            initial_display_state: Some(serde_json::json!({"mode": "solid"})),
        },
        Rc::new(|_| {}),
    )
    .unwrap()
}

fn submit_scene(
    host: &RendererPageHost,
    input: serde_json::Value,
    sequence: u64,
) -> Result<bool, String> {
    host.submit_scene_with_meshes_keyed(input, &SceneMeshBuffers::default(), sequence, None, None)
}

async fn settle() {
    TimeoutFuture::new(100).await;
}

fn mounted(fail: &str) -> (Fixture, RendererPageHost) {
    let fixture = Fixture::new(fail);
    let host = fixture.mount().unwrap();
    (fixture, host)
}

#[wasm_bindgen_test]
fn model_buffers_share_only_within_each_complete_packet() {
    let fixture = Fixture::new("");
    let control = Reflect::get(&fixture.module, &"control".into()).unwrap();
    Reflect::set(&control, &"retained".into(), &JsValue::FALSE).unwrap();
    let host = fixture.mount().unwrap();
    let first = SceneMeshEntry {
        id: "front".into(),
        name: Some("same.step".into()),
        color: Some("#ff0000".into()),
        explosion_group: None,
        positions: Rc::from([-0.0, 2.0, 3.0]),
        normals: Rc::from([0.0, 0.0, 1.0]),
        colors: None,
        lines: Some(Rc::from([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])),
        edge_starts: None,
        edge_ends: None,
    };
    let mut back = first.clone();
    back.id = "back".into();
    back.color = Some("#0000ff".into());
    let mut replacement = back.clone();
    replacement.positions = Rc::from([4.0, 2.0, 3.0]);
    let preview = PcbPreview {
        revision: 0,
        thickness: 1.6,
        contours: Vec::new(),
        surfaces: Vec::new(),
        holes: Vec::new(),
        models: [("front", Side::Front, 1.0), ("back", Side::Back, 5.0)]
            .map(|(id, side, x)| PcbModel {
                id: id.into(),
                reference: id.into(),
                path: "same.step".into(),
                pose: Pose2 {
                    at: Vec2 { x, y: 0.0 },
                    rotation: 45.0,
                },
                side,
                offset: Vec3::default(),
                rotation: Vec3::default(),
                scale: Vec3 {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            })
            .into(),
        diagnostics: Vec::new(),
    };
    let mut source = SceneMeshBuffers {
        models: vec![first, back],
        base_scene: Some(Rc::new(CaseSceneBase::new(preview, Vec::new(), None))),
        ..Default::default()
    };
    let scene_packet = |instance, packet: usize| fixture.calls(instance, "setScene")[packet].get(2);
    let model_rows = |scene: &JsValue| {
        Reflect::get(scene, &"models".into())
            .unwrap()
            .unchecked_into::<Array>()
    };
    let templates = |scene: &JsValue| {
        let value = Reflect::get(scene, &"meshTemplates".into()).unwrap();
        if value.is_undefined() {
            None
        } else {
            Some(value.unchecked_into::<Array>())
        }
    };
    let field =
        |rows: &Array, index, key: &str| Reflect::get(&rows.get(index), &key.into()).unwrap();
    let buffer = |scene: &JsValue, rows: &Array, index, key: &str| {
        let mesh = field(rows, index, "mesh");
        let template_id = Reflect::get(&mesh, &"templateId".into()).unwrap();
        if let Some(id) = template_id.as_f64() {
            let entry = templates(scene).unwrap().get(id as u32);
            Reflect::get(&entry, &key.into()).unwrap()
        } else {
            Reflect::get(&mesh, &key.into()).unwrap()
        }
    };
    let submit = |source: &SceneMeshBuffers, sequence| {
        host.submit_scene_with_meshes_keyed(
            serde_json::json!({
                "view": "assembled", "keepCamera": true,
                "hidden": [], "mechanicalStack": []
            }),
            source,
            sequence,
            None,
            None,
        )
        .unwrap()
    };
    assert!(submit(&source, 2));
    let initial_scene = scene_packet(1, 1);
    let initial = model_rows(&initial_scene);
    assert_eq!(initial.length(), 0);
    let packed = Reflect::get(&initial_scene, &"packedTemplateModels".into()).unwrap();
    assert!(!packed.is_undefined());
    assert_eq!(
        Reflect::get(&packed, &"count".into()).unwrap().as_f64(),
        Some(2.0)
    );
    assert_eq!(
        Reflect::get(&packed, &"ids".into())
            .unwrap()
            .as_string()
            .as_deref(),
        Some("front\0back")
    );
    let color_table = Reflect::get(&packed, &"colorTable".into())
        .unwrap()
        .unchecked_into::<Array>();
    let color_indices = Reflect::get(&packed, &"colorIndices".into())
        .unwrap()
        .unchecked_into::<js_sys::Uint32Array>();
    assert_eq!(color_indices.length(), 2);
    assert_eq!(
        color_table
            .get(color_indices.get_index(1))
            .as_string()
            .as_deref(),
        Some("#0000ff")
    );
    let slots = Reflect::get(&packed, &"slots".into())
        .unwrap()
        .unchecked_into::<js_sys::Uint32Array>();
    assert_eq!(slots.to_vec(), vec![0, 1]);
    let template_ids = Reflect::get(&packed, &"templateIds".into())
        .unwrap()
        .unchecked_into::<js_sys::Uint32Array>();
    assert_eq!(template_ids.to_vec(), vec![0, 0]);
    let initial_templates = templates(&initial_scene).unwrap();
    assert_eq!(initial_templates.length(), 1);
    let template0 = initial_templates.get(0);
    for key in ["positions", "normals", "lines"] {
        assert!(
            Reflect::get(&template0, &key.into())
                .unwrap()
                .is_instance_of::<Float32Array>()
        );
    }
    let positions = Reflect::get(&template0, &"positions".into())
        .unwrap()
        .unchecked_into::<Float32Array>();
    assert_eq!(positions.get_index(0).to_bits(), (-0.0_f32).to_bits());

    source.models[1] = replacement;
    assert!(submit(&source, 3));
    let retained = fixture.calls(1, "setSceneWithRetainedModels");
    assert_eq!(retained.len(), 1);
    let attempt_scene = retained[0].get(2);
    let attempt = model_rows(&attempt_scene);
    assert_eq!(field(&attempt, 0, "retain").as_bool(), Some(true));
    assert!(field(&attempt, 0, "mesh").is_undefined());
    let updated_scene = scene_packet(1, 2);
    let updated = model_rows(&updated_scene);
    assert!(templates(&updated_scene).is_none());
    assert!(!Object::is(
        &buffer(&updated_scene, &updated, 0, "positions"),
        &positions
    ));
    assert!(!Object::is(
        &buffer(&updated_scene, &updated, 0, "positions"),
        &buffer(&updated_scene, &updated, 1, "positions")
    ));
    let updated_back =
        buffer(&updated_scene, &updated, 1, "positions").unchecked_into::<Float32Array>();
    assert_eq!(updated_back.get_index(0), 4.0);
    assert!(!Object::is(
        &buffer(&attempt_scene, &attempt, 1, "positions"),
        &updated_back
    ));
    assert!(Object::is(
        &buffer(&updated_scene, &updated, 0, "normals"),
        &buffer(&updated_scene, &updated, 1, "normals")
    ));

    Reflect::set(&control, &"retained".into(), &JsValue::TRUE).unwrap();
    source.models[1].positions = Rc::from([8.0, 2.0, 3.0]);
    assert!(submit(&source, 4));
    assert_eq!(fixture.calls(1, "setScene").len(), 3);
    let accepted = fixture.calls(1, "setSceneWithRetainedModels");
    let accepted = model_rows(&accepted[1].get(2));
    assert_eq!(field(&accepted, 0, "retain").as_bool(), Some(true));

    Reflect::set(&control, &"retained".into(), &JsValue::FALSE).unwrap();
    Reflect::set(&control, &"result".into(), &JsValue::FALSE).unwrap();
    source.models.truncate(1);
    assert!(!submit(&source, 5));
    assert_eq!(model_rows(&scene_packet(1, 3)).length(), 1);
    Reflect::set(&control, &"result".into(), &JsValue::TRUE).unwrap();
    fixture.event("webglcontextlost");
    fixture.event("webglcontextrestored");
    let replay_scene = scene_packet(2, 0);
    let replay = model_rows(&replay_scene);
    assert_eq!(replay.length(), 2);
    assert!(Object::is(
        &buffer(&replay_scene, &replay, 0, "normals"),
        &buffer(&replay_scene, &replay, 1, "normals")
    ));
    let replay_back =
        buffer(&replay_scene, &replay, 1, "positions").unchecked_into::<Float32Array>();
    assert!(!Object::is(&replay_back, &updated_back));
    assert_eq!(replay_back.get_index(0), 8.0);
}

fn live_frame() -> LivePreviewBuffers {
    LivePreviewBuffers {
        ids: vec!["left/sw".into()],
        matrices: vec![
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 5., -3., 0., 1.,
        ],
        board_outline: None,
        highlights: Vec::new(),
        proxies: Vec::new(),
    }
}

#[wasm_bindgen_test]
fn live_preview_packets_replay_after_scene_and_clear_on_cancel_or_acceptance() {
    let (f, host) = mounted("");
    host.set_display_state(serde_json::json!({})).unwrap();
    host.set_handles(serde_json::json!([])).unwrap();
    let mut frame = live_frame();
    let expected = frame.matrices.clone();
    host.set_live_preview(Some(&frame)).unwrap();
    frame.matrices[12] = 20.;
    let restore = || {
        f.event("webglcontextlost");
        f.event("webglcontextrestored");
    };
    assert_eq!(
        f.canvas()
            .get_attribute("data-scene-submissions")
            .as_deref(),
        Some("1")
    );

    // Rejected submissions preserve the current drag and do not count as uploads.
    let control = Reflect::get(&f.module, &"control".into()).unwrap();
    Reflect::set(&control, &"result".into(), &false.into()).unwrap();
    assert_eq!(submit_scene(&host, serde_json::json!({}), 2), Ok(false));
    assert_eq!(
        f.canvas()
            .get_attribute("data-scene-submissions")
            .as_deref(),
        Some("1")
    );
    Reflect::set(&control, &"result".into(), &true.into()).unwrap();
    restore();
    let order: Vec<_> = f
        .log
        .iter()
        .map(|entry| entry.unchecked_into::<Array>())
        .filter(|entry| entry.get(0).as_f64() == Some(2.))
        .filter_map(|entry| entry.get(1).as_string())
        .filter(|method| {
            [
                "setScene",
                "setState",
                "setHandles",
                "setLivePreview",
                "fit",
            ]
            .contains(&method.as_str())
        })
        .collect();
    assert_eq!(
        order,
        [
            "setScene",
            "setState",
            "setHandles",
            "setLivePreview",
            "fit"
        ]
    );
    let packet = f.calls(2, "setLivePreview")[0].get(2);
    let ids: Array = Reflect::get(&packet, &"ids".into())
        .unwrap()
        .dyn_into()
        .unwrap();
    assert_eq!(ids.get(0).as_string().as_deref(), Some("left/sw"));
    let matrices: Float32Array = Reflect::get(&packet, &"matrices".into())
        .unwrap()
        .dyn_into()
        .unwrap();
    assert_eq!(matrices.to_vec(), expected);

    host.set_live_preview(None).unwrap();
    assert!(f.calls(2, "setLivePreview")[1].get(2).is_null());
    restore();
    assert!(f.calls(3, "setLivePreview").is_empty());

    host.set_live_preview(Some(&frame)).unwrap();
    assert_eq!(submit_scene(&host, serde_json::json!({}), 3), Ok(true));
    assert_eq!(
        f.canvas()
            .get_attribute("data-scene-submissions")
            .as_deref(),
        Some("2")
    );
    restore();
    assert!(f.calls(4, "setLivePreview").is_empty());
    assert_eq!(f.calls(4, "setScene").len(), 1);
}

#[wasm_bindgen_test]
async fn scene_sequences_are_monotonic_and_only_accepted_updates_draw() {
    let (f, host) = mounted("");
    settle().await;
    let renders = f.calls(1, "render").len();
    let scene = serde_json::json!({});
    let control = Reflect::get(&f.module, &"control".into()).unwrap();
    for (sequence, result) in [(2, false.into()), (3, JsValue::UNDEFINED)] {
        Reflect::set(&control, &"result".into(), &result).unwrap();
        assert_ne!(submit_scene(&host, scene.clone(), sequence), Ok(true));
        assert!(submit_scene(&host, scene.clone(), sequence).is_err());
    }
    settle().await;
    assert_eq!(f.calls(1, "render").len(), renders);
    Reflect::set(&control, &"result".into(), &true.into()).unwrap();
    assert_eq!(submit_scene(&host, scene, 4), Ok(true));
    settle().await;
    assert_eq!(f.calls(1, "render").len(), renders + 1);
    assert_eq!(f.calls(1, "setScene").len(), 4);
}

#[wasm_bindgen_test]
async fn observer_resizes_backing_buffer_and_teardown_stops_draws() {
    let (f, host) = mounted("");
    f.canvas().style().set_property("width", "125px").unwrap();
    settle().await;
    let dpr = web_sys::window().unwrap().device_pixel_ratio().max(1.0);
    assert_eq!(f.canvas().width(), (125.0 * dpr).round() as u32);
    let resize = f.calls(1, "resize");
    assert_eq!(
        resize.last().unwrap().get(2).as_f64(),
        Some(f64::from(f.canvas().width()))
    );
    assert!(host.pick_at_client(10.0, 10.0).unwrap().is_some());
    host.dispose().unwrap();
    host.dispose().unwrap();
    drop(host);
    let log = f.log.length();
    f.canvas().style().set_property("width", "140px").unwrap();
    f.event("webglcontextrestored");
    settle().await;
    assert_eq!(f.log.length(), log);
    assert_eq!(f.calls(1, "free").len(), 1);
    assert_eq!(f.state().as_deref(), Some("disposed"));
}

#[wasm_bindgen_test]
fn dpr_change_replaces_its_listener_and_resizes_the_canvas() {
    let window = web_sys::window().unwrap();
    let window = window.unchecked_ref::<Object>();
    // Record the resolution queries the host watches, in creation order.
    let queries = Array::new();
    let media_key = JsValue::from_str("matchMedia");
    // `matchMedia` is an own property of the window, so put the original back.
    let original_media = Reflect::get(window, &media_key).unwrap();
    Reflect::set(
        window,
        &media_key,
        &Function::new_with_args(
            "original, queries",
            "return function (query) {
                const list = original.call(this, query);
                if (query.startsWith('(resolution')) queries.push(list);
                return list;
            };",
        )
        .call2(&JsValue::NULL, &original_media, &queries)
        .unwrap(),
    )
    .unwrap();
    let (f, _host) = mounted("");
    let key = JsValue::from_str("devicePixelRatio");
    let previous = Object::get_own_property_descriptor(window, &key);
    let descriptor = Object::new();
    Reflect::set(&descriptor, &"configurable".into(), &true.into()).unwrap();
    Reflect::set(&descriptor, &"value".into(), &2.0.into()).unwrap();
    Object::define_property(window, &key, &descriptor);

    let previous_query: web_sys::MediaQueryList = queries.get(0).unchecked_into();
    let dispatched = previous_query.dispatch_event(&Event::new("change").unwrap());
    let changed_width = f.canvas().width();
    let watched = queries.length();
    // The replaced listener is gone: the stale query must not watch again.
    let stale = previous_query.dispatch_event(&Event::new("change").unwrap());
    let rewatched = queries.length();

    Reflect::set(window, &media_key, &original_media).unwrap();
    if previous.is_undefined() {
        Reflect::delete_property(window, &key).unwrap();
    } else {
        Object::define_property(window, &key, previous.unchecked_ref());
    }
    dispatched.unwrap();
    stale.unwrap();
    assert_eq!(changed_width, 160);
    assert_eq!(watched, 2, "a DPR change watches a fresh query");
    assert_eq!(rewatched, watched);
}

#[wasm_bindgen_test]
async fn lost_context_blocks_input_and_restoration_replays_latest_packets() {
    let (f, host) = mounted("");
    // Use the real WebGL context if available. The lifecycle still receives native DOM events.
    let gl = f.canvas().get_context("webgl2").unwrap();
    assert!(submit_scene(&host, serde_json::json!({}), 5).unwrap());
    host.set_display_state(serde_json::json!({})).unwrap();
    host.set_handles(serde_json::json!([])).unwrap();
    assert!(f.event("webglcontextlost").default_prevented());
    assert_eq!(f.state().as_deref(), Some("context-lost"));
    assert!(host.zoom(1.1).is_err());
    assert!(host.pick_at_client(5.0, 5.0).is_err());
    settle().await;
    assert!(f.calls(1, "render").is_empty());
    f.event("webglcontextrestored");
    settle().await;
    assert_eq!(f.state().as_deref(), Some("active"));
    let scene = f.calls(2, "setScene")[0].get(2);
    assert_eq!(
        Reflect::get(&scene, &"revision".into()).unwrap().as_f64(),
        Some(5.0)
    );
    for method in ["setState", "setHandles", "fit", "render"] {
        assert_eq!(f.calls(2, method).len(), 1, "{method}");
    }
    assert_eq!(f.calls(1, "free").len(), 1);
    host.dispose().unwrap();
    if let Some(gl) = gl {
        let extension = call(gl.as_ref(), "getExtension", &["WEBGL_lose_context".into()]).unwrap();
        if !extension.is_null() {
            settle().await;
            assert_eq!(
                call(gl.as_ref(), "isContextLost", &[]).unwrap().as_bool(),
                Some(true)
            );
        }
    }
}

#[wasm_bindgen_test]
async fn initialization_and_frame_failure_stop_and_release_the_renderer() {
    let failed = Fixture::new("setScene");
    assert!(failed.mount().err().unwrap().contains("setScene failed"));
    assert_eq!(failed.calls(1, "free").len(), 1);
    assert_eq!(failed.state().as_deref(), Some("disposed"));

    let (frame, host) = mounted("render");
    settle().await;
    assert_eq!(frame.state().as_deref(), Some("frame-failed"));
    assert!(host.fit().is_err());
    frame
        .canvas()
        .style()
        .set_property("width", "72px")
        .unwrap();
    settle().await;
    assert_eq!(frame.calls(1, "render").len(), 1);
    drop(host);
    assert_eq!(frame.calls(1, "free").len(), 1);
}

#[wasm_bindgen_test]
async fn resize_redraw_failure_parks_the_canvas_and_restore_recovers() {
    let (f, host) = mounted("");
    assert!(submit_scene(&host, serde_json::json!({}), 2).unwrap());
    settle().await;
    assert!(!f.calls(1, "render").is_empty());
    let control = Reflect::get(&f.module, &"control".into()).unwrap();
    Reflect::set(&control, &"fail".into(), &"render".into()).unwrap();
    f.canvas().style().set_property("width", "131px").unwrap();
    settle().await;
    let dpr = web_sys::window().unwrap().device_pixel_ratio().max(1.0);
    assert_eq!(f.state().as_deref(), Some("frame-failed"));
    // Resize bookkeeping (backing size, CSS size, DPR) completes even though
    // the redraw failed and parked the canvas; DPR/resize counts are host
    // `Cell`s now, so the backing width is the observable proof.
    assert_eq!(f.canvas().width(), (131.0 * dpr).round() as u32);
    assert!(host.fit().is_err(), "a parked canvas refuses input");

    Reflect::set(&control, &"fail".into(), &"".into()).unwrap();
    f.event("webglcontextrestored");
    settle().await;
    assert_eq!(f.state().as_deref(), Some("active"));
    assert!(!f.calls(2, "render").is_empty());
    host.dispose().unwrap();
}

#[wasm_bindgen_test]
async fn pooled_host_reuses_renderer_and_skips_redundant_scene_upload() {
    let _pool = WarmPool::isolated();
    let fixture = Fixture::new("");
    let slots = Slots::new(&[(100, 80), (120, 90)]);
    let (slot_a, slot_b) = (&slots.0[0], &slots.0[1]);
    let module = RendererModule::for_tests(fixture.module.clone());
    let attrs = CanvasAttributes {
        accessible_name: "Pooled 3D test",
        case_viewer: false,
    };
    let pose = Some("pose:0,0,0,-1.57,1.57,100,8");

    // First acquire: cold construct + initial setScene + pose command (skips fit).
    let host_a = acquire(&module, slot_a, attrs, "layout:board-1", pose);
    settle().await;
    let canvas_a = slot_a.query_selector("canvas").unwrap().unwrap();
    assert_eq!(
        canvas_a.get_attribute("data-renderer-state").as_deref(),
        Some("active")
    );
    assert_eq!(fixture.calls(1, "setScene").len(), 1);
    assert_eq!(fixture.calls(1, "fit").len(), 0);
    assert_eq!(fixture.calls(1, "view").len(), 1);
    assert!(canvas_a.get_attribute("data-render-submissions").is_some());

    // The live packet belongs to this lease, even when the next lease reuses the scene.
    assert!(!host_a.reused_initial_scene());
    host_a
        .set_display_state(serde_json::json!({"mode": "solid"}))
        .unwrap();
    host_a.set_live_preview(Some(&live_frame())).unwrap();
    assert_eq!(
        canvas_a.get_attribute("data-scene-submissions").as_deref(),
        Some("1")
    );
    // Park detaches the canvas from the DOM without disposing or freeing the renderer.
    host_a.park().unwrap();
    drop(host_a);
    assert!(slot_a.query_selector("canvas").unwrap().is_none());
    assert_eq!(fixture.calls(1, "free").len(), 0);
    assert_eq!(fixture.calls(1, "dispose").len(), 0);

    // Second acquire with the SAME scene_key reuses Renderer #1, skips setScene,
    // and forgets the previous view's display state and debug counters.
    let host_b = acquire(&module, slot_b, attrs, "layout:board-1", pose);
    let canvas_b = slot_b.query_selector("canvas").unwrap().unwrap();
    assert!(Object::is(canvas_a.as_ref(), canvas_b.as_ref()));
    assert!(canvas_b.get_attribute("data-render-submissions").is_none());
    settle().await;
    assert_eq!(fixture.calls(2, "setScene").len(), 0);
    assert_eq!(fixture.calls(1, "setScene").len(), 1);
    assert!(fixture.calls(1, "resetView").is_empty());
    assert_eq!(fixture.calls(1, "resetTransientView").len(), 1);
    assert!(host_b.reused_initial_scene());
    assert!(host_b.display_matches(&serde_json::json!({"mode": "solid"})));
    assert_eq!(host_b.scene_key().as_deref(), Some("layout:board-1"));
    assert!(canvas_b.get_attribute("data-scene-submissions").is_none());
    for name in ["webglcontextlost", "webglcontextrestored"] {
        canvas_b.dispatch_event(&Event::new(name).unwrap()).unwrap();
    }
    assert_eq!(fixture.calls(2, "setScene").len(), 1);
    assert!(fixture.calls(2, "setLivePreview").is_empty());
    assert!(canvas_b.get_attribute("data-scene-submissions").is_none());

    // Distinct keyed scenes allocate separate warm slots up to capacity (3) without
    // clobbering the parked "layout:board-1" canvas; a 4th distinct scene_key reuses
    // the oldest LRU renderer (restored Renderer #2) and stamps a strictly monotonic
    // internal revision (> 1) even though caller sequence resets to 1.
    host_b.park().unwrap();
    drop(host_b);
    let host_2 = acquire(&module, slot_a, attrs, "layout:board-2", None);
    let canvas_2 = slot_a.query_selector("canvas").unwrap().unwrap();
    assert!(!Object::is(canvas_a.as_ref(), canvas_2.as_ref()));
    host_2.park().unwrap();
    drop(host_2);
    let host_3 = acquire(&module, slot_b, attrs, "layout:board-3", None);
    host_3.park().unwrap();
    drop(host_3);

    let scratch = RendererPageHost::acquire_pooled_with_meshes(
        &module,
        Element::from(slot_b.clone()),
        attrs,
        boardstudio_web_host::renderer_host::PooledSceneRequest {
            input: serde_json::json!({}),
            meshes: &SceneMeshBuffers::default(),
            sequence: 1,
            scene_key: None,
            case_scene: None,
            initial_pose: None,
            initial_display_state: None,
        },
        Rc::new(|_| {}),
    )
    .unwrap();
    assert!(!Object::is(
        canvas_a.as_ref(),
        slot_b.query_selector("canvas").unwrap().unwrap().as_ref()
    ));
    scratch.park().unwrap();
    assert!(
        slot_b
            .query_selector("canvas[data-renderer-state=disposed]")
            .unwrap()
            .is_some()
    );

    let host_c = acquire(
        &module,
        slot_a,
        CanvasAttributes {
            accessible_name: "Case test",
            case_viewer: true,
        },
        "layout:board-4",
        None,
    );
    settle().await;
    let canvas_c = slot_a.query_selector("canvas").unwrap().unwrap();
    assert!(Object::is(canvas_a.as_ref(), canvas_c.as_ref()));
    assert_eq!(
        canvas_c.get_attribute("data-case-viewer-canvas").as_deref(),
        Some("true")
    );
    host_c
        .set_canvas_attributes(CanvasAttributes {
            accessible_name: "Layout test",
            case_viewer: false,
        })
        .unwrap();
    assert_eq!(canvas_c.get_attribute("data-case-viewer-canvas"), None);
    assert_eq!(
        canvas_c.get_attribute("aria-label").as_deref(),
        Some("Layout test")
    );
    let scenes = fixture.calls(2, "setScene");
    assert_eq!(scenes.len(), 2);
    let rev2 = Reflect::get(&scenes[1].get(2), &"revision".into())
        .unwrap()
        .as_f64();
    assert_eq!(rev2, Some(2.0));
    // One `fit` from the earlier `webglcontextrestored` replay on Renderer #2;
    // `host_c`'s fresh `"layout:board-4"` upload relies on `setScene`'s initial fit.
    assert_eq!(fixture.calls(2, "fit").len(), 1);

    host_c.park().unwrap();
    drop(host_c);
    clear_warm_pool();
    assert_eq!(fixture.calls(2, "free").len(), 1);
}

#[wasm_bindgen_test]
async fn stale_pooled_host_wrapper_never_touches_the_reacquired_renderer() {
    let _pool = WarmPool::isolated();
    let fixture = Fixture::new("");
    let slots = Slots::new(&[(100, 80), (120, 90)]);
    let module = RendererModule::for_tests(fixture.module.clone());
    let attrs = CanvasAttributes {
        accessible_name: "Pooled 3D test",
        case_viewer: false,
    };

    let old = acquire(&module, &slots.0[0], attrs, "layout:board-1", None);
    old.park().unwrap();
    let new = acquire(&module, &slots.0[1], attrs, "layout:board-1", None);
    let canvas = slots.0[1].query_selector("canvas").unwrap().unwrap();

    // The old view's wrapper is stale: it cannot drive, park or dispose the canvas.
    assert!(old.view("top").is_err());
    assert!(old.camera_pose().is_none());
    assert!(old.scene_key().is_none());
    old.park().unwrap();
    old.dispose().unwrap();
    drop(old);
    settle().await;

    assert_eq!(
        canvas.get_attribute("data-renderer-state").as_deref(),
        Some("active")
    );
    assert!(slots.0[1].contains(Some(&canvas)));
    assert!(fixture.calls(1, "free").is_empty());
    assert!(fixture.calls(1, "dispose").is_empty());
    assert!(fixture.calls(1, "view").is_empty());
    new.fit().unwrap();
    drop(new);
    assert_eq!(fixture.calls(1, "free").len(), 1);
}

#[wasm_bindgen_test]
fn complete_case_scene_survives_a_same_location_incomplete_projection() {
    let _pool = WarmPool::isolated();
    let fixture = Fixture::new("");
    let slots = Slots::new(&[(100, 80), (100, 80)]);
    let module = RendererModule::for_tests(fixture.module.clone());
    let scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 1,
        document_id: "project".into(),
        board_id: "split".into(),
        instance_id: Some("left".into()),
    };
    let acquire_case = |index: usize, key: &str, scope: &Scope, pcb_ready| {
        RendererPageHost::acquire_pooled_with_meshes(
            &module,
            Element::from(slots.0[index].clone()),
            CanvasAttributes {
                accessible_name: "Case",
                case_viewer: true,
            },
            boardstudio_web_host::renderer_host::PooledSceneRequest {
                input: serde_json::json!({"label": key}),
                meshes: &SceneMeshBuffers::default(),
                sequence: 1,
                scene_key: Some(key.into()),
                case_scene: Some(CaseCanvasScene { scope, pcb_ready }),
                initial_pose: None,
                initial_display_state: None,
            },
            Rc::new(|_| {}),
        )
        .unwrap()
    };
    let initial = acquire_case(0, "complete", &scope, true);
    initial
        .set_display_state(serde_json::json!({"selectedLayer": "pcb"}))
        .unwrap();
    initial.park().unwrap();
    let right = Scope {
        instance_id: Some("right".into()),
        ..scope.clone()
    };
    let other_project = Scope {
        session_epoch: SessionEpoch(2),
        ..scope.clone()
    };
    for (different_scope, key) in [(&right, "right"), (&other_project, "other-project")] {
        let cold = acquire_case(1, key, different_scope, false);
        assert!(!cold.reused_initial_scene());
        cold.dispose().unwrap();
    }
    let revisit = Scope {
        scope_epoch: 2,
        ..scope
    };
    let retained = acquire_case(1, "outline", &revisit, false);
    assert_eq!(retained.scene_key().as_deref(), Some("complete"));
    assert!(retained.display_matches(&serde_json::json!({"selectedLayer": "pcb"})));
    assert_eq!(fixture.calls(1, "setScene").len(), 1);
    assert!(fixture.calls(1, "fit").is_empty());
    assert_eq!(
        fixture.calls(1, "view")[0].get(2).as_string().as_deref(),
        Some("pose:1,2,3,1,1,90,14")
    );
    let submit = |sequence, pcb_ready| {
        retained.submit_scene_with_meshes_keyed(
            serde_json::json!({"label": "replacement"}),
            &SceneMeshBuffers::default(),
            sequence,
            Some("replacement".into()),
            Some(CaseCanvasScene {
                scope: &revisit,
                pcb_ready,
            }),
        )
    };
    assert!(!submit(2, false).unwrap());
    assert!(submit(2, true).is_err());
    assert!(submit(3, true).unwrap());
    assert_eq!(retained.scene_key().as_deref(), Some("replacement"));
    assert_eq!(fixture.calls(1, "setScene").len(), 2);
    retained.park().unwrap();
    clear_warm_pool();
    let cold = acquire_case(1, "outline-after-eviction", &revisit, false);
    assert_eq!(cold.scene_key().as_deref(), Some("outline-after-eviction"));
}

#[wasm_bindgen_test]
fn cold_acquire_applies_initial_display_state_before_set_scene_and_warm_reuse_skips_it() {
    clear_warm_pool();
    let fixture = Fixture::new("");
    let module = RendererModule::for_tests(fixture.module.clone());
    let slots = Slots::new(&[(320, 200)]);
    let state = serde_json::json!({"mode": "hybrid", "view": "assembled"});
    let acquire = || {
        RendererPageHost::acquire_pooled_with_meshes(
            &module,
            Element::from(slots.0[0].clone()),
            CanvasAttributes {
                accessible_name: "Case 3D view",
                case_viewer: true,
            },
            boardstudio_web_host::renderer_host::PooledSceneRequest {
                input: serde_json::json!({}),
                meshes: &SceneMeshBuffers::default(),
                sequence: 1,
                scene_key: Some("phase-b-key".into()),
                case_scene: None,
                initial_pose: None,
                initial_display_state: Some(state.clone()),
            },
            Rc::new(|_| {}),
        )
        .unwrap()
    };
    let host = acquire();
    assert!(host.display_matches(&state));
    let log: Vec<String> = fixture
        .log
        .iter()
        .filter_map(|entry| {
            let entry = Array::from(&entry);
            (entry.get(0).as_f64() == Some(1.0))
                .then(|| entry.get(1).as_string())
                .flatten()
        })
        .collect();
    let set_state_pos = log.iter().position(|name| name == "setState");
    let set_scene_pos = log.iter().position(|name| name == "setScene");
    assert_eq!(
        fixture.calls(1, "setState").len(),
        1,
        "cold acquire must issue exactly one setState"
    );
    assert!(
        set_state_pos.zip(set_scene_pos).is_some_and(|(a, b)| a < b),
        "cold acquire must call setState before setScene: {log:?}"
    );
    host.park().unwrap();

    // Warm reuse must not issue any additional setState.
    let reused = acquire();
    assert!(reused.reused_initial_scene());
    assert!(reused.display_matches(&state));
    assert_eq!(
        fixture.calls(1, "setState").len(),
        1,
        "warm reuse must not issue a second setState"
    );
    reused.dispose().unwrap();
}
