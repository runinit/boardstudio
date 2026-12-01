# Draw scheduling after the loaded Case coverage trial

**No exact duplicate draw was identified in the measured edits.** The stale frame presented separately. The two fresh draws shared one compositor frame but had different backing sizes. The earlier fresh draw performed the directional depth pass. The resize-observer draw restored the cleared buffer at the new dimensions. A same-epoch suppression rule would remove visible work. The demonstrated saving from dropping exact duplicates is **0 ms in this workload**. The traces leave open whether a layout-aware scheduler could move the first draw’s work to the final-size draw.

## Package and evidence

Source inspection used `821da7662`. The timing baseline is the retained **coverage-enabled** package from the [loaded edit audit](complex-loaded-edit-opportunities.md). The immutable page and instrumented scratch renderer were reused with `auditShadowCull=true` after model warm-up. The packaged renderer WASM SHA-256 is `d1645b213484e75fc91a854e8c885fb9506777cc63b406f83c48eb93018a53a6`. Chrome headless reported ANGLE Vulkan on the Radeon 780M. The retained stock and forced-full tracks were read as historical controls. The full contact raster cost belongs to those arms and is excluded from the residual. [Original package, fixtures and trace lineage](/home/chris/.local/state/boardstudio-audits/complex-loaded-edit.9m6OMt/README.md)

I replayed three wall and three opening edits each on loaded Bridge40, loaded Ortho96 and Bridge40 with model resources suppressed. The passive hooks record renderer calls, local scene epoch, preview mode, backing size, camera pose, display and handles arguments, and GL draw counts. The retained host and renderer binaries run unchanged. The page enters the values through the normal inspector and waits for one saved revision per edit. Each replay matched the corresponding retained coverage-arm saved document, final camera, backing dimensions, contact texture, readiness text and byte-exact settled RGBA. The pixel readback is a separate settled render after the timed samples. The replay exercises same-project, same-scope edits. Pointer picking, scope changes, camera gestures and context restore were outside this probe. [Instrumented records and checks](/home/chris/.local/state/boardstudio-audits/loaded-edit-draw.HZMR5b/verification.log)

## Which requests render

All 18 replay edits followed this sequence. The retained coverage traces show the same callback and compositor-frame sequence for all 24 loaded wall and opening edits. The frame association uses the renderer thread’s enclosing `ProxyMain::BeginMainFrame`, matching `MainFrame.Draw` pipeline ID and matching begin-frame ID in `AnimationFrame::Presentation`. It identifies accepted Chrome compositor feedback for the containing frame and cannot give each WebGL call an independent presentation. The draw records link the rAF callback to its request ID where one exists.

| Draw | Request and state | Work and feedback |
| --- | --- | --- |
| Stale resize | ResizeObserver callback, retained epoch and stale mode. Both loaded canvases grow to 1127 × 711. | Same-turn redraw after the buffer is cleared. Camera pose and renderer display packet match the later draws. The stale state has its own compositor feedback before the accepted fresh frame. |
| First fresh | Pending rAF after accepted `patchBodies` and focus refresh. New scene epoch and fast-2.5d status. The backing is still 1127 × 711. | First render of the accepted geometry and the only fresh draw with the directional depth pass. It runs before the observer brings the viewport to its final size. Its containing main frame shares feedback with the next draw. |
| Fresh resize | ResizeObserver callback within that same main frame. Same fresh epoch and camera pose, with backing now 1127 × 492 (Bridge40) or 1127 × 568 (Ortho96). | Same-turn render after the second buffer clear and viewport update. The directional map is already current. This supplies the final-size fresh buffer for the frame. |

