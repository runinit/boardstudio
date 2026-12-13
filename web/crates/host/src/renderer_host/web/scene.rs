use super::super::{
    CanvasAttributes, CaseCanvasScene, HighlightSeverity, LivePreviewBuffers, ProjectedPoint,
    SceneMeshBuffers, body_patch::BodyPatch, model_reuse::retained_models,
};
use super::packets::{
    LiveProxyIdentity, body_patch_packet, clear_live_proxies, highlight_colors, json_to_js,
    mesh_entry_to_js, proxy_upload_identity, scene_packet,
};
use super::{RendererPageHost, apply_canvas_attrs};
use crate::dom::js_error;
use crate::perf::PerfSpan;
use js_sys::{Array, Float32Array, Object, Reflect};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};

impl RendererPageHost {
    /// Keep the canvas's accessible name and Case marker in step with the view
    /// that currently holds it.
    pub fn set_canvas_attributes(&self, attrs: CanvasAttributes<'_>) -> Result<(), String> {
        if !self.current() {
            return Ok(());
        }
        apply_canvas_attrs(&self.canvas.element, attrs).map_err(js_error)
    }

    /// At mount, a keyed scene with zero submissions was retained from the pool.
    pub fn reused_initial_scene(&self) -> bool {
        self.canvas.scene_submissions.get() == 0 && self.scene_key().is_some()
    }

    /// The uploaded scene identity, when this host still holds the canvas lease.
    pub fn scene_key(&self) -> Option<String> {
        self.current()
            .then(|| self.canvas.scene_key.borrow().clone())
            .flatten()
    }

    pub fn submit_scene(&self, input: serde_json::Value, sequence: u64) -> Result<bool, String> {
        self.submit_scene_with_meshes_keyed(input, None, sequence, None, None)
    }

    pub fn submit_scene_with_meshes_keyed(
        &self,
        input: serde_json::Value,
        meshes: Option<&SceneMeshBuffers>,
        sequence: u64,
        scene_key: Option<String>,
        case_scene: Option<CaseCanvasScene<'_>>,
    ) -> Result<bool, String> {
        self.ensure_active()?;
        if sequence <= self.canvas.sequence.get() {
            return Err("Renderer scene sequence must increase".into());
        }
        self.canvas.sequence.set(sequence);
        if self.canvas.defer_case_scene(case_scene) {
            return Ok(false);
        }
        let renderer_sequence = self
            .canvas
            .renderer_sequence
            .get()
            .saturating_add(1)
            .max(sequence);
        self.canvas.renderer_sequence.set(renderer_sequence);
        let c = &self.canvas;
        let base_valid = c.scene_base_valid.replace(false);
        let patch = if base_valid && c.has_method("patchBodies") {
            let saved = c.saved_scene_source.borrow();
            saved
                .as_ref()
                .zip(meshes)
                .and_then(|((old_input, old_meshes, _), next)| {
                    BodyPatch::plan(old_input, old_meshes, &input, next)
                })
                .and_then(|delta| body_patch_packet(&input, delta, renderer_sequence).ok())
        } else {
            None
        };
        // Keep admission closed until a submission or context replay succeeds.
        c.scene_key.borrow_mut().take();
        let patched = patch.as_ref().is_some_and(|packet| {
            self.call("patchBodies", std::slice::from_ref(packet))
                .is_ok_and(|reply| reply.as_bool() == Some(true))
        });
        let retained =
            if base_valid && patch.is_none() && c.has_method("setSceneWithRetainedModels") {
                let saved = c.saved_scene_source.borrow();
                saved
                    .as_ref()
                    .zip(meshes)
                    .and_then(|((old_input, old_meshes, revision), next)| {
                        retained_models(old_input, old_meshes, &input, next)
                            .and_then(|retained| {
                                scene_packet(&input, meshes, renderer_sequence, &retained).ok()
                            })
                            .map(|packet| (packet, *revision))
                    })
            } else {
                None
            };
        let retained = retained.is_some_and(|(packet, revision)| {
            self.call(
                "setSceneWithRetainedModels",
                &[packet, (revision as f64).into()],
            )
            .is_ok_and(|reply| reply.as_bool() == Some(true))
        });
        let mut full_packet = None;
        let accepted = if patched || retained {
            true
        } else {
            let packet = {
                let _span = PerfSpan::new("bs:scene_packet");
                scene_packet(&input, meshes, renderer_sequence, &[])?
            };
            let reply = self.call("setScene", std::slice::from_ref(&packet))?;
            full_packet = Some(packet);
            reply
                .as_bool()
                .ok_or("Renderer setScene returned no scene acceptance result")?
        };
        if accepted {
            *c.scene_key.borrow_mut() = scene_key;
            *c.case_scope.borrow_mut() = case_scene.map(|case| case.scope.clone());
            c.case_pcb_ready
                .set(case_scene.is_some_and(|case| case.pcb_ready));
            c.scene_base_valid.set(true);
            *c.saved_scene_source.borrow_mut() =
                meshes.map(|meshes| (input, meshes.clone(), renderer_sequence));
            // Scene acceptance returns live objects to their authored placement.
            {
                let mut packets = c.packets.borrow_mut();
                packets[0] = full_packet.filter(|_| meshes.is_none());
                packets[3] = None;
            }
            clear_live_proxies(c);
            let count = c.scene_submissions.get().saturating_add(1);
            c.scene_submissions.set(count);
            c.element
                .set_attribute("data-scene-submissions", &count.to_string())
                .map_err(js_error)?;
            if patched {
                let count = c.body_patches.get().saturating_add(1);
                c.body_patches.set(count);
                c.element
                    .set_attribute("data-body-patches", &count.to_string())
                    .map_err(js_error)?;
            }
            c.schedule().map_err(js_error)?;
        }
        Ok(accepted)
    }

