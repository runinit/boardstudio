# Extensible Case Generation Architecture — Multi-Wave Implementation Plan

**Base Branch:** `review/case-generation-reliability` (`e99141932`)  
**Related ADRs:** [ADR-0036](../../adr/0036-matrices-follow-ergogen-point-layout.md), [ADR-0041](../../adr/0041-auto-buildable-case-and-process-dfm.md), ADR-0042 (added in Wave 1)  
**Related Standards:** [AGENTS.md](../../../AGENTS.md), [CODING_STANDARDS.md](../../../CODING_STANDARDS.md), [docs/architecture.md](../../architecture.md), [docs/agents/model-routing.md](../../agents/model-routing.md)

---

## Locked Architectural Decisions

1. **Clean `formatVersion: 9` cutover (ADR-0042):** Bump `document_format::CURRENT_VERSION` from `8` to `9` (no v8 migration machinery, matching ADR-0036 & delete-on-cutover). Retire legacy `OuterGasket` and legacy manual `ProjectDoc::case_bodies`, collapsing the 4-state Case mode machine into 3 states (`Auto | Authored | Disabled`).
2. **Full end-to-end scope (Phases 0–3 + all target enclosure styles):**
   - **Gasket variants:** Poron strips, gasket socks, tadpoles, O-rings, leaf-spring flex tabs
   - **Mount styles:** Plate / Top / Bottom / Integrated Plate Mount (plus unified Tray & Rigid)
   - **Sandwich / Stacked N-layer cases:** Arbitrary ordered stack layers + full-stack through-bolts
   - **Two-Piece Top + Bottom enclosures:** High-profile bezels, blocker top frames (WKL/HHKB/split clusters), stepped alignment lips/rabbets, seam-splitting ports, sloped typing-angle wedges, and exterior chamfers / cherry lips
   - **Modular attachments:** Underside weights (internal & exposed flush), badges, daughterboard bays (Unified C3/S1/C5 & custom), interchangeable port inserts, and removable side panels with real horizontal housing cross-bores
3. **Metadata-driven Case UI:** Drive Objects tree, dynamic Z-sorted `StackupPreview`, per-part `ContextualPartInspector`, process/JLCPCB preset controls, and 3D handles purely from Core-emitted `PartDescriptor` and `JointSpec` metadata.
4. **Green baseline first (Wave 0):** Reconcile the pre-existing WASM `boundary_parity_tests` failure (`transcript.core[0:open].scene.boardReadiness[0].case` under ADR-0041) in Wave 0 so every wave closes on a 100% green `scripts/check.py` gate.

---

## Wave Tracker & Orchestration Routing Map