The Case shell retains same-scope geometry while its live status changes. The host queues at most one active rAF and cancels a pending callback when the resize observer can draw synchronously. The accepted scene and display are tracked separately, with handles guarded by the current viewer state. The renderer’s camera pose omits viewport dimensions. `resize` still changes the projection and rebuilds the supersample target, and picking converts client coordinates through the current backing size and uses the current camera projection. Equal camera parameters and an equal scene epoch therefore cannot establish equal pixels or pick coordinates. [Case status and scope](../../../web/crates/case/src/cad_presentation.rs#L828) · [Host scene and display](../../../web/crates/ui-shared/src/viewport_3d/host/canvas.rs#L598) · [Host scheduling and resize](../../../web/crates/host/src/renderer_host/web.rs#L1184) · [Renderer viewport](../../../renderer/src/wasm.rs#L742) · [Client coordinate conversion](../../../web/crates/host/src/renderer_host/web.rs#L860)

The replay saw the same assembled hybrid state and empty handles at each draw, with a fresh-side `focusObjects([])` call and no authored camera movement. The timing hook does not access private dirty flags. Source inspection and the draw-call differences identify the dirty directional pass. Scene/state changes compute the desired caster key. The first fresh render consumes that dirty flag and generates its 1024-pixel map. A resize invalidates the supersample target and updates the camera viewport while preserving that world-space map. There is no second contact texture rebuild or depth pass attributable to the fresh resize draw. [Dirty flag and depth pass](../../../renderer/src/wasm/render.rs#L537) · [Render and supersample resolve](../../../renderer/src/wasm.rs#L998)

## Where the residual time goes

Retained coverage-arm wall edits (six per board) measure the original residual. Frame waits are the union of main-thread `ImplementationBase::WaitForCmd` spans within each containing main frame. The two fresh draws get the **same** frame wait. The first-fresh-end interval already contains subsequent CPU work, waits and the compositor tail, so those columns cannot be added.

| Retained coverage-arm wall medians, ms | Bridge40 | Ortho96 |
| --- | ---: | ---: |
| Enter to fresh compositor feedback | 290.41 | 279.84 |
| Command waits in stale main frame | 71.12 | 19.68 |
| Command waits in shared fresh main frame | 55.38 | 38.99 |
| First fresh render completion to shared feedback | 71.00 | 66.01 |

In the passive replay, wall presentation medians were 223.45 ms on Bridge40, 273.29 ms on Ortho96 and 158.68 ms on the zero-model control. Sample counts and machine variability make these replay observations unsuitable as paired speedups. GPU command synchronization dominates the observed draw-phase spans relative to the JS submission cost. No traced command wait intersected an instrumented render call. The larger waits fell inside resize-observer framebuffer setup/checks (including `GetGLError` and `CheckFramebufferStatus`) and compositor commit (`ReadPixels` under `LayerTreeHost::DoUpdateLayers`). For example, replay Bridge40 wall sample 1 had a 31.67 ms wait during stale resize with 1.05 ms elapsed thread CPU, followed by a separate 13.59 ms commit wait with 0.58 ms thread CPU. Waits can drain earlier queued work, and their placement does not identify a particular draw as their sole cause. This trace does not measure standalone GPU execution time.

| Replay wall edit, medians over three edits | Bridge40 loaded | Ortho96 loaded | Bridge40 zero models |
| --- | ---: | ---: | ---: |
| WebGL draws, stale / first fresh / fresh resize | 238 / 373 / 238 | 495 / 788 / 495 | 158 / 253 / 158 |
| Instrumented render elapsed, same order, ms | 4.98 / 5.15 / 4.67 | 9.20 / 10.83 / 11.90 | 2.93 / 3.65 / 2.98 |
| Command wait union, stale / shared fresh frame, ms | 49.16 / 25.64 | 17.08 / 18.98 | 7.82 / 6.38 |

The pre-resize fresh render’s 5.15/10.83 ms observed median submission spans include depth work that the final-size render would still need if the scheduler moved it. Those spans are ceilings on the direct instrumented render time that moving the call could save in these replays. The savings from rendering the foreground once, or any downstream change to command waits, remain unmeasured. The zero-model control shows the same resize sequence with shorter waits, so model load amplifies the cost without explaining when the host draws. No suppression trial was warranted by an exact duplicate. An independent change to layout or callback ordering would require a proof that the final dimensions are available before submitting work and that the same frame still restores the buffer, then controls for current scope and revision, resize, stale presentation, fresh pixels, camera and picking.

## Reproduce

The [external replay directory](/home/chris/.local/state/boardstudio-audits/loaded-edit-draw.HZMR5b/) holds the passive hook generator, prepared runners, browser logs, NDJSON draw tables and raw CDP traces. From the checkout, run the following on a copy of that directory beside the original evidence to retain the original results. Each browser session uses the existing packaged harness, shallow isolated Chrome temp and a blocking FD 9 build lock for the session. No full gates or Cargo builds were run.

```bash
d=/absolute/path/to/copied/replay
for fixture in Bridge40 Ortho96 zero; do
  bash "$d/replay.sh" "$fixture"
  board="$fixture"
  if [[ "$fixture" == zero ]]; then board=Bridge40; fi
  python3 "$d/draws.py" "$d/$fixture" "$board" >"$d/$fixture/replay-draws.ndjson"
done
python3 "$d/verify-draws.py"
```
