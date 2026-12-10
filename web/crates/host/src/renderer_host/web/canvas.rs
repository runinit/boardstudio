use super::super::{CaseCanvasScene, RendererStatus};
use super::packets::{Callback, Canvas, Frame, Listener, PACKETS, scene_packet};
use crate::dom::js_error;
use js_sys::{Array, Float32Array, Function, Reflect};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Event, EventTarget, HtmlCanvasElement, ResizeObserver};

impl Canvas {
    /// Backing-buffer device-pixel ratio. Desktop keeps the exact HiDPI ratio;
    /// coarse-pointer (touch/mobile) devices cap it so a 3x phone tile GPU does
    /// not render 9x the pixels of the CSS viewport.
    fn effective_dpr(raw_dpr: f64, coarse_pointer: bool) -> f64 {
        if coarse_pointer {
            raw_dpr.clamp(1.0, 1.5)
        } else {
            raw_dpr.max(1.0)
        }
    }

    /// Whether the device's primary pointer is coarse (touch-first). Resolved
    /// through a media query; browsers without it fall back to the fine path.
    pub(super) fn coarse_pointer(&self) -> bool {
        self.window
            .match_media("(pointer: coarse)")
            .ok()
            .flatten()
            .is_some_and(|query| query.matches())
    }

    /// Keep 2x2 SSAA disabled on coarse-pointer devices. Idempotent per renderer
    /// object, and a no-op for older renderer builds without the method.
    fn sync_supersample(&self, coarse_pointer: bool) {
        if !self.has_method("setSupersampleEnabled") {
            return;
        }
        if self.coarse_pointer_synced.get() == Some(coarse_pointer) {
            return;
        }
        self.coarse_pointer_synced.set(Some(coarse_pointer));
        let _ = self.call(
            "setSupersampleEnabled",
            &[JsValue::from_bool(!coarse_pointer)],
        );
    }

    pub(super) fn has_case_scene(&self, scene: CaseCanvasScene<'_>) -> bool {
        self.scene_key.borrow().is_some()
            && self
                .case_scope
                .borrow()
                .as_ref()
                .is_some_and(|scope| scope.same_location(scene.scope))
    }

    pub(super) fn has_ready_case_scene(&self, scene: CaseCanvasScene<'_>) -> bool {
        self.case_pcb_ready.get() && self.has_case_scene(scene)
    }

    pub(super) fn defer_case_scene(&self, scene: Option<CaseCanvasScene<'_>>) -> bool {
        scene.is_some_and(|scene| !scene.pcb_ready && self.has_ready_case_scene(scene))
    }

    pub(super) fn camera_pose(&self) -> Option<[f32; 7]> {
        let pose = self
            .call("cameraPose", &[])
            .ok()?
            .dyn_into::<Float32Array>()
            .ok()?;
        let pose: [f32; 7] = pose.to_vec().try_into().ok()?;
        pose.iter().all(|value| value.is_finite()).then_some(pose)
    }

    pub(super) fn camera_command(&self) -> Option<String> {
        let [x, y, z, yaw, pitch, distance, fov] = self.camera_pose()?;
        Some(format!("pose:{x},{y},{z},{yaw},{pitch},{distance},{fov}"))
    }

    pub(super) fn emit_status(&self, event: RendererStatus) {
        let cb = self.status.borrow().clone();
        cb(event);
    }

    pub(super) fn active(&self) -> bool {
        !self.disposed.get() && !self.parked.get() && !self.lost.get()
    }

    pub(super) fn call(&self, name: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
        call(&self.renderer.borrow(), name, args)
    }

    pub(super) fn has_method(&self, method: &str) -> bool {
        Reflect::get(&self.renderer.borrow(), &method.into()).is_ok_and(|value| value.is_function())
    }

    pub(super) fn save(&self, slot: usize, value: JsValue) -> Result<(), String> {
        self.packets.borrow_mut()[slot] = Some(value);
        self.schedule().map_err(js_error)
    }

    pub(super) fn mark(&self, state: &str) -> Result<(), JsValue> {
        self.element.set_attribute("data-renderer-state", state)
    }

    fn weak_callback(self: &Rc<Self>, run: impl Fn(&Self) + 'static) -> Frame {
        let weak = Rc::downgrade(self);
        Frame::new(move || weak.upgrade().map_or((), |canvas| run(&canvas)))
    }

