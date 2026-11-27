# Fast 3D Switching & Smooth In-Place 2D ↔ 3D Morph Architecture

## 1. Executive Summary

Switching between **2D** and **3D** in BoardStudio currently feels slow and jarring compared to the OpenDesign mockup because:
1. Every `2D ↔ 3D` toggle **destroys and recreates** the entire WebGL2 context, compiled GLSL shader cache, GPU vertex/index buffers, and `LayoutPreviewSnapshot`.
2. `AssemblyViewer3d` **blocks the first 3D frame** behind a spinner while waiting for synchronous KiCad export/re-parse (`preview_pcb`) and asynchronous `.wrl`/`.step`/keycap CAD delivery before even mounting `<Viewport3D />`.
3. `renderer` runs expensive **per-object CPU edge extraction** (`feature_edges` via `BTreeMap`) and **per-triangle polygon clipping** (`SurfaceClipper`) on every upload, without instancing repeated switches/keycaps.
4. `Renderer::mount_with_meshes` immediately calls `fit()`, snapping to a hardcoded isometric pose (`yaw = 0.78`, `pitch = 0.55`, `fov = 34°`) with no correspondence to the 2D `viewBox`, and `update_camera()` has a **135° up-vector roll discontinuity** near `pitch = 78.5°` (`direction.z.abs() > 0.98`).

This document details every measured/architectural bottleneck, derives the exact mathematical 2D `viewBox` ↔ 3D camera alignment and dolly-zoom morph specification, defines a phased architecture that stays compatible with `CODING_STANDARDS.md` and `scripts/run-drag-browser.py`, and documents the working Layout prototype.

---

## 2. OpenDesign Mockup Baseline

In the OpenDesign mockup (`od-latest/scene3d.js`, `core.js`, `styles.css`), 2D ↔ 3D switching feels instantaneous for four concrete reasons:

1. **Persistent Warm WebGL Host (`scene3d.js:6-7, 79-80, 211`, `core.js:119`)**:
   - `bootScene()` instantiates `Stage3D` (`WebGLRenderer`, lights, `OrbitControls`, `ResizeObserver`) once at startup.
   - `setViewMode(on)` calls `scene3d.show(mode)` / `scene3d.hide()`, which toggles visibility (`#stage-3d[hidden]`) rather than disposing the WebGL context or destroying GPU buffers.
   - `show(mode)` hashes geometry (`geometryKey = JSON.stringify(layoutGeometry())`) and skips `build()` completely when the geometry and mode have not changed.
2. **Instant Lightweight Procedural Geometry (`scene3d.js:8-12, 69-73`)**:
   - Board outline extrusions, switch bases, and keycaps are constructed directly in memory from key coordinates without waiting on KiCad board generation, `.wrl`/`.step` fetches, or external CAD tessellation workers.
3. **Animated Camera Tweening (`scene3d.js:78, 87`)**:
   - `fit(animate = true)` records `{ from, to, start, dur: 360 }` and `loop()` eases the camera position with cubic ease-out (`1 - Math.pow(1 - t, 3)`).
4. **Reduced Motion Respect (`styles.css:454-457`)**:
   - `@media (prefers-reduced-motion: reduce)` collapses transitions and animations immediately.

---

## 3. Concrete Bottleneck Breakdown in BoardStudio