| Wave | Status | Scope | Execution Mode & Routing | Review Route (`isolation: "shared"`) | Closeout Commit |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Wave 0** | `done` | Baseline WASM boundary parity fix, `is_process_target` + electrical-parts leak fix, Core mechanical rule deduplication | Direct in coordinator | `claude-sonnet-5-5` (`effort: "medium"`) | `af5befb95` |
| **Wave 1** | `done` | ADR-0042 `formatVersion: 9` clean cutover: `SharedEnclosureSpec`, `EnclosureArchitecture`, `BodyRole`/`PartDescriptor`/`FeatureSemantic`/`Pose3`/ordered `BodyOp`, retire `OuterGasket` & `case_bodies`, decouple PCB NPTH sync | Prep commit (`contracts`/`model`) → 2 lanes: 1B `gemini-4-hydrogen` (`medium`), 1C `muse-spark-1.3` (`max`) + Wave 1.2 direct | `claude-opus-5-5` (`effort: "medium"`) | `95fd204d7` |
| **Wave 2** | `done` | CAD Tier A: ordered 2.5D+ `BodyOp` CSG, arc-preserving `ExactRing`, outward ears/tabs, arbitrary-Z bosses, `Pose3` tessellation/STL, STEP AP214 assembly hierarchy | Prep commit (`ExactModel.pose`) → 2 lanes: 2A `gemini-4-hydrogen` (`high`), 2B `codex/gpt-6.2-sol` (`medium`) | `claude-sonnet-5-5` (`effort: "medium"`) | `fe8b5c9fe` |
| **Wave 3** | `done` | Metadata-driven Case UI: dynamic `StackupPreview`, `ContextualPartInspector`, `BodyRole` Objects tree, Core-driven 3D handles, zero string-ID branches | Prep commit (`PartDescriptor` fields) → 2 lanes: 3A `muse-spark-1.3` (`max`), 3B `gemini-4-hydrogen` (`medium`) | `claude-sonnet-5-5` (`effort: "medium"`) | `ef015f150` |
| **Wave 4** | `done` | 3D interval keepouts `(z_min, z_max)`, `DatumSolver`, `JointSpec` compiler, pure `ArchitectureCompiler` pipeline, data-driven `PortInterface` + seam-splitting port solver | Prep commit (`EnclosureDatums`, `JointSpec`, `ArchitectureCompiler`, `PortInterface`) → 3 lanes: 4A `codex/gpt-6.2-sol` (`high`), 4B `gemini-4-hydrogen` (`high`), 4C `muse-spark-1.3` (`max`) | `claude-opus-5-5` (`effort: "medium"`) | Wave 4 closeout |
| **Wave 5** | `done` | Full 2.5D+ enclosure compilers (5 Gasket styles, Top/Bottom/Integrated Mount, N-layer Sandwich, Two-Piece vertical + blockers + lips) & modular attachments (weights, badges, daughterboard bays, port inserts, local-frame side panels) | 3 lanes: 5A `gemini-4-hydrogen` (`medium`), 5B `codex/gpt-6.2-sol` (`medium`), 5C `muse-spark-1.3` (`max`) | `claude-sonnet-5-5` (`effort: "medium"`) | Wave 5 closeout |
| **Wave 6** | `in_progress` | CAD Tier B: arbitrary-axis `Support::Round`, analytic `EdgeCurve::Ellipse`, `ClipPlane` typing-angle wedges & exterior chamfers/cherry lips, horizontal `CrossBore` side holes, 3D divergence-theorem volume check, multi-setup DFM | Prep commit (`BodyOp::ClipPlane` + `CrossBore`) → 2 lanes: 6A `gemini-4-hydrogen` (`high`) or `codex/gpt-6.2-sol` (`high`), 6B `muse-spark-1.3` (`max`) | `claude-opus-5-5` (`effort: "medium"`) | — |

---

## Non-Negotiable Guardrails