    pub(super) fn install(self: &Rc<Self>) -> Result<(), JsValue> {
        *self.frame_callback.borrow_mut() = Some(self.weak_callback(|canvas| {
            canvas.frame.set(None);
            if canvas.active()
                && let Err(error) = canvas.draw()
            {
                canvas.fail_frame(error);
            }
        }));
        let callback = self.weak_callback(|canvas| canvas.report(canvas.resize()));
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref())?;
        observer.observe(&self.element);
        *self.observer.borrow_mut() = Some((observer, callback));
        for (target, event) in [
            (self.window.as_ref(), "resize"),
            (self.element.as_ref(), "webglcontextlost"),
            (self.element.as_ref(), "webglcontextrestored"),
        ] {
            self.listeners
                .borrow_mut()
                .push(self.listen(target, event)?);
        }
        self.sync_supersample(self.coarse_pointer());
        self.watch_dpr()
    }

    pub(super) fn listen(
        self: &Rc<Self>,
        target: &EventTarget,
        name: &'static str,
    ) -> Result<Listener, JsValue> {
        let weak = Rc::downgrade(self);
        let callback = Callback::new(move |event: Event| {
            if let Some(c) = weak.upgrade() {
                c.report(match name {
                    "webglcontextlost" => {
                        event.prevent_default();
                        c.lost.set(true);
                        c.emit_status(RendererStatus::ContextLost);
                        c.cancel_frame().and(c.mark("context-lost"))
                    }
                    "webglcontextrestored" => c.restore(),
                    "change" => {
                        c.report(c.resize());
                        c.watch_dpr()
                    }
                    _ => c.resize(),
                });
            }
        });
        target.add_event_listener_with_callback(name, callback.as_ref().unchecked_ref())?;
        Ok(Listener(target.clone(), name, callback))
    }

    fn report(&self, result: Result<(), JsValue>) {
        if let Err(error) = result {
            self.emit_status(RendererStatus::Error(js_error(error)));
        }
    }

    fn watch_dpr(self: &Rc<Self>) -> Result<(), JsValue> {
        let query = format!("(resolution: {}dppx)", self.window.device_pixel_ratio());
        let query = self
            .window
            .match_media(&query)?
            .ok_or("DPR query unavailable")?;
        let listener = self.listen(query.as_ref(), "change")?;
        self.dpr.borrow_mut().replace(listener);
        Ok(())
    }

    /// Park the canvas after a failed draw: no further frames are scheduled and
    /// input is refused until a `webglcontextrestored` replay succeeds.
    fn fail_frame(&self, error: JsValue) {
        self.lost.set(true);
        let _ = self.mark("frame-failed");
        self.emit_status(RendererStatus::Error(format!(
            "Renderer submission failed: {}",
            js_error(error)
        )));
    }

    fn draw(&self) -> Result<(), JsValue> {
        self.call("render", &[])?;
        let count = self.submissions.get().saturating_add(1);
        self.submissions.set(count);
        self.element
            .set_attribute("data-render-submissions", &count.to_string())
    }

    pub(super) fn schedule(&self) -> Result<(), JsValue> {
        if self.active()
            && self.frame.get().is_none()
            && let Some(callback) = self.frame_callback.borrow().as_ref()
        {
            self.frame
                .set(Some(self.window.request_animation_frame(
                    callback.as_ref().unchecked_ref(),
                )?));
        }
        Ok(())
    }

    pub(super) fn cancel_frame(&self) -> Result<(), JsValue> {
        self.frame
            .take()
            .map_or(Ok(()), |id| self.window.cancel_animation_frame(id))
    }

    pub(super) fn resize(&self) -> Result<(), JsValue> {
        if !self.active() {
            return Ok(());
        }
        let canvas = &self.element;
        let coarse_pointer = self.coarse_pointer();
        self.sync_supersample(coarse_pointer);
        let dpr = Self::effective_dpr(self.window.device_pixel_ratio(), coarse_pointer);
        // Single forced-layout read: the client rect feeds both the backing
        // buffer size and the CSS size, instead of probing `client_width` /
        // `client_height` (a second synchronous layout) plus the rect.
        let rect = canvas.get_bounding_client_rect();
        let css_size = (rect.width(), rect.height());
        let backing = |length: f64| (length * dpr).round().max(1.0) as u32;
        let (width, height) = (backing(rect.width()), backing(rect.height()));
        let pixel_changed = (canvas.width(), canvas.height()) != (width, height);
        let css_changed = self.last_css_size.get() != css_size;
        if pixel_changed {
            if canvas.width() != width {
                canvas.set_width(width);
            }
            if canvas.height() != height {
                canvas.set_height(height);
            }
            self.call("resize", &[width.into(), height.into()])?;
            if self.submissions.get() > 0 {
                // Resizing a WebGL2 canvas synchronously clears its drawing buffer;
                // redraw in the same turn so panel/window resizes never flash blank.
                let _ = self.cancel_frame();
                // A failed redraw parks the canvas like a failed frame, but the
                // resize bookkeeping below (`last_css_size`, `Resized`)
                // still completes so a later restore measures a consistent canvas.
                if let Err(error) = self.draw() {
                    self.fail_frame(error);
                }
            } else {
                self.schedule()?;
            }
        }
        if css_changed {
            self.last_css_size.set(css_size);
        }
        if pixel_changed || css_changed {
            self.emit_status(RendererStatus::Resized);
        }
        Ok(())
    }

    fn replay(&self, canvas: &HtmlCanvasElement, next: &JsValue) -> Result<(), JsValue> {
        let saved = self.saved_scene_source.borrow();
        let packets = self.packets.borrow();
        let scene = if let Some((input, meshes, revision)) = saved.as_ref() {
            Some(
                scene_packet(input, Some(meshes), *revision, &[])
                    .map_err(|error| JsValue::from_str(&error))?,
            )
        } else {
            packets[0].clone()
        };
        if let Some(scene) = scene
            && call(next, PACKETS[0], &[scene])?.as_bool() != Some(true)
        {
            return Err("Renderer rejected its restored scene".into());
        }
        for (name, packet) in PACKETS[1..].iter().zip(&packets[1..]) {
            if let Some(packet) = packet {
                call(next, name, std::slice::from_ref(packet))?;
            }
        }
        call(
            next,
            "resize",
            &[canvas.width().into(), canvas.height().into()],
        )?;
        if let Some(pose) = self
            .case_scope
            .borrow()
            .as_ref()
            .and_then(|_| self.camera_command())
        {
            call(next, "view", &[pose.into()])?;
        } else {
            call(next, "fit", &[])?;
        }
        Ok(())
    }

    fn restore(&self) -> Result<(), JsValue> {
        if self.disposed.get() || !self.lost.get() {
            return Ok(());
        }
        let canvas = &self.element;
        let next = Reflect::construct(&self.constructor, &Array::of1(canvas))?;
        if let Err(error) = self.replay(canvas, &next) {
            let _ = release_renderer(&next);
            return Err(error);
        }
        self.report(release_renderer(&self.renderer.replace(next)));
        self.scene_base_valid.set(true);
        self.lost.set(false);
        // The fresh renderer starts with SSAA enabled and no interactive
        // gesture, so resync both renderer-owned flags before resizing.
        self.coarse_pointer_synced.set(None);
        self.interactive.set(false);
        self.sync_supersample(self.coarse_pointer());
        self.resize()?;
        if self.lost.get() {
            // The restored renderer failed its first redraw; it stays `frame-failed`.
            return Ok(());
        }
        self.schedule()?;
        self.mark("active")?;
        self.emit_status(RendererStatus::ContextRestored);
        Ok(())
    }
}