| # | Bottleneck | Exact Source Location | Root Cause & Cost Impact |
|---|---|---|---|
| 1 | **Full WebGL2 + DOM teardown on every 2D ↔ 3D toggle** | `web/crates/layout/src/workspace/scene.rs:774-800`<br>`web/crates/ui-shared/src/viewport_3d/host/canvas.rs:247-256`<br>`web/crates/host/src/renderer_host/web.rs:310-341, 567-587`<br>`renderer/src/wasm.rs:857-863` | `layout_stage` conditionally unmounts `#stage-3d` on `3D → 2D`. `MountedCanvas::use_drop` calls `host.dispose()` → `Renderer::dispose()` (clears `self.context.programs` shader cache!) and `WEBGL_lose_context.loseContext()`. Re-entering 3D must fetch/await `renderer_module()`, recreate the `WebGL2RenderingContext`, recompile `PhysicalMaterial` + `SectionMaterial` GLSL shaders, and re-upload every GPU mesh buffer. |
| 2 | **Retiring `LayoutPreviewSnapshot` on 3D → 2D unmount** | `web/crates/ui-shared/src/viewport_3d/sources.rs:95-103`<br>`web/crates/runtime/src/runtime/layout_preview.rs:45-54` | `use_layout_preview_source` calls `runtime.retire_layout_source(generation)` in `use_drop`, clearing both `previews.layout_preview` and `previews.layout_model_rows` even when the document/scope has not changed. Every `2D → 3D → 2D → 3D` cycle recomputes the full board preview from zero. |
| 3 | **Blocking first 3D frame on `preview_pcb` & spinner gate** | `web/crates/ui-shared/src/viewport_3d/assembly_viewer.rs:325-351`<br>`web/crates/runtime/src/runtime/scene_preview.rs:658-688`<br>`core/crates/artifact/src/artifact/kicad/generation.rs:23-67`<br>`core/crates/artifact/src/artifact/kicad/output.rs:8-25` | When `runtime.layout_preview()` is `None`, `AssemblyViewer3d` refuses to mount `<Viewport3D />` and renders a blank `"Preparing canonical board preview…"` spinner. `prepare_layout_preview` runs `preview_pcb` synchronously on the main thread: plans all footprint jobs, runs Ergogen generators, formats KiCad S-expressions, and re-parses the KiCad board text back into `PcbPreview`. |
| 4 | **Heavy CPU mesh tessellation, `BTreeMap` edge extraction, and un-instanced uploads** | `renderer/src/wasm/scene.rs:180-338`<br>`renderer/src/wasm/render.rs:211-329`<br>`renderer/src/geometry.rs:121-210, 428-464` | `SurfaceClipper::clip` runs per-triangle `i_overlay` intersection + `lyon_tessellation` across copper/mask/silkscreen surfaces. `Renderer::upload` unconditionally computes `feature_edges` using a `BTreeMap<[i64; 3], _>` over every triangle (e.g. `>100k` floats per `Choc_V2_Red.wrl` × 42 switches), creating duplicate GPU `Mesh` + `edges` + `PhysicalMaterial` objects per switch instead of sharing or skipping redundant edge meshes when `item.lines` / high-poly vendor meshes are used. |
| 5 | **Async model & keycap CAD churn + `fit()` camera snap** | `web/crates/ui-shared/src/viewport_3d/sources.rs:19-77`<br>`web/crates/runtime/src/runtime/sources.rs:181-245`<br>`web/crates/host/src/renderer_host/web.rs:105`<br>`renderer/src/wasm/render.rs:169-195` | `use_keycaps_cad_preview` spawns a CAD worker per mount and cancels it on unmount. `mount_with_meshes` unconditionally calls `host.fit()`, snapping straight to `yaw = 0.78, pitch = 0.55` regardless of 2D `viewBox`. `update_camera()` switches `up` abruptly from `(0, 1, 0)` to `(0, 0, 1)` at `direction.z.abs() == 0.98`, causing a roll discontinuity if animated across `pitch ≈ 78.5°`. |

---

## 4. Exact Mathematical Camera-Alignment & Morph Specification

### 4.1 2D SVG Coordinate System (`LayoutSvgViewport`)

From `web/crates/ui-shared/src/canvas_surface.rs:196-206` and `web/crates/layout/src/workspace/scene.rs:938, 997-1028`:
- World coordinates `(x_w, y_w)` are in millimeters, `+X` right, `+Y` up (via `<g transform="scale(1,-1)">`).
- `camera_view_rect(world_bounds, &camera)` returns `(vx, vy, vw, vh)` in SVG coordinates where:
  $$c_x = v_x + \frac{v_w}{2}, \qquad c_y = -\left(v_y + \frac{v_h}{2}\right)$$
- With `preserveAspectRatio="xMidYMid meet"` inside a canvas of CSS dimensions $(W_{\text{px}}, H_{\text{px}})$ and aspect ratio $a = W_{\text{px}} / H_{\text{px}}$, the exact visible world height in millimeters is:
  $$H_{\text{vis}} = \max\!\left(v_h,\; \frac{v_w}{a}\right)$$

### 4.2 Singularity-Free 3D Orthonormal Camera Frame

In `renderer/src/wasm/render.rs:169-195`, the camera sits at $\text{eye} = \text{target} + \mathbf{d} \cdot \text{distance}$ looking toward $\text{target}$, with:
$$\mathbf{d}(\psi, \theta) = \big(\cos\psi\cos\theta,\; \sin\psi\cos\theta,\; \sin\theta\big)$$
where $\psi$ is `yaw` and $\theta$ is `pitch`.