- **Build lock & temp isolation:** Hold blocking `flock ~/.cache/tmp/boardstudio-build.lock` with `BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`. Redirect long build/test logs to `.evidence/` and inspect summaries.
- **CAD formatting & packaging:** Format modified `cad/` files surgically with `rustfmt <files>` (never `cd cad && cargo fmt --all`). Run `python3 scripts/check.py build browser` whenever `cad/` sources change so the CAD web package stays current.
- **Safety & UI invariants:** Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*` and `web/crates/runtime`; RAII `ui_shared::DomEventListener` only; compose `ui_shared::inspector_primitives` & `stage_toolbar`; never read a `ReactiveSlot` in its owning component; no sideways `-> case` crate dependencies; keep `Float32Array` `SceneMeshBuffers`.
- **Canonical coordinate frame:** Keep `pcb_top = 0.0` axis-aligned in Z for all PCB/switch/plate geometry; angled typing-wedge bottom cases clip the underside of `BottomCase` (and orient flush underside weights via `Pose3`) without rotating canonical PCB coordinates.
- **Disjoint worktree ownership:** No file may appear in two concurrent lanes; defer shared dead-code deletions to the coordinator merge pass (`Pass XD`), and immediately `git worktree remove` merged worktrees.

---

## Wave Details & File Ownership

### Wave 0 — Baseline Gate Fix, Active Bug Fixes, & Domain-Rule Deduplication (Direct)
- **Owned files:**
  - `core/tests/fixtures/boundary/transcript.json`, `core/tests/boundary_parity.rs` (if needed)
  - `core/crates/mechanical/src/mechanical/rules.rs` (NEW), `core/crates/mechanical/src/mechanical.rs`, `core/crates/mechanical/src/mechanical/dfm.rs`, `core/crates/mechanical/src/mechanical/edit/processes.rs`, `core/crates/mechanical/src/mechanical/inputs.rs`, `core/crates/mechanical/src/mechanical/part_geometry.rs`, `core/crates/mechanical/src/mechanical_checks.rs`
  - `web/crates/runtime/src/mechanical_package.rs`
  - `web/crates/case/src/mechanical_rules.rs`, `web/crates/case/src/mechanical_projection.rs`, `web/crates/case/src/mechanical_profiles.rs`
- **Deliverables:**
  1. Reconcile `core/tests/fixtures/boundary/transcript.json` with ADR-0041 `compute_case_readiness` so `boundary_parity_tests::wasm_entry_points_reproduce_the_native_transcript` passes on native and WASM.
  2. Fix `is_process_target` (`edit/processes.rs`): admit `"retainer"` and `"middle-frame"`, remove electrical `document.parts` leak; remove electrical `document.parts` from Case process targets (`mechanical_projection.rs`) and lift the `"plate" | "bottom"`-only JLCPCB preset guard (`mechanical_profiles.rs`).
  3. Centralize `body_process_method`, `CLOSURE_INSERT_PRESETS` / `closure_insert_preset`, wide-key stabilizer detection (`>= 37.0 mm`, `ceoloide/switch_mx`, `STAB_MX_`), switch-family inference, and `DFM_CONSTRAINT_VERSION` into `core/crates/mechanical/src/mechanical/rules.rs`; remove duplicated FR-4 checks from `mechanical_checks.rs` in favor of `dfm.rs`.
- **Done conditions:** Zero duplicate copies of `body_process_method`, `CLOSURE_INSERT_PRESETS`, or `STAB_MX_` outside `core/crates/mechanical`; `python3 scripts/check.py` 100% green (`run-wasm-tests.py --all --depth 1` 48/48).

### Wave 1 — Format v9 Clean Cutover (ADR-0042), Typed Enclosure IR, & Legacy Retirement
- **Coordinator prep commit:** `docs/adr/0042-extensible-enclosure-ir-and-format-v9.md`, `docs/adr/README.md`, `contracts/rust/src/case.rs` (`BodyRole`, `FeatureSemantic`, `Pose3`, `ExactRing`, ordered `BodyOp`), `core/crates/model/` (`CURRENT_VERSION = 9`, `SharedEnclosureSpec`, `EnclosureArchitecture`, `ModularAttachments`, `ExteriorProfileSpec`, domain-scoped `MechanicalChange` commands, `PartDescriptor`, `DfmQuickFix`, `PcbMountRequirement`, remove `ProjectDoc::case_bodies` & `MechanicalConstruction`).
- **Lane 1B (`core/crates/engine/`, `core/crates/mechanical/`):** Remove `SHARED_OVERLAY_FIELDS` JSON patching, retire legacy `OuterGasket`, emit `BodyRole::TopCase` (`id: "top-case"`), remove `doc.case_bodies` engine/readiness paths, switch `dfm.rs` to `BodyRole` + `FeatureSemantic` tags + typed `DfmQuickFix`, dispatch scoped `MechanicalChange`, emit `PcbMountRequirement`s.
- **Lane 1C (`web/crates/runtime/`, `web/crates/case/`):** Delete `case_bodies.rs` & `case_body_edit.rs`, remove `case_bodies` branches & `load_mounting_hole_definition` from Case edits, add dedicated Runtime `sync_pcb_mount_requirements`, replace `physical_case_fingerprint` JSON allowlist with structural typed hashing, update `mechanical_package.rs` to `BodyRole` + `PartDescriptor`.
- **Pass XD gates:** `--must-delete web/crates/case/src/case_bodies.rs web/crates/case/src/case_body_edit.rs`, `--forbid-symbol SHARED_OVERLAY_FIELDS --forbid-symbol outer_gasket_bottom --forbid-symbol case_bodies`, regenerate v9 fixtures, full `scripts/check.py`.

### Wave 2 — CAD Kernel Tier A (`cad/core`)
- **Lane 2A (`cad/core/src/layered/`, `core/crates/kernel/src/case.rs`):** Ordered 2.5D+ `BodyOp` evaluation, arc-preserving `ExactRing` CSG, outward additive tabs/ears (`allow_exterior`), arbitrary-Z `UnionCylinder`, explicit `allow_multi_shell` guard.
- **Lane 2B (`cad/core/src/export/`, `cad/core/src/mesh.rs`, `cad/wasm/`):** `Pose3` rigid transforms in tessellation & quantized watertight STL; true STEP AP214 assembly hierarchy (`NEXT_ASSEMBLY_USAGE_OCCURRENCE` + `ITEM_DEFINED_TRANSFORMATION`).
- **Closeout:** `rustfmt <touched-cad-files>`, `python3 scripts/check.py build browser`, full `check.py`, and `check.py release` `.wasm` size check.

### Wave 3 — Metadata-Driven Case UI & Core-Driven 3D Handles
- **Lane 3A (`web/crates/case/src/mechanical_*.rs`):** Dynamic Z-sorted `StackupPreview`, metadata-driven `ContextualPartInspector` using `PartDescriptor` & `ui_shared::inspector_primitives`, unblocked per-part JLCPCB preset selection, typed `DfmQuickFix` triggers.
- **Lane 3B (`web/crates/case/src/workspace/tree.rs`, `case_handles.rs`, `web/crates/ui-shared/src/viewport_3d/assembly_projection.rs`):** `BodyRole`-grouped Objects tree (preserving `#m1-*` DOM IDs), Core-emitted 3D handle anchors, `BodyRole` + `Pose3` mesh styling.
- **Closeout:** Zero `"retainer"` / `"middle-frame"` / `"plate-foam"` / `"bottom-foam"` string-ID switches in `web/crates/case` and `web/crates/ui-shared`; full `scripts/check.py`.