    /// Whether the pooled renderer already holds `state` as its display
    /// state, so a warm mount can seed its tracking without a `setState`
    /// round-trip.
    pub fn display_matches(&self, state: &serde_json::Value) -> bool {
        self.current() && self.canvas.last_display_state.borrow().as_ref() == Some(state)
    }

    pub fn set_display_state(&self, state: serde_json::Value) -> Result<(), String> {
        let js_state = json_to_js(&state)?;
        self.call("setState", std::slice::from_ref(&js_state))?;
        *self.canvas.last_display_state.borrow_mut() = Some(state);
        self.canvas.save(1, js_state)
    }

    /// Toggle the renderer's interactive-camera mode. While active the renderer
    /// skips the 2x2 supersample pass, and returns to it on the settle frame
    /// after the gesture ends. Redundant toggles are skipped; the desktop
    /// `true -> false` transition schedules one crisp post-drag frame while
    /// coarse-pointer devices let the camera move schedule it.
    pub fn set_interactive(&self, interactive: bool) -> Result<(), String> {
        if !self.active() || !self.canvas.has_method("setInteractive") {
            return Ok(());
        }
        if self.canvas.interactive.get() == interactive {
            return Ok(());
        }
        self.canvas.interactive.set(interactive);
        self.call("setInteractive", &[interactive.into()])?;
        if !interactive && !self.canvas.coarse_pointer() {
            self.canvas.schedule().map_err(js_error)?;
        }
        Ok(())
    }

    pub fn set_handles(&self, handles: serde_json::Value) -> Result<(), String> {
        let handles = json_to_js(&handles)?;
        self.call("setHandles", std::slice::from_ref(&handles))?;
        self.canvas.save(2, handles)
    }

