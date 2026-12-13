# Post-Campaign Polish Slice 1: Sloped-Chamfer Tier 1 Live Preview

| Field | Value |
| --- | --- |
| **Slice** | Polish Slice 1 — Sloped-Chamfer Support in `boardstudio-body-preview` |
| **Base Commit** | `7cc370d7f` (`dev`) |
| **Branch (Worktree)** | `feat/sloped-chamfer-live-preview` |
| **Status** | Ready for Handoff |
| **Coordinator Target** | `antigravity` / `gemini-pro-orchestrator-neon` (`thought_level: "low"`) |

---

## 1. Problem Statement & Verified Root Cause

When a case has both a typing/tenting wedge (`BodyOp::ClipPlane`) and a bottom perimeter chamfer (`BodyOp::PerimeterChamfer { top: false, target_normal: Some(n), .. }`), Tier 1 live preview currently fails and withholds the entire frame:

1. `core/crates/body-preview/src/lib.rs:46-69` partitions all ops into `band_ops` and `cuts` (`ClipPlane` / `CrossBore`), returning `Err("body ...: PerimeterChamfer ... follows a ClipPlane/CrossBore")` whenever a `PerimeterChamfer` follows a cut.
2. `core/crates/body-preview/src/bands.rs:246-250` unconditionally returns `Err("PerimeterChamfer '...' target_normal requires exact CAD")` when `target_normal.is_some()`.
3. `web/crates/worker-host/src/accepted_mechanical/parametric.rs:439-453` withholds the entire `PreviewParametric` frame on any `mesh_body` error, and `core/crates/body-preview/tests/parity_and_perf.rs:457-474` explicitly skips `chamfer_after_cut` fixtures (`fallbacks += 1`).

**User-visible impact:** On any board with typing angle > 0° and bottom chamfer > 0 mm, scrubbing *any* parametric slider (wall thickness, typing angle, bottom chamfer, etc.) silently stalls live 3D feedback until pointer release + Tier 2 exact CAD completes.

---

## 2. Geometric Design (Exact Match to `cad/core`)

Match `cad/core/src/layered/brep3d/chamfer.rs:336-435` directly on `TriMesh` in `boardstudio-body-preview`:

1. **Preserve post-cut `PerimeterChamfer` ordering in `core/crates/body-preview/src/lib.rs`:**
   - Partition `body.ops` into:
     - `band_ops`: leading 2.5D ops + pre-cut flat `PerimeterChamfer` (`target_normal.is_none()` with no prior cuts) + `SubtractSlopedPocket`.
     - `post_ops`: `ClipPlane`, `CrossBore`, and any `PerimeterChamfer` that either carries `target_normal.is_some()` or appears after a `ClipPlane`/`CrossBore`.
   - Keep rejecting additive ops (`Extrude`, `UnionPrism`, `UnionCylinder`) after a `ClipPlane`/`CrossBore`.
   - After `bands::sweep(&band_ops, options)`, apply `post_ops` in op order to `&mut tri_mesh`.

2. **Implement `chamfer_mesh_cap` in `core/crates/body-preview/src/chamfer.rs` (new focused module, `< 350` prod lines):**
   - Expose `bands::miter_inset` as `pub(crate)` (or share a tiny inset helper) so 2D miter offset logic is not duplicated.
   - Given `(&mut TriMesh, id, size, top, target_normal)`:
     - Validate `size.is_finite() && size > 0.0`.
     - Resolve `target_dir`: if `target_normal` is `Some(n)`, normalize it and verify its Z hemisphere matches `top` (`n.z > 0` for `top`, `n.z < 0` for bottom, non-degenerate); if `None`, use `[0.0, 0.0, if top { 1.0 } else { -1.0 }]`. Reject near-vertical planes (`target_dir[2].abs() <= 1e-4`).
     - Select all cap triangles whose `face_n · target_dir >= 1.0 - 1e-4` lying on the extreme plane offset along `target_dir` (`d_ext = max(v · target_dir)` within `PLANE_EPS`). Error if no cap exists.
     - Reconstruct closed 2D boundary loop(s) on `(cap_origin, n_cap)` from the cap triangle boundary edges (outer CCW loop(s) + CW interior hole loops such as exposed bottom weight pockets or screw bores).
     - For each outer loop `orig_2d`:
       - Compute `inset_2d = miter_inset(&orig_2d, size)` (handling collapsed edges identically to `bands::miter_inset` / `cad/core/src/layered/brep3d/chamfer.rs`).
       - Verify all interior cap hole loops inside this outer loop remain strictly inside `inset_2d` (returning `Err` on encroachment).
       - Compute `dz = if top { -size } else { size }`. Notice that shifting every cap perimeter point vertically by `dz` puts all shifted wall-bevel seam vertices on a single parallel plane `(shifted_origin, n_cap)` where `shifted_origin = cap_origin + (0, 0, dz)`.
       - Verify exterior side walls adjacent to the perimeter are vertical (`face_n.z.abs() <= 1e-3`) and have sufficient height (`>= size - 1e-4`) so the bevel does not overrun the wall or clip into an adjacent feature.
       - Clip/trim **only** the exterior vertical wall triangles touching the cap perimeter against the shifted plane `(shifted_origin, n_cap)` — **do not** clip interior hole walls (e.g., exposed weight cutouts or screw holes must remain untouched down to `(cap_origin, n_cap)`).
       - Replace the cap triangles with re-triangulated cap triangles bounded by `inset_2d` (lifted onto `(cap_origin, n_cap)` via `z_on_plane`) + preserved interior hole loops, and emit planar bevel quads / collapsed-edge fan triangles connecting `(orig_2d[i], z_on_plane + dz)` to `(inset_2d[i], z_on_plane)` with outward normals.
   - Verify sharp/crease edge extraction (`edge_starts` / `edge_ends`) automatically captures both the bevel-to-wall and bevel-to-cap creases cleanly.