### Wave 4 — 3D Interval Keepouts, `JointSpec`, Pure `ArchitectureCompiler` Pipeline, & Seam-Splitting Ports
- **Coordinator prep commit:** Define `EnclosureDatums`, `JointSpec`, `ArchitectureCompiler` trait, `PortInterface` on `PartDefinition`.
- **Lane 4A (`keepouts.rs`, `placement.rs`, `datums.rs`):** Exact `(z_min, z_max)` keepout volumes (zero `z: None`), volumetric `clear_in_z_range`, canonical `DatumSolver`.
- **Lane 4B (`joints.rs`, `construction.rs`, `mechanical.rs`, `clearance.rs`):** Unified `JointSpec` compiler, pure 5-stage `resolve()` replacing all post-hoc body mutations and `middle-frame` harvest hack, port Tray/Rigid/Gasket(PoronStrip).
- **Lane 4C (`ports.rs`, `catalogue/`, `footprints/`):** Declarative `PortInterface` metadata on bundled footprints & Unified C3/S1/C5 daughterboards, multi-body seam-splitting port solver & `PortInsert` emission.

### Wave 5 — Full 2.5D+ Enclosure Compilers & Modular Attachments
- **Lane 5A (`compilers/gasket/`):** Lift `sides.len() < 4` restriction; implement `PoronStrip`, `GasketSock`, `Tadpole`, `ORing`, and `LeafSpring` styles.
- **Lane 5B (`compilers/enclosures/`):** `TopMount`, `BottomMount`, `IntegratedPlate`, N-layer `Sandwich` + full-stack through-bolts, and `TwoPiece` vertical (bezel margins, auto-derived WKL/HHKB/cluster blocker top frames, `StepRabbet` alignment lips, parting seam Z).
- **Lane 5C (`compilers/attachments/`, `web/crates/case/`):** Underside `WeightBaySpec`, `BadgeSpec`, `DaughterboardSpec`, `PortInsertSpec`, local-frame `Pose3` `SidePanelSpec`, and metadata-driven Case UI pickers + Sandwich layer list controls. *(Prerequisite before emitting non-identity `Pose3` bodies: update `cad/core/src/qualification/final_trace/` to prove posed bodies in local space with transform error bound — Wave 2 review M3.)*

### Wave 6 — CAD Kernel Tier B (3D B-Rep Primitives), Sloped/Sculpted Housings, & Multi-Setup DFM
- **Coordinator prep commit:** Add `BodyOp::ClipPlane` and `BodyOp::CrossBore` to `contracts/rust/src/case.rs`.
- **Lane 6A (`cad/core/src/`):** Arbitrary-axis `Support::Round`, analytic `EdgeCurve::Ellipse` + STEP `ELLIPSE`, generalized `check_shell()` + 3D divergence-theorem signed volume, `brep3d/clip.rs` exact half-space trimming, `brep3d/cross_bore.rs` planar-wall cross-bore subtraction.
- **Lane 6B (`compilers/sculpting.rs`, `dfm/`, `web/crates/case/`):** Typing-angle wedges + flush angled weight alignment, exterior top/bottom chamfers & front cherry lips, horizontal `SidePanelFastener` cross-bores, multi-setup & overhang 3D DFM rules, Exterior Profile UI controls.
- **Closeout:** `rustfmt <touched-cad-files>`, `python3 scripts/check.py build browser`, full `check.py`, `check.py release` `.wasm` size verification, and final architectural review.