Previously, `update_camera()` branched `up = (0, 1, 0)` when $|d_z| > 0.98$ and `(0, 0, 1)` otherwise, creating a discontinuous roll jump whenever $\psi \neq -\pi/2$ and $\theta$ crossed $\arcsin(0.98) \approx 78.5^\circ$.

Instead, we compute the analytical Z-up camera frame directly from $(\psi, \theta)$:
$$\mathbf{r}(\psi) = (-\sin\psi,\; \cos\psi,\; 0), \qquad \mathbf{u}(\psi, \theta) = (-\cos\psi\sin\theta,\; -\sin\psi\sin\theta,\; \cos\theta)$$
This frame is unit-length, strictly orthogonal to $\mathbf{d}$, matches `look_at(eye, target, +Z)` identically for all $|\theta| < \pi/2$, and eliminates the pole flip at $\theta \to \pi/2$. At $\psi = -\pi/2, \theta = \pi/2$:
$$\mathbf{d} = (0, 0, 1), \qquad \mathbf{r} = (1, 0, 0)\;(+X\text{ right}), \qquad \mathbf{u} = (0, 1, 0)\;(+Y\text{ up})$$
matching the 2D SVG axes identically.

### 4.3 Pixel-Exact Top-Down Alignment (`t = 0`) & Dolly-Zoom Morph (`t ∈ [0, 1]`)

For a perspective camera with vertical field of view $\text{fov}_y$ centered on $\text{target} = (c_x, c_y, z_{\text{board}})$, matching the 2D visible height $H_{\text{vis}}$ at the board plane requires:
$$d_{\text{2D}} = \frac{H_{\text{vis}}}{2 \tan(\text{fov}_{y,0} / 2)}$$

To eliminate perspective parallax on tall keycaps (~10 mm above the PCB) at $t = 0$ so the 2D SVG and 3D board align sub-pixel-for-pixel, the morph starts at a narrow telephoto FOV ($\text{fov}_{y,0} = 8^\circ$, where parallax at 100 mm radius × 10 mm height is $< 0.7\%$ of viewport height) and widens smoothly to $\text{fov}_{y,1} = 34^\circ$ (`FOV_Y_DEGREES`) at $t = 1$.

For any eased progress $e(t) = 1 - (1 - t)^3$ over $t \in [0, 1]$:
- $\text{target}(t) = \text{lerp}(\text{target}_0, \text{target}_1, e)$
- $\Delta\psi = ((\psi_1 - \psi_0 + \pi) \bmod 2\pi) - \pi$, $\psi(t) = \psi_0 + \Delta\psi \cdot e$ (shortest angular path)
- $\theta(t) = \text{lerp}(\theta_0, \theta_1, e)$
- $\text{fov}_y(t) = \text{lerp}(\text{fov}_{y,0}, \text{fov}_{y,1}, e)$
- Apparent world height $H_{\text{vis}}(t) = \text{lerp}(H_{\text{vis},0}, H_{\text{vis},1}, e)$ is interpolated linearly rather than raw distance, and distance is derived from it:
  $$d(t) = \frac{H_{\text{vis}}(t)}{2 \tan(\text{fov}_y(t) / 2)}$$
  This guarantees **constant apparent board scale** with zero dolly-zoom breathing pulse.

Default 2D → 3D target pose preserves `target = (c_x, c_y, z_board)` in place, tilts $\theta: \pi/2 - 0.0005 \to 0.68\text{ rad}$ ($\approx 39^\circ$) and $\psi: -\pi/2 \to -1.18\text{ rad}$ ($\approx 22^\circ$ gentle isometric azimuth so Left remains on the left and Right remains on the right), with a slight 6% framing margin ($H_{\text{vis},1} = 1.06 \cdot H_{\text{vis},0}$).

Returning **3D → 2D** reads the renderer's live camera pose `(target, yaw, pitch, distance, fov)` through `Renderer::cameraPose()` → `RendererPageHost::camera_pose()` (so arbitrary user orbit, clamped zoom, Fit, presets and remounts never drift) and tweens back along shortest $\Delta\psi$ to the exact current 2D `top_down_pose_from_view_rect(...)`, cross-fading back to crisp 2D SVG once aligned.

---

## 5. Phased Architecture