    /// Pose the accepted scene for one live drag frame, or (`None`) return it to
    /// its accepted placement. The matrices cross as a copied `Float32Array`, never
    /// a view into WASM memory, so the replay packet survives memory growth.
    pub fn set_live_preview(&self, preview: Option<&LivePreviewBuffers>) -> Result<(), String> {
        let Some(preview) = preview else {
            self.call("setLivePreview", &[JsValue::NULL])?;
            self.canvas.packets.borrow_mut()[3] = None;
            clear_live_proxies(&self.canvas);
            return self.canvas.schedule().map_err(js_error);
        };
        let packet = Object::new();
        let ids = preview
            .ids
            .iter()
            .map(|id| JsValue::from_str(id))
            .collect::<Array>();
        Reflect::set(&packet, &"ids".into(), &ids).map_err(js_error)?;
        Reflect::set(
            &packet,
            &"matrices".into(),
            &Float32Array::from(preview.matrices.as_slice()),
        )
        .map_err(js_error)?;
        if let Some(outline) = &preview.board_outline {
            let contours = outline
                .contours
                .iter()
                .map(|contour| {
                    serde_json::json!({
                        "points": contour
                            .points
                            .iter()
                            .map(|[x, y]| serde_json::json!({ "x": x, "y": y }))
                            .collect::<Vec<_>>(),
                        "hole": contour.hole,
                    })
                })
                .collect::<Vec<_>>();
            let outline = json_to_js(&serde_json::json!({
                "contours": contours,
                "keepHoles": outline.keep_holes,
            }))?;
            Reflect::set(&packet, &"boardOutline".into(), &outline).map_err(js_error)?;
        }
        // Empty highlights/proxies stay off the wire: Layout packets keep their
        // pre-Wave-H shape, the renderer reads a missing `highlights` as no
        // tints, and a missing `proxies` as "keep the uploaded set" so pose-only
        // frames never resend mesh bytes.
        // A theme-token failure degrades to an untinted frame rather than
        // dropping the whole live frame (poses/proxies still land).
        let mut proxies_on_wire = false;
        // Proxy identity is only recorded after the renderer accepts the
        // frame; a rejected upload must not make later frames omit proxies.
        let mut uploaded_proxy_identity: Option<Vec<LiveProxyIdentity>> = None;
        if !preview.highlights.is_empty()
            && let Ok((red, amber)) = highlight_colors()
        {
            let highlights = Array::new_with_length(preview.highlights.len() as u32);
            for (index, highlight) in preview.highlights.iter().enumerate() {
                let entry = Object::new();
                Reflect::set(&entry, &"id".into(), &JsValue::from_str(&highlight.id))
                    .map_err(js_error)?;
                let color = match highlight.severity {
                    HighlightSeverity::Red => red,
                    HighlightSeverity::Amber => amber,
                    HighlightSeverity::Active => [0.14, 0.68, 0.96, 1.0],
                    HighlightSeverity::Dim => [0.55, 0.59, 0.65, 0.58],
                };
                Reflect::set(
                    &entry,
                    &"color".into(),
                    &Float32Array::from(color.as_slice()),
                )
                .map_err(js_error)?;
                highlights.set(index as u32, entry.into());
            }
            Reflect::set(&packet, &"highlights".into(), &highlights).map_err(js_error)?;
        }
        if !preview.proxies.is_empty() {
            let identity = proxy_upload_identity(preview);
            let unchanged = self.canvas.live_proxy_ptrs.borrow().as_slice() == identity.as_slice();
            if !unchanged {
                let proxies = Array::new_with_length(preview.proxies.len() as u32);
                for (index, proxy) in preview.proxies.iter().enumerate() {
                    let entry = mesh_entry_to_js(&proxy.mesh, None, None).map_err(js_error)?;
                    // The mesh can name its source stack layer while the proxy
                    // id still addresses its independent live pose.
                    if proxy.mesh.id != proxy.id {
                        Reflect::set(
                            &entry,
                            &"explosionLayer".into(),
                            &proxy.mesh.id.as_str().into(),
                        )
                        .map_err(js_error)?;
                    }
                    Reflect::set(
                        entry.unchecked_ref::<Object>(),
                        &"id".into(),
                        &JsValue::from_str(&proxy.id),
                    )
                    .map_err(js_error)?;
                    proxies.set(index as u32, entry);
                }
                *self.canvas.live_proxies.borrow_mut() = Some(proxies.clone().into());
                uploaded_proxy_identity = Some(identity);
                Reflect::set(&packet, &"proxies".into(), &proxies).map_err(js_error)?;
                proxies_on_wire = true;
            }
        }
        let wire: JsValue = packet.clone().into();
        self.call("setLivePreview", std::slice::from_ref(&wire))?;
        if let Some(identity) = uploaded_proxy_identity {
            *self.canvas.live_proxy_ptrs.borrow_mut() = identity;
        }
        // Replay after context loss targets a fresh renderer with no retained
        // upload, so the saved packet re-attaches this gesture's proxies
        // whenever the wire frame omitted them (empty or pointer-identical).
        let saved =
            if !proxies_on_wire && let Some(proxies) = self.canvas.live_proxies.borrow().clone() {
                let replay = Object::assign(&Object::new(), &packet);
                Reflect::set(&replay, &"proxies".into(), &proxies).map_err(js_error)?;
                replay.into()
            } else {
                wire
            };
        self.canvas.save(3, saved)
    }