pub(super) fn release_renderer(renderer: &JsValue) -> Result<(), JsValue> {
    call(renderer, "dispose", &[])
        .and(call(renderer, "free", &[]))
        .map(|_| ())
}

pub(super) fn release_context(canvas: &HtmlCanvasElement) -> Result<(), JsValue> {
    if let Some(context) = canvas.get_context("webgl2")?
        && call(context.as_ref(), "isContextLost", &[])?.as_bool() != Some(true)
    {
        let ext = call(
            context.as_ref(),
            "getExtension",
            &["WEBGL_lose_context".into()],
        )?;
        if !ext.is_null() && !ext.is_undefined() {
            call(&ext, "loseContext", &[])?;
        }
    }
    Ok(())
}

fn call(receiver: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    Reflect::get(receiver, &name.into())?
        .dyn_into::<Function>()?
        .apply(receiver, &args.iter().collect::<Array>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_host::{
        BoardMeshReply, BoardMeshes, CaseSceneBase, PendingBoardMeshes, RendererPageHost,
        SceneMeshBuffers,
    };
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    #[wasm_bindgen_test]
    fn effective_dpr_caps_only_coarse_pointer_devices() {
        // Desktop preserves the exact HiDPI ratio (and never drops below 1x).
        assert_eq!(Canvas::effective_dpr(1.0, false), 1.0);
        assert_eq!(Canvas::effective_dpr(2.0, false), 2.0);
        assert_eq!(Canvas::effective_dpr(3.0, false), 3.0);
        assert_eq!(Canvas::effective_dpr(0.5, false), 1.0);
        // Coarse pointers clamp into [1.0, 1.5].
        assert_eq!(Canvas::effective_dpr(3.0, true), 1.5);
        assert_eq!(Canvas::effective_dpr(1.25, true), 1.25);
        assert_eq!(Canvas::effective_dpr(0.75, true), 1.0);
    }

    #[wasm_bindgen_test]
    async fn context_restore_replays_the_same_prebuilt_buffer_from_the_saved_case_base() {
        let element: HtmlCanvasElement = web_sys::window()
            .unwrap()
            .document()
            .unwrap()
            .create_element("canvas")
            .unwrap()
            .dyn_into()
            .unwrap();
        let constructor = Function::new_with_args(
            "canvas",
            r#"
            this.setScene = scene => {
                this.board = scene.board;
                return !("surfaces" in scene.board) && !("holes" in scene.board);
            };
            this.resize = this.fit = this.render = this.dispose = this.free = () => {};
        "#,
        );
        let status = Rc::new(std::cell::RefCell::new(Vec::new()));
        let host = RendererPageHost::construct(constructor, element.clone(), {
            let status = status.clone();
            Rc::new(move |event| status.borrow_mut().push(event))
        })
        .unwrap();
        host.canvas.install().unwrap();

        let (reply, receive) = futures_channel::oneshot::channel();
        let base = CaseSceneBase::outline(1.6, vec![])
            .with_board_meshes(Some(PendingBoardMeshes::new(receive)));
        let buffer = js_sys::ArrayBuffer::new(128);
        reply
            .send(Ok(BoardMeshReply::Prebuilt(Rc::new(BoardMeshes {
                key: "saved-board".into(),
                buffer: buffer.clone(),
            }))))
            .unwrap();
        base.wait_for_board_meshes().await;
        let meshes = SceneMeshBuffers {
            base_scene: Some(Rc::new(base)),
            ..SceneMeshBuffers::default()
        };
        assert!(
            host.submit_scene_with_meshes_keyed(
                serde_json::json!({"boardStyle": "pcb"}),
                Some(&meshes),
                1,
                None,
                None,
            )
            .unwrap()
        );
        let first = host.canvas.renderer.borrow().clone();
        drop(meshes);

        element
            .dispatch_event(&Event::new("webglcontextlost").unwrap())
            .unwrap();
        element
            .dispatch_event(&Event::new("webglcontextrestored").unwrap())
            .unwrap();
        assert!(
            status
                .borrow()
                .iter()
                .any(|event| matches!(event, RendererStatus::ContextRestored))
        );
        let restored = host.canvas.renderer.borrow();
        assert!(!js_sys::Object::is(&first, &restored));
        let board = Reflect::get(&restored, &"board".into()).unwrap();
        let packet = Reflect::get(&board, &"prebuilt".into()).unwrap();
        assert_eq!(
            Reflect::get(&packet, &"key".into())
                .unwrap()
                .as_string()
                .as_deref(),
            Some("saved-board")
        );
        assert!(js_sys::Object::is(
            &Reflect::get(&packet, &"buffer".into()).unwrap(),
            &buffer
        ));
        assert_eq!(buffer.byte_length(), 128);
    }

    #[wasm_bindgen_test]
    fn cached_prebuilt_board_is_ready_without_awaiting() {
        let board = Rc::new(BoardMeshes {
            key: "cached-board".into(),
            buffer: js_sys::ArrayBuffer::new(16),
        });
        let meshes = PendingBoardMeshes::ready(BoardMeshReply::Prebuilt(board));
        let base = CaseSceneBase::outline(1.6, vec![]).with_board_meshes(Some(meshes));
        // A cache hit must take the canvas's immediate mount path.
        assert!(!base.board_meshes_pending());
    }
}