### Phase 1: Fast-First Procedural 3D & Renderer CPU Optimizations (Implemented in Prototype)
1. **Immediate Procedural Layout Scene (`ViewportSource::ProceduralLayout`)**:
   - Constructed synchronously in `< 1 ms` from `ProjectDoc` + `SceneDelta` (`board_contours`, `parts`, `definitions`, `transforms`), rendering extruded PCB contour, switch housings, beveled keycaps, and component blocks immediately on frame 0 with zero `preview_pcb` wait.
   - Bodies use the canonical model albedo (theme-independent) and the same enabled `board_reference` placement the canonical preview captures (`enabled_board_reference`), so the upgrade does not flash colours or shift geometry. Back-side prisms keep outward winding under `Cull::Back`.
   - Every procedural body is keyed by part id, so Layout 3D picks resolve to parts on the active board (`procedural_part_for_pick`) before the canonical preview exists.
2. **Renderer CPU Hot-Path Speedups (`renderer/src/`)**:
   - Replace `BTreeMap` in `feature_edges` (`geometry.rs`) with a contiguous sorted `Vec` (zero per-edge heap allocations).
   - Feature-edge rule in `Renderer::upload` (`wasm/render.rs`): skip `edge_mesh` only where no display mode can show it — objects that carry CAD `lines` (drawn in every mode) and `Copper`/`Mask`/`Silkscreen` print layers (never part of the wireframe/hybrid edge pass). Every other mesh, however dense, keeps its outline in wireframe and hybrid.
   - Support dynamic `fov_y_degrees`, singularity-free `cam_up`, `view("pose:...")` camera pose updates and a `cameraPose()` getter in `Renderer`. A `keepCamera` scene replacing an empty one re-fits only while no explicit pose/preset/orbit/zoom has placed the camera.

### Phase 2: Warm WASM Module & Non-Retiring Layout Preview Cache (Implemented in Prototype)
1. **Background Renderer Module Prewarm**:
   - Call `prewarm_renderer_module()` from Layout 2D mount so `boardstudio_renderer_wasm.js` + `.wasm` are fetched and compiled before the user clicks `3D`.
2. **Keep Valid `LayoutPreviewSnapshot` Across `2D ↔ 3D` Toggles (`sources.rs`)**:
   - Layout, PCB, Keymap and Keycaps workspace roots call `use_layout_preview_retention`: while one is mounted, a same-board preview stays warm across its toggles; a `(scope, snapshot_token)` change retires it at once, and leaving for a workspace without retention retires it on the next frame.
   - While a morph tween is active, `use_layout_preview_source` defers `prepare_layout_preview` so the procedural scene animates unblocked; the request starts as soon as the stage settles.
3. **Persistent Warm WebGL2 Host Pool (`host/src/renderer_host/web.rs`, `ui-shared/src/viewport_3d/host/canvas.rs`)**:
   - Implemented: `MountedCanvas` mounts a `.viewport-3d-canvas-slot` container and acquires its `<canvas>` via `RendererPageHost::acquire_pooled_with_meshes(...)`. On unmount (`3D → 2D`), `use_drop` calls `host.park()`, which disconnects observers/listeners, detaches `<canvas>` from the DOM (so `#stage-3d` and its canvas remain completely absent in settled `2D`), and parks the warm WebGL2 context + compiled GLSL shaders + uploaded GPU mesh buffers in a bounded single-slot `WARM_POOL`.
   - On repeat `2D → 3D` toggles for an unchanged `Layout` or `ProceduralLayout` scene, a deterministic value-based `warm_scene_key` matches the parked renderer and skips `setScene` (`SurfaceClipper`, `feature_edges`, and GPU buffer uploads) entirely while resetting handles/focus and applying the initial morph pose directly. Switching boards/themes/workspaces still reuses the warm WebGL2 context + compiled shaders via a monotonic internal `renderer_sequence` and `Renderer::accept_scene` fingerprint diffing.

   - Paired with a single-slot `WARM_PROJECTION_CACHE` in `viewport_3d/host.rs` (`Rc<ProjectedScenePayload>`), repeat `2D → 3D` toggles and cross-workspace 3D switches on the same board skip `project_source()` JSON serialization and mesh assembly in O(1) as well.