    pub fn orbit(&self, x: f64, y: f64) -> Result<(), String> {
        self.update("orbit", &[x.into(), y.into()]).map(|_| ())
    }

    pub fn pan(&self, dx_css: f64, dy_css: f64) -> Result<(), String> {
        let (_, css_height) = self.canvas_css_size();
        let scale = f64::from(self.canvas.element.height()) / css_height.max(1.0);
        self.update("pan", &[(dx_css * scale).into(), (dy_css * scale).into()])
            .map(|_| ())
    }

    pub fn space_pan_listeners(held: Rc<Cell<bool>>) -> [Option<crate::dom::DomEventListener>; 3] {
        use crate::dom;
        let keydown = dom::listen_window("keydown", false, {
            let held = held.clone();
            move |event| {
                let event: web_sys::KeyboardEvent = event.unchecked_into();
                if event.code() == "Space" {
                    let editing = dom::document_active_element().is_some_and(|element| {
                        dom::closest(&element, "input, textarea, select, [contenteditable]")
                            .is_some()
                    });
                    held.set(!editing && !event.default_prevented());
                }
            }
        });
        // Clear even if a focused control consumes the keyup.
        let keyup = dom::listen_window("keyup", true, {
            let held = held.clone();
            move |event| {
                let event: web_sys::KeyboardEvent = event.unchecked_into();
                if event.code() == "Space" {
                    held.set(false);
                }
            }
        });
        let blur = dom::listen_window("blur", false, move |_| held.set(false));
        [keydown, keyup, blur]
    }

    pub fn zoom(&self, factor: f64) -> Result<(), String> {
        self.update("zoom", &[factor.into()]).map(|_| ())
    }

    pub fn view(&self, preset: &str) -> Result<(), String> {
        self.update("view", &[preset.into()]).map(|_| ())
    }

    pub fn fit(&self) -> Result<(), String> {
        self.update("fit", &[]).map(|_| ())
    }

    /// The renderer's live camera as `[tx, ty, tz, yaw, pitch, distance, fov_y_degrees]`,
    /// or `None` when the renderer is inactive or reports a malformed pose.
    pub fn camera_pose(&self) -> Option<[f32; 7]> {
        self.active().then(|| self.canvas.camera_pose()).flatten()
    }

    /// Snapshot the renderer's live camera pose when active and finite.
    pub fn snapshot_camera_pose(&self) -> Option<[f32; 7]> {
        self.camera_pose()
            .filter(|pose| super::super::format_camera_pose_command(pose).is_ok())
    }

    /// Apply a camera pose `[tx, ty, tz, yaw, pitch, distance, fov_y_degrees]` on
    /// the active renderer without disturbing saved display preferences.
    pub fn set_camera_pose(&self, pose: [f32; 7]) -> Result<(), String> {
        let command = super::super::format_camera_pose_command(&pose)?;
        self.view(&command)
    }

    /// Restore a previously snapshotted camera pose on the active renderer.
    pub fn restore_camera_pose(&self, pose: [f32; 7]) -> Result<(), String> {
        self.set_camera_pose(pose)
    }

    pub fn focus_objects(&self, ids: &[String]) -> Result<bool, String> {
        let ids: Array = ids.iter().map(|id| JsValue::from_str(id)).collect();
        self.update("focusObjects", &[ids.into()])?
            .as_bool()
            .ok_or_else(|| "Renderer returned an invalid focus result".into())
    }

    pub fn pick_at_client(&self, x: f64, y: f64) -> Result<Option<String>, String> {
        let coords = self.coordinates(x, y)?;
        let hit = self.call("pick", &coords)?;
        if hit.is_null() || hit.is_undefined() {
            Ok(None)
        } else {
            hit.as_string()
                .map(Some)
                .ok_or_else(|| "Invalid renderer pick result".into())
        }
    }