3. **Zero-fallback parity & worker-host parametric tests:**
   - In `core/crates/body-preview/tests/parity_and_perf.rs`:
     - Delete the `if chamfer_after_cut { ... fallbacks += 1; continue; }` bypass at lines 457–474 and assert **`fallbacks == 0`** across every demo fixture.
     - Add an explicit unit/integration parity test comparing a wedged + bottom-chamfered body (both plain and with an interior bottom pocket/hole) against closed-mesh volume & AABB bounds.
   - In `core/crates/body-preview/src/chamfer.rs` (unit tests):
     - Test tilted `ClipPlane` + bottom `PerimeterChamfer { target_normal: Some(...) }` (closed manifold, positive volume, expected volume reduction vs unchamfered clipped wedge, intact interior hole wall).
     - Test error paths: oversized chamfer, interior hole encroachment, wrong hemisphere `target_normal`, non-vertical adjacent wall.
   - In `web/crates/worker-host/src/accepted_mechanical/parametric.rs`:
     - Update `compile_or_mesh_error_withholds_the_whole_parametric_frame` so `BottomChamferMm(0.5)` on a wedged tray **succeeds** and emits a non-empty preview packet (`mesh_sent == true`), while keeping a separate genuine mesh-error case (e.g., `BottomChamferMm(50.0)` or an intentionally invalid body in `preview_case_bodies_packet`) proving real mesh errors still withhold the entire frame atomically.

---

## 3. Owned Files & Cross-Slice Seam

### Owned Files
- `core/crates/body-preview/src/lib.rs`
- `core/crates/body-preview/src/bands.rs` (expose `pub(crate) fn miter_inset` + minor cleanup)
- `core/crates/body-preview/src/clip.rs` (only if sharing loop stitching / `z_on_plane` helpers)
- `core/crates/body-preview/src/chamfer.rs` *(new)*
- `core/crates/body-preview/tests/parity_and_perf.rs`
- `web/crates/worker-host/src/accepted_mechanical/parametric.rs`

### Cross-Slice Seam with Slice 2 (`06-docs-sync-and-casebody-cleanup.md`)
- Slice 2 removes `CaseBody::{wall_height, wall_thickness}`, which edits `core/crates/body-preview/src/bands.rs` around line 717 (unit test helper). **Do not touch `bands.rs` lines 700–730 in Slice 1** so merging both branches onto `dev` has zero textual conflict.

---

## 4. Execution & Verification Plan

1. **Implementation:** Small, tightly coupled 2-crate slice (`~5` files). Implement directly or delegate 1 focused lane to `antigravity/gemini-4-hydrogen` (`thought_level: "high"`) or `muse/muse-spark-1.3` (`reasoningEffort: "high"`). Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green (zero `unwrap`/`expect` in production code).
2. **Mandatory Read-Only Review (`isolation: "shared"`):** Run 1 read-only review via `acpRegistry_cmd/stealth/crux-alpha:free` checking manifold closure, interior-hole preservation (exposed weight cutouts), normal orientation, and zero regressions on flat chamfers.
3. **Verification Gates (always bind FD 9 lock):**
   ```bash
   exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
   export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
   cargo fmt --all --check
   cargo nextest run -p boardstudio-body-preview -p boardstudio-worker-host
   cargo test -p boardstudio-body-preview --release --test parity_and_perf -- --nocapture
   cargo clippy -p boardstudio-body-preview -p boardstudio-worker-host --all-targets -- -D warnings
   cargo check -p boardstudio-worker-host --target wasm32-unknown-unknown --features cad
   python3 scripts/check.py quick
   ```
4. **Done Condition:**
   - All commands above pass with 0 warnings and 0 skipped `parity_and_perf` fallbacks.
   - `boardstudio-body-preview` release timings stay within existing Tier 1 budget (`macro-12 < 1 ms`, `studio-60 < 2 ms`, `split-42 < 12 ms`).
   - Clean git commits on branch `feat/sloped-chamfer-live-preview` (DCO signed-off if committing) with concise summary of changed files, test receipts, and review verdict.