### Phase 3: Smooth In-Place 2D ↔ 3D Morph (Implemented Across Layout, PCB, Keymap, and Keycaps)
1. **Shared Morph State Machine (`ui-shared::viewport_3d::morph`, `StageMorphPhase`: `Settled2D | Entering3D | Settled3D | Exiting3D`)**:
   - One RSX tree (`render_morphed_stage`) for every phase; `stage_nodes(phase)` is the pure phase → DOM mapping (unit-tested): `#stage-2d` exists only in `Settled2D`, `#stage-2d-morph` (an inert, `aria-hidden` SVG backdrop with no `onmounted`/pointer/wheel handlers) only while morphing, and `#stage-3d` from `Entering3D` through `Exiting3D`.
   - **2D → 3D**: `#stage-3d` mounts at `top_down_pose_from_view_rect(...)` with only its `<canvas>` hidden (status/error chrome stays visible) and pointer input disabled until the first morph frame, then animates via `dom::request_frame` over `360 ms` cubic ease-out (`0 ms` under `prefers_reduced_motion()`). `camera_revision` is bumped when the morph settles, and otherwise only when the scene, display state or camera actually changes, so the projected `#handleRail` never feeds a re-render loop.
   - **3D → 2D**: `#stage-3d` stays mounted for the `320 ms` `Exiting3D` tween from the live renderer pose back to `top_down_pose_from_view_rect(...)`, fading out over the backdrop, then `Settled2D` unmounts it. Toggling back to 3D mid-exit re-enters from the live pose with the canvas already visible.
   - **Never stuck**: a superseded morph (user orbit/zoom, newer toggle), a failed pose write, a mount failure or a lost WebGL context reports the morph settled, and a per-morph watchdog (`duration + 250 ms`, cancelled on phase change or unmount) forces `Entering3D → Settled3D` / `Exiting3D → Settled2D` if the canvas never reports.
2. **Unified Rollout Across All Four 2D ↔ 3D Workspaces**:
   - Layout (`layout/src/workspace/scene.rs`), PCB (`pcb/src/workspace.rs`), Keymap (`workspaces/src/keymap_workspace.rs`), and Keycaps (`workspaces/src/keycaps_workspace.rs`) all compose `use_stage_morph` + `render_morphed_stage` + `board_midplane_z` directly, sharing module prewarm, warm WebGL2 pooling, procedural frame-0 3D, and in-place 2D ↔ 3D morphs.

### Phase 4: Progressive Asset & Keycap CAD Upgrade (Implemented / Preserved)
- `AssemblyViewer3d` renders a single `<Viewport3D />` template for both sources, so `ViewportSource::ProceduralLayout` → `ViewportSource::Layout(preview)` only changes props on the same `MountedCanvas`: the WebGL2 context survives and the new scene is submitted with `keepCamera: true`, preserving an active morph or orbit. The procedural `Rc` is cached on `(scope, token, revision)` plus the accepted document/scene, so re-renders reuse one projection.
- `prepare_layout_preview`, `deliver_layout_models` (`.wrl`/`.stl`/`.step`), and `use_keycaps_cad_preview` stream in afterwards. A `layout_preview_error()` always shows as a destructive banner, including over the procedural fallback.

---

## 6. Tradeoffs, Selector Contracts & Risks

- **`scripts/run-drag-browser.py` selector contract**:
  - `drag()` polls `document.querySelector('#stage-2d')` (must be `null` in settled 3D) and `Boolean(document.querySelector('#stage-2d') && !document.querySelector('#stage-3d'))` (must be `true` in settled 2D).
  - By giving the temporary morph backdrop `id="stage-2d-morph"` during `Entering3D`/`Exiting3D`, and unmounting `#stage-3d` upon entering `Settled2D`, both settled states preserve the exact DOM contract required by `run-drag-browser.py` and the `stage_nodes` unit test (`stage_nodes_mount_live_2d_only_when_settled_and_never_hide_3d_chrome`).
- **`prefers-reduced-motion: reduce`**:
  - Checked via `crate::dom::prefers_reduced_motion()` before starting any morph; when reduced motion is preferred, transitions jump immediately to `Settled3D` / `Settled2D` with zero timer delay.
- **Native vs WASM build parity**:
  - Camera alignment math (`MorphCameraPose`, interpolation, shortest-angle wrap) and procedural layout mesh generation live in pure Rust (`viewport_3d/camera.rs`, `viewport_3d/geometry.rs`) with native `#[test]` coverage; `request_frame` / `now_ms` compile cleanly via `host::dom` inert stubs natively.
- **Persistent WebGL2 Context Scope**:
  - Implemented via single-slot warm pooling (`RendererPageHost::acquire_pooled_with_meshes` + `park()` + `clear_warm_pool()`). Direct `RendererPageHost::mount` + `dispose()` remains unchanged for standalone host tests, while live viewports keep at most one detached warm WebGL2 context in memory (discarding/disposing on `webglcontextlost` or pool eviction).