    pub fn point_on_plane_at_client(
        &self,
        x: f64,
        y: f64,
        z: f32,
    ) -> Result<Option<[f32; 3]>, String> {
        let [x, y] = self.coordinates(x, y)?;
        let hit = self
            .call("pointOnPlane", &[x, y, z.into()])?
            .dyn_into::<Float32Array>()
            .map_err(|_| "Invalid renderer world point")?;
        match hit.length() {
            0 => Ok(None),
            3 => {
                let p = [hit.get_index(0), hit.get_index(1), hit.get_index(2)];
                p.iter()
                    .all(|v| v.is_finite())
                    .then_some(Some(p))
                    .ok_or_else(|| "Non-finite renderer world point".into())
            }
            _ => Err("Invalid renderer world point length".into()),
        }
    }

    pub fn project_points(&self, points: &[[f32; 3]]) -> Result<Vec<ProjectedPoint>, String> {
        if points.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_active()?;
        let canvas = &self.canvas.element;
        let rect = canvas.get_bounding_client_rect();
        let css_w = rect.width();
        let css_h = rect.height();
        let px_w = f64::from(canvas.width());
        let px_h = f64::from(canvas.height());
        if !css_w.is_finite()
            || !css_h.is_finite()
            || css_w <= 0.0
            || css_h <= 0.0
            || px_w <= 0.0
            || px_h <= 0.0
        {
            return Ok(vec![
                ProjectedPoint {
                    x: 0.0,
                    y: 0.0,
                    visible: false,
                };
                points.len()
            ]);
        }
        let mut coords = Vec::with_capacity(points.len() * 3);
        for p in points {
            coords.extend_from_slice(p);
        }
        let coords_js = Float32Array::from(coords.as_slice());
        let projected = self
            .call("projectPoints", &[coords_js.into()])?
            .dyn_into::<Float32Array>()
            .map_err(|_| "Invalid renderer projected points")?;
        let values = projected.to_vec();
        if values.len() != points.len().saturating_mul(3) {
            return Err("Invalid renderer projected points length".into());
        }
        let scale_x = css_w / px_w;
        let scale_y = css_h / px_h;
        let mut result = Vec::with_capacity(points.len());
        for chunk in values.as_chunks::<3>().0 {
            let px = f64::from(chunk[0]);
            let py = f64::from(chunk[1]);
            let visible = chunk[2] > 0.5 && px.is_finite() && py.is_finite();
            if visible {
                result.push(ProjectedPoint {
                    x: px * scale_x,
                    y: py * scale_y,
                    visible: true,
                });
            } else {
                result.push(ProjectedPoint {
                    x: 0.0,
                    y: 0.0,
                    visible: false,
                });
            }
        }
        Ok(result)
    }

    pub fn canvas_css_size(&self) -> (f64, f64) {
        if !self.active() {
            return (0.0, 0.0);
        }
        let rect = self.canvas.element.get_bounding_client_rect();
        let width = rect.width();
        let height = rect.height();
        if width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0 {
            (width, height)
        } else {
            (0.0, 0.0)
        }
    }

    fn coordinates(&self, x: f64, y: f64) -> Result<[JsValue; 2], String> {
        let canvas = &self.canvas.element;
        let rect = canvas.get_bounding_client_rect();
        let x = (x - rect.left()) * f64::from(canvas.width()) / rect.width();
        let y = (y - rect.top()) * f64::from(canvas.height()) / rect.height();
        (x.is_finite() && y.is_finite())
            .then(|| [x.into(), y.into()])
            .ok_or_else(|| "Renderer pointer coordinates are invalid".into())
    }

    /// Whether this wrapper still holds the canvas lease (a re-acquire moves it on).
    pub(super) fn current(&self) -> bool {
        self.lease == self.canvas.lease.get()
    }

    fn active(&self) -> bool {
        self.current() && self.canvas.active()
    }

    fn ensure_active(&self) -> Result<(), String> {
        self.active()
            .then_some(())
            .ok_or_else(|| "3D view is unavailable".into())
    }

    pub(super) fn call(&self, method: &str, args: &[JsValue]) -> Result<JsValue, String> {
        self.ensure_active()?;
        self.canvas.call(method, args).map_err(js_error)
    }

    fn update(&self, method: &str, args: &[JsValue]) -> Result<JsValue, String> {
        let value = self.call(method, args)?;
        self.canvas.schedule().map_err(js_error)?;
        Ok(value)
    }
}
